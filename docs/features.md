# Features in detail

> The README keeps a short version. This page lists what each part of LatticeLog does today; the status of each area is
> in [`ROADMAP.md`](../ROADMAP.md).

## Capture: SDKs

| | Python | Rust | Node.js / TypeScript | PHP |
|---|---|---|---|---|
| Typed events | Typed values (`int` → Int64/UInt64, `Decimal`, `UUID`, `datetime`…) | Typed values (`Value` trait: integers, floats, `Bytes`, `Timestamp`, `Uuid`, `Decimal`, maps, raw UTF-16) | Typed values (safe integers → Int64, other numbers → Double, `bigint` → Int64/UInt64/Decimal, `Date`, bytes, `Map`, wrappers for UUID/decimal/duration) | Typed values |
| Integration | `logging.Handler`, structlog | `tracing` layer (spans → contexts), `log` bridge, own builder and macros | Contexts through `AsyncLocalStorage`, pino destination (typed) and transport, winston transport | Scopes and operations |
| Storage | Local folder or durable JSONL spool | Local folder (writer thread, batched, allocation-free hot path) | Local folder (the call only encodes; batched positional writes and fsync on libuv's thread pool) | Spool shared across PHP processes (`flock`) |
| Shipping | Background thread, backoff + jitter | Background thread ships the folder's own lines byte for byte | Event-loop shipper sends the folder's own lines byte for byte | At request end, after `fastcgi_finish_request` |

See the [Python](../sdks/python), [Rust](../sdks/rust), [TypeScript](../sdks/typescript) and [PHP](../sdks/php) READMEs for setup.


## Storage: the `.llog` format

- Append-only **segments** of **blocks**; a segment is sealed when it grows and is immutable afterwards.
- **Contextual** codec (Lattice-C, the one written): keys, names and templates go to a catalog; each block has a dictionary of repeated text, time and sequence deltas, a table of trace ids and inherited ids; then DEFLATE.
- **Integrity**: CRC per block; after a power cut, everything valid is recovered and the torn segment is sealed.
- **Open**: normative spec in [`specs/llog-format-v0.md`](../specs/llog-format-v0.md) and an [independent Python reader](../tools/pyllog) that verifies frozen golden files on every CI run.
- Online **compaction**, **retention** by age or size, verified **hot backup**.


## Query and evidence

```bash
latticelog query   ./logs --where "level >= ERROR AND service = 'orders-api'" --since 1h --explain
latticelog trace   ./logs --trace-id 4bf92f3577b34da6a3ce929d0e0e4736 --format markdown
latticelog stats   ./logs --by event --bucket 1m
latticelog errors  ./logs --since 24h --top 10
latticelog context ./logs --where "level >= WARN" --budget-bytes 32000 --format json
latticelog export  ./logs --format llog-jsonl --output logs.jsonl
latticelog verify  ./logs                       # exit code 3 when integrity issues are found
latticelog mcp     ./logs                       # read-only MCP server over stdio, bound to one store
latticelog mcp                                  # MCP server over every source, found by name
latticelog sources                              # list sources (Python folders are indexed first)
latticelog roots   add ./services               # per-user folders searched for sources
latticelog migrate ./old/app.log --preview      # what a migration would keep, nothing written
latticelog migrate "./old/app.log*" --name legacy-app [--follow]
latticelog mcp install --client claude-desktop  # merge LatticeLog into an MCP client's config
latticelog demo    ./demo-store                 # deterministic demo store with one injected incident
```

- A small [query language](../specs/query-language.md) with fields, attributes (`attr.name`), time ranges and traces. `--explain` lists the index of each condition, and `stats.pruned_by` how many blocks each one skipped. Ids, exception types and attribute values use an optional [block index](../specs/block-index-v1.md) (`latticelog index <dir>` builds it for older segments).
- **Context Packs**: error groups, traces and samples within a byte budget, each with an `llog://` reference to the original record.
- **Untrusted-content marking**: evidence lists which fields contain text copied from logs, so downstream tools treat it as data.
- Run `latticelog --help` for every command, including `inspect`, `repair`, `compact`, `backup`, `retention` and `import`.


## Server: `latticelog-server`

| Area | What you get |
|---|---|
| Multi-tenant | Namespaces `tenant/project/env`, each with an isolated store |
| Access | Hashed bearer tokens with `ingest` / `read` / `admin` scopes per namespace; hot reload; brute-force brake |
| Read API | Search with HMAC-signed, expiring cursors · events · traces · stats · context packs · lossless export · catalog ([spec](../specs/server-api.md)) |
| Online admin | Retention, compaction, verification, privacy erasure, hot backup, all without stopping ingestion and all audited |
| Operations | Prometheus `/metrics`, audit log, web console at `/ui` (strict CSP, log text rendered as text only) |
| Replication | Asynchronous primary → replica, with manual failover and no duplicates |
| Ingestion | Binary or JSONL bodies, group commit, quotas, bounded queues, TLS required off loopback |

```bash
latticelog-server hash-token "<secret>"                    # put the hash in tokens.json
latticelog-server --data ./server-data --tokens tokens.json
# → http://127.0.0.1:7400/ui  ·  /v1/search  ·  /metrics
```

See the [single-node deployment guide](deploy/single-node.md), the [operations runbook](operations/runbook.md) and the [replication guide](operations/replication.md).


## Repository layout

```text
tools/llog-scan-rust/            the native implementation (Rust)
  src/lib.rs                     segment scanner (projected, index-aware scans)
  src/server/                    .llog writer/reader, query, evidence, ingest, formats, migration, replication
  src/server_main.rs             latticelog-server executable
  src/cli_main.rs                latticelog CLI (also `llog`): query, evidence, import/export, setup, update, demo
  src/catalog.rs                 sources by name: roots, latticelog.toml, Python index
  src/mcp_stdio.rs               MCP server (read tools over sources, opt-in migration)
  src/service.rs                 per-user background service, MCP shim, registration (task/systemd/launchd)
  ui/                            web console
sdks/python  sdks/rust  sdks/typescript  sdks/php   SDKs
specs/                           normative specs (format, ingest protocol, server API, query language)
examples/developer-flow          structlog service + migrated legacy log, asked over MCP by name
tools/pyllog                     independent Python reader of the format
tests/sdk                        cross-language SDK checks (interop.py)
tests/GoldenFiles                frozen .llog files per format version
deploy/                          server Dockerfile and its HTTPS smoke test
installer/  research/  reports/  scripts/
```
