# Compatibility and versioning (P14-T10, P27)

## What is guaranteed

| surface | rule | how it is checked |
|---|---|---|
| `.llog` format | Current readers support v0.1 through v0.4, including stores written by .NET. Older readers can skip optional fields or fall back to a sequential scan. They must refuse segments with an unknown required feature, such as v0.4 compact ingest contexts. | [Golden files](../tests/GoldenFiles) checked by the [Rust scanner](../tools/llog-scan-rust/tests/golden.rs) and [independent Python reader](../tools/pyllog). |
| `latticelog.jsonl` v1 exchange | Stable output; optional fields may be added, the meaning of an existing one never changes | CLI import/export round trips (`tools/llog-scan-rust/tests/native_local.rs`) and the typed-value comparisons in `tests/sdk/interop.py` |
| Ingest protocol v1 | `body_encoding` 1 (JSONL) is always accepted; new encodings are negotiated (415 → the client falls back to an accepted one) | `tests/sdk/interop.py`: every SDK ships to a real `latticelog-server` |
| HTTP API v1 (`/v1/...`) | Added fields are compatible; removing or changing one requires `/v2`. `error` codes are stable. | `tests/sdk/interop.py` and the container smoke test (`deploy/smoke-test.sh`) |
| Cursors | Opaque. Server cursors expire (1 h) and are signed; CLI cursors are bound to the store and the query. No client should interpret them. | CLI cursor reuse with another query is refused (`tools/llog-scan-rust/tests/native_local.rs`) |

## Upgrade and rollback

- Each namespace lives in `data/ns/<namespace>`. A store created by the original collector can be migrated by moving it to `data/ns/default`.
- Check the [format requirements](../specs/llog-format-v0.md#14-changes-from-03-to-04) and [upgrade instructions](deploy/upgrade.md)
  before rolling back. A v0.3 reader cannot open a segment that uses compact ingest contexts. Keep a verified pre-upgrade backup.

## Deprecation policy

1. Anything to be removed is flagged in the CHANGELOG and the documentation at least **one minor version earlier**.
2. Meanwhile the previous version keeps working: readers, encodings and `/v1` coexist.
3. A newer reader can read persistent data written by earlier minors of the same major. A new major ships a migration tool.
