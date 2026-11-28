# Experimental Rust segment scanner

`llog-scan` reads sealed LatticeLog v0 segments and filters on minimum severity and inclusive Unix nanosecond bounds. It supports Raw, Lattice-S and Lattice-C with no compression or raw DEFLATE. The scanner returns sequence, timestamp and severity in file order. It reuses block buffers and validates skipped fields without constructing full event objects.

Use an explicit, ordered list of stable segment files. The default scan visits all frames. With `--indexed`, it reads the footer directory, rules out entire segments using time and severity, and skips record blocks using time bounds and the severity masks in v0.3. Older footers can still prune blocks by time. Catalog frames needed by the selected blocks are read in file order.

Both modes check the checksums of frames they read. Indexed mode does not verify unread payloads. Results delivered to a library callback before an error must be discarded. The standalone scanner is read-only and accepts sealed files, with date and level as its supported filters. The managed server can opt into the projection library separately from the native server below.

## Build and compare

Run from the repository root. Use Rust 1.89 or later and the .NET SDK pinned in `global.json`.

```powershell
cargo test --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml
cargo build --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml
dotnet build -c Release benchmarks/LatticeLog.Benchmarks

$scanner = 'tools/llog-scan-rust/target/release/llog-scan.exe'
$segments = @('path/to/seg-0000000001.llog')
./tools/llog-scan-rust/compare.ps1 -Segments $segments -RustExe $scanner -Workers 1
./tools/llog-scan-rust/compare.ps1 -Segments $segments -RustExe $scanner -Workers 4 -RustFirst
```

Drop `.exe` on Linux. Pass `-MinLevel`, `-Since` and `-Until` to set the filter and `-Affinity` to pin both processes to the same CPU mask where supported. Each worker warms up with two unmeasured scans. The timer covers opening the segment, decoding, filtering and hashing the ordered matching projections. The runner rejects mismatches in scanned count, match count or result digest. It reports aggregate scanned records per second, p50 and p99 per query, and the highest OS process working-set peak observed by the sampler.

The sequential .NET comparison uses the production `SegmentReader` and applies the same filter and output projection. It measures the projected Rust scan against the existing full-record .NET scan. Both benchmarks measure storage and filtering, outside HTTP and JSON response serialization. They compare implementations with different decoding work.

## OpenStack corpus

`prepare-openstack.ps1` creates a fresh store from a local Loghub-2.0 `OpenStack.zip`. It strips the source filename column, normalizes the timestamp prefix to RFC 3339 and imports the remaining log text using the normal CLI.

```powershell
dotnet build -c Release src/LatticeLog.Cli
$out = Join-Path ([IO.Path]::GetTempPath()) ('llog-scan-' + [guid]::NewGuid().ToString('N'))
$segments = ./tools/llog-scan-rust/prepare-openstack.ps1 `
    -Archive research/data/loghub-2.0/zip/OpenStack.zip -OutputDirectory $out
$since = [DateTimeOffset]::Parse('2017-05-15T00:00:00Z').ToUnixTimeSeconds() * 1000000000L
./tools/llog-scan-rust/compare.ps1 -Segments $segments -RustExe $scanner `
    -MinLevel 13 -Since "$since" -Workers 4 -Affinity F
```

To test the compacted representation, run `latticelog compact <store> --policy compact` on that scratch store, then pass the resulting sealed segment to the same comparison.

### Trial results

Windows 11, Intel Core i9-14900KF, affinity mask `0xF`, Rust 1.100.0 (Windows GNU) and .NET 10.0.15. One run per row with 101 measured queries, warm filesystem cache and no HTTP. Each query scanned 207,632 records and returned the same 2,855 projections in both engines (digest `31b239e529741c11`). The Lattice-S segment was 56.1 MiB, and the Lattice-C with DEFLATE segment was 9.3 MiB.

