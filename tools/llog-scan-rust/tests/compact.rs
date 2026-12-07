//! `compact: true` (MCP-05): the same evidence in fewer bytes, through every tool that takes it.
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = format!(
            "{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(format!("latticelog-compact-{unique}"));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn trace(n: u64) -> String {
    format!("{:032x}", 0xbeef_0000 + n)
}

/// 600 events: one in 7 an error, one in 5 a warning, traces of 20 events whose operations form a chain.
fn store() -> Dir {
    let dir = Dir::new();
    llog_scan::server::local::initialize(&dir.0).unwrap();
    let mut input =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    input += &json!({"type": "context", "ref": 1, "kind": "Resource",
        "attributes": [["service.name", "checkout"]]})
    .to_string();
    input.push('\n');
    for seq in 1..=600u64 {
        let severity = if seq % 7 == 0 {
            17
        } else if seq % 5 == 0 {
            13
        } else {
            9
        };
        let mut record = json!({"type": "record", "seq": seq.to_string(), "severity_number": severity,
            "time": format!("2026-01-01T00:{:02}:{:02}Z", seq / 60, seq % 60), "context": 1,
            "event": format!("step.{}", seq % 11), "trace_id": trace(seq / 20),
            "operation_id": format!("op-{seq}"), "body": format!("event number {seq}"),
            "attributes": [["n", seq as i64]]});
        if seq % 20 != 0 {
            record["parent_operation_id"] = json!(format!("op-{}", seq - 1));
        }
        if severity == 17 {
            record["exception"] =
                json!({"type": "TimeoutError", "message": format!("timed out after {seq} ms")});
        }
        input += &record.to_string();
        input.push('\n');
    }
    llog_scan::server::local::import_from(&dir.0, &mut input.as_bytes()).unwrap();
    dir
}

fn ask(store: &Path, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("mcp")
        .arg(store)
        .arg("--no-service")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"protocolVersion":"2025-11-25"}}}}"#
    )
    .unwrap();
    for (i, (name, arguments)) in calls.iter().enumerate() {
        let request = json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}});
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let reply: Value = serde_json::from_str(line).unwrap();
            assert_eq!(reply["result"]["isError"], false, "{reply}");
            reply["result"]["structuredContent"].clone()
        })
        .collect()
}

/// Every event reference in a document, written out in full, by where it appears.
fn references(document: &Value) -> BTreeSet<(String, String)> {
    let prefix = document["ref_prefix"].as_str().unwrap_or_default();
    let full = |value: &Value| {
        value.as_str().map(|text| {
            if text.starts_with("llog://") {
                text.to_owned()
            } else {
                format!("{prefix}{text}")
            }
        })
    };
    let mut out = BTreeSet::new();
    for list in ["timeline", "events", "groups", "relations"] {
        for row in document[list].as_array().into_iter().flatten() {
            for key in ["ref", "first_ref", "last_ref"] {
                if let Some(reference) = full(&row[key]) {
                    out.insert((format!("{list}.{key}"), reference));
                }
            }
            for reference in row["evidence_refs"].as_array().into_iter().flatten() {
                out.insert((format!("{list}.evidence_refs"), full(reference).unwrap()));
            }
        }
    }
    out
}

fn size(document: &Value) -> usize {
    document.to_string().len()
}

