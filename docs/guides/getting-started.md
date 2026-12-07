# Getting started: investigate an incident in five minutes

This tutorial writes the logs of a simulated order service that has an incident, then investigates it with the CLI the
way you (or a coding agent) would on a real one. Every command and every output below was run on 2026-11-28, and the
same commands run in CI through [`scripts/check-examples.sh`](../../scripts/check-examples.sh). Store ids and timings
differ on each run; the records themselves do not (the demo is deterministic).

**You need:** the `latticelog` executable (also available as the short `llog`). Nothing else: no server, no
container, no account.

## 1. Install

On Windows run `latticelog-win-x64.msi` from the [releases](https://github.com/lreyesm1999/LatticeLog/releases), or
use one line:

```powershell
irm https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.ps1 | iex
```

```bash
curl -fsSL https://raw.githubusercontent.com/lreyesm1999/LatticeLog/main/scripts/install.sh | sh   # Linux x64
```

From a checkout instead (any platform with [Rust](https://rustup.rs)):

```bash
git clone https://github.com/lreyesm1999/LatticeLog.git
cd LatticeLog
cargo build --release --features server-pilot --manifest-path tools/llog-scan-rust/Cargo.toml
alias latticelog="$PWD/tools/llog-scan-rust/target/release/latticelog"   # PowerShell: Set-Alias latticelog ...\latticelog.exe
```

Details and options: [Install](install.md).

## 2. Produce some logs, with an incident in them

```bash
latticelog demo demo-store
```

```text
wrote 8042 records in 548 ms (14681 rec/s), dropped=0
store: demo-store
incident trace: 71c019a1460b55a9197d387a16f4da31
```

`demo` places 2,000 orders from a service called `orders-api`. Each order is an operation with typed events
(`order.received`, `inventory.stock.reserved`, `payment.authorized`…), and a few stock queries time out; one of them
(order 11500, 12 seconds) is the incident. `demo-store` is a folder with one `.llog` segment (about 300 KB). Use
`--orders N` for a bigger or smaller store.

## 3. What failed, and how often?

```bash
latticelog errors demo-store --top 3
```

The answer (excerpt of `--format markdown`):

```text
| coverage | value |
|---|---|
| matched_events | 10 |
| returned_events | 2 |
| omitted_events | 8 |
| truncated | False |
| partial_results | False |
| sampling | none |
| exhaustive | yes |

## Error groups (deterministic fingerprints, not root causes)

- `a85a07c80de55c35` ×5 ERROR `inventory.stock.timeout`, first llog://1baac53ae55910bffd9fca29aa55b627/e/2845
- `ecd40b631ecc7b71` ×5 ERROR `order.failed` exception=`TimeoutError`, first llog://1baac53ae55910bffd9fca29aa55b627/e/2846
```

Two things to notice:

- **Coverage.** 10 error events matched, 2 are shown as group representatives, and the other 8 are *counted*, not
  silently dropped. `exhaustive: yes` means every relevant segment was read. If a segment were damaged, the answer would
  say `partial_results: True` and why.
- **Groups are fingerprints, not diagnoses.** LatticeLog groups events by event name, exception type chain and message shape.
  It does not guess causes; that is the reader's job.

## 4. Look at one failure

```bash
latticelog event demo-store 2846 --format json
```

Excerpt of the event in that answer (context and the stack left out):

```json
{
  "ref": "llog://1baac53ae55910bffd9fca29aa55b627/e/2846",
  "severity": "ERROR",
  "event": "order.failed",
  "event_id": 2102,
  "service": "orders-api",
  "message": "Order 10708 failed: STOCK_TIMEOUT",
  "attributes": { "orderId": 10708, "reason": "STOCK_TIMEOUT" },
  "trace_id": "e2c3c4c8810ed48a020e732e244ba9a1",
  "operation_id": "order-10708",
  "exception": { "type": "TimeoutError", "message": "Reservation for product 198 timed out", "inner": [ … ] }
}
```

`orderId` is stored as a 64-bit integer, not as text, so `attr.orderId = 10708` is an exact typed comparison. The
`ref` works anywhere: in the CLI, in the MCP server, in the HTTP API.

## 5. Follow the trace

```bash
latticelog trace demo-store --trace-id 71c019a1460b55a9197d387a16f4da31 --format markdown
```

```text
| matched_events | 3 |
| exhaustive | yes |
- **by_event**: inventory.stock.timeout=1, order.failed=1, order.received=1
- **ordering_note**: Timeline is ordered by producer wall-clock time then sequence. Order across processes is not causal.

## Timeline
- `+0ms` **INFO** `order.received` svc=`orders-api` llog://…/e/6032
- `+0.436ms` **ERROR** `inventory.stock.timeout` svc=`orders-api` llog://…/e/6033
- `+0.686ms` **ERROR** `order.failed` svc=`orders-api` llog://…/e/6034
```

Every record carries W3C trace context (`trace_id`, `span_id`) when the producer has it; the SDKs record it for you.
Note the `ordering_note`: the tool states what its ordering does *not* prove.

## 6. Ask precise questions

```bash
latticelog query demo-store --where "level >= ERROR" --limit 3 --explain
```

```text
… 3 events …
-- 3 event(s)
-- more results: --cursor eyJ2ZXJzaW9uIjoxLCJzdG9yZSI6…
Prune by time and sequence ranges. Use sealed block severity, event, and service summaries when the predicate permits. Evaluate the complete predicate on candidate records.
```

`--explain` shows how the scan was pruned. Other questions:

```bash
latticelog query demo-store --where "event = 'inventory.stock.timeout' AND attr.elapsedMs > 8000"   # the incident
latticelog stats demo-store --by event
latticelog context demo-store --where "level >= WARN" --budget-bytes 16000 --format json   # a budgeted evidence pack
latticelog verify demo-store                     # CRC check of every block; exit code 3 on damage
```

The query language is in [`specs/query-language.md`](../../specs/query-language.md).

## 7. Hand it to your coding agent

Everything above is also available to Claude Code, Cursor, Claude Desktop and VS Code through the MCP server, which
finds logs **by service name** instead of by path. See [MCP setup](mcp.md) and
[Investigating an incident with an agent](investigate-with-an-agent.md).

## 8. Your own app

- **Python services:** `latticelog.open("logs/orders-api", service="orders-api")`, with a one-line structlog or
  `logging` integration. See the [Python SDK](../../sdks/python).
- **Rust, Node.js/TypeScript and PHP:** the [Rust](../../sdks/rust), [TypeScript](../../sdks/typescript) and
  [PHP](../../sdks/php) SDKs (local folders for Rust and Node.js; server shipping for all of them).
- **Laravel:** `composer require "latticelog/latticelog:^0.1@alpha"`, set `LATTICELOG_ENDPOINT` and `LATTICELOG_TOKEN`, then
  `LOG_CHANNEL=latticelog` (or `LOG_STACK=single,latticelog` to keep your current channels). PSR-3 and Monolog work
  without Laravel. See the [PHP SDK](../../sdks/php#laravel-11-12-and-13).
- Register the parent folder once (`latticelog roots add logs`) and the CLI, the web console (`llog ui`) and the MCP
  server find each service by name.
- **Old log files:** convert them on request; the originals are never touched. See
  [Migrating from text logs](migrating-from-text-logs.md).

Something did not work? [Troubleshooting](troubleshooting.md).