| Segment | Workers | .NET → Rust, million records/s | Speedup | .NET → Rust, p99 ms | .NET → Rust, sampled peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lattice-S, uncompressed | 1 | 1.07 → 14.63 | 13.7× | 205.6 → 18.1 | 66.5 → 6.7 |
| Lattice-S, uncompressed | 4 | 2.15 → 35.72 | 16.6× | 486.5 → 28.5 | 122.4 → 10.6 |
| Lattice-C, DEFLATE | 1 | 1.21 → 4.53 | 3.7× | 206.7 → 48.3 | 69.2 → 6.7 |
| Lattice-C, DEFLATE | 4 | 2.17 → 13.30 | 6.1× | 475.8 → 74.6 | 136.8 → 13.6 |

This is a warm-cache result on one dataset and one machine.

## Indexed comparison with the server's query engine

Use `-IndexedStore` to compare the Rust footer path to `QueryEngine.Open(...).Execute(...)`, the .NET execution path used by the server's search endpoint. Each measured .NET query opens a store snapshot. Pass its corresponding ordered files to Rust. The runner compares match count and ordered digest, and reports the number of blocks or segments each engine pruned. Use filters with at most 10,000 hits so the full set can fit in one .NET query.

```powershell
$store = Join-Path $out 'store'
$start = [DateTimeOffset]::Parse('2017-05-14T19:39:00Z').ToUnixTimeSeconds() * 1000000000L
$end = [DateTimeOffset]::Parse('2017-05-14T19:40:00Z').ToUnixTimeSeconds() * 1000000000L
./tools/llog-scan-rust/compare.ps1 -Segments $segments -RustExe $scanner -IndexedStore $store `
    -Workers 4 -Iterations 201 -Affinity F -MinLevel 9 -Since "$start" -Until "$end"
```

### Indexed trial results

Same OpenStack data and machine as above, four concurrent workers and warm filesystem cache. Both engines returned the same ordered projections and decoded the same number of records in every case. Rates count complete queries per second, including index and file-open work.

| Segment and filter | Matches | Blocks decoded | Iterations | .NET → Rust, queries/s | .NET → Rust, p99 ms | .NET → Rust, sampled peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| DEFLATE, WARN+ since May 15 | 2,855 | 44 / 51 | 101 | 9.5 → 72.4 (7.6×) | 523.63 → 67.28 | 131.8 → 11.1 |
| DEFLATE, INFO+ in the one-minute window above | 121 | 1 / 51 | 201 | 569.6 → 2,632.3 (4.6×) | 30.49 → 4.31 | 84.9 → 9.9 |
| Uncompressed, same one-minute window | 121 | 1 / 51 | 201 | 556.6 → 7,885.5 (14.2×) | 25.67 → 0.98 | 80.8 → 9.1 |
| DEFLATE, minimum severity 24 | 0 | 0 / 51 | 1,001 | 8,783.3 → 34,354.8 (3.9×) | 1.43 → 0.23 | 52.4 → 4.8 |

The one-minute query decoded 4,096 of 207,632 records. The severity-24 query ruled out the whole segment using footer metadata. These measurements describe the projected, read-only query path against the existing server engine. Server response handling and other filter types are outside this comparison.

## Experimental server integration

Build the release crate as above. Pass the resulting native library to `latticelog-server --rust-search-library <path>` or set `LATTICELOG_RUST_SEARCH_LIBRARY`. The library is `llog_scan.dll` on Windows, `libllog_scan.so` on Linux and `libllog_scan.dylib` on macOS. Load a trusted library built for the server's OS and architecture.

In `/v1/search`, the existing query engine still chooses the segment and block order, reads and checks each block, owns scan limits and builds signed cursors. On eligible random-access reads, Rust selects record locations from the decoded block. .NET materializes the selected page records and writes the usual JSON with the same redaction rules. An eligible query is a conjunction of time/severity comparisons over sealed indexed segments with a readable footer catalog. Other filters, unsealed segments, and ascending queries that use the sequential scan use managed decoding. If a particular block cannot be projected, the managed decoder handles it and preserves integrity reporting.

An opted-in server includes the `LatticeLog-Search-Backend` response header. The value `rust` means at least one block used projection, even if another block went through the managed decoder. The benchmark checks this header on every Rust request.

```powershell
$library = (Resolve-Path tools/llog-scan-rust/target/release/llog_scan.dll).Path
$env:LATTICELOG_TEST_RUST_SEARCH_LIBRARY = $library
dotnet test -c Release tests/LatticeLog.Tests --filter Rust_search_preserves