#[test]
fn compact_replies_carry_the_same_evidence_in_fewer_bytes() {
    let dir = store();
    let big = json!({"budget_bytes": 1_000_000, "max_events": 1000, "max_groups": 100});
    let with = |arguments: &Value, compact: bool| {
        let mut arguments = arguments.clone();
        arguments["compact"] = json!(compact);
        arguments
    };
    let tools = [
        ("search_events", json!({"limit": 200})),
        ("get_context_pack", big.clone()),
        (
            "get_trace",
            json!({"trace_id": trace(3), "budget_bytes": 1_000_000}),
        ),
        ("get_evidence_delta", big.clone()),
        ("get_error_groups", json!({"top": 200})),
        ("get_related_events", json!({"ref": "45"})),
        ("get_rare_events", json!({"max_count": 1000})),
        ("get_overview", json!({})),
    ];
    let mut calls = Vec::new();
    for (name, arguments) in &tools {
        calls.push((*name, with(arguments, false)));
        calls.push((*name, with(arguments, true)));
    }
    let documents = ask(&dir.0, &calls);
    for (i, (name, _)) in tools.iter().enumerate() {
        let (plain, compact) = (&documents[2 * i], &documents[2 * i + 1]);
        assert_eq!(compact["compact"], 1, "{name}");
        // A budget holds more compact rows: a truncated plain reply has a subset of the compact one.
        let (a, b) = (references(plain), references(compact));
        let fits = plain["coverage"]["truncated"] == true;
        assert!(
            if fits { a.is_subset(&b) } else { a == b },
            "{name}: only plain {:?}; only compact {:?}",
            a.difference(&b).take(5).collect::<Vec<_>>(),
            b.difference(&a).take(5).collect::<Vec<_>>()
        );
        assert!(
            size(compact) < size(plain),
            "{name}: {} >= {}",
            size(compact),
            size(plain)
        );
        // The store's prefix is written once.
        let text = compact.to_string();
        assert!(text.matches("llog://").count() <= 1, "{name}: {text}");
        for list in ["timeline", "events"] {
            for row in compact[list].as_array().into_iter().flatten() {
                assert!(
                    row.get("evidence_ref").is_none() && row.get("source").is_none(),
                    "{name}"
                );
                assert!(row.get("dt_us").is_none(), "{name}");
            }
            let rows = |document: &Value| document[list].as_array().map_or(0, Vec::len);
            if fits {
                assert!(rows(plain) <= rows(compact), "{name}");
            } else {
                assert_eq!(rows(plain), rows(compact), "{name}");
            }
        }
        // Only the declared paths this document has.
        let declared = compact["trust"]["untrusted_fields"].as_array().unwrap();
        assert!(
            declared.len() <= plain["trust"]["untrusted_fields"].as_array().unwrap().len(),
            "{name}"
        );
        if let Some(rows) = compact["timeline"]
            .as_array()
            .filter(|rows| !rows.is_empty())
        {
            assert!(declared.contains(&json!("timeline[].msg")), "{name}");
            assert!(rows.iter().any(|row| row["msg"].is_string()), "{name}");
        }
    }
    // A short reference reads the event, as the full one does.
    let reference = documents[3]["timeline"][0]["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = ask(
        &dir.0,
        &[
            ("get_event", json!({"ref": reference})),
            (
                "get_event",
                json!({"ref": format!("{}{reference}", documents[3]["ref_prefix"].as_str().unwrap())}),
            ),
        ],
    );
    assert_eq!(read[0]["event"], read[1]["event"]);
}

#[test]
fn a_budget_holds_more_events_when_compact() {
    let dir = store();
    let call = |compact: bool| {
        (
            "get_context_pack",
            json!({"budget_bytes": 16_384, "max_events": 1000, "compact": compact}),
        )
    };
    let documents = ask(&dir.0, &[call(false), call(true)]);
    let rows = |document: &Value| document["timeline"].as_array().unwrap().len();
    assert!(size(&documents[0]) <= 16_384 && size(&documents[1]) <= 16_384);
    assert!(
        rows(&documents[1]) * 10 >= rows(&documents[0]) * 12,
        "{} rows compact, {} plain",
        rows(&documents[1]),
        rows(&documents[0])
    );
    assert_eq!(
        documents[1]["coverage"]["structured_bytes"],
        size(&documents[1])
    );
}

#[test]
fn a_compact_delta_chain_delivers_every_event_once() {
    let dir = store();
    let mut token: Option<String> = None;
    let mut delivered = BTreeSet::new();
    for _ in 0..40 {
        let mut arguments =
            json!({"budget_bytes": 16_000, "total_budget_bytes": 2_000_000, "compact": true});
        if let Some(token) = &token {
            arguments["delivered_token"] = json!(token);
        }
        let document = ask(&dir.0, &[("get_evidence_delta", arguments)]).remove(0);
        for row in document["timeline"].as_array().unwrap() {
            let sequence: u64 = row["ref"].as_str().unwrap().parse().unwrap();
            assert!(delivered.insert(sequence), "{sequence} delivered again");
        }
        assert_eq!(document["delivery"]["delivered_events"], delivered.len());
        token = document["delivery"]["delivered_token"]
            .as_str()
            .map(str::to_owned);
    }
    assert_eq!(delivered, (1..=600).collect());
}
