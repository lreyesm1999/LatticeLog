# Roadmap

## In plain words (2026-11-29)

| Now | Next | Later | Out of scope |
|---|---|---|---|
| Native engine (Rust), CLI, MCP server, per-user service, web console, Python/Rust/Node.js/PHP SDKs: usable, alpha. Closing Local v1.0 (P14) on the native build | Measurements on stable hardware and Linux; server over a real network; encryption at rest and an external pentest; runbook drills; external evaluation of the AI-facing evidence | Cluster, object-storage tiers, Java/Go SDKs, a fuller console with user testing, published packages and a stable release | Running AI models inside LatticeLog |

What blocks a stable 1.0 is listed per phase below: mainly P14 (signing, N-1 compatibility, a release candidate) and
measurements on other hardware. Suggestions and votes: open an issue.

**2026-11-28: LatticeLog is native.** The .NET implementation (SDK, `[LatticeEvent]` generator, `ILogger` bridge, CLI,
MCP server, service and server) was removed. The Rust build in `tools/llog-scan-rust` is the only one, and the SDKs are
Python, Rust, TypeScript/Node.js and PHP. P03 and the phase reviews dated before 2026-11-28 describe the .NET build and
are history; the .NET code remains in git history up to commit `c59fa10`.

## Phase status

Updated 2026-12-08. This is the source of truth for the status of each phase; details are in
`docs/decisions/PHASE-XX-REVIEW.md`.
Statuses: PASS · CONDITIONAL (gate met with explicit open items) · NOT PASSED · NOT STARTED · N/A.

| phase | title | status |
|---|---|---|
| P00 | Vision, scope, requirements and governance | CONDITIONAL |
| P01 | Semantic event model and contracts | PASS |
| P02 | Lab, datasets and baselines (R&D) | CONDITIONAL |
| P03 | .NET SDK and event generator | N/A (removed on 2026-11-28; it was CONDITIONAL) |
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
| P14 | Local v1.0: production-ready local engine and SDKs | NOT PASSED (its 2026-11-18 evidence was measured on the .NET SDK; to repeat on the native build) |
| P15 | CLI and local tools | CONDITIONAL (native CLI since 0.2.0-alpha.1) |
| P16 | Remote ingestion protocol and collector | CONDITIONAL (binary body, multi-producer, TLS tested end to end; real network between machines pending) |
| P17 | Query server and multi-tenancy | CONDITIONAL (online admin, retention, Docker image built and smoke-tested in CI; managed namespaces with lifecycle and quotas since the enterprise foundation; other hardware pending) |
| P18 | Security, privacy and auditability | NOT PASSED (audit, erasure, brake, headers, managed hashed tokens with expiry, rotation and no escalation, legal hold, encrypted backups and archives; no encryption of live data or pentest) |
| P19 | Horizontal scalability and replication | NOT PASSED (one replica with epochs, fencing, control-plane replication, manual promotion and an opt-in replicated ack; no automatic failover, quorum or cluster) |
| P20 | Tiered storage and object storage | NOT STARTED (backups and retention archives can be copied to S3-compatible storage; queries do not read from it) |
| P21 | SDKs in other languages | CONDITIONAL (Python, Rust, TypeScript/Node.js and PHP; Java/Go out of scope for now) |
| P22 | Read-only MCP adapter | CONDITIONAL |
| P23 | Web console | CONDITIONAL (minimal, secure console; browser tests of the main flows in `tests/console`; no user testing) |
| P24 | Operations, SRE, backup and DR | CONDITIONAL (metrics, verified incremental backups, scheduled jobs with retries and restore tests, runbooks, remote copies on S3-compatible storage tested against SeaweedFS; no real drills) |
| P25 | Commercial product, licensing and SaaS | N/A (decision: free project under the MIT license; `docs/product/commercial-decisions.md`) |
| P26 | Quality, chaos and internal certification | NOT PASSED (practices in place; stable hardware missing) |
| P27 | Launch, documentation and support | CONDITIONAL (public repository under MIT; packages not published) |
| P28 | Maintenance and evolution | NOT STARTED (policy drafted) |

## Current
- Close Local v1.0 (P14) on the native build. The crash tests, ring, hot-path and fixed-rate latency results of
  2026-11-18 were measured on the .NET SDK, which is gone; the native engine and SDKs need their own:
  - ~~crash tests with a real process kill~~ done for the collector and for the local index (`tests/crash.rs`,
    `specs/durability.md`); the SDKs' own crash tests and power cuts on real hardware are still open;
  - fixed-rate latency on another disk and on Linux;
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
- P18: encryption of live data, external pentest (`docs/security/pentest-scope.md`).
- P24: run the runbooks on real infrastructure (restoring on another OS and CPU architecture already runs in CI).
- **Platform**: the reference machine corrupts memory under all-core load (old BIOS/microcode); repeat the measurements
  on stable hardware, this time with the native build.
- Prebuilt executables of the per-user `latticelog` for macOS ARM64 and Linux ARM64: CI already tests both, but
  releases ship Windows x64 and Linux x64 only (the server, `latticelog-server`, ships all four from the next tag).
- External AI-friendly evaluation (P12-T17..T19) with an external model and human review.
- Real datasets of our own in the lab (Loghub-2.0 measured with the native engine: `reports/loghub2-native.md`).
- Enterprise administration program (`docs/enterprise/README.md`): phase 1 implemented, unreleased
  (control plane, namespaces, managed tokens, operations engine, retention with archive, incremental backups, Admin
  console) and encrypted backups and archives. Encryption of live data, object storage/tiers and HA are proposals
  waiting for owner decisions (ADR-0015..0017).
- The next-generation program (block index, crash tests, compaction, Loghub on the native build) keeps its own task
  list: `docs/next-generation/IMPLEMENTATION-STATUS.md`.

## Later
- P19 cluster (after measuring single-node limits on stable hardware), P20 tiers/object storage, Java/Go SDKs,
  P23 full console with user testing, P27 packages and stable release.

## Blocked (needs people or resources)
- User interviews (P23-T01), pentest (P18-T16).
