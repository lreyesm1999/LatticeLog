# Roadmap

## In plain words (2026-11-29)

| Now | Next | Later | Out of scope |
|---|---|---|---|
| Native engine (Rust), CLI, MCP server, per-user service, web console, Python/Rust/Node.js/PHP SDKs: usable, alpha. Closing Local v1.0 (P14) on the native build | Measurements on stable hardware and Linux; server over a real network; encryption at rest and an external pentest; runbook drills; external evaluation of the AI-facing evidence | Cluster, object-storage tiers, Java/Go SDKs, a fuller console with user testing, published packages and a stable release | Running AI models inside LatticeLog |

What blocks a stable 1.0 is listed per phase below: mainly P14 (signing, N-1 compatibility, a release candidate) and
measurements on other hardware. Suggestions and votes: open an issue.

The Rust engine in [`tools/llog-scan-rust`](tools/llog-scan-rust) is the implementation baseline. The
[release checklist](docs/release/rc-checklist.md) defines the release gates, and
[implementation status](docs/next-generation/IMPLEMENTATION-STATUS.md) tracks work on the Rust engine.
The initial .NET architecture decision is [superseded](docs/decisions/ADR-0001.md).

## Phase status

This table tracks the product phases. The [specifications](docs/README.md#reference) define the current contracts.
Statuses: PASS · CONDITIONAL (gate met with explicit open items) · NOT PASSED · NOT STARTED · N/A.

| phase | title | status |
|---|---|---|
| P00 | Vision, scope, requirements and governance | CONDITIONAL |
| P01 | Semantic event model and contracts | PASS |
| P02 | Lab, datasets and baselines (R&D) | CONDITIONAL |
| P03 | Initial .NET SDK and event generator | N/A (retired) |
| P04 | `.llog` v0.x binary specification | PASS |
| P05 | Ingestion pipeline, WAL and durable writes | CONDITIONAL |
| P06 | Reader, exact reconstruction and compatibility | PASS |
| P07 | Lattice-S: structural encoding (R&D) | PASS |
| P08 | Lattice-C: context inheritance (R&D) | CONDITIONAL |
| P09 | Lattice-P: prediction (R&D) | PASS (negative result) |
| P10 | Adaptive planner and compaction | CONDITIONAL |
| P11 | Indexes, queries and selective retrieval | PASS |
| P12 | AI-friendly reading without AI: evidence | CONDITIONAL |
| P13 | OpenTelemetry interoperability and importers | CONDITIONAL |
| P14 | Local v1.0: production-ready local engine and SDKs | NOT PASSED (see the release gates below) |
| P15 | CLI and local tools | CONDITIONAL (native CLI since 0.2.0-alpha.1) |
| P16 | Remote ingestion protocol and collector | CONDITIONAL (binary body, multi-producer, TLS tested end to end; real network between machines pending) |
| P17 | Query server and multi-tenancy | CONDITIONAL (online admin, retention, Docker image built and smoke-tested in CI; managed namespaces with lifecycle and quotas since the enterprise foundation; other hardware pending) |
| P18 | Security, privacy and auditability | NOT PASSED (audit, erasure, brake, headers, managed hashed tokens with expiry, rotation and no escalation, legal hold, encrypted backups and archives; encryption of live data with envelope keys and KMS providers, unreleased; no pentest) |
| P19 | Horizontal scalability and replication | NOT PASSED (one replica with epochs, fencing, control-plane replication, manual promotion and an opt-in replicated ack; automatic failover through a witness, unreleased; no quorum or cluster) |
| P20 | Tiered storage and object storage | CONDITIONAL, unreleased (hot/warm/cold tiers: warm segments queried in place by HTTP Range with a local cache, cold segments recalled; tested against SeaweedFS only) |
| P21 | SDKs in other languages | CONDITIONAL (Python, Rust, TypeScript/Node.js and PHP; Java/Go out of scope for now) |
| P22 | Read-only MCP adapter | CONDITIONAL |
| P23 | Web console | CONDITIONAL (minimal, secure console; browser tests of the main flows in `tests/console`; no user testing) |
| P24 | Operations, SRE, backup and DR | CONDITIONAL (metrics, verified incremental backups, scheduled jobs with retries and restore tests, runbooks, remote copies on S3-compatible storage tested against SeaweedFS; no real drills) |
| P25 | Commercial product, licensing and SaaS | N/A ([MIT project policy](docs/product/prd.md)) |
| P26 | Quality, chaos and internal certification | NOT PASSED (practices in place; stable hardware missing) |
| P27 | Launch, documentation and support | CONDITIONAL (public repository under MIT; PHP on Packagist, other registries pending) |
| P28 | Maintenance and evolution | NOT STARTED (policy drafted) |

## Current
- Close Local v1.0 (P14) on the native build:
  - SDK process-kill tests and power cuts on real hardware. Collector and local index process-kill coverage is
    documented in [durability](specs/durability.md);
  - producer hot-path and fixed-rate latency measurements on stable hardware, including a different disk and Linux;
  - signed executables and MSI (Windows shows a SmartScreen warning for unsigned ones);
  - N-1 compatibility checks and a release candidate.
- Durable ingest group commit (0.2.0-alpha.5): on Ubuntu WSL2 the paced p99 grew and stayed variable. Since the
  flush moved outside the writer lock, WSL2 durable bursts have 61 % more throughput and a p99 of 10 ms instead of 24
  (12 alternating trials); the paced case and Windows are still to re-measure
  (`docs/next-generation/BENCHMARKS.md`, `reports/durable-ingest-group-commit.md`).
- ~~Mitigate P04-R1~~ done in format 0.2 (compressed catalog copy in the footer).

## Next
- P16–P17 open items: a real network between machines. Publishing the image (GHCR, amd64+arm64, signed) and the
  server executables is wired and runs on the next tag.
- Server onboarding program (`docs/deploy/onboarding-program.md`): first-run setup, `init`, `doctor`, TLS modes,
  `server.toml`, Compose files and the timed quickstart test are built; still open: console wizard beyond the first
  administrator, "connect an app" with connectivity checks, Windows Service/launchd, `upgrade` command, SDK
  certificate trust beyond Python.
- P18: external pentest (`docs/security/pentest-scope.md`); measure the overhead of live-data encryption.
- P24: run the runbooks on real infrastructure (restoring on another OS and CPU architecture already runs in CI).
- **Platform**: the reference machine corrupts memory under all-core load (old BIOS/microcode); repeat the measurements
  on stable hardware, this time with the native build.
- Prebuilt executables of the per-user `latticelog` for macOS ARM64 and Linux ARM64: CI already tests both, but
  releases ship Windows x64 and Linux x64 only (the server, `latticelog-server`, ships all four from the next tag).
- External AI-friendly evaluation (P12-T17..T19) with an external model and human review.
- Real datasets of our own in the lab (Loghub-2.0 measured with the native engine: `reports/loghub2-native.md`).
- Enterprise administration program (`docs/enterprise/README.md`): phase 1 implemented, unreleased
  (control plane, namespaces, managed tokens, operations engine, retention with archive, incremental backups, Admin
  console) and encrypted backups and archives. Second round, unreleased: retention by record class, encryption of
  live data, storage tiers on S3 and automatic failover through a witness (ADR-0015..0017). Still open: providers
  other than SeaweedFS, AWS KMS against the real service (Vault Transit is tested against OpenBao), quorum with several replicas.
- The next-generation program (block index, crash tests, compaction, Loghub on the native build) keeps its own task
  list: `docs/next-generation/IMPLEMENTATION-STATUS.md`.

## Later
- P19 cluster (after measuring single-node limits on stable hardware), P20 certification on more providers, Java/Go SDKs,
  P23 full console with user testing, P27 remaining packages and stable release.

## Blocked (needs people or resources)
- User interviews (P23-T01), pentest (P18-T16).
