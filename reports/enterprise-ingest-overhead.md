# Ingest overhead of the enterprise control plane

Date: 2026-12-08 · Branch: `enterprise/foundation` · Compared with: `main` at `d35616a`

## Question
The control plane adds work to every ingest batch: a shared read of `control.json` state (namespace state, quota),
a token-bucket check per namespace when `records_per_second` is set, and a size check against `max_mb`. Does it slow
ingestion?

## Method
- Both servers built in release mode from the same toolchain in the `llog-interop` Docker image.
- Each trial starts a fresh server on a fresh data directory on `/dev/shm` (tmpfs), so the measurement is the request
  path and not the disk; `fsync` on tmpfs is cheap and does not represent real durable-ack latency.
- 4 producer threads × 150 batches × 200 records (120,000 records per run), one keep-alive connection per producer,
  binary batch envelope, ack `os` and then ack `fsync`.
- Three builds per trial, alternating: `base` (main), `new` (this branch, no namespace configuration) and
  `new+quota` (this branch, the namespace created through the admin API with a quota of 10⁹ records/s and 100 GB, so
  every batch goes through the quota checks without ever being refused).
- 5 trials; the table shows medians. Script: `bench_ingest.py` (kept outside the repository; method above is complete).
- Container limited to 2 CPUs (`--cpuset-cpus 0-1`) because the reference machine is unstable under all-core load.

## Results

| ack | build | records/s (median) | p50 ms | p95 ms | p99 ms | trials |
|---|---|---|---|---|---|---|
| os | base | 827,540 | 0.86 | 1.68 | 2.15 | 5 |
| os | new | 832,473 | 0.87 | 1.64 | 2.17 | 5 |
| os | new+quota | 846,973 | 0.86 | 1.58 | 2.09 | 5 |
| fsync | base | 759,466 | 0.98 | 1.68 | 2.04 | 5 |
| fsync | new | 744,512 | 1.02 | 1.68 | 2.09 | 5 |
| fsync | new+quota | 755,992 | 1.00 | 1.64 | 1.94 | 5 |

## Reading
- The differences between builds (−2 % to +2 % throughput, ±0.05 ms at p50) are within run-to-run noise of this
  setup; their sign is not consistent (the quota build is the fastest with ack `os`). No overhead is measurable at
  this resolution.
- This does **not** show the cost is zero: it shows it is below what 5 trials on a shared 2-CPU container can resolve
  (roughly 2–3 %).

## Caveats
- tmpfs, not a real disk: durable-ack numbers on SSD/HDD are dominated by `fsync` and are reported in
  `reports/durable-ingest-group-commit.md`.
- Loopback, single machine, client and server sharing the 2 CPUs.
- The quota was never reached; the cost of refusing batches (HTTP 429) was not measured.
- Background jobs were not running during the measurement. A backup or compaction running alongside ingestion competes
  for disk and CPU; that interaction has not been benchmarked.
