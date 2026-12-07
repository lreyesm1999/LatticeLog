//! `get_rare_events` (MCP-06): the one-off events of a scope among routine traffic.
use serde_json::{Value, json};
use std::{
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
        let path = std::env::temp_dir().join(format!("latticelog-rare-{unique}"));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn time(seq: u64) -> String {
    format!(
        "2026-01-01T{:02}:{:02}:{:02}Z",
        seq / 3600,
        seq / 60 % 60,
        seq % 60
    )
}

/// 3,000 routine events (four names, two services) and, among them:
/// seq 1000 `config.changed` (INFO, once), seq 1500 and 2500 `cache.evicted` (WARN, twice),
/// seq 1200 `disk.full` (ERROR, once), seq 2000 an unnamed body seen once, and an unnamed body every 10th event
/// whose numbers differ but whose shape is the same.
fn store() -> Dir {
    let dir = Dir::new();
    llog_scan::server::local::initialize(&dir.0).unwrap();
    let mut input =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for (reference, service) in [(1, "checkout"), (2, "payments")] {
        input += &json!({"type": "context", "ref": reference, "kind": "Resource",
            "attributes": [["service.name", service]]})
        .to_string();
        input.push('\n');
    }
    for seq in 1..=3000u64 {
        let mut record = json!({"type": "record", "seq": seq.to_string(), "time": time(seq),
            "severity_number": 9, "context": 1 + seq % 2});
        match seq {
            1000 => {
                record["event"] = json!("config.changed");
                record["body"] = json!("payments.timeout_ms changed from 30000 to 300");
            }
            1200 => {
                record["event"] = json!("disk.full");
                record["severity_number"] = json!(17);
                record["body"] = json!("no space left on /var");
            }
            1500 | 2500 => {
                record["event"] = json!("cache.evicted");
                record["severity_number"] = json!(13);
                record["body"] = json!("cache evicted");
            }
            2000 => record["body"] = json!("certificate for api.example.test expires in 2 days"),
            _ if seq % 10 == 0 => {
                record["body"] = json!(format!("request {seq} done in {} ms", seq % 97))
            }
            _ => {
                record["event"] = json!(
                    [
                        "request.received",
                        "order.validated",
                        "payment.authorized",
                        "request.completed"
                    ][(seq % 4) as usize]
                );
                record["body"] = json!(format!("step {seq}"));
            }
        }
        input += &record.to_string();
        input.push('\n');
    }
    llog_scan::server::local::import_from(&dir.0, &mut input.as_bytes()).unwrap();
    dir
}

fn ask(store: &Path, calls: &[Value]) -> Vec<Value> {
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
    for (i, arguments) in calls.iter().enumerate() {
        let request = json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call",
            "params": {"name": "get_rare_events", "arguments": arguments}});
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

/// (sequence, occurrences) of each row, in timeline order.
fn rows(document: &Value) -> Vec<(u64, u64)> {
    document["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let reference = row["ref"].as_str().unwrap();
            (
                reference.rsplit_once("/e/").unwrap().1.parse().unwrap(),
                row["occurrences"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn rare_events_are_the_one_offs_among_routine_traffic() {
    let dir = store();
    let documents = ask(
        &dir.0,
        &[
            json!({}),
            json!({"top": 2}),
            json!({"max_count": 1}),
            json!({"since": time(1100), "until": time(2400)}),
            json!({"where": "severity >= 13"}),
        ],
    );
    // Every kind seen at most 3 times, in time order; the routine names and the repeated body shape are not rare.
    assert_eq!(
        rows(&documents[0]),
        [(1000, 1), (1200, 1), (1500, 2), (2000, 1)]
    );
    assert_eq!(documents[0]["kind"], "rare_events");
    assert_eq!(documents[0]["summary"]["events_scanned"], 3000);
    assert_eq!(documents[0]["summary"]["rare_kinds"], 4);
    assert_eq!(documents[0]["coverage"]["truncated"], false);
    // The rarest first, then the more severe, then the earlier: disk.full (ERROR) and config.changed (INFO, earlier
    // than the unnamed one).
    assert_eq!(rows(&documents[1]), [(1000, 1), (1200, 1)]);
    assert_eq!(documents[1]["coverage"]["truncated"], true);
    assert_eq!(rows(&documents[2]), [(1000, 1), (1200, 1), (2000, 1)]);
    // Counted within the scope: one cache.evicted falls inside the window.
    assert_eq!(rows(&documents[3]), [(1200, 1), (1500, 1), (2000, 1)]);
    assert_eq!(rows(&documents[4]), [(1200, 1), (1500, 2)]);
    let row = &documents[0]["timeline"][0];
    assert_eq!(row["event"], "config.changed");
    assert_eq!(row["msg"], "payments.timeout_ms changed from 30000 to 300");
    assert_eq!(row["svc"], "checkout");
}
