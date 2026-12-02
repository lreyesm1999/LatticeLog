---
title: Building a Local-First Logging Engine
published: false
description: How LatticeLog keeps log values typed, stores them in an open binary format, and answers queries with an explicit statement of what it covered. Including what didn't work.
tags: rust, logging, opensource, mcp
cover_image:
canonical_url:
---

<!--
Status: draft, not published. Every number below links to a report in the repository. Before publishing, re-check the
numbers against reports/ (they change when benchmarks are rerun) and replace relative paths with full GitHub URLs:
https://github.com/lreyesm1999/LatticeLog/blob/main/<path>
-->

Most application logs end their lives as lines of text or JSON. That works until you need to answer a specific
question: which orders failed in the last hour, and why? Then you `grep`, decompress, parse, and hope nothing important
was in the file you skipped. If you paste the result to a teammate or a coding agent, neither of you can tell whether
the excerpt is complete.

I've been building [LatticeLog](https://github.com/lreyesm1999/LatticeLog), an MIT-licensed log and event engine, to
see how far a different set of defaults can go:

- values keep their **types** from the call site to the disk;
- the storage format is **open and documented**, with a second reader written independently;
- queries **skip** what they cannot match, and every answer **states what it covered**;
- everything works **locally**, with no server, and a server is optional.

The engine is one native executable written in Rust: CLI, MCP server, a per-user background service with a web
console, and an optional HTTP server. The SDKs are for Python, Rust and Node.js (local and server mode) and PHP
(server mode). This post walks through the architecture, the decisions behind it, the measurements, and the
experiments that failed. It is alpha software, and I'll be explicit about what isn't done.

## What "local-first" means here

The application writes to a folder on its own disk. Nothing has to be running for logging to work: no collector, no
database, no network. Reading happens through the CLI, the MCP server for AI tools, or the web console. Register the
parent folder once (`latticelog roots add logs`) and they find each service **by name**.

If you configure a server instead, the SDK keeps a durable spool on local disk: records wait there while the network or
the server is down, and they are shipped later. The application never waits on the network to log.

LatticeLog is **not** a hosted observability platform and not a cluster. The server is single-node, with an
asynchronous replica and manual failover. If you need central search across hundreds of machines today, this isn't it.

## Capture: typed values through the logger you already use

In Python:

```python
import latticelog
log = latticelog.open("logs/orders-api", service="orders-api")        # a local folder, no server
log.error("Order {orderId} failed: {reason}", event="order.failed", orderId=11500, reason="STOCK_TIMEOUT")
```

The SDKs also plug into existing loggers as one more destination, so the current output can stay the source of truth
until you trust the new one: a structlog processor or a `logging` handler in Python, a `tracing` layer or a `log`
bridge in Rust, a pino destination or transport and a winston transport in Node.js. In Rust:

```rust
tracing_subscriber::registry().with(latticelog::layer(&log)).init();

let span = tracing::info_span!("checkout", operation_id = "op-991", cart = 7);
let _e = span.enter();
tracing::error!(event = "payment_failed", order_id = 991, "payment failed");
```

`orderId` and `order_id` are stored as 64-bit integers, so `attr.orderId = 11500` is an exact typed comparison, not a
string match. The event name is just a field; there is no schema to declare first. The value model covers integers of
each width, doubles (NaN and infinities included), decimals with their scale, UUIDs, timestamps, durations, bytes,
arrays and ordered maps. Exceptions keep their real type and their chain of causes.

Operations and scopes are first-class. A Rust span with an `operation_id` becomes an operation that every record
inside it references; Node.js contexts follow async code through `AsyncLocalStorage`. Trace context (`trace_id`,
`span_id`) is stored in its own fields.

In local mode the SDKs write `latticelog.jsonl` lines into one subfolder per process, next to a small manifest. Several
processes can share the folder, sequences continue across restarts, and a torn last line from a crash is cut off.

### The hot path, and the fix the first benchmark found

The Rust SDK's calling thread encodes the record into a reused thread-local buffer and copies the bytes into a shared
batch under one short lock. A background thread assigns sequences and appends whole batches with one `write`.

The first benchmark gave 273k records/s on one thread, and almost all of the 1,687 ns per call was spent waiting on a
full queue. On the test HDD, `fsync` of a 16 MiB file took 264 ms while writing it took 7 ms, and the writer fsynced
every rotated file on its own thread. Moving that work to a separate durability thread took one thread to
**4.6 M records/s at 216 ns per call**, against 1,618 ns for `tracing_subscriber`'s JSON formatter through
`tracing_appender::non_blocking` on the same workload. A disabled level costs 0.18 ns. More threads lower the rate
(2.9 M records/s at 8 threads), because the producers share one batch lock.

