# Query language v1 (P11-T02)

Filter expressions only: no functions, no code execution, bounded length (8 KiB), nesting (64) and IN lists (1024).

```
expr      := or
or        := and ("OR" and)*
and       := unary ("AND" unary)*
unary     := "NOT" unary | "(" expr ")" | "EXISTS" "(" field ")" | "TRUE" | predicate
predicate := field op literal | field "IN" "(" literal ("," literal)* ")" | field ("CONTAINS"|"~") literal
           | field "STARTSWITH" literal | field "IS" ["NOT"] "NULL"
op        := "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">="
literal   := 'single quoted' | "double quoted" | number | true | false | null | bare word (ERROR, hex ids, ...)
field     := builtin | ctx.<name> | attr.<name> | attributes.<name> | `quoted name` | <attribute name>
```

Builtins: `time` (RFC 3339 literal or Unix ns), `level|severity` (TRACE..FATAL, sub-levels, or 0..24), `event`,
`event_id`, `service`, `trace_id`, `span_id`, `operation_id`, `parent_operation_id`, `correlation_id`, `body|message`,
`seq`, `exception.type`, `exception.message`, `text` (body, event name, string attributes and exception text).

Semantics: typed comparison (numbers numerically across int/uint/double/decimal, strings ordinally, uuid and
timestamps parsed). A **missing field makes every comparison false, including `!=`**; use `EXISTS` / `IS NULL`.
`CONTAINS` and `STARTSWITH` are case-insensitive ordinal. Text search scans decoded candidates (no inverted index yet).

Execution: before any block is decoded, time and `seq` ranges skip blocks in every segment. In sealed segments, level,
event and service skip blocks of format 0.3 (block summaries, `llog-format-v0.md` §7.4); trace, operation and correlation
ids skip whole segments (footer filter, §7.2) and, like exception types and attributes, single blocks when the segment
has a block index (`block-index-v1.md`). `--explain` lists the index each condition uses and `stats.pruned_by` counts
the blocks each one skipped. The full predicate is always re-evaluated on decoded records, so indexes never change
results (compared with exhaustive scans in `tools/llog-scan-rust/tests/block_index.rs`).

Consistency (P11-T17): a query sees sealed segments plus the complete blocks of the active segment at scan time
(`includes_unsealed_segments=true`). Pagination cursors encode (version, store, query hash, last sequence, order) and
are stable under compaction because sequences never change. Limits: `limit ≤ 10000`, scan limit, timeout and
cancellation; hitting one sets `partial_results` with a reason. `stats` by event or severity without a filter
or a time range is answered from footer counters without decoding blocks (`from_index_only`); other aggregations scan.
