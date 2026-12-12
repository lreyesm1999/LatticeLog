//! `explain_query_cost` and `get_evidence_delta` (MCP-02).
use llog_scan::server::local::{LocalStore, Selection};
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
        let path = std::env::temp_dir().join(format!("latticelog-delta-{unique}"));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Held while a test writes a store in this process and while one spawns a child. A child process starts with a
/// copy of every open descriptor, closed only once its program is loaded (macOS takes milliseconds there), and a
/// copy of the store's LOCK keeps its lock: opening the store again at that moment fails with "operation would
/// block". Tests run in parallel threads, so a spawn must not overlap a store being written.
static SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn spawn_lock() -> std::sync::MutexGuard<'static, ()> {
    SPAWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn trace(n: u64) -> String {
    format!("{:032x}", 0xfeed_0000 + n)
}

/// `count` events in time order: one in 7 is an error, one in 5 a warning; traces of 50 events each; each run of
/// 4,096 is a block of its own, so the traces of different blocks differ.
fn store(count: u64) -> Dir {
    let dir = Dir::new();
    let _no_spawn = spawn_lock();
    llog_scan::server::local::initialize(&dir.0).unwrap();
    let mut input =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    input += &json!({"type": "context", "ref": 1, "kind": "Resource",
        "attributes": [["service.name", "checkout"]]})
    .to_string();
    input.push('\n');
    for seq in 1..=count {
        let severity = if seq % 7 == 0 {
            17
        } else if seq % 5 == 0 {
            13
        } else {
            9
        };
        let record = json!({"type": "record", "seq": seq.to_string(), "severity_number": severity,
            "time": format!("2026-01-01T{:02}:{:02}:{:02}Z", seq / 3600, seq / 60 % 60, seq % 60),
            "context": 1, "event": format!("step.{}", seq % 11), "trace_id": trace(seq / 50),
            "body": format!("event number {seq}"), "attributes": [["n", seq as i64]]});
        input += &record.to_string();
        input.push('\n');
    }
    llog_scan::server::local::import_from(&dir.0, &mut input.as_bytes()).unwrap();
    dir
}

#[test]
fn the_cost_is_what_the_query_reads() {
    let dir = store(10_000);
    let store = LocalStore::open(&dir.0).unwrap();
    for filter in [
        String::new(),
        format!("trace_id = '{}'", trace(3)),
        format!("trace_id = '{}'", trace(150)),
        "severity >= 17".into(),
        "n > 9000".into(),
        "n = 123456".into(),
    ] {
        let selection = || Selection {
            filter: filter.clone(),
            ..Selection::default()
        };
        let cost = store.cost(selection()).unwrap();
        let estimate = &cost["estimate"];
        let read = store.query(selection(), None, 10_000, false, true).unwrap();
        let stats = &read["stats"];
        assert_eq!(read["coverage"]["truncated"], false, "{filter}");
        assert_eq!(
            estimate["blocks_to_read"], stats["blocks_scanned"],
            "{filter}"
        );
        assert_eq!(
            estimate["blocks_pruned"], stats["blocks_pruned"],
            "{filter}"
        );
        assert_eq!(estimate["pruned_by"], stats["pruned_by"], "{filter}");
        assert_eq!(estimate["bytes_to_read"], stats["bytes_read"], "{filter}");
        assert_eq!(
            estimate["segments_to_open"], stats["segments_scanned"],
            "{filter}"
        );
        assert_eq!(
            estimate["records_to_decode_at_most"], stats["records_decoded"],
            "{filter}"
        );
        assert!(
            estimate["blocks_total"].as_u64().unwrap()
                >= estimate["blocks_to_read"].as_u64().unwrap(),
            "{filter}"
        );
    }
    // A lookup by trace reads one of the three blocks.
    let one = store
        .cost(Selection {
            filter: format!("trace_id = '{}'", trace(3)),
            ..Selection::default()
        })
        .unwrap();
    assert_eq!(one["estimate"]["blocks_total"], 3);
    assert_eq!(one["estimate"]["blocks_to_read"], 1);
}

struct Mcp {
    requests: Vec<Value>,
}

impl Mcp {
    fn new() -> Self {
        Self {
            requests: vec![
                json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
            ],
        }
    }

    fn call(&mut self, name: &str, arguments: Value) {
        let id = self.requests.len();
        self.requests
            .push(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}));
    }

    /// Each call's result, in order.
    fn run(self, store: &Path) -> Vec<Value> {
        let spawning = spawn_lock();
        let mut child = Command::new(env!("CARGO_BIN_EXE_latticelog"))
            .arg("mcp")
            .arg(store)
            .arg("--no-service")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(spawning);
        let mut input = child.stdin.take().unwrap();
        for request in &self.requests {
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
        assert_eq!(replies.len(), self.requests.len());
        replies[1..]
            .iter()
            .map(|reply| reply["result"].clone())
            .collect()
    }
}

