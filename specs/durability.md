# Durability, acknowledgement and loss contract (P00-T07, P05, spec §3.1)

## Native engine (collector, local index, imports)

| event | guarantee | where it is tested |
|---|---|---|
| `FsyncConfirmed` | the records were synchronized before the reply; they are published to readers only then | `server/mod.rs` (`ingest_commit_tests`) |
| The process is killed | every confirmed batch is there, nothing is stored twice, and a producer that resends gets `duplicate` | `tests/crash.rs` (real kills, with segment rotation) |
| The indexing of SDK files is killed | the next pass continues: no line is lost or repeated | `tests/crash.rs` |
| An indexing pass ends | its records are synchronized; a segment under 256 KiB and 1 h old stays open, and the next pass continues it. `verify` counts it in `open_segments`. A segment recorded as sealed that has no footer is an issue and is never continued | `server/crash_tests.rs`, `tests/block_index.rs` |
| The active segment is cut at any byte | its complete blocks are kept; the rest is copied to `recovered/` and reported on standard error | `server/crash_tests.rs` |
| The tail is zeros or garbage, or the newest segment has no header (power cut) | the same; a file that holds no complete block is moved to `recovered/` | `server/crash_tests.rs` |
| Sealing is interrupted (footer, journal, checkpoint, block index) | the next open completes it | `server/crash_tests.rs` |
| A damaged block is followed by a complete one | the store does not open for writing and nothing is changed: this is corruption of data that may have been confirmed | `server/crash_tests.rs` |

Limits: power cuts are simulated by changing files, not by cutting power. A damaged **last** block of an unsealed segment
cannot be told apart from an unfinished write, so it is set aside too, with its bytes kept. If a power cut persists
later unconfirmed blocks but not an earlier one, the store does not open until someone repairs it. After a recoverable
append error the writer restores the previous complete block boundary before accepting more writes. A fatal error or
a failed rollback stops the writer.

## SDK buffers and acknowledgement levels

Acceptance into an SDK buffer, writing to the OS and synchronization to storage are separate guarantees.
A buffered record can be lost on process exit or crash, and an unsynchronized write can be lost on power
failure. SDKs differ in buffering, synchronization, saturation and shutdown behaviour. See the
[Python](../sdks/python/README.md), [Rust](../sdks/rust/README.md), [TypeScript](../sdks/typescript/README.md)
and [PHP](../sdks/php/README.md) SDK documentation.

[LLIB](ingest-protocol.md#2-server-processing) defines the server acknowledgement and retry contract.
The collector and local index have process-kill tests. SDK process-kill validation and real power-cut
testing remain [release gates](../docs/release/rc-checklist.md).