# Copy a prepared sealed store into a fresh server-data folder as ns/openstack.
$serverData = 'path/to/server-data'
$route = '/v1/search?ns=openstack&since=2017-05-14T19%3A39%3A00Z&until=2017-05-14T19%3A40%3A00Z&where=level%20%3E%3D%20INFO&limit=1000'
$bench = 'benchmarks/LatticeLog.Benchmarks/bin/Release/net10.0/LatticeLog.Benchmarks.dll'
dotnet $bench search-http $serverData $route 201 4 --affinity F
dotnet $bench search-http $serverData $route 201 4 $library --affinity F
```

The HTTP benchmark starts a separate server process on loopback. Each client reads the full JSON response body, and the tool reports the child server's peak working set. The results include an ordered digest of the events in a sample response for parity checks.

### Full-response HTTP results

Same OpenStack corpus as above, using the compacted Lattice-C/DEFLATE segment and the same four-CPU affinity mask. Each case ran once per backend and client count after warm-up. Both backends returned the same event digests, coverage and decoded-record counts. The wide query uses `WARN+` since May 15 in descending order, with a limit of 1,000.

| Query | Clients | Requests | .NET → Rust, requests/s | .NET → Rust, p99 ms | .NET → Rust, server peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| One minute, 121 events, ~61 kB | 1 | 201 | 238 → 376 (1.6×) | 16.59 → 3.76 | 77.4 → 87.9 |
| One minute, 121 events, ~61 kB | 4 | 201 | 483 → 1,189 (2.5×) | 27.55 → 4.51 | 102.9 → 87.2 |
| Wide descending page, 1,000 events, ~450 kB | 1 | 101 | 31.4 → 54.2 (1.7×) | 38.42 → 27.86 | 75.3 → 107.8 |
| Wide descending page, 1,000 events, ~450 kB | 4 | 101 | 24.6 → 138.5 (5.6×) | 242.22 → 44.96 | 140.5 → 136.9 |

The concurrent workloads were faster with a lower sampled server peak in these runs. The single-client workloads were faster with higher peaks. The measurements include HTTP transport, signed cursors and full JSON serialization on one Windows host.

## Mixed ingestion and search

The `search-mixed` benchmark starts an isolated loopback server and creates a fresh scratch store for each run. It seeds 25,000 deterministic synthetic order events, then offers 10,000 new records per second in pre-encoded binary batches with fsync acknowledgements. The Lattice-C/DEFLATE writer rolls its active segment at 512 KiB or five seconds.

Four clients offer 40 full-response searches per second. Half search a historical window by time and level, a quarter search a committed window near the live tail, and a quarter search history by event and service. Both runs use the same ordinal schedule and validate each page's event fields against the generator. At three fixed ingest milestones, the benchmark follows real signed cursors to a second page over both historical and live windows. It checks the final sealed store count after the server shuts down.

```powershell
dotnet build -c Release benchmarks/LatticeLog.Benchmarks
$bench = 'benchmarks/LatticeLog.Benchmarks/bin/Release/net10.0/LatticeLog.Benchmarks.dll'
$library = (Resolve-Path tools/llog-scan-rust/target/release/llog_scan.dll).Path
dotnet $bench search-mixed 60 --no-active-block-index --affinity F
dotnet $bench search-mixed 60 $library --no-active-block-index --affinity F
```

The report includes acknowledged ingestion rate, ACK p99, HTTP search p99, p99 from the scheduled send time, projection coverage by query family, and sampled resident memory of the server process. The Rust response header counts a request if at least one block used Rust, including requests that also scanned an unsealed segment in .NET. In descending scans without a footer index, the managed engine can decode blocks before applying its block filter. The API's decoded-record counter describes blocks passed to the query and can omit that work.

### Mixed-load results

Two paired runs on the same four-core Windows test configuration, reversing backend order for the second pair. Each 60-second trial acknowledged 600,000 records, completed 2,400 scheduled searches, and observed 14 sealed segments before shutdown. In all four trials, the two historical and live pages at each of the three checkpoints contained the same ordered sequences, and the final store contained 625,000 sealed records including the seed.

| Pair | Backend | Records/s | ACK p99 ms | HTTP p99 ms | Scheduled p99 ms | Peak MiB | Last-third median MiB | Requests using Rust |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | .NET | 10,007 | 124.6 | 204.9 | 531 | 250 | 166 | 0 |
| 1 | Rust enabled | 10,007 | 118.6 | 183.3 | 420 | 296 | 178 | 1,244 |
| 2 (reversed) | Rust enabled | 10,007 | 125.8 | 186.7 | 469 | 284 | 158 | 1,246 |
| 2 (reversed) | .NET | 10,007 | 138.1 | 200.0 | 850 | 263 | 122 | 0 |

Both engines met the offered ingest rate. Rust lowered HTTP p99 by about 7–11% across the two pairs and had higher peak and late-window resident memory in both. The within-run memory trend varied across trials.

The Rust server projected all 1,200 historical time/level searches in each trial, 44–46 of 600 live searches, and zero of 600 event/service searches. More than 99% of its search responses still reported visiting an unsealed segment. The next optimization to test is pruning completed blocks of that active segment before decoding, with bounds that remain valid for out-of-order timestamps.

## Active-block pruning

The colocated writer publishes an immutable in-memory directory after each complete frame write. The directory carries the true time minimum and maximum of each block, so it preserves late events. A reader uses it only when its path, segment identity and opened length match; otherwise it falls back to the recovering scan. An indexed active search opens the necessary catalog entries and visits only candidate record blocks in the requested sequence order. CRC and decoding checks apply to the frames it reads.

This optimization is enabled for server searches. Use `--no-active-block-index` (or `LATTICELOG_DISABLE_ACTIVE_BLOCK_INDEX=1`) on `latticelog-server` to disable it. The file format is unchanged. Search stats report `active_blocks_pruned` and `active_segments_indexed`.

```powershell
dotnet $bench search-mixed 60 --no-active-block-index --affinity F
dotnet $bench search-mixed 60 --affinity F
dotnet $bench search-mixed 60 $library --affinity F
```

### Active-block trial results

One 60-second run per configuration on the same Windows host and four-CPU affinity mask. Each run acknowledged 600,000 records with fsync, served 2,400 paced queries, and saw 14 sealed segments before shutdown. Every search matched the synthetic event oracle, and the 12 checkpoint pages contained identical ordered records across configurations.

| Configuration | Records/s | ACK p99 ms | HTTP p50 ms | HTTP p99 ms | Peak MiB | Active block skips |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| .NET, active index off | 10,007 | 144.2 | 14.6 | 199.3 | 274 | 0 |
| .NET, active index on | 10,006 | 7.4 | 6.3 | 21.6 | 114 | 107,012 |
| Rust enabled, active index on | 10,008 | 5.3 | 5.7 | 22.4 | 115 | 107,101 |

With managed decoding, active pruning reduced search p99 by 89% and peak working set by 58% in this workload. Most of the improvement came from the managed active path shared by both modes. With pruning enabled, Rust projected 1,225 of 2,400 requests and had a lower p50, while p99 and peak memory were similar in this trial. The previous sealed-store HTTP results remain a separate workload.

Active block skips count every skipped block per request, including repeated queries. This fixed-rate trial tests interference with ingestion at the offered rate.

## Native server

`latticelog-server` serves the single-node HTTP API from Rust. It supports TLS from a PFX,
namespace-scoped tokens, binary LLIB v1 and JSONL ingest, schema-aware search and evidence reports,
verified backups, retention, compaction, erasure, and asynchronous replication. It reads existing v0 stores
and writes files readable by the managed storage tools. Regular runs rotate at 64 MiB or one hour.
The operating options and mounted paths are in the [single-node guide](../../docs/deploy/single-node.md).

Existing event references and producer acknowledgements carry over between implementations. Clients with
open pages must start a new search after switching implementations because their cursor encodings differ.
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
~~~

Local queries read sealed footer directories and open only candidate record blocks. They can also read
complete frames from an active segment through a read-only file handle. `verify` reads all frames.
The native CLI also provides `init`, `inspect`, `stats`, `event`, `schema`, `related`, `trace`, `overview`,
`errors`, `context`, `repair`, `compact`, and `retention`. Use an empty destination for import if you
want a copy of a store's events in a new store.

Import accepts `llog-jsonl`, `otlp-json` (one ExportLogsServiceRequest), `jsonl` (Serilog CLEF, pino,
structlog and other JSON lines, with `--preserve-raw` to keep each original line) and `text`. Text import keeps
each line's bytes, so `export --format raw` reproduces the file byte for byte. Export accepts `llog-jsonl`,
`otlp-json` and `raw`. The mappings follow the managed importers, and both CLIs report the same fidelity
losses. One deliberate difference from releases before this change: a text line that starts with a date, a
space and a time (`2024-01-01 12:00:00 INFO …`) takes that time instead of midnight, in both implementations.
The text importer reads ISO 8601 dates with `-` or `/`; other date notations that .NET's lenient parser accepts
(month names, a time without a date) are treated as lines without a timestamp.

`mcp` without a store and `sources` read the per-user source catalog: the folders added with `roots add`, a
project's `latticelog.toml` (found from the working folder, or `--project DIR`), and migrated sources in the data folder. `sources`
first indexes new lines from SDK (Python) source folders. `LATTICELOG_CONFIG_DIR` and `LATTICELOG_DATA_DIR`
(or `--config-dir`) select other locations.

`mcp` without a store relays the session to the per-user background service and starts the service when none
answers; with `--no-service` (or `LATTICELOG_NO_SERVICE=1`), or when the service cannot start, it serves in
process. If the service restarts mid-session, the shim reconnects, replays `initialize` and resends the requests in
flight. `service run|start|stop|restart|status` manage the service, and `roots add|remove` send their change to
it when it runs. The native service speaks the managed `service/1` protocol and uses the same endpoint file, lock
and token: managed clients reach a native service, native clients reach a managed one, and only one of them can
run per data folder. It indexes SDK folders every five seconds, applies configured retention and compacts the
stores LatticeLog owns every ten minutes, and on Windows adopts the `config.json` copies that packaged apps (Claude
desktop) kept privately.

The service serves the web console on the same port: `latticelog ui` (or `service ui --open`) prints the address
with the token in its `#fragment` and opens it. The console's read API (`/v1/sources`, `/v1/namespaces`,
`/v1/search`, `/v1/stats`, `/v1/catalog`, `/v1/traces/<id>`, `/v1/status`) needs the bearer token; `/v1/changes`
streams Server-Sent Events while a console is open, and the service then refreshes every two seconds.

