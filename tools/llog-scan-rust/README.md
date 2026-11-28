# LatticeLog native implementation

This crate is LatticeLog: the `.llog` engine, the `latticelog` CLI (`llog` after `setup`), the MCP server, the
per-user service with the web console (files in `ui/`), migration, and the HTTP server `latticelog-server`. It
reads and writes the same v0 format as earlier releases, including stores written by the former .NET
implementation.

## Segment scanner

`llog-scan` reads sealed LatticeLog v0 segments and filters on minimum severity and inclusive Unix nanosecond bounds. It supports Raw, Lattice-S and Lattice-C with no compression or raw DEFLATE. The scanner returns sequence, timestamp and severity in file order. It reuses block buffers and validates skipped fields without constructing full event objects.

Use an explicit, ordered list of stable segment files. The default scan visits all frames. With `--indexed`, it reads the footer directory, rules out entire segments using time and severity, and skips record blocks using time bounds and the severity masks in v0.3. Older footers can still prune blocks by time. Catalog frames needed by the selected blocks are read in file order.

Both modes check the checksums of frames they read. Indexed mode does not verify unread payloads. Results delivered to a library callback before an error must be discarded. The standalone scanner is read-only and accepts sealed files, with date and level as its supported filters.

## Build and test

Run from the repository root with Rust 1.100 or later. The `server-pilot` feature builds the `latticelog` CLI and
`latticelog-server`; the binaries land in `tools/llog-scan-rust/target/release`.

```sh
cargo test --locked --features server-pilot --manifest-path tools/llog-scan-rust/Cargo.toml
cargo build --locked --release --features server-pilot --manifest-path tools/llog-scan-rust/Cargo.toml
```

`tests/golden.rs` scans every frozen file in `tests/GoldenFiles` (v0.1, v0.2, v0.3; every codec, with and without
DEFLATE) and compares the projections with each folder's `expected.llog.jsonl`.

## Earlier measurements against the .NET engine

Before LatticeLog became native, this crate was benchmarked against the former .NET implementation (removed; it
remains in git history up to commit `c59fa10`, together with the comparison scripts and the full tables). Those runs
used one Windows 11 host (Intel Core i9-14900KF, four-CPU affinity mask, Rust 1.100.0, .NET 10.0.15), warm caches and
the Loghub-2.0 OpenStack corpus, and both engines returned identical ordered results in every case:

- Sequential projected scans of one 207,632-record segment: 13.7–16.6× the .NET records/s uncompressed and
  3.7–6.1× with Lattice-C/DEFLATE, at 1 and 4 workers.
- Indexed queries through the footer directory: 3.9–14.2× the queries/s of the .NET query engine.
- `/v1/search` in the .NET server with Rust projection: 1.6–5.6× the requests/s on full HTTP responses.
- Mixed fsync-acknowledged ingest at 10,000 records/s with paced searches: both met the ingest rate; pruning the
  active segment's completed blocks lowered the .NET server's search p99 by 89% in that workload.

These are warm-cache results on one dataset and one machine.

## Native server

`latticelog-server` serves the single-node HTTP API from Rust. It supports TLS from a PFX,
namespace-scoped tokens, binary LLIB v1 and JSONL ingest, schema-aware search and evidence reports,
verified backups, retention, compaction, erasure, and asynchronous replication. It reads existing v0 stores
and writes the same format. Regular runs rotate at 64 MiB or one hour.
The operating options and mounted paths are in the [single-node guide](../../docs/deploy/single-node.md).

Existing event references and producer acknowledgements carry over from the former .NET server. Clients with
open pages must start a new search after upgrading from it because the cursor encodings differ.
Native cursors survive restart when the data directory and token ID stay the same.

### Native local CLI

Build the `latticelog` binary with the same toolchain as the server image.

~~~sh
cargo +1.100.0 build --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml --features server-pilot --bin latticelog
~~~

Run it from `tools/llog-scan-rust/target/release` or use the full path to the executable. For example:

~~~sh
latticelog query /logs/orders --where 'level >= ERROR' --format json
latticelog tail /logs/orders --follow --format jsonl
latticelog backup /logs/orders /backups/orders-copy
latticelog export /logs/orders --format llog-jsonl --output orders.jsonl
latticelog import /logs/orders-copy-from-json orders.jsonl --format llog-jsonl
latticelog import /logs/legacy app.log --format text --service orders
latticelog import /logs/from-otel export.json --format otlp-json
latticelog export /logs/legacy --format raw --output app.copy.log
latticelog roots add /srv/services
latticelog sources
latticelog mcp /logs/orders --no-service
latticelog mcp
latticelog service status
latticelog service install --dry-run
latticelog ui
latticelog migrate '/var/log/billing/*.log' --name legacy-billing --follow
latticelog errors /logs/orders --format markdown
latticelog setup --clients claude-desktop
latticelog demo ./demo-store --orders 2000
~~~

