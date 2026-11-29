# Durable ingest group commit

The collector now schedules one synchronization per namespace for durable appends that reach the writer before the
scheduled sync acquires it. The writer publishes the group's HTTP query snapshot after a successful sync and then
releases the durable acknowledgements. Appends that ask for OS acknowledgement can publish immediately. A sealed
segment is synchronized by sealing. This version relies on queued appends and adds no collection timer.

## Method

The [ingest benchmark](ingest-native-alpha4.md) used the same SDK producer, namespace, CLI and reader throughout this
comparison. Only the collector binary changed. The reference is `v0.2.0-alpha.4` (`eb0f28e`). Four-producer runs sent
200,000 events each and used a concurrent MCP context reader. The paced cases offered 40,000 events/s in total.
Each comparison used separate temporary stores and two trials per variant in baseline, group, group, baseline order.
Windows used the host filesystem. Linux used Ubuntu 22.04 on WSL2 with scratch data on its Linux filesystem and a
Debian 12 Docker container with scratch data on its own filesystem. Each run used four logical CPUs.

`fsync` counts in this report come from the collector's ingest-flush counter. It counts successful active-segment
synchronizations requested by ingest. Sealing, manifest writes and the client's own durable checkpoints are outside
this counter. Visibility latency includes the probe's query interval as described in the baseline report.

## Results

All 7.6 million events across 44 trials were stored. The benchmark found zero SDK drops, duplicate batches or
shipping retries. The ranges show the two trials per variant. [Per-trial measurements](../research/results/durable-ingest-group-commit.csv)

| Environment and load | Ingest fsyncs before → group | Delivered k events/s before → group | Visibility p99 ms before → group |
| --- | ---: | ---: | ---: |
| Windows, solo burst | 10 → 10 | 184.9–210.5 → 187.9–197.7 | 235–262 → 244–264 |
| Windows, four producers burst + MCP | 40 → 30–37 | 462.6–473.7 → 443.5–452.8 | 423–433 → 449–452 |
| Windows, 40k/s + MCP | 155–168 → 104–119 | 39.8 → 39.7–39.8 | 171–664 → 165–167 |
| Windows, 40k/s + MCP, zero linger | 534–1,311 → 442–458 | 27.5–39.7 → 39.8–39.9 | 72–3,743 → 152–219 |
| Ubuntu WSL2, solo burst | 10 → 10 | 200.4–253.4 → 68.2–255.1 | 193–243 → 192–723 |
| Ubuntu WSL2, four producers burst + MCP | 40 → 30–33 | 576.5–593.1 → 606.0–622.4 | 324–345 → 318–322 |
| Ubuntu WSL2, 40k/s + MCP | 183–185 → 44–83 | 39.7–39.8 → 36.0–38.5 | 132–145 → 876–2,396 |
| Ubuntu WSL2, 40k/s + MCP, zero linger | 1,225–1,242 → 1,046–1,243 | 39.7 → 39.7–39.8 | 45 → 37–249 |
| Debian Docker, four producers burst + MCP | 40 → 27–30 | 30.9 → 33.8–41.2 | 6,270–6,283 → 4,705–5,811 |
| Debian Docker, 40k/s + MCP | 45 → 34 | 25.1–26.6 → 31.5–33.3 | 2,635–2,922 → 1,195–1,546 |
| Ubuntu WSL2, 40k/s + MCP, second comparison | 186 → 126–171 | 39.7 → 37.7–39.6 | 130–132 → 139–791 |

Windows sustained delivery at roughly the same rate with 31% fewer ingest syncs across the default paced trials. The
four-producer Windows burst showed a small throughput regression. Debian Docker showed the clearest improvement at
40k/s offered. Its 45 batches required 34 syncs after grouping, and both trials delivered more records per second
with better tail latency.

Ubuntu WSL2's paced tail grew in the first comparison and remained variable when the run order was reversed. The
burst results improved. Grouping lowers collector sync frequency under these workloads, with throughput and tail
latency sensitive to the storage environment and arrival pattern.

## Correctness

The 47 Windows Rust tests passed. The group tests exercise acknowledgement after synchronization, a detached first
waiter, an upgrade from `WrittenToOs`, sealing, reader visibility and failure propagation. The Python SDK interop
test passed against the grouped collector. On Windows and WSL2, eight HTTP producers received `FsyncConfirmed` for
800 records, the collector was killed before its graceful shutdown, and all 800 were recovered on restart. Replay
returned eight durable duplicate acknowledgements. The process-restart check exercises recovery and deduplication.
