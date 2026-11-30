//! Real processes killed without warning: the collector while producers send durable batches, and the command that
//! indexes SDK files. A killed process keeps what it handed to the operating system; power cuts are simulated by
//! `server/crash_tests.rs`.
#![cfg(feature = "server-pilot")]

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    thread,
    time::Duration,
};

const TOKEN: &str = "crash-token";
const PRODUCERS: usize = 4;
const PER_BATCH: u64 = 20;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("latticelog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Kills the process if a test fails.
struct Server {
    process: Child,
    address: String,
}

impl Server {
    /// The pilot mode of the collector: one namespace and segments of 512 KiB, so kills also meet rotation.
    fn start(data: &Path) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_latticelog-server"))
            .arg(data)
            .args(["crash", "2"])
            .env("LATTICELOG_PILOT_TOKEN", TOKEN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .trim()
            .strip_prefix("http://")
            .unwrap_or_else(|| panic!("the collector did not start: {line:?}"))
            .trim_end_matches('/')
            .to_owned();
        Self { process, address }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn line(producer: usize, seq: u64) -> String {
    // Incompressible enough for segments to rotate within the test.
    let noise: String = (0..12)
        .map(|i| {
            format!(
                "{:016x}",
                (seq + i * 7 + producer as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            )
        })
        .collect();
    format!(
        "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:00:00Z\",\"severity_number\":9,\
         \"event\":\"{producer}:{seq}\",\"body\":\"{noise}\"}}\n"
    )
}

fn envelope(producer: usize, first: u64) -> Vec<u8> {
    let mut body =
        String::from("{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n");
    for seq in first..first + PER_BATCH {
        body += &line(producer, seq);
    }
    let mut out = b"LLIB\x01\x01\x00\x00".to_vec();
    out.extend([producer as u8 + 1; 16]);
    out.extend(first.to_le_bytes());
    out.extend((first + PER_BATCH - 1).to_le_bytes());
    out.extend((PER_BATCH as u32).to_le_bytes());
    out.extend(crc32fast::hash(body.as_bytes()).to_le_bytes());
    out.extend(body.as_bytes());
    out
}

/// The status of a durable ingest, or `None` when the collector went away.
fn send(address: &str, producer: usize, first: u64) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(address).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let body = envelope(producer, first);
    let head = format!(
        "POST /v1/ingest HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {TOKEN}\r\nConnection: close\r\n\
         Content-Type: application/vnd.latticelog.batch\r\nLatticeLog-Namespace: crash\r\nLatticeLog-Ack: fsync\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&body).ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    let status = reply.split(' ').nth(1)?.parse().ok()?;
    let (_, text) = reply.split_once("\r\n\r\n")?;
    text.trim_end()
        .ends_with('}')
        .then(|| (status, text.to_owned()))
}

/// Every record of a store, by event name.
fn exported(store: &Path) -> HashMap<String, u32> {
    let verified = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("verify")
        .arg(store)
        .output()
        .unwrap();
    assert!(verified.status.success(), "{verified:?}");
    let output = Command::new(env!("CARGO_BIN_EXE_latticelog"))
        .arg("export")
        .arg(store)
        .args(["--format", "llog-jsonl", "--stdout"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    let mut found = HashMap::new();
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        if value["type"] == "record" {
            *found
                .entry(value["event"].as_str().unwrap().to_owned())
                .or_insert(0) += 1;
        }
    }
    found
}

#[test]
fn a_killed_collector_keeps_every_durable_batch_and_repeats_none() {
    let dir = Dir::new("kill-server");
    let confirmed: [AtomicU64; PRODUCERS] = Default::default(); // last sequence confirmed as durable
    let duplicates = AtomicU64::new(0);
    let mut kills = 0;
    for round in 0..8u64 {
        let mut server = Server::start(&dir.0);
        let address = server.address.clone();
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            for (producer, confirmed) in confirmed.iter().enumerate() {
                let (address, stop, duplicates) = (&address, &stop, &duplicates);
                scope.spawn(move || {
                    // Resend the last two confirmed batches: a producer may not have seen their confirmation.
                    let mut next = confirmed
                        .load(SeqCst)
                        .saturating_sub(2 * PER_BATCH)
                        .next_multiple_of(PER_BATCH)
                        + 1;
                    while !stop.load(SeqCst) {
                        let Some((status, text)) = send(address, producer, next) else {
                            break;
                        };
                        assert_eq!(status, 200, "{text}");
                        assert!(text.contains("FsyncConfirmed"), "{text}");
                        if next + PER_BATCH - 1 <= confirmed.load(SeqCst) {
                            assert!(text.contains("\"duplicate\""), "{producer}:{next}: {text}");
                            duplicates.fetch_add(1, SeqCst);
                        } else {
                            confirmed.store(next + PER_BATCH - 1, SeqCst);
                        }
                        next += PER_BATCH;
                    }
                });
            }
            // A different moment each round, from before the first confirmations to well after several rotations.
            thread::sleep(Duration::from_millis(40 + round * round * 31));
            server.process.kill().unwrap();
            server.process.wait().unwrap();
            stop.store(true, SeqCst);
            kills += 1;
        });
    }
    // One clean run that completes what was in flight, then the whole store is compared.
    let server = Server::start(&dir.0);
    let mut sent = [0; PRODUCERS];
    for (producer, sent) in sent.iter_mut().enumerate() {
        let last = confirmed[producer].load(SeqCst) + 2 * PER_BATCH;
        let mut first = last.saturating_sub(5 * PER_BATCH) + 1;
        first = (first - 1).next_multiple_of(PER_BATCH) + 1;
        while first <= last {
            let (status, text) = send(&server.address, producer, first).unwrap();
            assert_eq!(status, 200, "{text}");
            first += PER_BATCH;
        }
        *sent = first - 1;
    }
    drop(server); // killed again, with an unsealed segment
    let mut server = Server::start(&dir.0);
    drop(server.process.stdin.take());
    assert!(server.process.wait().unwrap().success());
    let store = dir.0.join("ns/crash");
    let found = exported(&store);
    for (producer, sent) in sent.into_iter().enumerate() {
        assert!(sent > 0);
        for seq in 1..=sent {
            assert_eq!(
                found.get(&format!("{producer}:{seq}")),
                Some(&1),
                "{producer}:{seq}"
            );
        }
    }
    assert_eq!(found.len() as u64, sent.iter().sum::<u64>());
    assert_eq!(kills, 8);
    assert!(duplicates.load(SeqCst) > 0);
}

#[test]
fn a_killed_indexing_pass_neither_loses_nor_repeats_lines() {
    let dir = Dir::new("kill-index");
    let folder = dir.0.join("logs/orders/p-1");
    fs::create_dir_all(&folder).unwrap();
    for part in ["config", "data"] {
        fs::create_dir(dir.0.join(part)).unwrap();
    }
    fs::write(
        dir.0.join("logs/orders/latticelog.source.json"),
        "{\"format\":\"latticelog.source\",\"version\":1,\"service\":\"orders\",\"environment\":null,\
         \"data_format\":\"latticelog.jsonl\",\"data_version\":1,\"producer_id\":\"df5f02e9dec0463e9dda050237d3325e\",\
         \"layout\":\"process-folders\",\"created\":\"2026-01-01T00:00:00Z\"}",
    )
    .unwrap();
    fs::write(
        folder.join("process.json"),
        "{\"producer_id\": \"cd94758d894d42938ade22cd1931b679\"}",
    )
    .unwrap();
    let log = folder.join("latticelog-00000000000000000001.jsonl");
    fs::write(
        &log,
        "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
    )
    .unwrap();
    let command = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_latticelog"));
        command
            .args(args)
            .env("LATTICELOG_CONFIG_DIR", dir.0.join("config"))
            .env("LATTICELOG_DATA_DIR", dir.0.join("data"))
            .env("LATTICELOG_NO_SERVICE", "1")
            .current_dir(&dir.0)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    };
    let logs = dir.0.join("logs");
    assert!(
        command(&["roots", "add", logs.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let mut total = 0;
    for round in 0..14u64 {
        let mut text = String::new();
        for _ in 0..6000 {
            total += 1;
            text += &line(0, total);
        }
        fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let mut pass = command(&["sources", "--format", "json"]).spawn().unwrap();
        thread::sleep(Duration::from_millis(3 + round * 17));
        pass.kill().unwrap();
        pass.wait().unwrap();
    }
    for _ in 0..2 {
        let status = command(&["sources", "--format", "json"]).status();
        assert!(status.unwrap().success());
    }
    let mut stores = vec![dir.0.join("data")];
    let mut found = None;
    while let Some(path) = stores.pop() {
        if path.join("STORE.json").is_file() {
            found = Some(path);
            break;
        }
        stores.extend(
            fs::read_dir(path)
                .unwrap()
                .map(|item| item.unwrap().path())
                .filter(|path| path.is_dir()),
        );
    }
    let records = exported(&found.expect("the index of the source"));
    assert_eq!(records.len() as u64, total);
    assert!(records.values().all(|count| *count == 1));
}