Local queries read sealed footer directories and open only candidate record blocks. They can also read
complete frames from an active segment through a read-only file handle. `verify` reads all frames.
The native CLI also provides `init`, `inspect`, `stats`, `event`, `schema`, `related`, `trace`, `overview`,
`errors`, `context`, `repair`, `compact`, and `retention`. `demo <dir> [--orders N]` writes a deterministic
demo store (a simulated `orders-api` service with one injected incident) and prints the incident's trace ID.
Use an empty destination for import if you
want a copy of a store's events in a new store.

Import accepts `llog-jsonl`, `otlp-json` (one ExportLogsServiceRequest), `jsonl` (Serilog CLEF, pino,
structlog and other JSON lines, with `--preserve-raw` to keep each original line) and `text`. Text import keeps
each line's bytes, so `export --format raw` reproduces the file byte for byte. Export accepts `llog-jsonl`,
`otlp-json` and `raw`, and report the fidelity losses of each mapping. A text line takes its time from a leading
timestamp in the common log formats: ISO 8601 (also with a space before the time), syslog, ctime, RFC 2822,
Apache/Nginx access logs, day-first and month-first numeric dates, klog and Unix time. A time of day alone takes the
date of the previous timestamped line.

`mcp` without a store and `sources` read the per-user source catalog: the folders added with `roots add`, a
project's `latticelog.toml` (found from the working folder, or `--project DIR`), and migrated sources in the data folder. `sources`
first indexes new lines from SDK (Python) source folders. `LATTICELOG_CONFIG_DIR` and `LATTICELOG_DATA_DIR`
(or `--config-dir`) select other locations.

`mcp` without a store relays the session to the per-user background service and starts the service when none
answers; with `--no-service` (or `LATTICELOG_NO_SERVICE=1`), or when the service cannot start, it serves in
process. If the service restarts mid-session, the shim reconnects, replays `initialize` and resends the requests in
flight. `service run|start|stop|restart|status` manage the service, and `roots add|remove` send their change to
it when it runs. The service speaks the `service/1` protocol and uses one endpoint file, lock and token per data folder,
so only one service runs per data folder. It indexes SDK folders every five seconds, applies configured retention and compacts the
stores LatticeLog owns every ten minutes, and on Windows adopts the `config.json` copies that packaged apps (Claude
desktop) kept privately.

The service serves the web console on the same port: `latticelog ui` (or `service ui --open`) prints the address
with the token in its `#fragment` and opens it. The console's read API (`/v1/sources`, `/v1/namespaces`,
`/v1/search`, `/v1/stats`, `/v1/catalog`, `/v1/traces/<id>`, `/v1/status`) needs the bearer token; `/v1/changes`
streams Server-Sent Events while a console is open, and the service then refreshes every two seconds.

`service install` registers the service to start at logon, with the same names as earlier releases: a Task
Scheduler task `LatticeLog` (or `--method run-key`) on Windows, the systemd user unit `latticelog.service` on Linux,
and the launchd agent `dev.latticelog.service` on macOS. On Windows the task runs `latticelogw.exe`, a copy of the
executable marked as a GUI program, so no console window opens. `--dry-run` prints the files and commands, and
`service uninstall` removes the registration. When the service is registered and the default folders are in use,
the MCP shim starts it through the service manager.

`migrate <path|glob> --name SOURCE [--follow]` converts traditional log files inside the registered roots or the
allowlist (`allow add`, or `[migrate] allow` in `latticelog.toml`) into a source in the data folder, and `--preview`
shows the detected format, samples, field mapping and size estimate without writing a source. The originals are only
read. A first migration is built in a staging folder and registered by one rename; later runs import only new
complete lines, follow rotation renames, and never duplicate. The checkpoints keep the format of earlier releases, so a
migration started by an earlier release continues. With `--follow` the service imports new lines in the background. MCP clients
get the same two operations as `preview_migration` and `migrate_logs` (not offered when bound to one store).
`sources retention [<name>|*] --max-age 30d --max-mb N` sets the retention the service applies to LatticeLog's own
copies, and evidence commands accept `--format markdown`.

