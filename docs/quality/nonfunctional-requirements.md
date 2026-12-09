# Non-functional requirements and target SLOs (P00-T05)

These are targets. The [benchmark index](../benchmarks.md) links to native measurements and their conditions.

| area | initial target | how it is measured | status |
|---|---|---|---|
| Disabled logging (filtered level) | 0 allocations, < 5 ns per call | per-SDK hot-path benchmark | release validation pending |
| Enabled typed event (producer path) | p99 < 2 µs without saturation; bounded, documented allocations | per-SDK hot-path and fixed-rate latency tests | release validation pending |
| Sustained local throughput | ≥ 100k events/s per process in Balanced mode on desktop hardware | native SDK workload | stable-hardware validation pending |
| Durable | p99 ACK < 10 ms on NVMe | durable ingest with fixed-rate load | see [group commit measurements](../../reports/durable-ingest-group-commit.md) |
| Crash recovery | no corruption and no invented records in 100 % of test cases | fault injection | met in tests (offset sampling) |
| Sequential read | ≥ 1M records/s decoded | native sequential scan | release validation pending |
| Selective query | trace lookup without decoding segments the bloom filter excludes | `tests/block_index.rs`, [laboratory](../next-generation/BENCHMARKS.md) | met again on the native engine after 0.2.0-alpha.5 (0.2.0-alpha.1 to alpha.5 wrote the filter without reading it) |
| Server availability | 99.9 % monthly | P24 SLIs (`docs/operations/runbook.md`) | defined, not measured in production |
| Server durability | ACK only after persistence according to policy | P16 | met in tests |
| Security | no known secret persisted; log text marked as untrusted in outputs | tests | met for the local engine |
| Portability | file readable by an independent implementation | independent Python reader | met (golden files) |
