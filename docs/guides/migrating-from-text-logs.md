# Migrating from traditional logging without losing information

There are two separate things to migrate: **the code that writes logs**, and **the log files you already have**.
You can do either one without the other, and nothing forces a big-bang switch.

## Step 1: write to LatticeLog alongside what you have

Add LatticeLog as an additional destination first. Your current output stays the source of truth until you trust the
new one.

| You use | Add | Your existing code |
|---|---|---|
| Python `logging` | `logging.getLogger().addHandler(latticelog.LatticeLogHandler(log))` | unchanged |
| Python structlog | `latticelog.structlog_processor(log)` in the processor chain | unchanged |
| Rust `tracing` / `log` | `latticelog::layer(&log)` in the subscriber, or `latticelog::init_log(&log)` ([SDK](../../sdks/rust/README.md)) | unchanged |
| Node.js pino / winston | `destination(log)` from `latticelog/pino`, or `new LatticeLogTransport({ logger: log })` ([SDK](../../sdks/typescript/README.md)) | unchanged |
| PHP | `new LatticeLog\Logger($spool, [...])` (server shipping) | new calls |

## Step 2: convert existing files, only when you want to

```bash
latticelog allow add D:/old-service/logs                         # folders migration may read
latticelog migrate D:/old-service/logs/app.log --preview          # what would be kept; writes nothing
latticelog migrate "D:/old-service/logs/app.log*" --name legacy-app [--follow]
```

- **The originals are never modified, moved or deleted.** The result is a new source in LatticeLog's data folder.
- **Re-running imports only new lines** (`--follow` keeps doing it from the background service).
- **The preview says what cannot be kept.** For structured JSON (structlog and similar), number formatting such as
  `1.50` vs `1.5` and key order inside nested objects are normalized; everything else maps to typed fields.
- **Lines that are not JSON are kept as text**, not dropped, and counted in the report.
- Plain text is imported **byte-exact** (`import --format text --preserve-raw`): you can query it and export the exact
  original bytes. It is not smaller than compressed text: in our measurement it was +15 % vs zstd-3 after
  compaction, between −15 % and +82 % ([report](../../reports/loghub2-native.md)), so do it for queryability, not for
  disk space.

A real example from this repository's development machine: a 378 MB structlog file became a 7.9 MB source with
1,762,702 records. Your ratio depends entirely on how repetitive your logs are.

## Step 3: check, then switch

```bash
latticelog verify <store>                                   # CRC of every block
latticelog export <store> --format llog-jsonl --output check.jsonl   # lossless, human-readable
latticelog stats <store> --by level                         # compare counts with your old tooling
```

Keep both outputs for a while. When the counts and the queries you rely on match, remove the old provider. You can
always leave LatticeLog again: `export --format llog-jsonl` is lossless, and `--format otlp-json` produces OTLP/JSON
for any OpenTelemetry backend.