`setup` copies this executable to a per-user folder (`%LOCALAPPDATA%\Programs\LatticeLog` or `~/.local/bin`), adds the
short command `llog`, puts the folder on the user's PATH, registers and starts the service, and adds MCP entries for
the clients picked (`--clients claude-desktop,claude-code,cursor,vscode` or `none`). `setup --uninstall` undoes it and
keeps the data folder unless `--remove-data`. `mcp install|uninstall --client X` edits one client's config file,
keeping its other entries and member order and saving a backup. `update` installs the newest release
(`latticelog-win-x64.exe`, `latticelog-linux-x64`), verified against SHA256SUMS, by running its `setup`. The release workflow builds those assets with the tag's version (`LATTICELOG_VERSION`).

Native local query cursors work with subsequent pages from the same store and query. The library built with
`--features server-pilot --lib` (`llog_scan.dll`, `libllog_scan.so`, `libllog_scan.dylib`) also exports a versioned
writer C ABI (`llog_writer_*_v1`, in `src/server/writer_abi.rs`) that takes batches as latticelog.jsonl, for hosts
that embed the engine.

### Standalone pilot results

These results compare the Rust server with the former .NET server; the benchmark harness that produced them was
removed with the .NET implementation and remains in git history up to commit `c59fa10`.

Each pair ran sequentially on one Windows host with the same four-logical-CPU mask, one writer,
four reader tasks, batches of 500 with an fsync ACK, and 40 scheduled searches/s.
The 10,000-record/s schedule ran for 60 seconds, the 100,000-record/s schedule for 20 seconds,
and the 300,000-record/s schedule for 12 seconds. Every run passed the same event and cursor oracle
and sealed every acknowledged record at shutdown.

| Offered records/s | Backend | Measured records/s | Search p99 ms | Scheduled search p99 ms | ACK p99 ms | Peak MiB |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | .NET with active index | 10,007 | 22.39 | 32.54 | 27.33 | 98.25 |
| 10,000 | Standalone Rust | 10,006 | 12.46 | 1,392.17 | 24.83 | 13.42 |
| 100,000 | .NET with active index | 99,997 | 44.81 | 318.15 | 5.28 | 122.09 |
| 100,000 | Standalone Rust | 100,002 | 11.53 | 21.26 | 6.64 | 18.98 |
| 300,000 | .NET with active index | 261,708 | 65.35 | 2,254.78 | 6.70 | 128.98 |
| 300,000 | Standalone Rust | 300,000 | 6.70 | 25.13 | 6.34 | 23.48 |

HTTP p99 measures time from request send through receipt of the body. Scheduled p99 also includes
time the reader fell behind its schedule. Peak working set refers to the server process.
The initial 60-second Rust run at 10,000 records/s measured 7.63 ms HTTP p99 and 19.71 ms scheduled p99.
The final run's scheduled p99 was 1.39 s. The aggregate measurements leave the cause of that delay open.
A 15-second repeat at the same offered rate, with Rust first, measured 8.68 ms HTTP p99 and 20.21 ms
scheduled p99 for Rust, compared with 23.55 ms and 31.26 ms for .NET.
At 300,000 offered records/s, Rust sustained the offered ingest rate and 40.1 searches/s.
.NET ingested the same 3.6 million records and completed 480 searches after falling behind, at 261,708 records/s
and 35.0 searches/s.
After adding schema support, a smoke run of the same 12-second, 300,000-record/s workload without
schemas measured 299,971 records/s, 40.1 searches/s, search p99 of 8.28 ms, scheduled p99 of
223.52 ms, and peak working set of 23.13 MiB.
Both implementations keep DEFLATE and the same rotation thresholds. Their compression implementations
and sealed segment counts differ. The pilot holds the parsed directories and context catalogs in memory
and rebuilds them at startup. The measurements compare the two implementations on the pilot's supported workload.

### Schema-backed workload

Also measured against the former .NET server. These paired loopback trials use two typed event descriptors,
four logical CPUs, 500 records per fsync-confirmed request, and 40 scheduled searches/s. The 100k run lasted 20 seconds
and the 300k run lasted 12 seconds.

| Offered records/s | Backend | Measured records/s | Searches/s | Search p99 ms | ACK p99 ms | Peak MiB |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 | .NET with active index | 99,968 | 40.03 | 76.98 | 6.37 | 128.45 |
| 100,000 | Native Rust | 99,997 | 40.03 | 7.34 | 4.90 | 19.27 |
| 300,000 | .NET with active index | 279,830 | 37.44 | 57.18 | 5.65 | 130.45 |
| 300,000 | Native Rust | 300,041 | 40.03 | 6.86 | 7.08 | 23.59 |

At the highest offered load, the p99 measured from the search schedule was 1,542.8 ms in .NET and 281.0 ms in Rust.
These are Windows HTTP benchmarks; the HTTPS and container checks validate interoperability and startup.
