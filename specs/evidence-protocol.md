# Evidence protocol `latticelog.evidence.v1` (P12)

Versioned independently of the binary format and of the query API (P12-T20).
The native report builder lives in `tools/llog-scan-rust/src/server/reports.rs`.

Every document has: `format`, `kind` (`overview | error_groups | event | related_events | trace | context_pack | schema`),
`store_id`, `query {version, filter}`, `trust {untrusted_fields[], note, redaction_applied}`, `coverage`, and
kind-specific sections (`summary`, `groups`, `relations`, `timeline`, `event` + `provenance`, `events`).

`coverage`: `matched_events`, `returned_events`, `omitted_events`, `truncated`, `partial_results`, `partial_reason`,
`sampling` (`none` or `priority-tiers-v1`), `budget_bytes`, `timeline_bytes`, `approx_tokens_chars_div_4`,
`exhaustive` ("yes" only if nothing was omitted and the scan was complete). A consumer MUST NOT present a document
with `truncated=true` or `partial_results=true` as exhaustive.

Timeline entry: `ref` (stable; resolvable with `latticelog event` or MCP `get_event`), `t`, `dt_us` (microseconds
relative to the first matched event), `sev`, `event`, `svc`, `relation` (related_events only), `trace`, `span`, `op`,
`msg` (rendered template or text body), `body`, `attrs`, `exception {type, message, top_frames[], inner[]}`, `flags`.

## Context Pack selection `priority-tiers-v1`

Records are added in this order until the timeline budget (75 % of `budget_bytes`) is used:
1. ERROR/FATAL records, at most 3 per fingerprint (first, last, middle);
2. first and last record of the scope;
3. WARN records, at most 2 per fingerprint;
4. ±2 neighbours of each error that share its trace or operation;
5. evenly spaced samples; 6. everything else in order.

Output is ordered by (time, sequence). Selection is deterministic: same store + same request ⇒ byte-identical document.

## Context Pack v2 in MCP

MCP `get_context_pack` and `get_trace` set `context_version: "2"` and keep the
`latticelog.evidence.v1` envelope. The effective byte ceiling applies to the
entire serialized `structuredContent`. The compatibility copy in `content`
contributes separately to the response limit of the MCP server process.

- `budget_bytes` ranges from 2,000 to 262,144. `budget_tokens` ranges from
  500 to 65,536 and estimates tokens as `ceil(UTF-8 bytes / 4)`. The smaller
  of the byte ceiling and four times the token ceiling wins.
- `detail_level` defaults to `investigation`. `summary` returns totals and
  available groups. `investigation` adds the selected timeline and explicit
  relations. `evidence` adds guidance for resolving stable `evidence_ref` values
  with `get_event`. `max_events` and `max_groups` cap the selected rows
  and groups. `include_evidence` controls the added evidence reference fields.
- `structured_bytes` measures the delivered document. Coverage reports the
  candidate count, the exact matched count when the scan completed, and any
  truncation. Severity counts cover all matches when the census completes.
  Service and event distributions describe the candidate window.
- When that window reaches its limit, repeat the same request with
  `continuation_token` to inspect the next window. The token preserves each
  source's sequence watermark and the reference time for relative filters.
  Each page is a bounded selection. Per-page counts on resumed requests cover
  the sources that still have candidate windows. If the token exceeds the
  remaining budget or its size limit, coverage sets `continuation_omitted`.
  The MCP server process can reuse the completed counts of a token it issued
  while the source files through the watermark still match. Another process or
  changed files trigger a recount; the document is the same either way, so no
  state outside the token decides an answer.
- Explicit parent-operation edges are tagged `observed`, with their basis and
  references to the containing records. Multi-source merges retain source
  labels and deterministic ordering.

## Delivery without repetition (`get_evidence_delta`)

`get_evidence_delta` takes the arguments of `get_context_pack` (except `continuation_token`) plus `delivered_token` and
`total_budget_bytes` (2,000 to 8 MiB, default 262,144; set by the first call of a chain).

- The token is base64url JSON: `{version: 1, total, used, stores: {store_id: [[first_sequence, count], …]}}`. It is
  the only state: the server keeps none, and the token is not tied to a scope, so a chain may change its filter, time
  range or sources. It is not a security boundary: editing it only changes what its own holder receives. Tokens
  over 64 KiB or listing more than 1,000,000 events are refused.
