# LatticeLog product requirements

LatticeLog captures structured logs, stores them in an open binary format and lets people and external agents
investigate incidents using deterministic queries and evidence. The project is free and [MIT-licensed](../../LICENSE).
Paid editions, hosted SaaS and billing are outside its scope. Local capture and investigation work without cloud
services or models in the engine.
Product telemetry is off by default and requires explicit opt-in and disclosure.

| area | requirement |
|---|---|
| Capture | SDKs preserve declared types, free text, exceptions, context and explicit correlation identifiers. Each SDK documents its capture cost, buffering, saturation and failure behaviour. |
| Persistence | Preserve the acknowledgement level actually reached. Make reported loss and gaps observable, including filtering, sampling, saturation, write failures and retention where applicable. Recover verified data from interrupted writes and surface corruption or missing data. |
| Fidelity and portability | Reconstruct supported structured values and observable order in the exchange format, and preserve raw line bytes and delimiters in byte-exact text import. Report losses in interoperability conversions. Keep the format public, verify frozen files with an independent reader and provide lossless export. |
| Investigation | Provide typed queries, stable event references, cursors, aggregates, query diagnostics and evidence with provenance and explicit coverage. Correlate by observed identifiers and relationships. Timestamps alone cannot establish causality. |
| Access | Enforce namespace and scope restrictions for event lookups, searches, exports and MCP. Apply redaction before persistence for fields declared secret and label untrusted log content in evidence. Report the limits of erasure across backups and replicas. |
| Deployment | Support local use and a central server with scoped ingest and read access, operational controls, verified backup, asynchronous replication and a web console. Use the deployment and operation guides for the guarantees of each mode. |

The [feature guide](../features.md) describes available surfaces, including the Rust CLI, local service, server and
the Python, Rust, TypeScript and PHP SDKs. The [documentation index](../README.md) links to the normative format,
durability, ingest, query, evidence and interoperability specifications. The [compatibility policy](../compatibility.md)
covers versioning and supported data.

The [roadmap](../../ROADMAP.md) links to the tracked work. See the [release checklist](../release/rc-checklist.md)
for release gates and [benchmarks](../benchmarks.md) for measurements and conditions.
