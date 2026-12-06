#![cfg(feature = "server-pilot")]

use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Cursor, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        // The clock alone is not unique: macOS reports microseconds, and tests run in parallel threads.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let root =
            std::env::temp_dir().join(format!("latticelog-local-{}-{unique}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root);
        assert!(fixture.run("init", &[]).status.success());
        fs::copy(golden(), fixture.segment()).unwrap();
        fixture
    }

    fn segment(&self) -> PathBuf {
        let bytes = fs::read(golden()).unwrap();
        let id = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
        self.0.join("segments").join(format!("seg-{id:010}.llog"))
    }

    fn run(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_latticelog"))
            .arg(command)
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/GoldenFiles/v0.3/contextual-deflate.llog")
}

fn returned(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn mcp(fixture: &Fixture, path: Option<&Path>) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_latticelog"));
    command
        .args(["mcp", "--no-service"])
        .env("LATTICELOG_CONFIG_DIR", fixture.0.join("config"))
        .env("LATTICELOG_DATA_DIR", fixture.0.join("data"))
        .current_dir(&fixture.0);
    if let Some(path) = path {
        command.arg(path);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn tool(fixture: &Fixture, path: Option<&Path>, name: &str, args: Value) -> Value {
    let mut child = mcp(fixture, path);
    let request = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":name, "arguments":args}});
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    returned(child.wait_with_output().unwrap())["result"].clone()
}

fn demo(path: &Path, count: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("demo")
        .arg(path)
        .args(["--orders", count])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn context_budget_covers_the_complete_payload_and_preserves_evidence_refs() {
    let fixture = Fixture::new();
    let path = fixture.0.join("demo-v2");
    demo(&path, "30");
    let small = tool(
        &fixture,
        Some(&path),
        "get_context_pack",
        json!({
            "budget_bytes": 8192, "budget_tokens": 500, "max_events": 2, "max_groups": 0,
        }),
    );
    assert_eq!(small["isError"], false, "{small}");
    let small = &small["structuredContent"];
    let size = serde_json::to_vec(small).unwrap().len();
    assert!(size <= 2000);
    assert_eq!(small["coverage"]["structured_bytes"], size);
    assert_eq!(
        small["coverage"]["estimated_tokens_utf8_bytes_div_4"],
        size.div_ceil(4)
    );
    assert_eq!(small["coverage"]["effective_budget_bytes"], 2000);
    assert_eq!(small["context_version"], "2");
    assert!(small["timeline"].as_array().unwrap().len() <= 2);
    assert!(small["groups"].as_array().is_none_or(Vec::is_empty));
    let summary = tool(
        &fixture,
        Some(&path),
        "get_context_pack",
        json!({"detail_level":"summary"}),
    );
    assert_eq!(summary["isError"], false, "{summary}");
    assert!(summary["structuredContent"].get("timeline").is_none());
    let full = tool(
        &fixture,
        Some(&path),
        "get_context_pack",
        json!({"detail_level":"evidence", "max_events":10}),
    );
    assert_eq!(full["isError"], false, "{full}");
    let full = &full["structuredContent"];
    let reference = &full["timeline"][0]["evidence_ref"];
    assert!(reference.as_str().unwrap().starts_with("llog://"));
    let event = tool(&fixture, Some(&path), "get_event", json!({"ref":reference}));
    assert_eq!(event["structuredContent"]["event"]["ref"], *reference);
    let relation = &full["relations"][0];
    assert_eq!(relation["classification"], "observed");
    assert!(
        relation["evidence_refs"][0]
            .as_str()
            .unwrap()
            .starts_with("llog://")
    );
}

#[test]
fn context_continuation_moves_past_the_capped_candidate_window() {
    let fixture = Fixture::new();
    let path = fixture.0.join("many-events");
    demo(&path, "2550");
    let total = llog_scan::server::local::LocalStore::open(&path)
        .unwrap()
        .last_sequence();
    assert!(total > 10_000);
    let options = json!({"max_events": 5, "budget_bytes": 16_000, "where": "seq >= 3"});
    let matched = total - 2;
    let first = tool(&fixture, Some(&path), "get_context_pack", options.clone());
    assert_eq!(first["isError"], false, "{first}");
    let first = &first["structuredContent"];
    assert_eq!(first["coverage"]["candidate_events"], 10_000);
    assert_eq!(first["coverage"]["matched_events"], matched);
    let severity = first["summary"]["by_severity"]
        .as_object()
        .unwrap()
        .values()
        .map(|count| count.as_u64().unwrap())
        .sum::<u64>();
    assert_eq!(severity, matched);
    let token = first["coverage"]["continuation_token"].as_str().unwrap();
    let mut next = options.clone();
    next["continuation_token"] = json!(token);
    let reply = tool(&fixture, Some(&path), "get_context_pack", next.clone());
    assert_eq!(reply["isError"], false, "{reply}");
    let page = &reply["structuredContent"];
    assert_eq!(page["coverage"]["matched_events"], matched);
    assert_eq!(page["coverage"]["candidate_events"], matched - 10_000);
    assert!(page["coverage"].get("continuation_token").is_none());
    let timeline = page["timeline"].as_array().unwrap();
    assert!(!timeline.is_empty());
    assert!(timeline.iter().all(|event| {
        event["ref"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 10_002
    }));
    next["where"] = json!("level >= ERROR");
    let rejected = tool(&fixture, Some(&path), "get_context_pack", next);
    assert_eq!(rejected["isError"], true);

    let exact = tool(
        &fixture,
        Some(&path),
        "get_context_pack",
        json!({"where":"seq <= 10000", "max_events": 5}),
    );
    assert_eq!(exact["isError"], false, "{exact}");
    let coverage = &exact["structuredContent"]["coverage"];
    assert_eq!(coverage["matched_events"], 10_000);
    assert_eq!(coverage["candidate_window_truncated"], false);
    assert!(coverage.get("continuation_token").is_none());
}

#[test]
fn continued_context_recounts_after_retention_in_the_same_session() {
    use llog_scan::server::local;

    let fixture = Fixture::new();
    let path = fixture.0.join("paginated-store");
    local::initialize(&path).unwrap();
    let append = |count, time, severity| {
        let mut lines = Vec::new();
        writeln!(
            lines,
            "{}",
            json!({"type":"header", "format":"latticelog.jsonl", "version":1})
        )
        .unwrap();
        for sequence in 1u64..=count {
            writeln!(lines, "{}", json!({"type":"record", "seq":sequence.to_string(), "time":time, "severity_number":severity})).unwrap();
        }
        // Other tests in this binary spawn processes. A child forked while the previous import still had the
        // store's LOCK open keeps a copy of that descriptor, and so the lock, until it execs. Retry for that.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match local::import_from(&path, &mut Cursor::new(&lines)) {
                Err(error) if error.exit_code == 6 && std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                result => break result.unwrap(),
            };
        }
    };
    append(4, "2024-01-01T00:00:00Z", 17);
    append(10_020, "2025-01-01T00:00:00Z", 9);
    let mut child = mcp(&fixture, Some(&path));
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |args| {
        let request = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"get_context_pack", "arguments":args}});
        writeln!(input, "{request}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        reply["result"]["structuredContent"].clone()
    };
    let first = call(json!({"max_events": 5}));
    let token = &first["coverage"]["continuation_token"];
    assert!(token.is_string());
    assert_eq!(first["coverage"]["matched_events"], 10_024);
    let next = json!({"max_events": 5, "continuation_token": token});

    append(3, "2025-01-02T00:00:00Z", 17);
    let warm = call(next.clone());
    let cold = tool(&fixture, Some(&path), "get_context_pack", next.clone());
    assert_eq!(warm, cold["structuredContent"]);
    assert_eq!(warm["coverage"]["matched_events"], 10_024);
    assert_eq!(
        warm["summary"]["by_severity"],
        json!({"ERROR":4, "INFO":10020})
    );

    let retired = local::retention(&path, Some("2024-06-01T00:00:00Z"), None, false).unwrap();
    assert_eq!(retired["records"], 4);
    let refreshed = call(next);
    assert_eq!(refreshed["coverage"]["matched_events"], 10_020);
    assert_eq!(refreshed["coverage"]["candidate_events"], 24);
    assert_eq!(refreshed["summary"]["by_severity"], json!({"INFO":10020}));
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn multi_source_context_merge_is_deterministic() {
    let fixture = Fixture::new();
    let roots = fixture.0.join("roots");
    fs::create_dir(&roots).unwrap();
    demo(&roots.join("a"), "10");
    demo(&roots.join("b"), "15");
    let config = fixture.0.join("config");
    fs::create_dir(&config).unwrap();
    fs::write(
        config.join("config.json"),
        json!({
            "format":"latticelog.config", "version":1, "roots":[roots],
        })
        .to_string(),
    )
    .unwrap();
    let args = json!({"source":["a", "b"], "max_events":6, "max_groups":2});
    let first = tool(&fixture, None, "get_context_pack", args.clone());
    assert_eq!(first["isError"], false, "{first}");
    let second = tool(&fixture, None, "get_context_pack", args.clone());
    assert_eq!(first["structuredContent"], second["structuredContent"]);
    let page = &first["structuredContent"];
    assert_eq!(page["sources"].as_array().unwrap().len(), 2);
    assert!(page["timeline"].as_array().unwrap().len() <= 6);
    assert!(
        page["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["source"].is_string())
    );
    assert!(
        page["relations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|relation| relation["source"].is_string())
    );

    fs::write(roots.join("b/MANIFEST.jsonl"), b"partial journal").unwrap();
    let partial = tool(&fixture, None, "get_context_pack", args);
    assert_eq!(partial["isError"], false, "{partial}");
    let page = &partial["structuredContent"];
    assert_eq!(page["coverage"]["partial_results"], true, "{page}");
    assert_eq!(page["coverage"]["matched_events"], "unknown (partial scan)");
    assert!(page["summary"].get("total_events").is_none());
}

#[test]
fn native_cli_queries_and_exports_managed_segments() {
    let fixture = Fixture::new();
    let full = returned(fixture.run("query", &["--format", "json", "--where", "seq >= 1"]));
    let events = full["events"].as_array().unwrap();
    assert!(events.len() >= 3);
    let first = returned(fixture.run(
        "query",
        &["--format", "json", "--where", "seq >= 1", "--limit", "2"],
    ));
    let cursor = first["coverage"]["next_cursor"].as_str().unwrap();
    let second = returned(fixture.run(
        "query",
        &[
            "--format",
            "json",
            "--where",
            "seq >= 1",
            "--cursor",
            cursor,
            "--no-index",
        ],
    ));
    assert_eq!(&second["events"].as_array().unwrap()[..], &events[2..]);
    let wrong_scope = fixture.run("query", &["--cursor", cursor, "--where", "seq >= 2"]);
    assert_eq!(wrong_scope.status.code(), Some(1));
    let reference = events[0]["ref"].as_str().unwrap();
    let event = returned(fixture.run("event", &[reference]));
    assert_eq!(event["event"], events[0]);
    let stats = returned(fixture.run("stats", &["--format", "json", "--by", "level"]));
    assert_eq!(stats["total"], events.len());
    let export = fixture.run("export", &["--format", "llog-jsonl", "--stdout"]);
    assert!(export.status.success());
    let decoded: Vec<Value> = String::from_utf8(export.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(decoded[0]["format"], "latticelog.jsonl");
    assert_eq!(
        decoded
            .iter()
            .filter(|line| line["type"] == "record")
            .count(),
        events.len()
    );
    let export_path = fixture.0.join("portable.jsonl");
    let text = decoded
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&export_path, text).unwrap();
    let imported_store = fixture.0.join("imported");
    let result = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("import")
        .arg(&imported_store)
        .arg(&export_path)
        .args(["--format", "llog-jsonl"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let store = llog_scan::server::local::LocalStore::open(&imported_store).unwrap();
    let query = store
        .query(Default::default(), None, 100, false, true)
        .unwrap();
    let imported = query["events"].as_array().unwrap();
    assert_eq!(imported.len(), events.len());
    for (left, right) in imported.iter().zip(events) {
        for field in [
            "time",
            "observed_time",
            "severity",
            "event_id",
            "event",
            "body",
            "attributes",
            "trace_id",
            "exception",
        ] {
            assert_eq!(
                left[field], right[field],
                "{field} differs across the canonical round trip"
            );
        }
    }
}

#[test]
fn query_does_not_take_writer_lock_or_change_a_torn_store() {
    let fixture = Fixture::new();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(fixture.0.join("LOCK"))
        .unwrap();
    lock.try_lock().unwrap();
    let segment = fixture.segment();
    let mut content = fs::read(&segment).unwrap();
    let trailer = &content[content.len() - 20..];
    let footer = u64::from_le_bytes(trailer[..8].try_into().unwrap()) as usize;
    content.truncate(footer);
    content.extend(b"incomplete");
    fs::write(&segment, &content).unwrap();
    let manifest = fixture.0.join("MANIFEST.jsonl");
    let mut journal = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&manifest)
        .unwrap();
    journal.write_all(b"partial journal").unwrap();
    drop(journal);
    let result = fixture.run("query", &["--format", "json"]);
    assert_eq!(result.status.code(), Some(4));
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["coverage"]["includes_unsealed_segments"], true);
    assert_eq!(value["coverage"]["partial_results"], true);
    assert!(value["events"].as_array().unwrap().len() >= 3);
    let verify = fixture.run("verify", &["--format", "json"]);
    assert_eq!(verify.status.code(), Some(3));
    let value: Value = serde_json::from_slice(&verify.stdout).unwrap();
    assert_eq!(value["issues"][0]["kind"], "MissingFooter");
    assert_eq!(fs::read(&segment).unwrap(), content);
    assert_eq!(fs::read(&manifest).unwrap(), b"partial journal");
    drop(lock);
    let result = fixture.run("repair", &[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let recovered: Vec<_> = fs::read_dir(fixture.0.join("recovered")).unwrap().collect();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        fs::read(recovered.into_iter().next().unwrap().unwrap().path()).unwrap(),
        b"incomplete"
    );
    assert_eq!(
        returned(fixture.run("verify", &["--format", "json"]))["ok"],
        true
    );
}

#[test]
fn native_cli_backs_up_and_plans_retention() {
    let fixture = Fixture::new();
    let bytes = fs::read(fixture.segment()).unwrap();
    let plan = returned(fixture.run(
        "retention",
        &["--max-age", "1s", "--dry-run", "--format", "json"],
    ));
    assert_eq!(plan["segments"], 1);
    assert_eq!(fs::read(fixture.segment()).unwrap(), bytes);
    assert!(!fixture.0.join("MANIFEST.jsonl").exists());
    let target = fixture.0.join("copy.partial");
    let result = fixture.run("backup", &[target.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let contents = llog_scan::server::local::verify(&target).unwrap();
    assert_eq!(contents["ok"], true);
    assert_eq!(contents["records"], plan["records"]);
}

#[test]
fn native_mcp_reads_only_its_bound_store() {
    let fixture = Fixture::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("mcp")
        .arg(&fixture.0)
        .arg("--no-service")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_events","arguments":{"where":"seq >= 1","limit":1}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_events","arguments":{"source":"another-source"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search_events","arguments":{"no-redact":true}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"migrate_logs"}}"#,
    ];
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 6);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(
        replies[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true)
    );
    let document = &replies[2]["result"]["structuredContent"];
    assert_eq!(document["trust"]["redaction_applied"], true);
    assert_eq!(document["events"].as_array().unwrap().len(), 1);
    for reply in &replies[3..] {
        assert_eq!(reply["result"]["isError"], true);
    }
}

#[test]
fn native_mcp_serves_requests_without_a_session() {
    let fixture = Fixture::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("mcp")
        .arg(&fixture.0)
        .arg("--no-service")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let meta = |version: &str| {
        json!({"io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"}})
    };
    let request = |id: u64, method: &str, mut params: Value, meta: Value| {
        params["_meta"] = meta;
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    };
    let search = json!({"name": "search_events", "arguments": {"where": "seq >= 1", "limit": 1}});
    let requests = [
        request(1, "server/discover", json!({}), meta("2026-07-28")),
        request(2, "tools/list", json!({}), meta("2026-07-28")),
        request(3, "tools/call", search.clone(), meta("2026-07-28")),
        request(
            4,
            "tools/call",
            json!({"name": "no_such_tool"}),
            meta("2026-07-28"),
        ),
        request(
            5,
            "tools/call",
            json!({"name": "migrate_logs"}),
            meta("2026-07-28"),
        ),
        request(6, "tools/list", json!({}), meta("1900-01-01")),
        request(
            7,
            "tools/list",
            json!({}),
            json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28"}),
        ),
        request(8, "ping", json!({}), meta("2026-07-28")),
        // A client of an earlier revision on the same process still gets its handshake and plain results.
        json!({"jsonrpc": "2.0", "id": 9, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
        json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": search}),
    ];
    let mut input = child.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 10);
    let discover = &replies[0]["result"];
    assert_eq!(discover["resultType"], "complete");
    assert_eq!(discover["supportedVersions"], json!(["2026-07-28"]));
    assert!(discover["capabilities"]["tools"].is_object());
    assert_eq!(discover["cacheScope"], "public");
    assert!(discover["ttlMs"].as_u64().is_some());
    assert_eq!(
        discover["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "latticelog"
    );
    let list = &replies[1]["result"];
    assert_eq!(list["resultType"], "complete");
    assert!(list["ttlMs"].as_u64().is_some());
    assert_eq!(list["cacheScope"], "public");
    let names: Vec<_> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"search_events") && !names.contains(&"migrate_logs"));
    let call = &replies[2]["result"];
    assert_eq!(call["resultType"], "complete");
    assert_eq!(call["isError"], false);
    assert_eq!(
        call["structuredContent"]["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(replies[3]["error"]["code"], -32602);
    // A known tool that cannot run here is a failed call, not a protocol error.
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[4]["result"]["resultType"], "complete");
    assert_eq!(replies[5]["error"]["code"], -32022);
    assert_eq!(
        replies[5]["error"]["data"],
        json!({"supported": ["2026-07-28"], "requested": "1900-01-01"})
    );
    assert_eq!(replies[6]["error"]["code"], -32602);
    assert_eq!(replies[7]["error"]["code"], -32601);
    assert_eq!(replies[8]["result"]["protocolVersion"], "2025-11-25");
    let legacy = &replies[9]["result"];
    assert!(legacy.get("resultType").is_none());
    // The cursor holds the time of the request, so only the events are compared.
    assert_eq!(
        legacy["structuredContent"]["events"],
        call["structuredContent"]["events"]
    );
}

fn latticelog(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .args(args)
        .output()
        .unwrap()
}

fn succeeded(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn native_cli_imports_and_exports_other_formats() {
    let root = Fixture::new();
    let os = |text: &str| std::ffi::OsString::from(text);
    let original: &[u8] = b"# banner\n2024-01-01 12:00:00,250 INFO started\n  detail\r\n\x1b[2m2024-01-01T12:00:05Z\x1b[0m [ERROR] boom\n\xe9t\xe9\nno newline";
    let log = root.0.join("app.log");
    fs::write(&log, original).unwrap();
    let text_store = root.0.join("text");
    let imported = succeeded(latticelog(&[
        &os("import"),
        text_store.as_os_str(),
        log.as_os_str(),
        &os("--format"),
        &os("text"),
        &os("--service"),
        &os("web"),
    ]));
    assert!(String::from_utf8_lossy(&imported.stdout).contains("imported 6 record(s)"));
    let raw = root.0.join("app.copy.log");
    let exported = succeeded(latticelog(&[
        &os("export"),
        text_store.as_os_str(),
        &os("--format"),
        &os("raw"),
        &os("--output"),
        raw.as_os_str(),
    ]));
    assert!(String::from_utf8_lossy(&exported.stderr).contains("exported 6 record(s) as raw"));
    assert_eq!(fs::read(&raw).unwrap(), original);
    let query = returned(latticelog(&[
        &os("query"),
        text_store.as_os_str(),
        &os("--where"),
        &os("level >= INFO"),
        &os("--format"),
        &os("json"),
    ]));
    let times: Vec<_> = query["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["time"].as_str().unwrap().to_owned(),
                e["severity"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        times,
        [
            (
                "2024-01-01T12:00:00.250000000Z".to_owned(),
                "INFO".to_owned()
            ),
            (
                "2024-01-01T12:00:05.000000000Z".to_owned(),
                "ERROR".to_owned()
            ),
        ]
    );

    let jsonl = root.0.join("app.jsonl");
    fs::write(
        &jsonl,
        concat!(
            r#"{"@t":"2024-01-01T12:00:00Z","@l":"Warning","@m":"Hi Bo","Name":"Bo","@tr":"0AF7651916CD43DD8448EB211C80319C"}"#, "\n",
            "not json\n",
            r#"{"event":"user_login","level":30,"time":1704110401000,"service":"auth"}"#, "\n",
        ),
    )
    .unwrap();
    let json_store = root.0.join("json");
    let imported = succeeded(latticelog(&[
        &os("import"),
        json_store.as_os_str(),
        jsonl.as_os_str(),
        &os("--format"),
        &os("jsonl"),
    ]));
    assert!(
        String::from_utf8_lossy(&imported.stdout)
            .contains("mapping: unparseable_json_line_kept_as_text=1"),
        "{}",
        String::from_utf8_lossy(&imported.stdout)
    );
    let otlp = root.0.join("app.otlp.json");
    let exported = succeeded(latticelog(&[
        &os("export"),
        json_store.as_os_str(),
        &os("--format"),
        &os("otlp-json"),
        &os("--output"),
        otlp.as_os_str(),
    ]));
    assert!(
        String::from_utf8_lossy(&exported.stderr).contains("exported 3 record(s) as otlp-json")
    );
    let document: Value = serde_json::from_slice(&fs::read(&otlp).unwrap()).unwrap();
    assert_eq!(document["resourceLogs"].as_array().unwrap().len(), 2);
    let copy = root.0.join("copy");
    succeeded(latticelog(&[
        &os("import"),
        copy.as_os_str(),
        otlp.as_os_str(),
        &os("--format"),
        &os("otlp-json"),
    ]));
    let original = returned(latticelog(&[
        &os("query"),
        json_store.as_os_str(),
        &os("--format"),
        &os("json"),
    ]));
    let copied = returned(latticelog(&[
        &os("query"),
        copy.as_os_str(),
        &os("--format"),
        &os("json"),
    ]));
    let strip = |data: &Value| -> Vec<Value> {
        data["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| {
                let mut event = event.clone();
                for key in ["ref", "observed_time"] {
                    event.as_object_mut().unwrap().remove(key);
                }
                event
            })
            .collect()
    };
    let (left, right) = (strip(&original), strip(&copied));
    assert_eq!(left.len(), 3);
    for (a, b) in left.iter().zip(&right) {
        for key in ["time", "severity", "body", "event", "trace_id", "service"] {
            assert_eq!(a[key], b[key], "{key}");
        }
    }
    assert_eq!(left[2]["event"], "user_login");
    assert_eq!(left[0]["trace_id"], "0af7651916cd43dd8448eb211c80319c");
}