The Node.js SDK only encodes on the call, and batched writes and fsync run on libuv's thread pool. Its call cost
318–430 ns against 1,216–1,395 ns for pino's async destination. Under a flood on the HDD, its bounded queue dropped
records (and counted them) during writer stalls; on the SSD, and at a steady 100k records/s on the HDD, it dropped none.

Both runs: one Windows 11 machine (i9-14900KF, pinned to 8 logical CPUs), files on a 7,200 rpm SATA HDD unless noted,
"end to end" meaning handed to the OS with no fsync waited. Sources:
[`reports/rust-sdk-v1.md`](../../../reports/rust-sdk-v1.md),
[`reports/typescript-sdk-v1.md`](../../../reports/typescript-sdk-v1.md).

### Durability you can check

There are three modes: `fast` (buffered), `balanced` and `durable` (fsync). A flush reports the level that was
**actually** reached, not the one requested. In server mode, the acknowledgement says whether the server confirmed the
records with an fsync (`FsyncConfirmed`) or only handed them to the OS. The point is that a caller can never be told
"durable" when the data isn't.

## Storage: the `.llog` format

A store is a folder of **segments**. A segment is an append-only file of **blocks**; once it grows past its size limit
it is sealed and never modified again. Stores are what `latticelog demo`, migrations and the server write.

- **Block frame.** A 24-byte header with type, codec, lengths and a CRC, then the payload. A block whose payload fails
  its CRC is skipped and its record count reported as lost; records are never returned from a partially decoded block.
- **Catalog.** Keys, event names and message templates are written once to schema and context blocks and referenced by
  number afterwards. Millions of repetitions of `"orderId"` become a small integer.
- **Codec.** Inside a records block, repeated text goes to a block dictionary, times and sequences are stored as deltas,
  and a record that keeps the previous one's trace and operation ids says so in one bit; then DEFLATE. DEFLATE is
  skipped automatically when it doesn't shrink the block.
- **Footer.** A sealed segment ends with a footer: time range, sequence range, counts per event and severity, the
  services present, a directory of every block with its time and sequence range, a bloom filter over trace, operation
  and correlation ids, and a copy of the catalog so any block can be decoded on its own.
- **Block summaries (format 0.3).** The footer can also carry per-block summaries, so severity, event and service
  filters skip individual blocks, not only whole segments.
- **Recovery.** After a crash, every block that verifies is kept, the rest of the file is set aside in `recovered/`,
  and the segment is sealed. Damage followed by complete blocks stops the store instead, because it may be data that was
  already confirmed. `latticelog verify` exits with code 3 when it finds integrity problems.

The format is specified in [`specs/llog-format-v0.md`](../../../specs/llog-format-v0.md). To keep the spec honest
there's a second reader, [`tools/pyllog`](../../../tools/pyllog), written in Python with no shared code. On every CI
run it has to decode frozen golden files for each format version, including a bit-flipped and a truncated file, and
produce the expected records. Golden files are never edited: a format change adds a new set.

That second reader paid off in format 0.2. With 0.1, a single flipped bit in a schema block made all 27 records in
the golden test unreadable. Adding the catalog copy to the footer brought that to 0 of 27.

It paid off again when the implementation changed language. LatticeLog was first written in .NET; since 0.2.0-alpha.1
it is Rust only. The golden files written by the .NET build are still decoded on every CI run, by the Python reader and
by the Rust engine's tests, and stores written by the old build still open.

Data isn't locked in: `latticelog export` writes lossless `latticelog.jsonl` or OTLP/JSON, and `latticelog import`
reads OTLP/JSON back.

## Query: skip first, then decode

The query language is small: fields, typed attributes (`attr.elapsedMs > 8000`), time ranges and trace ids.

```bash
latticelog query demo-store --where "event = 'inventory.stock.timeout' AND attr.elapsedMs > 8000"
latticelog query demo-store --where "level >= ERROR" --limit 3 --explain
```

The planner reads footers first. A segment whose time range, severity counts, service list or id filter can't match
is skipped without being opened. Inside a segment, block ranges and summaries skip blocks, and an optional block index
skips blocks by trace id, exception type and attribute value or range. `--explain` lists the index each condition can
use, and the reply counts the blocks each one skipped.

On a synthetic workload of 10 million events on Linux, a trace lookup went from about 4 s (a full scan) to 12 ms
([`docs/next-generation/BENCHMARKS.md`](../../next-generation/BENCHMARKS.md)). That is one machine, one workload and
the case where the index helps most; text search (`CONTAINS`) still reads every candidate block.

## Evidence: answers that say what they covered

The part I care about most is what comes back. Every evidence document (`errors`, `trace`, `context`, `event`,
`overview`) has a `coverage` section. From the demo store:

```json
"coverage": { "exhaustive": "yes", "matched_events": 10, "omitted_events": 8, "partial_results": false,
              "returned_events": 2, "sampling": "none", "truncated": false }
```

