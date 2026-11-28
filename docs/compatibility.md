# Compatibility and versioning (P14-T10, P27)

## What is guaranteed

| surface | rule | how it is checked |
|---|---|---|
| `.llog` format | A reader reads the current minor version and **every earlier minor of the same major** (today 0.1, 0.2 and 0.3). A new minor only adds optional elements: an older reader ignores them or reads the segment sequentially, and never returns wrong data. | frozen test files `tests/GoldenFiles/v0.1`, `v0.2` and `v0.3`, read by the native engine (`tools/llog-scan-rust/tests/golden.rs`) and by the independent Python reader on every test-suite and CI run |
| `latticelog.jsonl` v1 exchange | Stable output; optional fields may be added, the meaning of an existing one never changes | CLI import/export round trips (`tools/llog-scan-rust/tests/native_local.rs`) and the typed-value comparisons in `tests/sdk/interop.py` |
| Ingest protocol v1 | `body_encoding` 1 (JSONL) is always accepted; new encodings are negotiated (415 → the client falls back to an accepted one) | `tests/sdk/interop.py`: every SDK ships to a real `latticelog-server` |
| HTTP API v1 (`/v1/...`) | Added fields are compatible; removing or changing one requires `/v2`. `error` codes are stable. | `tests/sdk/interop.py` and the container smoke test (`deploy/smoke-test.sh`) |
| Cursors | Opaque. Server cursors expire (1 h) and are signed; CLI cursors are bound to the store and the query. No client should interpret them. | CLI cursor reuse with another query is refused (`tools/llog-scan-rust/tests/native_local.rs`) |

## User-facing changes in this cycle (not released yet)

- `latticelog-collector` becomes `latticelog-server`. Each namespace's store lives in `data/ns/<namespace>`. A store
  created by the P16 collector is migrated by moving it to `data/ns/default`; the collector was never released.
- The "friendly" JSON adds `observed_time` when present.
- New v1 API surfaces (additive, compatible): `/v1/admin/*`, `/metrics`, `/ui`. Stores of a replicated namespace keep
  `upstream` in `INGEST-CHECKPOINT.json` (an optional field; earlier versions ignore it).

## Deprecation policy

1. Anything to be removed is flagged in the CHANGELOG and the documentation at least **one minor version earlier**.
2. Meanwhile the previous version keeps working: readers, encodings and `/v1` coexist.
3. Persistent data formats (`.llog`, MANIFEST, STORE.json) are **never** made unreadable within the same major
   version. A new major ships a migration tool.
