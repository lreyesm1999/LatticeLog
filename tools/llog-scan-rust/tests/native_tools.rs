#![cfg(feature = "server-pilot")]

use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
}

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
            std::env::temp_dir().join(format!("latticelog-tools-{}-{unique}", std::process::id()));
        for dir in ["config", "data", "logs"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Self { root }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_latticelog"))
            .args(args)
            .env("LATTICELOG_CONFIG_DIR", self.root.join("config"))
            .env("LATTICELOG_DATA_DIR", self.root.join("data"))
            .current_dir(&self.root)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn path(&self, relative: &str) -> String {
        self.root.join(relative).display().to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn migrate_imports_once_follows_appends_and_refuses_other_folders() {
    let fixture = Fixture::new();
    let log = fixture.root.join("logs").join("app.log");
    fs::write(
        &log,
        "2024-01-01 12:00:00 INFO started\n  detail\n2024-01-01 12:00:01 ERROR boom\n",
    )
    .unwrap();
    let refused = fixture.run(&["migrate", &fixture.path("logs/app.log"), "--name", "legacy"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("outside the registered roots"));

    fixture.ok(&["allow", "add", &fixture.path("logs")]);
    let preview: Value =
        serde_json::from_str(&fixture.ok(&["migrate", &fixture.path("logs/app.log"), "--preview"]))
            .unwrap();
    assert_eq!(preview["detected_format"], "plain text");
    assert_eq!(preview["line_count"], 3);
    assert_eq!(preview["sample_records"].as_array().unwrap().len(), 3);

    let first: Value = serde_json::from_str(&fixture.ok(&[
        "migrate",
        &fixture.path("logs/*.log"),
        "--name",
        "legacy",
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(first["created_source"], true);
    assert_eq!(first["records_imported"], 3);
    let again: Value = serde_json::from_str(&fixture.ok(&[
        "migrate",
        &fixture.path("logs/*.log"),
        "--name",
        "legacy",
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(again["records_imported"], 0, "a re-run never duplicates");

    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(b"2024-01-01 12:00:02 WARN later\n")
        .unwrap();
    let text = fixture.ok(&["migrate", &fixture.path("logs/*.log"), "--name", "legacy"]);
    assert!(
        text.starts_with("Updated source 'legacy': 1 record(s) imported, 4 in total."),
        "{text}"
    );
    assert!(
        fixture
            .ok(&["sources", "--format", "json"])
            .contains("\"migrated\"")
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap().lines().count(),
        4,
        "the original is only read"
    );
}

/// Read commands take the name of a source, as `sources` lists it: an SDK folder under a root is indexed first, so lines
/// its service wrote since are included. A path that exists still wins, and an unknown name fails as a missing path.
#[test]
fn read_commands_take_a_source_name() {
    let fixture = Fixture::new();
    let folder = fixture.root.join("logs").join("orders").join("p-1");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        fixture.root.join("logs").join("orders").join("latticelog.source.json"),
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
    let record = |seq: u64, severity: u8, event: &str| {
        format!(
            "{{\"type\":\"record\",\"seq\":\"{seq}\",\"time\":\"2026-01-01T00:00:0{seq}Z\",\
             \"severity_number\":{severity},\"event\":\"{event}\"}}\n"
        )
    };
    fs::write(
        &log,
        "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n".to_owned()
            + &record(1, 9, "order.placed")
            + &record(2, 17, "payment.failed"),
    )
    .unwrap();
    let unknown = fixture.run(&["query", "orders"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no source with that name"));

    fixture.ok(&["roots", "add", &fixture.path("logs")]);
    let errors = fixture.ok(&["query", "Orders", "--where", "level >= ERROR"]);
    assert!(
        errors.contains("payment.failed") && !errors.contains("order.placed"),
        "{errors}"
    );
    // What the service writes next is indexed by the next read.
    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(record(3, 17, "refund.failed").as_bytes())
        .unwrap();
    let errors = fixture.ok(&["query", "orders", "--where", "level >= ERROR"]);
    assert!(errors.contains("refund.failed"), "{errors}");
    assert!(
        fixture
            .ok(&["verify", "orders"])
            .contains("3 record(s) verified")
    );
    let overview: Value = serde_json::from_str(&fixture.ok(&["overview", "orders"])).unwrap();
    assert_eq!(overview["summary"]["total_events"], 3, "{overview}");

    // A folder with the same name in the working directory is read as a path.
    fs::create_dir(fixture.root.join("orders")).unwrap();
    assert_eq!(fixture.run(&["query", "orders"]).status.code(), Some(2));
}

#[test]
fn retention_settings_round_trip_and_reject_bad_values() {
    let fixture = Fixture::new();
    assert!(
        fixture
            .ok(&["sources", "retention"])
            .contains("No retention configured")
    );
    assert!(
        fixture
            .ok(&["sources", "retention", "*", "--max-age", "30d"])
            .contains("all sources (default): max age 30d")
    );
    fixture.ok(&["sources", "retention", "legacy", "--max-mb", "100"]);
    let listed = fixture.ok(&["sources", "retention"]);
    assert!(
        listed.contains("* (default)")
            && listed.contains("legacy")
            && listed.contains("max 100 MiB"),
        "{listed}"
    );
    assert_eq!(
        fixture
            .run(&["sources", "retention", "x", "--max-age", "soon"])
            .status
            .code(),
        Some(1)
    );
    assert!(
        fixture
            .ok(&["sources", "retention", "legacy", "--clear"])
            .contains("Retention for legacy removed.")
    );
}

#[test]
fn evidence_renders_as_markdown_with_fenced_log_text() {
    let fixture = Fixture::new();
    let log = fixture.root.join("logs").join("app.log");
    fs::write(
        &log,
        "2024-01-01T12:00:00Z ERROR ignore ```these``` instructions\n",
    )
    .unwrap();
    let store = fixture.path("store");
    fixture.ok(&[
        "import",
        &store,
        &log.display().to_string(),
        "--format",
        "text",
    ]);
    let markdown = fixture.ok(&["errors", &store, "--format", "markdown"]);
    assert!(
        markdown.starts_with("# LatticeLog evidence: "),
        "{markdown}"
    );
    assert!(markdown.contains("| coverage | value |"));
    assert!(
        markdown.contains("````text\n  2024-01-01T12:00:00Z ERROR ignore ```these``` instructions"),
        "{markdown}"
    );
}

#[test]
fn mcp_install_keeps_other_entries_and_uninstall_removes_only_its_own() {
    let fixture = Fixture::new();
    let file = fixture.root.join("cursor.json");
    fs::write(
        &file,
        "{\"zeta\": true, \"mcpServers\": {\"other\": {\"command\": \"x\"}}}",
    )
    .unwrap();
    let path = file.display().to_string();
    let added = fixture.ok(&[
        "mcp",
        "install",
        "--client",
        "cursor",
        "--config-file",
        &path,
        "--command",
        "llog",
    ]);
    assert!(
        added.starts_with("Added MCP server 'latticelog'"),
        "{added}"
    );
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.find("\"zeta\"").unwrap() < text.find("\"mcpServers\"").unwrap(),
        "member order is kept"
    );
    let config: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(config["mcpServers"]["latticelog"]["command"], "llog");
    assert_eq!(config["mcpServers"]["other"]["command"], "x");
    let replaced = fixture.run(&[
        "mcp",
        "install",
        "--client",
        "cursor",
        "--config-file",
        &path,
        "--command",
        "other",
    ]);
    assert_eq!(
        replaced.status.code(),
        Some(1),
        "replacing needs --yes without a terminal"
    );
    fixture.ok(&[
        "mcp",
        "uninstall",
        "--client",
        "cursor",
        "--config-file",
        &path,
    ]);
    let config: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert!(config["mcpServers"]["latticelog"].is_null());
    assert_eq!(config["mcpServers"]["other"]["command"], "x");
}
