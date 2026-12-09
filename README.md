<div align="center">

<img src="docs/assets/latticelog-hero.png" alt="LatticeLog: typed, local-first logs in an open binary format" width="100%">

<h1>LatticeLog</h1>

<p><strong>Typed, local-first logs stored in an open binary format you can query by index<br>
and hand to people, scripts or coding agents (over MCP) as evidence that points back to every record.</strong></p>

[![CI](https://github.com/lreyesm1999/LatticeLog/actions/workflows/ci.yml/badge.svg)](https://github.com/lreyesm1999/LatticeLog/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/lreyesm1999/LatticeLog?include_prereleases&sort=semver&label=release)](https://github.com/lreyesm1999/LatticeLog/releases)
[![Rust](https://img.shields.io/badge/native-Rust-CE422B?logo=rust&logoColor=white)](tools/llog-scan-rust)
[![Status: alpha](https://img.shields.io/badge/status-alpha-A855F7)](#project-status)
[![License: MIT](https://img.shields.io/github/license/lreyesm1999/LatticeLog)](LICENSE)

<p>
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/guides/getting-started.md">Tutorial</a> ·
  <a href="docs/guides/mcp.md">MCP setup</a> ·
  <a href="examples">Examples</a> ·
  <a href="docs/benchmarks.md">Benchmarks</a> ·
  <a href="docs/README.md">Docs</a>
</p>

</div>

---

## What it looks like

**The problem.** An order service fails intermittently. The logs are there, but finding *which* failures are the same
failure, and handing that to a teammate or a coding agent, means grepping text and pasting fragments.

**The implementation.** Your services log through an SDK (Python, Rust, Node.js or PHP) or keep writing text and
JSON files that LatticeLog converts on request. Attribute types (`int`, `float`, `decimal`, `uuid`, timestamps…) are
kept in storage, so `attr.elapsedMs > 8000` compares numbers, not strings:

```python
import latticelog
log = latticelog.open("logs/orders-api", service="orders-api")        # a local folder, no server
log.error("Order {orderId} failed: {reason}", event="order.failed", orderId=11500, reason="STOCK_TIMEOUT")
```

**The result.** One command groups the failures deterministically and states what it covered: no sampling, nothing
silently truncated. This is real output from `latticelog demo` (8,042 records from a simulated order service, one
injected incident), checked on every CI run by [`scripts/check-examples.sh`](scripts/check-examples.sh):

```text
$ latticelog errors demo-store --format markdown          # excerpt; ids shortened with …
| coverage | value |
|---|---|
| matched_events | 10 |
| returned_events | 2 |
| truncated | False |
| partial_results | False |
| sampling | none |
| exhaustive | yes |

## Error groups (deterministic fingerprints, not root causes)

- `a85a07c80de55c35` ×5 ERROR `inventory.stock.timeout`, first llog://1baac53a…/e/2845
- `ecd40b631ecc7b71` ×5 ERROR `order.failed` exception=`TimeoutError`, first llog://1baac53a…/e/2846

$ latticelog stats demo-store --by event                  # excerpt
-- total 8042
order.received  2000
order.failed  5
```

Every `llog://` reference resolves to the original record (`latticelog event demo-store <ref>`). The same tools are
available to Claude Code, Cursor, Claude Desktop or VS Code as an [MCP server](docs/guides/mcp.md) that finds logs
**by service name**. LatticeLog runs no AI itself; it structures, filters and retrieves, and marks log text as untrusted
data.

<p align="center">
  <img src="docs/assets/screenshots/console-search.png" alt="LatticeLog web console: a day of events with an incident's errors highlighted in red" width="88%"><br>
  <sub>The local web console (<code>llog ui</code>) on <a href="docs/assets/screenshots/README.md">synthetic demo data</a>: a day of events, the incident's errors in red.</sub>
</p>

---

## Quick start

Install the single executable (no runtime, no administrator rights):

- **Windows, with a setup wizard:** download `latticelog-win-x64.msi` from the
  [releases](https://github.com/lreyesm1999/LatticeLog/releases) and run it. You pick the background service, PATH
  and which AI tools to connect; it appears in *Settings → Apps* for uninstalling.
- **Or one line:** it downloads the newest release (Windows x64, Linux x64), checks it against `SHA256SUMS` and runs
  `latticelog setup`:

```powershell
irm https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.ps1 | iex   # Windows
```

```bash
curl -fsSL https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.sh | sh   # Linux
```

- **Or from source** (macOS, Linux ARM64, or to hack on it): with [Rust](https://rustup.rs),
  `sh scripts/install.sh --build` (PowerShell: `scripts/install.ps1 -Build`).

Then try it on a demo store:

```bash
llog demo demo-store                       # ~8,000 events from a simulated order service, one injected incident
llog errors demo-store --top 3
llog query  demo-store --where "level >= ERROR" --limit 3 --explain
llog trace  demo-store --trace-id <id printed by the demo> --format markdown
```

The [tutorial](docs/guides/getting-started.md) walks through the same incident step by step, then connects your
coding agent. See [Install](docs/guides/install.md) for options, updates and uninstalling.

### Use it in your app

Pick the SDK for your language. Local mode writes into a folder that the CLI, the web console and the MCP server find
**by service name** (register the parent folder once with `llog roots add logs`); server mode ships through a durable
spool to `latticelog-server`.

| Guide | |
|---|---|
| [Getting started](docs/guides/getting-started.md) | The incident above, step by step, then your own app |
| [MCP: Claude Code, Cursor, Claude Desktop, VS Code](docs/guides/mcp.md) | One command per client, logs found by service name |
| [Investigating an incident with an agent](docs/guides/investigate-with-an-agent.md) | Which tools an agent calls, and what it gets back |
| [Migrating from text or JSON logs](docs/guides/migrating-from-text-logs.md) | Keep your files; convert them on request, losslessly where possible |
| [Python](sdks/python) · [Rust](sdks/rust) · [TypeScript](sdks/typescript) · [PHP](sdks/php) | Local folders (Python, Rust, Node.js) and server shipping (Python, Rust, Node.js, PHP) |
| [Troubleshooting](docs/guides/troubleshooting.md) | Common errors and what they mean |

---

## Why LatticeLog?

| If you need… | LatticeLog gives you | Evidence |
|---|---|---|
| To find the slice you need without decompressing everything | Each segment's footer indexes time, severity, event and service, and a block index covers ids and attribute values, so a query reads only the blocks that can match | [format](specs/llog-format-v0.md), [block index](specs/block-index-v1.md), [measurements](docs/next-generation/BENCHMARKS.md) |
| Small logs, for typed events | Compacted: **−11 %** vs. the same events as JSONL + zstd-3 on 14 public Loghub-2.0 datasets (smaller on 11 of them), and −48 % vs. CSV + zstd-3. Before compaction: **+11 %** vs. JSONL + zstd-3 | [Loghub-2.0 report](reports/loghub2-native.md) |
| Answers you can trust | Every response states its coverage (truncated? partial? sampled?) and links each item to its source record | [evidence protocol](specs/evidence-protocol.md) |
| Your coding agent to read logs safely | Read-only MCP server, sources by service name, log text marked as untrusted | [MCP guide](docs/guides/mcp.md) |
| No lock-in | Documented format, an independent Python reader that verifies golden files in CI, lossless export to JSONL or OTLP/JSON | [format spec](specs/llog-format-v0.md) · [`tools/pyllog`](tools/pyllog) |
| No infrastructure to start | Files in a folder; an optional per-user service and an optional single-node server | [install](docs/guides/install.md) · [server quickstart](docs/guides/quickstart-server.md) · [server](docs/deploy/single-node.md) |

Where it does **not** win: raw, unstructured text is **+15 %** larger than zstd-3 even after compaction (it keeps the exact
bytes and makes them queryable, not smaller). Compacted typed events are **+46 %** larger than the same events as JSONL +
zstd-19, and with hundreds of event templates they can lose to JSONL + zstd-3. All of it is in the report.

## How it compares

Different tools solve different layers. LatticeLog is a set of SDKs **and** a storage/query engine, so it overlaps
with several of them partly and replaces none of them in general.

| | LatticeLog | Seq | OpenTelemetry SDKs | Grafana Loki |
|---|---|---|---|---|
| Category | SDKs + local store + query engine | Log server with UI | Telemetry SDK and protocol | Log aggregation backend |
| Structured, typed attributes | Yes, types kept on disk | Structured events (JSON) | Typed attributes on the wire (OTLP) | Labels indexed; line content as text |
| Storage and query included | Yes, local files | Yes, server | No (exports to a backend) | Yes, server + object storage |
| Runs with no server | Yes | No | Yes (needs a backend to store) | No |
| Open on-disk format, independent reader | Yes | Server-internal storage | n/a (OTLP is an open wire format) | Server-internal storage |
| Access for coding agents (MCP) | Built in, read-only | Community MCP servers (not from Datalust) | Not built in | Through Grafana's MCP server |
| Maturity | **Alpha**, one maintainer, no cluster | Mature commercial product | Stable, CNCF project | Mature, horizontally scalable |

LatticeLog already exports to OTLP/JSON and imports OTLP, so it can sit next to an OpenTelemetry pipeline rather than
replace it. A longer, sourced comparison is in [docs/comparison.md](docs/comparison.md).

---

## Benchmarks

All numbers come from **one machine** (Intel i9-14900KF, Windows 11) and the reports say so. That machine is unstable
under all-core load, so concurrency runs were pinned to 4 CPUs. They are not a sizing guide. The Loghub
row is the native engine on Linux, after 0.2.0-alpha.5 (alpha.1 to alpha.5 wrote larger blocks). The synthetic row was
measured with the .NET implementation that preceded it and has not been repeated. The ingest row was measured with the
native build (0.2.0-alpha.4).

| What | Result | Method | Reproduce |
|---|---|---|---|
| Typed events, compacted, vs JSONL+zstd-3 (Loghub-2.0) | −11 % total (−34 % to +32 %) | first 200k lines of 14 datasets | [report](reports/loghub2-native.md) |
| `.llog` vs JSONL+zstd-3 (synthetic) | smaller on 7 of 8 workloads (−1.4 % to −23.4 %) | 100k records × 8 workloads | [report](reports/baseline-v1.md) |
| Native ingest with a concurrent MCP reader | 444–473k events/s on Windows; 30–32k in a Debian 12 container | Rust SDK, 4 producers, burst, durable acknowledgements, loopback; two trials each | [report](reports/ingest-native-alpha4.md) |

Methodology, datasets, versions, raw CSVs and known limitations: **[docs/benchmarks.md](docs/benchmarks.md)**.
[`scripts/reproduce.sh`](scripts/reproduce.sh) reruns the tests, the golden-file checks and the SDK interop checks.

---

## Architecture

```mermaid
flowchart LR
    PY["Python / Rust / Node.js SDKs, local mode<br/><sub>latticelog.jsonl files</sub>"] -->|indexed by name| SVC
    S[(".llog segments<br/><sub>blocks · catalog · CRC · footer index</sub>")]
    T["Old text / JSON logs"] -->|migrate, originals untouched| S
    S --> CLI["CLI<br/><sub>query · errors · trace · verify</sub>"]
    S --> SVC["Per-user service<br/><sub>sources by name · web console</sub>"]
    SVC --> MCP["MCP server<br/><sub>read-only, for coding agents</sub>"]
    SRV["latticelog-server<br/><sub>namespaces · tokens · HTTP API</sub>"] --> S
    SRV -.->|async| R["Replica"]
    PH["Python / Rust / Node.js / PHP SDKs<br/><sub>server mode, durable spool</sub>"] -->|HTTP ingest| SRV
```

- **Local first.** The application never waits on the network to log. In server mode the SDK's local spool is a
  durable outbox.
- **Honest acknowledgements.** `fast`, `balanced` or `durable` (fsync); a flush reports what was actually reached.
- **Exactly once at the server.** Every record carries `(producer, sequence)`, so retries are deduplicated.

Details: [features](docs/features.md) · [format spec](specs/llog-format-v0.md) · [architecture decisions](docs/decisions).

---

## Project status

**Alpha** (latest pre-release on [Releases](https://github.com/lreyesm1999/LatticeLog/releases)). The native engine,
CLI, MCP server, service and server, the four SDKs and their cross-language checks against the real server run in CI
on Windows x64, Linux x64, Linux ARM64 and macOS ARM64. LatticeLog is now native (Rust): the .NET implementation and
its SDK were removed (they are in the git history up to commit `c59fa10`).
Not production-hardened: the per-phase truth, including what did **not** pass, is in [`ROADMAP.md`](ROADMAP.md).

| Implemented | Experimental | Known limitations | On the [roadmap](ROADMAP.md) |
|---|---|---|---|
| Native engine: `.llog` 0.3 format, recovery, compaction, retention, backup | Async replication with manual failover | No PyPI / Packagist / crates.io / npm packages | Published packages, stable release (later) |
| CLI, MCP server, per-user service | Web console (browser tests cover its main flows; no user testing yet) | No encryption at rest, no external security review | Encryption at rest, external pentest (next) |
| Python, Rust and Node.js (local + server) and PHP (server) SDKs | Migration of text/JSON logs | Benchmarks from one unstable machine; the synthetic size results are still the former .NET build's | Measurements of the native build on stable hardware (next) |
| Single-node server: namespaces, tokens, audit, metrics | | No cluster or object storage; prebuilt executables for Windows x64 and Linux x64 only | Cluster, object-storage tiers (later) |

Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Contributing

Issues and pull requests are welcome; [`CONTRIBUTING.md`](CONTRIBUTING.md) explains the local setup, the tests and
where to start. Questions go to [`SUPPORT.md`](SUPPORT.md), vulnerabilities to [`SECURITY.md`](SECURITY.md) (privately).
Participation follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

[MIT](LICENSE).