`exhaustive` is `yes` only when nothing was omitted and the scan was complete. A consumer must not present a truncated
or partial document as complete.

Every record in the output has a stable reference like `llog://1baac53ae55910bffd9fca29aa55b627/e/2846`, which
resolves to the original record with `latticelog event` (or the MCP tool `get_event`). Claims can be checked.

Error groups are deterministic fingerprints, explicitly labelled "not root causes". Context packs select records in a
fixed priority order (errors first, at most three per fingerprint, then scope boundaries, warnings, neighbours sharing
a trace or operation, then even samples) until a budget is used, and the same request against the same store produces
a byte-identical document.

Each document also lists which fields contain text copied from logs, with a note to treat them as data, not
instructions. Log lines are attacker-influenced text, and that matters once a language model reads them.

## MCP: logs by service name for external tools

LatticeLog runs no AI and performs no inference. What it does provide is a read-only
[Model Context Protocol](https://modelcontextprotocol.io/) server, so coding agents and AI clients can ask about a
service by **name**:

- `list_sources`, `search_events`, `get_event`, `get_trace`, `get_related_events`, `get_error_groups`,
  `get_context_pack`, `get_event_schema`, `get_overview`;
- `preview_migration` and `migrate_logs`, which convert traditional text or JSON logs into a source only when asked,
  never touching the originals.

```bash
latticelog roots add ./logs                    # once: services under this folder are found by name
latticelog mcp install --client claude-code    # or claude-desktop, cursor, vscode
```

`mcp install` backs up the client's config and asks before replacing an existing entry; the installers can run it for
you. Context packs and traces take a byte or token budget for the whole structured document, three detail levels, and
a continuation token for the next candidate window. A per-user background service listens on `127.0.0.1` only and
serves every MCP client from one process, so several editors share one index. If it can't start, the MCP shim serves
in-process.

I haven't run a structured evaluation with external models yet, so I'm not claiming it makes agents better at
debugging. The design goal is narrower: an agent should be able to tell "there were no errors" from "I didn't look".

## Remote: idempotent by construction

For central collection there's `latticelog-server`: namespaces with isolated stores, hashed bearer tokens scoped to
`ingest`, `read` or `admin`, TLS required off loopback, a read API with signed cursors, online retention, compaction
and backup, an audit log and Prometheus metrics.

Every record carries a `(producer, sequence)` pair. The server deduplicates on it and rebuilds that state from its own
data after a crash, so a retry is always safe, and an ACK reports the durability actually reached. Durable requests
that wait at the same time share one fsync per namespace (group commit, since 0.2.0-alpha.5).

What I measured, on one machine over loopback, with the Rust SDK as producer and fsync-confirmed acknowledgements
([`reports/ingest-native-alpha4.md`](../../../reports/ingest-native-alpha4.md)):

- On Windows, four producers delivered about **460–477k events/s** in bursts (444–473k with an MCP client reading at
  the same time). Every one of the 6.6 M events across both platform matrices was stored, with no SDK losses,
  retries or duplicates.
- In a Debian 12 container on the same machine, the same four producers reached only **23–32k events/s**, with
  visibility in the seconds. At 40k events/s offered, switching to OS acknowledgements cut the receipt-to-visibility
  p99 from 651–712 ms to 28–53 ms, which points at the server's synchronous disk path. On Ubuntu under WSL2 the
  results were different again: the storage environment changed them materially.

Group commit cut ingest syncs by about 31 % on Windows at a paced 40k events/s. On WSL2 the paced p99 latency grew and
stayed variable, which I still have to explain
([`reports/durable-ingest-group-commit.md`](../../../reports/durable-ingest-group-commit.md)). In that report the
collector was also killed after eight producers had received `FsyncConfirmed` for 800 records; all 800 were recovered
on restart.

## Results, and where LatticeLog loses

All numbers come from one machine: an i9-14900KF on Windows 11. That CPU is unstable under all-core load (likely the
known Raptor Lake microcode issue), so runs were pinned to 4 or 8 logical CPUs. They are not a sizing guide.

**Size, on public data.** On 14 Loghub-2.0 datasets, events stored typed (template as the event, wildcard values as
typed attributes) and compacted were **11 % smaller** in total than the same events as JSON lines + zstd-3, smaller on
11 of 14, and 48 % smaller than the same content as CSV + zstd-3. Before compaction they were 11 % *larger* than JSONL +
zstd-3, and JSONL + zstd-19, a slow offline compressor, was 46 % smaller than the compacted store. These runs start from
Loghub's own annotated templates, which is the best case, and they measure the native engine on Linux
([`reports/loghub2-native.md`](../../../reports/loghub2-native.md)).

**Size, on synthetic workloads.** Measured with the former .NET implementation and not repeated: Lattice-S + DEFLATE
was smaller than JSONL + zstd-3 on 7 of 8 workloads (−1.4 % to −23.4 %) and larger on adversarial random data (+9.2 %);
zstd-19 was smaller on every workload ([`reports/baseline-v1.md`](../../../reports/baseline-v1.md)).

**Negative results I kept in the reports:**

- **Raw text compresses worse than zstd.** Importing raw log lines byte-exact, so they can be exported identically,
  costs 15 % more than the same text under zstd-3 after compaction, and 72 % more before. That import is for keeping
  the original and making it queryable, not for saving space.
- **No predictive codec.** Before building "Lattice-P", I computed an optimistic bound with adaptive code lengths
  (previous-event context for event identity, second-order deltas for timestamps). The best case was 0.6 % of the
  compressed size, so it wasn't built.
- **Context inheritance is marginal.** It saved 3–21 % before general compression but only 0–3.5 % after DEFLATE in
  the .NET measurements. The native engine writes it anyway, together with the dictionary, which is what saves most.
- **The target wasn't met.** I set out for 30 % below JSONL + zstd-3 and got 11 %.
- **Durable ingest** depends on the disk far more than on the engine. Flushing outside the writer lock raised durable
  throughput by 61 % on WSL2 (12 trials), but on a slow disk the same change was inconclusive, and Windows has not been
  re-measured.

## Decisions and trade-offs

- **A custom format instead of SQLite or Parquet.** I wanted append-only writes with no compaction on the write path,
  per-block integrity, crash recovery that keeps everything valid, and an index I could reason about down to the byte.
  The cost is real: a format to maintain, version and document. The independent reader and golden files are how I try
  to pay that cost honestly. I haven't benchmarked against Parquet.
- **DEFLATE instead of zstd.** It is available everywhere, including Python's standard library, so the independent
  reader needs no dependency. zstd as a block codec is the obvious next experiment; it needs a format version and an
  ADR.
- **Types at the source instead of parsing later.** The typed model only shines when values are logged as values.
  Free text and migrated logs work, but they don't get the size advantage.
- **Honest acknowledgements over optimistic ones.** Returning the level actually reached complicates the API, but
  "durable" should mean durable.
- **Changing the implementation, not the format.** Replacing the .NET engine with a Rust one kept the format, the
  golden files and the evidence output, so old stores still open and the second reader still applies.

## Limitations

- **Alpha** (`0.2.0-alpha`). The local v1.0 gate is marked NOT PASSED in the roadmap. Its earlier evidence was measured
  on the removed .NET SDK. Crash tests with real process kills now run for the collector and for local indexing; the
  native build still needs latency on another disk, signed executables, N-1 compatibility checks and a release
  candidate.
- **No packages** on PyPI, npm, crates.io or Packagist yet. The executable is prebuilt for Windows x64 and Linux x64
  (checksummed, not yet signed); other platforms build from source, and the SDKs are used from a clone.
- **No encryption at rest** and no external security review.
- **No cluster**, no object-storage tier.
- **PHP has server mode only**, no local folders.
- **One machine** for every measurement so far.

CI runs the cargo tests on Windows x64, Linux x64, Linux ARM64 and macOS ARM64, the SDK test suites, the golden files
with the independent reader, the documented examples, cross-language checks of all four SDKs against a real server, a
release build with a smoke test, the container image and a backup drill.

## Try it

Install the executable. No runtime is needed, and the installer checks the download against `SHA256SUMS`. On Windows
you can also run `latticelog-win-x64.msi` from the releases.

```bash
curl -fsSL https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.sh | sh     # Linux x64
```

```powershell
irm https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.ps1 | iex           # Windows
```

Then:

```bash
latticelog demo demo-store
latticelog errors demo-store --top 3
```

The first command writes 8,042 records from a simulated order service (2,000 orders), with an injected stock-timeout
incident, and prints the incident's trace id. The second groups the failures:

```text
- `a85a07c80de55c35` ×5 ERROR `inventory.stock.timeout`, first llog://1baac53a…/e/2845
- `ecd40b631ecc7b71` ×5 ERROR `order.failed` exception=`TimeoutError`, first llog://1baac53a…/e/2846
```

with a coverage table that says `exhaustive: yes`. From there, `event`, `trace` and `context` follow the `llog://`
references. CI runs these commands on every push, through `scripts/check-examples.sh`.

## Contributing

Issues and pull requests are welcome. The most useful things right now:

- run the benchmarks on stable hardware, especially Linux, and send the numbers;
- read the format spec and tell me where it's ambiguous;
- try the MCP server with your own agent and report where the output was unhelpful.

Start with [`CONTRIBUTING.md`](../../../CONTRIBUTING.md). Format changes need a spec update, new golden files and a
pass of the independent reader.

Thanks for reading. Criticism of the design is the most useful thing you can send.