`service install` registers the service to start at logon, as the managed CLI does and with the same names: a Task
Scheduler task `LatticeLog` (or `--method run-key`) on Windows, the systemd user unit `latticelog.service` on Linux,
and the launchd agent `dev.latticelog.service` on macOS. On Windows the task runs `latticelogw.exe`, a copy of the
executable marked as a GUI program, so no console window opens. `--dry-run` prints the files and commands, and
`service uninstall` removes the registration. When the service is registered and the default folders are in use,
the MCP shim starts it through the service manager.

`migrate <path|glob> --name SOURCE [--follow]` converts traditional log files inside the registered roots or the
allowlist (`allow add`, or `[migrate] allow` in `latticelog.toml`) into a source in the data folder, and `--preview`
shows the detected format, samples, field mapping and size estimate without writing a source. The originals are only
read. A first migration is built in a staging folder and registered by one rename; later runs import only new
complete lines, follow rotation renames, and never duplicate. The checkpoints use the managed format, so either CLI
continues a migration the other started. With `--follow` the service imports new lines in the background. MCP clients
get the same two operations as `preview_migration` and `migrate_logs` (not offered when bound to one store).
`sources retention [<name>|*] --max-age 30d --max-mb N` sets the retention the service applies to LatticeLog's own
copies, and evidence commands accept `--format markdown`.