- The selection is the context pack's, with the delivered events counted (`coverage.already_delivered`) but never put
  in the timeline again. Groups and relations may still point to them by `ref`. `coverage.not_yet_delivered` counts the
  candidates still to deliver.
- Each reply costs its serialized size, delivery section included; `delivery.used_bytes` never exceeds
  `total_budget_bytes`. A call's budget is the smaller of `budget_bytes` and what is left after room for the token.
  When nothing useful fits, the reply sets `coverage.total_budget_exhausted` and costs nothing.
- A chain covers the first 10,000 candidates of each scope (the context pack's window). Narrow the scope to go further.

## Query cost (`explain_query_cost`, `latticelog.cost.v1`)

Applies every pruning rule of a query (time and sequence ranges, block summaries, the segment id filter, the block
index) and counts what would be read, without opening a record block: `segments_to_open`, `blocks_to_read`,
`blocks_pruned` and `pruned_by`, `records_to_decode_at_most`, `bytes_to_read`, `index_bytes_read`. The query itself
reads exactly these blocks when it is not stopped early by its limit (`tests/evidence_delta.rs` compares both).

## Rare events (`get_rare_events`, kind `rare_events`)

A kind is the service with the event name, or, for an event without a name, the service with the normalized message
(numbers, quoted strings, long hex and UUIDs replaced, as in error groups). Each `timeline` row is the first occurrence
of a kind seen at most `max_count` times (1 to 1,000, default 3) in the scope, with `occurrences`. The `top` kinds (1 to
200, default 20) are the rarest, then the most severe, then the earliest; never ordered by what the text says. Rows are
then listed in time order. `summary` gives `events_scanned`, `distinct_kinds`, `rare_kinds` and
`kinds_untracked_events`: past 10,000 kinds, new kinds are counted there but not tracked, and `coverage.truncated` is
true. Rare is counted within the scope only: it says neither that a kind is new nor that it matters.

## Compact replies (`compact: true`)

Opt-in on `search_events`, `get_event`, `get_trace`, `get_related_events`, `get_error_groups`, `get_context_pack`,
`get_evidence_delta`, `get_rare_events` and `get_overview`; without it, replies are unchanged. A compact reply has
`compact: 1` and:

- when every reference in `timeline`, `events`, `groups`, `relations` and `anchor` shares one prefix
  (`llog://<store>/e/`), the prefix is written once as `ref_prefix` and each reference keeps its sequence (`"561"`).
  With several stores, references stay whole. The full reference is `ref_prefix` followed by the sequence; with one
  source selected, the sequence alone is accepted by `get_event` and `get_related_events`;
- when every row has the same `source`, it is written once, at the top;
- no `evidence_ref` (a copy of `ref`), `dt_us` (derived from `t`), `approx_tokens_chars_div_4`, `budget_bytes`,
  `requested_budget_bytes` (copies of other coverage fields), `token_estimator`, `budget_scope` or a null
  `budget_tokens`;
- `trust.untrusted_fields` lists only the declared paths that this reply has.

Context packs, traces and deltas compact their rows before choosing what fits the budget; `structured_bytes` is the
size of the compact reply.

## Guarantees

- All numbers are computed from data; there is no generated prose.
- Groupings are labeled as fingerprints, never as causes; relations are explicit only (trace, operation,
  parent/child operation, correlation). Temporal proximity is never reported as a relation.
- Log-originated text is listed in `trust.untrusted_fields`: messages, bodies, attributes and exceptions, and also
  event and service names, contexts, operation and correlation ids, and the summaries keyed by event or service.
  Markdown fences it with a fence longer than any backtick run it contains, so it cannot escape the code block. A
  fence keeps the format intact; it does not stop a model from following text inside it. The defence that holds is
  that the server is read-only and has no actions.
- Log text does not decide what is selected. Groups with equal counts are ordered by their last occurrence, not by
  fingerprint, so a message cannot be written to push another group out of the top ones or to take the budget of a
  context pack from another error. Strings longer than 4,096
  UTF-16 units end with `…[truncated N chars]`; the export keeps the exact text.
- `tests/injection.rs` checks these promises for every MCP read tool with a corpus of hostile text (overriding
  instructions, fake roles and tool calls, forged protocol lines and references, fence breaks, false diagnoses,
  terminal and Unicode tricks, long text).
- Redaction applies to every output (secret schema fields and sensitive keys), in addition to producer redaction.
- MCP v2 estimates tokens from UTF-8 bytes. Model-specific counts depend on the consumer's tokenizer.
