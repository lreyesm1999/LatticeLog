# Show HN draft

Status: **draft, not posted.** Post only after the pre-launch checklist in [`README.md`](README.md) is green, from the
maintainer's own account, and stay in the thread for the first few hours to answer questions.

## Title

Pick one (both ≤ 80 characters):

- `Show HN: LatticeLog – typed, local-first logs in an open binary format`
- `Show HN: LatticeLog – local log store with indexed queries and MCP access for agents`

URL field: `https://github.com/lreyesm1999/LatticeLog`

## Body

> Hi HN. LatticeLog is a local-first log and event engine I've been building. It is one native executable written in
> Rust (CLI, MCP server, per-user service with a web console, and an optional server), with SDKs for Python, Rust,
> Node.js and PHP. It is MIT licensed and in alpha.
>
> **The problem.** Most application logs end up as text or JSON lines. Types are lost (`42`, `"42"` and `42.0` all
> become text), and answering "what failed in the last hour" means decompressing and parsing everything. When you hand
> that to a teammate or to a coding agent, you hand over copy-pasted fragments with no way to tell whether something
> was left out.
>
> **The approach.**
>
> - Services log through an SDK (Python `logging`/structlog, Rust `tracing`/`log`, pino/winston in Node.js) into a
>   local folder, with no server. Attribute types are kept: integers, floats, decimals with their scale, UUIDs,
>   timestamps, bytes, maps. So `attr.elapsedMs > 8000` compares numbers, not strings. Existing text and JSON log
>   files can be converted on request; the originals are never touched.
> - Stores use `.llog`, an append-only segment format with a key/template catalog, a dictionary per block, a CRC per
>   block, crash recovery, and a footer index (time, severity, event, service, bloom filter for trace ids). The spec is
>   in the repo, and an independent Python reader verifies frozen golden files in CI.
> - Queries use the footer to skip segments and, since format 0.3, individual blocks; an optional block index also
>   skips blocks by trace id or attribute value. Every answer carries a
>   `coverage` section (matched, returned, truncated, partial, exhaustive yes/no) and `llog://` references back to the
>   exact records.
> - An MCP server exposes read-only tools (`list_sources`, `search_events`, `get_error_groups`, `get_trace`,
>   `get_context_pack`, …) so a coding agent can ask about a service **by name** instead of by file path. Log text in
>   the output is marked as untrusted data. LatticeLog itself runs no model.
> - Optionally, a single-node server ingests over HTTP with `(producer, sequence)` deduplication, so retries are
>   idempotent. In server mode the SDK keeps a durable spool on local disk while the network is down.
>
> **Try it in about five minutes.** Install the executable (no runtime needed; it checks the download against
> `SHA256SUMS`). On Windows there is also an MSI, `latticelog-win-x64.msi`, on the Releases page.
>
> ```
> curl -fsSL https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.sh | sh     # Linux x64
> irm https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.ps1 | iex           # Windows
>
> latticelog demo demo-store
> latticelog errors demo-store --top 3
> ```
>
> `demo` writes 8,042 records from a simulated order service with an injected stock-timeout incident and prints the
> incident's trace id. `errors` groups the failures deterministically and tells you whether the answer was exhaustive.
> CI runs these commands on every push. macOS and Linux ARM64 build from source with cargo
> (`sh scripts/install.sh --build`). The SDKs are not on PyPI, npm, crates.io or Packagist yet; you use them from a
> clone.
>
> **What it is not.** It is not a hosted observability platform, not a cluster (single node plus an async replica),
> and not production-hardened: there is no encryption at rest, no external security review, and the executables are
> not signed yet. All measurements come from one Windows machine whose CPU is unstable under all-core load. The
> reports in `reports/` include where it loses: JSON lines + zstd-19 beat `.llog` on size on every dataset, and storing
> raw text lines byte-exact is 15 % larger than the same text with zstd-3, even after compaction.
>
> **Feedback I'm looking for:** whether the typed model fits how you log today, whether the coverage/evidence output
> is useful to you or your tools, and anything in the format spec that looks wrong or underspecified.