`setup` copies this executable to a per-user folder (`%LOCALAPPDATA%\Programs\LatticeLog` or `~/.local/bin`), adds the
short command `llog`, puts the folder on the user's PATH, registers and starts the service, and adds MCP entries for
the clients picked (`--clients claude-desktop,claude-code,cursor,vscode` or `none`). `setup --uninstall` undoes it and
keeps the data folder unless `--remove-data`. `mcp install|uninstall --client X` edits one client's config file,
keeping its other entries and member order and saving a backup. `update` installs the newest release that carries
the native build (`latticelog-native-win-x64.exe`, `latticelog-native-linux-x64`), verified against SHA256SUMS, by
running its `setup`. The release workflow builds those assets with the tag's version (`LATTICELOG_VERSION`).

The managed SDK can write through the native engine: set `LatticeLoggerOptions.NativeEngineLibrary` (or
`LATTICELOG_NATIVE_ENGINE`) to this crate's library built with `--features server-pilot --lib` (`llog_scan.dll`,
`libllog_scan.so`, `libllog_scan.dylib`). `LatticeLogger.CreateLocal` then uses `NativeStoreSink`, which hands each
batch to the versioned `llog_writer_*_v1` ABI as latticelog.jsonl; the managed reader and writer open the same store.
It is opt-in, so the SDK package stays managed-only by default. Native local query cursors work with subsequent pages
from the same native store and query.

