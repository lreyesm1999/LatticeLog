# Native ingestion with concurrent MCP reads

Measured with `v0.2.0-alpha.4` (`eb0f28e`). The Rust SDK sent real ingest batches over loopback to a release build of
`latticelog-server`. The published release binary served MCP from the collector's store. The full measurements,
including producer drops, retries, confirmed batches, resident memory and the latency split, are in
[ingest-native-alpha4.json](../research/results/ingest-native-alpha4.json).

## Method

- Windows 11 Pro build 26300 on an Intel Core i9-14900KF. Linux used a Debian 12 Docker container on the same machine.
  The Windows process tree and the Linux container each used four logical CPUs. Linux scratch data lived inside the
  container's filesystem. The tests ran separately.
- Each producer was a separate process with its own Rust SDK spool. It logged the same structured order workload to
  one collector namespace. Default runs used balanced SDK durability, the normal 5,000-record batch ceiling, a
  100 ms wait after partial batches and `FsyncConfirmed`. The `os` and `no-linger` controls varied one setting each.
- Burst runs emitted as fast as possible. Paced runs scheduled 10,000 or 50,000 records/s per producer in blocks of
  32. Each row shows the range of two independent trials. The burst runs measure delivery over a finite batch.
- The visibility observer queried the HTTP endpoint every 10 ms after the previous response, following collector
  sequence numbers. One event in 64 was a probe. Its SDK timestamp, collector `observed_time`, and the first query
  response established the three boundaries. Visibility latency includes the polling delay. The paced trials also
  recorded latency from the scheduled instant to account for producer scheduling delays.
- The concurrent MCP client called `get_context_pack` with `level >= ERROR` and an 8,000-byte budget, pausing 50 ms
  after each response. Every case used the visibility observer. The burst controls ran with and without the extra
  MCP client. Delivered rate uses the interval from first emission through the last SDK confirmation.
- Through the two primary platform matrices, all **6,600,000** emitted events were counted by the collector. The
  observer found **103,192** distinct probes. SDK losses, shipping retries and collector duplicate batches were zero.

## Results

Visibility columns show elapsed time from SDK emission to the first HTTP query response containing the probe.
Memory is the collector's peak resident set on Linux and peak working set on Windows. Raw results include the
producer and MCP processes separately.

| Platform and load | Delivered k events/s | Visibility p95 ms | Visibility p99 ms | Collector peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Windows, 1 producer burst | 188.1–214.6 | 234–257 | 234–257 | 12.2–12.9 |
| Windows, 4 producers burst | 459.9–476.8 | 404–428 | 410–430 | 19.6–20.3 |
| Windows, 4 producers burst + MCP | 443.9–472.8 | 410–437 | 422–464 | 19.2–20.8 |
| Windows, 40k/s offered + MCP | 39.7 | 149 | 165–166 | 13.2–13.9 |
| Windows, 40k/s offered + MCP, OS ACK | 39.8–39.9 | 150–358 | 163–557 | 14.5–17.6 |
| Windows, 40k/s offered + MCP, zero linger | 39.8 | 51–343 | 64–541 | 21.9–23.2 |
| Windows, 200k/s offered + MCP | 192.1–194.4 | 214–466 | 264–530 | 19.7–19.8 |
| Debian Docker, 1 producer burst | 18.0–20.9 | 2,285–2,639 | 2,285–2,639 | 17.4–18.6 |
| Debian Docker, 4 producers burst | 22.9–31.5 | 5,879–7,769 | 6,173–8,364 | 30.9–32.1 |
| Debian Docker, 4 producers burst + MCP | 30.0–32.2 | 5,785–6,193 | 5,983–6,489 | 30.3–31.3 |
| Debian Docker, 40k/s offered + MCP | 26.9–27.6 | 2,314–2,362 | 2,442–2,476 | 32.0–32.3 |
| Debian Docker, 40k/s offered + MCP, OS ACK | 36.2 | 496–557 | 560–655 | 25.2–25.9 |
| Debian Docker, 40k/s offered + MCP, zero linger | 26.5–27.2 | 2,315–2,555 | 2,430–2,743 | 31.8–33.3 |
| Debian Docker, 200k/s offered + MCP | 29.2–29.6 | 16,213–16,462 | 16,713–17,017 | 32.6–35.7 |

## Where the time went

- On Windows at 40k/s offered, the p99 from SDK emission to collector receipt was about 138 ms. Receipt to visibility
  had a p99 of about 47 ms. A separate instrumented SDK build measured two runs of the same load (143 and 153 batches).
  The gzip and envelope path had a p99 of 0.76–0.99 ms per batch. The median wait after a partial batch was 108–109 ms.
  At the tail, the HTTP round trip and the producer's durable `cursor.json` checkpoint also stalled. Their respective
  p99 ranges were 337–358 ms and 205–229 ms in the instrumented runs.
- The Windows zero-linger control caused 1,194–1,327 collector syncs, up from 171–172. Its two p99 results ranged from
  64 to 541 ms. The added durable write frequency matters when tuning the delay. The Windows OS-ACK control also had
  variable tails.
- In Debian Docker, the `FsyncConfirmed` configuration at 40k/s offered fell behind and drained a backlog after
  producers stopped. Switching to OS ACK cut the p99 of collector receipt to visibility from 651–712 ms to 28–53 ms.
  It improved throughput to about 36k/s at that load. OS ACK confirms a different persistence level and serves as a
  control for the server's synchronous disk path.
- A follow-up used the same Linux binaries in Ubuntu 22.04 on WSL2, with scratch data on the distro's filesystem.
  At 40k/s offered with MCP, durable delivery reached 39.7k/s in both trials. Visibility p99 was 129–497 ms and
  receipt-to-visibility p99 was 20–114 ms. With OS ACK they were 124–125 ms and 15–16 ms respectively.
  The four trials delivered all 800,000 events. The change in storage environment materially changed the results.

Prioritize experiments that reduce the number of durable syncs per batch of work while keeping acknowledged records
durable. The Windows profile also gives a measurable reason to tune partial-batch waiting. Two trials on one machine
identify likely areas to investigate. Linux timings include virtualized storage. Repeat the measurement on the target
deployment's filesystem before sizing production capacity.

## Reproduce

Use the release's CLI and build `latticelog-server` from the same revision. On Windows, append `.exe` to the binary
paths. Run the harness with the CPU affinity and storage placement used for the comparison.

```sh
cargo build --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml --features server-pilot --bin latticelog-server
cargo build --locked --release --manifest-path sdks/rust/Cargo.toml --features server --example ingest_bench
python scripts/benchmark-ingest.py --cli /path/to/latticelog \
  --server tools/llog-scan-rust/target/release/latticelog-server \
  --producer sdks/rust/target/release/examples/ingest_bench --output ingest.json
```

For the higher offered rate, add `--records 150000 --rate 50000 --case paced-mcp`. The harness creates a temporary
store, generates a local benchmark credential and uses only a loopback listener.