## Prepared answers to likely questions

Keep answers short, link to the file that backs the claim, and concede points that are fair.

**Why not structlog / `tracing` / pino on their own?**
They are good logging libraries, and LatticeLog does not replace them. The SDKs plug into them as one more
destination: a structlog processor or a `logging` handler in Python, a `tracing` layer or a `log` bridge in Rust, a
pino destination or transport and a winston transport in Node.js
(`docs/guides/migrating-from-text-logs.md`). Your existing output can stay the source of truth until you trust the
new one. What LatticeLog adds is the storage and query side: typed values on disk, indexes and evidence output.

**Why not Seq / Loki / Elasticsearch / an OpenTelemetry backend?**
Those are servers you run or buy, built for central search across many machines. LatticeLog starts local: an
application writes to a folder with no infrastructure, and the CLI or MCP server reads it there. The optional server is
single-node. If you already have a central backend, LatticeLog can export OTLP/JSON and lossless `latticelog.jsonl`;
it is not trying to be a cluster.

**Why a custom binary format instead of Parquet / SQLite / JSONL + zstd?**
The format is append-only with per-block CRCs: after a crash every valid block is recovered and the torn segment is
sealed. The footer index lets reads skip what cannot match; JSONL + zstd has no index and has to be decompressed and
parsed to filter. The format is documented (`specs/llog-format-v0.md`) and has a second, independent reader to keep
it honest. Parquet was not benchmarked. The native engine's query timings are from one synthetic workload on one
machine (`docs/next-generation/BENCHMARKS.md`), so treat them as a direction, not a result.

**Do I have to declare event schemas?**
No. The event name is a field (`event="order.failed"` in Python, `.event("payment_failed")` in Rust), and every other
key stays a typed attribute. Error grouping and queries work on that.

**Is it production ready?**
No. It is `0.2.0-alpha`. The local-v1.0 gate (P14 in `ROADMAP.md`) is marked NOT PASSED: its earlier evidence was
measured on the removed .NET SDK. Crash tests with real process kills now run for the collector and for local
indexing; the native build still needs latency on another disk, signed executables, N-1 compatibility checks and a
release candidate.
CI runs the cargo tests on Windows x64, Linux x64, Linux ARM64 and macOS ARM64, plus the SDK suites, the golden files,
the documented examples and cross-language checks against a real server.

**Why Rust? Wasn't it .NET?**
It was. The first implementation was .NET 10. The Rust code began as a scanner for the same format, benchmarked
against the .NET engine (`tools/llog-scan-rust/README.md`), and in 0.2.0-alpha.1 it became the only implementation;
the .NET code is in the git history. Stores written by the old build still open: the `.llog` format did not change.

**What does MCP actually add over grep?**
Lookup by service name instead of path, deterministic error grouping, trace timelines and context packs within a byte
or token budget, and an explicit statement of coverage so an agent can tell "nothing found" from "not looked at". The
output marks which fields contain log text, so a downstream model can treat it as data rather than instructions.

**Is there AI inside?**
No. LatticeLog structures, filters, groups and retrieves. It performs no inference and calls no model. Interpreting
the result is up to the reader.

**How does compression compare?**
On 14 Loghub-2.0 datasets, typed and compacted, 11 % smaller in total than the same events as JSON lines + zstd-3,
but 46 % larger than JSONL + zstd-19 (`reports/loghub2-native.md`). Before compaction it is 11 % larger than
JSONL + zstd-3. Those runs start from Loghub's own templates, which is a best case for templating.

**How fast is it?**
Only one-machine numbers so far, and that machine is unstable under all-core load. Over loopback on Windows, four
Rust SDK producers delivered about 460–477k events/s to `latticelog-server` with fsync-confirmed acknowledgements; in a
Debian container on the same machine the same test reached only 23–32k events/s (`reports/ingest-native-alpha4.md`).
I would rather someone ran it on other hardware than lean on those.

**Who is behind it?**
One maintainer so far. Say so plainly if asked.
