# Research references (P02, master plan §10)

Review status: every entry below was checked against its source on 2026-11-30; the details, with what each one means
for LatticeLog, are in [`next-generation/papers/publications.md`](next-generation/papers/publications.md) §1. None has
been reproduced here, and no result from them is a LatticeLog target.

| # | work | year | relevant idea | reproduced | notes |
|---|---|---|---|---|---|
| 1 | NanoLog (USENIX ATC) | 2018 | move formatting to compile time / post-processing | no | code is ISC-licensed |
| 2 | CLP (OSDI) | 2021 | lossless compression with search over compressed logs | no | Apache-2.0 code |
| 3 | μSlope (OSDI) | 2024 | compression of semi-structured logs | no | its `clp-s` implementation does not keep event order |
| 4 | LogCrisp (USENIX ATC) | 2025 | aggregation over compressed logs, two-phase pattern extraction | no | no code found |
| 5 | Tracezip (ISSTA) | 2025 | span redundancy | no | targets transmission to a backend, not storage |
| 6 | LogPrism (arXiv 2601.17482) | 2026 | structure/variable correlation | no | preprint; its numbers changed between v1 and v2; no licence |
| 7 | OpenTelemetry Logs Data Model | — | semantic model | applied | stable; `specs/otel-mapping.md` |
| 8 | OTel semantic conventions for events | — | names/attributes | partially | still "Development", not stable; `exception.*`, `service.*` |
| 9–10 | Model Context Protocol 2026-07-28 / tools | 2026 | tool interface | not yet | final and breaking (no sessions, no `initialize`); the adapter serves it next to 2025-11-25 and earlier (MCP-01) |

Loghub-2.0 is used from its Zenodo record (CC-BY-4.0); the licence in its GitHub repositories says research or academic
use only, so no sample from GitHub is redistributed here.

Before claiming originality or drafting patents: a full literature review (R15).