/// One `get_evidence_delta` call at a time, each with the previous reply's token.
fn chain(store: &Path, steps: &[Value]) -> Vec<Value> {
    let mut results = Vec::new();
    let mut token: Option<String> = None;
    for step in steps {
        let mut arguments = step.clone();
        if let Some(token) = &token {
            arguments["delivered_token"] = json!(token);
        }
        let mut mcp = Mcp::new();
        mcp.call("get_evidence_delta", arguments);
        let result = mcp.run(store).remove(0);
        assert_eq!(result["isError"], false, "{result}");
        let document = result["structuredContent"].clone();
        token = document["delivery"]["delivered_token"]
            .as_str()
            .map(str::to_owned);
        results.push(document);
    }
    results
}

fn timeline(document: &Value) -> Vec<u64> {
    document["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let reference = row["ref"].as_str().unwrap();
            reference.rsplit_once("/e/").unwrap().1.parse().unwrap()
        })
        .collect()
}

fn size(document: &Value) -> u64 {
    serde_json::to_vec(document).unwrap().len() as u64
}

#[test]
fn a_delta_chain_delivers_every_event_once_within_its_budget() {
    let dir = store(600);
    let step = json!({"budget_bytes": 16_000, "total_budget_bytes": 2_000_000});
    let documents = chain(&dir.0, &vec![step; 60]);
    let mut delivered = BTreeSet::new();
    let mut spent = 0;
    for (i, document) in documents.iter().enumerate() {
        for sequence in timeline(document) {
            assert!(
                delivered.insert(sequence),
                "call {i} delivered {sequence} again"
            );
        }
        spent += size(document);
        let delivery = &document["delivery"];
        assert!(
            spent <= delivery["used_bytes"].as_u64().unwrap(),
            "call {i}"
        );
        assert_eq!(delivery["delivered_events"], delivered.len(), "call {i}");
        assert_eq!(
            document["coverage"]["not_yet_delivered"],
            600 - delivered.len(),
            "call {i}"
        );
        if i > 0 && delivered.len() < 600 {
            assert!(
                delivery["new_events"].as_u64().unwrap() > 0,
                "call {i} made no progress"
            );
        }
    }
    assert_eq!(delivered, (1..=600).collect(), "every event, once");
    // The first call gives the errors first, as a context pack does.
    let first = timeline(&documents[0]);
    assert!(first.iter().filter(|&&sequence| sequence % 7 == 0).count() > first.len() / 2);
    // Once all is delivered, further calls deliver nothing.
    assert_eq!(documents.last().unwrap()["delivery"]["new_events"], 0);
}

#[test]
fn a_delta_chain_stops_at_its_total_budget() {
    let dir = store(600);
    let total = 30_000;
    let step = json!({"budget_bytes": 8000, "total_budget_bytes": total});
    let documents = chain(&dir.0, &vec![step; 12]);
    // Replies that only say the budget is spent carry no evidence and are not charged.
    let mut charged = 0;
    for document in &documents {
        let used = document["delivery"]["used_bytes"].as_u64().unwrap();
        assert!(used <= total);
        if document["coverage"]["total_budget_exhausted"] != true {
            charged += size(document);
            assert!(charged <= used, "{charged} > {used}");
        } else {
            assert_eq!(document["timeline"], json!([]));
        }
    }
    assert!(charged <= total);
    let last = documents.last().unwrap();
    assert_eq!(last["coverage"]["total_budget_exhausted"], true);
    assert!(documents[0]["coverage"]["total_budget_exhausted"] != true);
}

#[test]
fn a_delta_chain_may_change_its_scope() {
    let dir = store(300);
    let documents = chain(
        &dir.0,
        &[
            json!({"where": "severity >= 17", "budget_bytes": 60_000, "max_events": 1000}),
            json!({"budget_bytes": 60_000, "max_events": 1000}),
        ],
    );
    let errors = timeline(&documents[0]);
    assert_eq!(errors, (1..=300).filter(|n| n % 7 == 0).collect::<Vec<_>>());
    let rest = timeline(&documents[1]);
    assert!(
        rest.iter().all(|n| n % 7 != 0),
        "errors were delivered again"
    );
    assert_eq!(documents[1]["coverage"]["already_delivered"], errors.len());
}

#[test]
fn bad_tokens_and_the_cost_tool_over_mcp() {
    let dir = store(300);
    let mut mcp = Mcp::new();
    mcp.call(
        "get_evidence_delta",
        json!({"delivered_token": "not a token"}),
    );
    // A forged token cannot make the server expand a huge set.
    let forged = base64_url(&json!({"version": 1, "total": 1000, "used": 0,
        "stores": {"x": [[1, u64::MAX / 2]]}}));
    mcp.call("get_evidence_delta", json!({"delivered_token": forged}));
    mcp.call(
        "explain_query_cost",
        json!({"trace_id": trace(2), "where": "severity >= 13"}),
    );
    let results = mcp.run(&dir.0);
    assert_eq!(results[0]["isError"], true);
    assert_eq!(results[1]["isError"], true);
    let cost = &results[2]["structuredContent"];
    assert_eq!(cost["format"], "latticelog.cost.v1");
    assert_eq!(cost["total"]["blocks_to_read"], 1);
    assert!(
        cost["sources"][0]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|condition| condition["condition"]
                .as_str()
                .unwrap()
                .starts_with("Trace Eq"))
    );
}

fn base64_url(value: &Value) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = value.to_string().into_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &byte)| n | u32::from(byte) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}