Build and run the cross-implementation checks from the repository root. The benchmark uses a single loopback
namespace with the same 512 KiB and five-second rotation threshold for both implementations.

~~~powershell
cargo build --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml --features server-pilot --bin latticelog-server
dotnet build -c Release benchmarks/LatticeLog.Benchmarks
$bench = 'benchmarks/LatticeLog.Benchmarks/bin/Release/net10.0/LatticeLog.Benchmarks.dll'
$native = 'tools/llog-scan-rust/target/release/latticelog-server.exe'
dotnet $bench search-pilot-verify $native --affinity F
dotnet $bench search-mixed 12 --schemas --batches-per-second 600 --affinity F
dotnet $bench search-mixed 12 --schemas --batches-per-second 600 --rust-server $native --affinity F
~~~

The verification starts Rust on a sealed .NET store, kills it after a confirmed fsync, adds a torn tail,
and restarts it on the same files. It checks retries and overlapping batches, then reopens the result in .NET
and checks that it can query the Rust-written records and recover the producer cursor.
It also checks schema revisions, precision and redaction, JSONL round trips, scoped tokens, cursor recovery,
Unicode, online rewrites and verified backups, erasure with retry, replication recovery, and HTTPS.
The mixed benchmark verifies every returned page and every fsync ACK, then checks the sealed store
with the .NET reader. `--batches-per-second` changes the offered ingest rate with the same 500-record batches.

### Standalone pilot results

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

These paired loopback trials use two typed event descriptors, four logical CPUs, 500 records per fsync-confirmed
request, and 40 scheduled searches/s. The 100k run lasted 20 seconds and the 300k run lasted 12 seconds.

| Offered records/s | Backend | Measured records/s | Searches/s | Search p99 ms | ACK p99 ms | Peak MiB |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 | .NET with active index | 99,968 | 40.03 | 76.98 | 6.37 | 128.45 |
| 100,000 | Native Rust | 99,997 | 40.03 | 7.34 | 4.90 | 19.27 |
| 300,000 | .NET with active index | 279,830 | 37.44 | 57.18 | 5.65 | 130.45 |
| 300,000 | Native Rust | 300,041 | 40.03 | 6.86 | 7.08 | 23.59 |

At the highest offered load, the p99 measured from the search schedule was 1,542.8 ms in .NET and 281.0 ms in Rust.
These are Windows HTTP benchmarks; the HTTPS and container checks validate interoperability and startup.
