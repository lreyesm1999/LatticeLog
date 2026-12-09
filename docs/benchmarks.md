# Rust benchmarks

The reports give the build, workload, hardware and raw data for each result.

| Measurement | Report |
|---|---|
| Store opening, indexing, queries, compression and MCP investigation cost | [Engine benchmark program](next-generation/BENCHMARKS.md) |
| Size and exact reconstruction on 14 public Loghub-2.0 datasets | [Loghub-2.0 with the native engine](../reports/loghub2-native.md) |
| Rust SDK to server with concurrent MCP reads | [Native ingest](../reports/ingest-native-alpha4.md) |
| Durable acknowledgement latency with group commit | [Durable ingest group commit](../reports/durable-ingest-group-commit.md) |
| Ingest with enterprise administration enabled | [Enterprise ingest overhead](../reports/enterprise-ingest-overhead.md) |

The reference i9-14900KF host is unstable under all-core load. The reports describe their CPU limits and environment.
Ingest runs use loopback and durable acknowledgements are sensitive to the storage and filesystem. Loghub uses
ground-truth templates for typed events. Use the [roadmap](../ROADMAP.md) for open validation on stable hardware,
different disks and a real network. The earlier synthetic size, producer hot-path and fixed-rate latency numbers
were measured against the retired implementation. Producer latency measurements should record the delay from the
scheduled emission, including stalls, to avoid coordinated omission.

Run [`scripts/reproduce.sh`](../scripts/reproduce.sh) or [`scripts/reproduce.ps1`](../scripts/reproduce.ps1) to check
correctness and SDK interoperability. To repeat a measurement, follow the command and conditions in its report.
