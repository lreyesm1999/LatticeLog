# Cost of encrypting live data and of reading segments from object storage

Date: 2026-12-12 · Branch: `enterprise/second-round` · ADR-0015, ADR-0016

## Questions
1. How much does `--encrypt-data` cost on ingestion, on a full scan and on disk?
2. How much slower is a query over segments moved to object storage (warm tier), with the block cache empty and
   with the blocks already cached?

## Method
- One release build (`--features server-pilot,encryption`) in the `llog-interop` Docker image, 2 CPUs
  (`--cpuset-cpus 0-1`), data on `/dev/shm` (tmpfs), so the numbers are CPU cost, not disk.
- Records: 400 batches × 500 = 200,000 records, one producer, `fsync` acknowledgement, with varied text (user IDs,
  amounts, paths, statuses, durations) and a unique trace ID per record. About 8.2 MB of segments.
- Two queries, timed by the server (`stats.elapsed_ms`), median of 5 after one unmeasured query:
  - **full scan**: `body CONTAINS 'user uzzzzzz'`, which no record matches and no summary can prune: every block is
    read and all 200,000 records are decoded (the test checks `records_decoded`);
  - **selective**: `trace_id = '…'` for one record, which the block index narrows to one block (the test checks that
    exactly one record is found).
- Encryption: plain and encrypted alternate, 5 trials each, each on a fresh store with a key file; medians.
  Reproduce with `cargo test --release --features server-pilot,encryption --test admin bench_live_encryption --
  --ignored --nocapture --test-threads 1`.
  A second run of 5 trials gave the same figures within 0.5 ms on the full scan (plain 65.6, encrypted 70.6 ms).
- Object storage: SeaweedFS in a container on the same Docker network (1 CPU), S3 over plain HTTP. Four sealed
  segments of month-old records moved to warm by `POST /v1/admin/tiers/run`. A restart empties the block cache, so
  the first query after a restart fetches every block it needs; measured over 3 restarts. One run. Reproduce with
  `… --test admin bench_remote_segment_reads -- --ignored --nocapture --test-threads 1` and the S3 lab variables
  (`LATTICELOG_TEST_S3`, see `tests/admin.rs`).

## Results

### Encryption of live data

| live data | ingest s (200,000 records) | full scan ms | selective ms | bytes read by a full scan | segment bytes | trials |
|---|---|---|---|---|---|---|
| plain | 0.55 | 65.6 | 0.83 | 7,906,985 | 8,179,879 | 5 |
| encrypted | 0.56 | 70.1 | 0.96 | 7,926,162 | 8,218,262 | 5 |

### Segments in object storage

| segments | full scan ms | selective ms |
|---|---|---|
| local | 65.3 | 0.36 |
| warm, block cache empty (median of 3 restarts) | 405.4 | 2.98 |
| warm, blocks cached | 66.9 | 0.34 |

Moving the four segments (8 MB) took 0.06 s. The full scan with an empty cache made 400 ranged GETs and fetched
7,903,453 bytes: one request per block, the same bytes a local scan reads.

## Reading
- **Encryption: about +2 % on ingestion, +7 % on a full scan, +0.5 % on disk.** One XChaCha20-Poly1305 pass per block
  on write and on read, next to compression and decoding, which dominate. The selective query moves from 0.83 to
  0.96 ms: one block decrypted, plus the sealed block index.
- **Warm tier, cold cache: about 6× slower on a full scan (0.4 s against 0.07 s), 8× on a selective query (3 ms
  against 0.4 ms).** The cost is one HTTP request per block, issued one after another: about 0.85 ms per request on
  this loopback network. On a real provider each request costs tens of milliseconds, so a full scan of the same data
  would take seconds; the block index matters more there, because a selective query fetches only the blocks it needs.
- **Warm tier, cached blocks: the same as local** (66.9 against 65.3 ms). The cache keeps fetched blocks on local disk, up
  to `--tier-cache-mb` (default 1024).
- Selective queries differ between the two tables (0.83 and 0.36 ms locally) because the first table's stores held
  one segment written in one run and the second four segments: fewer blocks to look up in the index. Compare rows
  within a table, not across tables.

## Caveats
- tmpfs, a 2-CPU container and an object store on the same machine: on a real disk and a real provider the relative
  cost of encryption is smaller, and the cost of a cold remote read is much larger (network latency per request).
- Blocks are fetched one at a time; reading several blocks in parallel is not implemented, so the remote figures are
  sequential latency, not throughput.
- One machine (the unstable reference machine, see `ROADMAP.md`); the object storage run was done once.
- Not measured: recall, cold storage class (SeaweedFS accepts the class but does not change the latency), memory use,
  key providers other than the key file (Vault adds one request per data key when a namespace is opened, not per
  block).
