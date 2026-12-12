# Server API v1 (P17)

`latticelog-server` ([Rust server implementation](../tools/llog-scan-rust/src/server)). Ingestion is specified in
`specs/ingest-protocol.md`; this document covers namespaces, tokens and the read API. All responses are JSON unless
stated; errors are `{"error": "<code>", "message": "…"}`.

## 1. Namespaces

A namespace is `tenant[/project[/environment]]`; each segment matches `[a-z0-9][a-z0-9._-]{0,62}`. Each namespace is
an independent store at `<data>/ns/<tenant~project~env>`:
- **Separate data:** sequence numbers, dedup state, indexes and segments.
- **One namespace per query:** a query never reads two namespaces.
- **Creation:** a namespace exists after its first accepted batch, or once created with `POST /v1/admin/namespaces`
  (required when the setting `require_explicit_namespaces` is on). Reading one with no data gives 404
  `namespace_not_found`.
- **Selecting it:**
  - Ingestion uses the header `LatticeLog-Namespace`, or the token's first namespace.
  - Reads use the query parameter `ns`, or the token's first namespace.

## 2. Tokens and scopes

`tokens.json` stores only SHA-256 hashes (`latticelog-server hash-token <secret>`). The server re-reads it when it
changes, so tokens rotate without a restart. Tokens can also be issued, rotated, given an expiry and revoked through
the API (§5a); those live in `control.json`, also as hashes, and both kinds work side by side.

```json
{"tokens":[
  {"id":"orders-api","sha256":"…","scopes":["ingest"],"namespaces":["acme/prod"],"records_per_second":5000},
  {"id":"sre","sha256":"…","scopes":["read"],"namespaces":["acme/prod","acme/staging"]},
  {"id":"ops","sha256":"…","scopes":["read","admin"],"namespaces":["*"]}]}
```

| scope | allows |
|---|---|
| `ingest` | `POST /v1/ingest` into its namespaces (optionally restricted to `producers`, rate limited by `records_per_second`) |
| `read` | every `GET` below on its namespaces |
| `admin` | the `/v1/admin/*` routes on its namespaces, per-namespace details in `/v1/health` |

Defaults: scopes `["ingest"]`, namespaces `["default"]`. Missing or unknown token → 401. A token without the scope →
403 `forbidden_scope`. A namespace the token does not have → 403 `forbidden_namespace`.

The tokens file is optional (`--tokens`, `LATTICELOG_TOKENS` or `tokens` in `server.toml`): a server set up by
`latticelog-server init` or by the first-run setup below uses managed tokens only.

### 2a. First-run setup (no token)

A server with no usable admin token (none in the tokens file, none managed that is not revoked or expired) is
*unconfigured*. It writes a one-time code to `setup-code` in its data folder (owner-only on Unix, one hour) and logs
where it is, never the code. `latticelog-server setup-code [--new]` prints it.

| route | body | answer |
|---|---|---|
| `GET /v1/setup` | — | `{"required": bool, "code_expires": time or null}` |
| `POST /v1/setup` | `{"code": "…", "description": "…"?}` | 200 `{"id","token","note"}`: a managed token with scopes `admin`, `ingest`, `read` on `*`, shown once; the code is deleted |

Errors: 401 `invalid_setup_code` (counts towards the per-address brake on failed authentications; the tenth wrong
code deletes the code), 410 `setup_code_expired` (no valid code: run `setup-code --new`), 409 `setup_complete` (an
admin token exists). Letters are compared without case, spaces or dashes. The action is audited as `setup.complete`.

## 3. Read endpoints

Common parameters:
- `ns`: the namespace;
- `where`: the query language (`specs/query-language.md`);
- `since` / `until`: RFC 3339, or a relative duration such as `15m`, `2h` or `7d`;
- `limit`: default 100, maximum `MaxPageSize`, which is 1000 by default;
- `order`: `asc` or `desc`;
- `cursor`: a signed cursor;
- `timeout_ms`: default 10 s, maximum 60 s.

| endpoint | answer |
|---|---|
| `GET /v1/namespaces` | namespaces with data that the token can read |
| `GET /v1/search` | `latticelog.query.v1`: `coverage` (returned, truncated, partial_results, partial_reason, includes_unsealed_segments, next_cursor), `stats` (records decoded, blocks scanned and pruned, `pruned_by` per index, bytes read and decompressed, block index bytes, `segments_without_block_index`), `events` (secrets redacted unless `redact=false`; `explain=true` adds the plan and, per condition, the index that can serve it) |
| `GET /v1/events/{seq or llog-ref}` | evidence for one event (404 `event_not_found`) |
| `GET /v1/events/{ref}/related` | explicitly related events (same trace, operation or correlation) |
| `GET /v1/traces/{trace_id}` | trace timeline (`budget_bytes`) |
| `GET /v1/stats` | `latticelog.stats.v1`: counts `by=event|level|service|time|<field>`, `bucket=5m`, `top`; `from_index_only` is true when footers answered without decoding blocks (`event` and `level` with no filter or time range) |
| `GET /v1/overview`, `/v1/error-groups`, `/v1/context`, `/v1/schema` | evidence documents `latticelog.evidence.v1` (`budget_bytes` for context packs); headers `LatticeLog-Truncated`, `LatticeLog-Partial` |
| `GET /v1/export` | one lossless page of `latticelog.jsonl` (≤ 10,000 records), with headers `LatticeLog-Next-Cursor` (signed), `LatticeLog-Truncated`, `LatticeLog-Partial` and `LatticeLog-Records` |
| `GET /v1/catalog` | `latticelog.catalog.v1`: segments (sealed or active, records, sequence and time ranges, services, bytes) and manifest problems |
| `GET /v1/health` | `ok`/`failed` plus the number of open namespaces; with an `admin` token, also per-namespace store id, last sequence, producers, batches, flushes and queue depth |

## 4. Semantics

- **Cursors (P17-T07).** `c1.<expiry>.<engine cursor>.<HMAC-SHA256>`. The key lives in `<data>/server.key` (32
  random bytes, created at first start). The MAC covers the namespace, the token id, the expiry and the engine cursor.
  A tampered cursor, an expired one (`CursorTtl`, default 1 h) or one used by another token or namespace → 400
  `invalid_request`.
- **Snapshots (P17-T09).** A request opens the store once. The segment list it reads is fixed at that moment. Records
  written later are not mixed in, except into the active segment, which is read up to its last complete block
  (`includes_unsealed_segments`). Pages of the same cursor follow sequence order, so they never repeat or skip
  records that existed when the first page was read. Compaction (offline today) retires segments through the manifest
  and never rewrites a segment in place.
- **Recent and old data together (P17-T10).** One planner reads sealed segments (pruned by their footer indexes) and
  the active segment.
- **Timestamps (P17-T11).** `time` is the event time chosen by the producer. `observed_time` is when the collector
  received the record, unless the producer had already set it. Queries filter on `time`.
- **Limits (P17-T06/T08).**
  - Concurrency: `MaxConcurrentQueries` (default half the CPUs, at least 2; otherwise 503 `overloaded` after
    `QueueWait`) and `PerTokenConcurrentQueries` (default 4; otherwise 429 `too_many_queries`).
  - Per request: `MaxScannedRecords` (default 20 M). Past it the answer is returned with `partial_results=true`.
  - Separation: reads take a snapshot under a separate concurrency limit. Ingestion serializes writes within a
    namespace. Both workloads compete for CPU and storage.
- **Errors.**
  - 400: `invalid_query`, `invalid_request`, `invalid_namespace`;
  - 404: `namespace_not_found`, `event_not_found`;
  - 503: `query_timeout`;
  - 500: `internal_error` (reported through `ServerOptions.Diagnostics`; the stack trace is never sent to the client).

## 5. Administration (scope `admin`, P17-T12, P18, P24)

Every admin call takes `ns=<namespace>`, runs **while the server keeps ingesting and answering reads**, and is
written to the audit log. Requests are serialized per namespace (one admin operation at a time).

| endpoint | parameters | effect |
|---|---|---|
| `POST /v1/admin/retention` | `max_age` (`30d`, `12h`…) and/or `max_mb`; `dry_run=true` | deletes whole **sealed** segments, oldest first, entirely older than the cutoff / until under the size. The deletion is journaled (`segment_deleted`) before the file goes. Never touches the active segment. |
| `POST /v1/admin/compact` | `policy=fast\|balanced\|compact` | rewrites sealed segments into fewer, larger ones, and a single segment of small blocks once, merging blocks of up to 4,096 records; every record is compared with its source before the originals go; sequences and references stay valid. 409 `compaction_refused` when there is nothing to do or no space. Audited as `namespace.compact`. |
| `POST /v1/admin/verify` | — | full read of the namespace; returns records and issues. Uses a query slot (503 `overloaded` when none). |
| `POST /v1/admin/erase` | `where=<filter>` (required, must not match everything); `dry_run=true` | privacy erasure (P18-T12): rewrites every segment that holds a match without those records; the active segment is sealed first. The rewritten files contain no trace of the erased values. Resends of the erased batches are answered as duplicates, so they do not come back. An erasure (not a dry run) is audited as `namespace.erase` with its filter and the number of records. |
| `POST /v1/admin/backup` | — | hot backup into the server's configured backup directory (`--backup-dir`; the client never names a path): sealed segments as they are, the active one up to its last complete block, verified by reading it back. Sealed segments already in the previous backup of the same store are hard-linked instead of copied (`reused_bytes`), and `BACKUP.json` lists every file with its SHA-256. 409 `backup_not_configured` without a directory. |

Erasure and backups: an erase does not reach backups taken before it, nor the producers' local spools, nor a replica
(the replica must receive the same call). This is documented in `docs/operations/runbook.md` §Privacidad.

## 5a. Control plane (0.4: namespaces, managed tokens, jobs, backups)

The server keeps its administrative state in `data/control.json` (`latticelog.control.v1`): namespace configuration,
managed tokens (SHA-256 only), settings and scheduled jobs. Every change is written to `control.json.tmp`, flushed and
renamed, so a crash leaves the old or the new state. A damaged `control.json` stops the server from starting rather
than being replaced with an empty one. Nothing here is required: a server without `control.json` behaves as before.

**Delegation rule.** An administrator never grants or reaches more than it has: a token restricted to some namespaces
only sees, creates and changes namespaces, tokens, jobs and audit entries inside them; it cannot grant scopes,
producers, a higher or unlimited rate, or a later expiry than its own. Server-wide settings, file tokens and
replication status are for administrators of `*` only.

| endpoint | body / parameters | effect |
|---|---|---|
| `GET /v1/whoami` | any valid token | its id, scopes, namespaces, expiry, and which features this server has |
| `GET /v1/admin/overview` | — | health, ingest rate (last minute), namespaces, disk, replication, alerts, latest job runs; see *Console measurements* below |
| `GET /v1/admin/namespaces` | — | every reachable namespace with state, configuration and usage (records, bytes, segments, producers, quota use) |
| `POST /v1/admin/namespaces` | `{name, description?, labels?, quota?, retention?, legal_hold?}` | creates a namespace (adopts an existing store with that name) |
| `GET`/`PATCH /v1/admin/namespace?ns=` | `{description?, labels?, quota?: {max_mb?, records_per_second?}, retention?: {max_age?, max_mb?, archive?}, clear_retention?, legal_hold?, legal_hold_reason?}` | reads / changes one namespace. Only `*` administrators may raise or remove a quota or lift a legal hold (403 `forbidden`); others may only tighten. Turning the hold on records `legal_hold_since` (time), `legal_hold_by` (token id) and `legal_hold_reason` (≤ 500 characters, only with `legal_hold: true`, else 400); setting it again only replaces the reason; lifting it clears the three (null in the answer, absent from `control.json`). The audit entry's detail includes `legal_hold_reason`. GET adds `producers`: up to 500 `{producer, through, last_seen, batches, records}`, most recently seen first (`through` is the last producer sequence, kept with the data; `last_seen`, `batches` and `records` count since the process started and are null for a producer not seen since), and `compression`: `{raw_bytes, stored_bytes, blocks_sampled, blocks, ratio}` from the headers of up to 512 record blocks spread over the namespace (`ratio` = raw / stored, null without blocks) |
| `POST /v1/admin/namespace/disable`, `/enable` | `ns` | a disabled namespace refuses ingestion (403 `namespace_disabled`); reads keep working |
| `POST /v1/admin/namespace/delete` | `ns`, `confirm=<ns>` | 428 without the confirmation; 409 `legal_hold`. Closes the store and moves it to `data/trash/`; ingestion answers 410 `namespace_deleted` |
| `POST /v1/admin/namespace/recover` | `ns` | moves it back from the trash |
| `POST /v1/admin/namespace/purge` | `ns`, `confirm=<ns>` | removes a deleted namespace for good (also the `purge_trash` job after `trash_days`). On a primary, 409 `replica_behind` until the replica has applied the deletion |
| `POST /v1/admin/namespace/restore` | `ns`, `backup`, `from` (default `ns`), `confirm=<ns>`, `source` (`local` \| `remote`) | verifies a backup and restores it as `ns`, which must not exist; `source=remote` downloads it first (every SHA-256 checked, no object larger than its manifest says; a mismatch is 502 and creates nothing). 409 `plaintext_backup` for an unencrypted backup on a server with a key unless `allow_plaintext=true`; a backup whose manifest names another namespace than `from` is refused |
| `GET`/`POST /v1/admin/tokens` | `{scopes, namespaces, producers?, records_per_second?, expires_in?, description?}` | lists / issues a managed token. The secret (`llog_…`) is in the creation response only. The list is `{tokens, last_used_since}`; every token (managed and file) has `last_used`: its last successful authentication in this process, to the minute (rewritten at most once a minute), or null. `last_used_since` is when the process started: the value is in memory only |
| `POST /v1/admin/tokens/{id}/revoke` | — | the token stops working at once (409 for tokens of the tokens file) |
| `POST /v1/admin/tokens/{id}/rotate` | `{grace?: "1h"}` | issues a new secret with the same rights; the old one stops now or after `grace` |
| `GET`/`PUT /v1/admin/settings` | `{require_explicit_namespaces, default_retention, min_free_mb, trash_days, max_concurrent_jobs}` | server-wide settings (`*` administrators) |
| `GET`/`PUT /v1/admin/server-config` | `{values: {backup_dir, archive_dir, remote_backup, tier_storage, tier_cache_mb, s3_endpoint, s3_region, s3_path_style, replicate_to, replica, replicated_ack_timeout}, secrets?: {s3_access_key?, s3_secret_key?, s3_session_token?, replica_token?: "value" \| null}}` | the start-up configuration in `server.toml` (`*` administrators; ADR-0018). GET: `{file, file_error, values, running, overridden, pending, restart_required, secrets: {name: {set, source, started_with}}, secret_store, restart: {supported, supervisor, hint}}`; secret values are never returned. PUT replaces the managed keys (`null` = not set, other keys of the file are kept), validates them as the next start would (400 with `field`), stores secrets (`null` removes one; 409 `secret_from_environment` for one the environment gives), writes the file atomically keeping `server.toml.previous`, audits `server.config.update`, and answers like GET. 409 `config_unreadable` when the file does not parse |
| `POST /v1/admin/server-config/restart` | — | 202: the server stops cleanly and exits with code 75 for its service manager (Windows service, systemd, or `LATTICELOG_SUPERVISED=1`); audited `server.restart`. 409 `restart_unsupported` without one |
| `GET /v1/admin/audit` | `limit` (default 200, max 2000), `kind` (`action` \| `request`), `action` (exact, or a prefix ending with `.` such as `token.`), `actor`, `namespace`, `since`, `until`, `before` (RFC 3339) | newest audit entries first, filtered while the files are read (only the daily files in the range). `before` returns entries strictly older than that time; the answer's `next_before` is the time of its last entry when `limit` entries were returned (more may exist), else null. Without filters a line whose CRC does not match is returned as `{"tampered": true}`; with any filter it is left out and counted in `tampered`. A restricted administrator only sees actions on its namespaces (no requests). 400 for an unknown `kind` or a time that is not RFC 3339 |
| `GET`/`POST /v1/admin/jobs` | `{kind, namespace ("*" = all in the creator's scope), every? \| cron?, enabled?, max_retries?, options?}` | lists / creates scheduled jobs (`retention`, `verify`, `backup` (`keep`; not applied under legal hold: `pruning_skipped: "legal_hold"`), `verify_backups`, `restore_test`, `compact` (`policy`, `target_mb`), `purge_trash`). A job runs with its creator's rights; once a managed creator is revoked or expired (following rotations) its runs fail with `creator_revoked`. Runs of deleted jobs are listed to `*` administrators only |
| `PATCH`/`DELETE /v1/admin/jobs/{id}` | `{enabled?, every?, cron?, manual?, max_retries?, options?}` | changes / removes a job (409 while it runs). `manual: true` removes the schedule: the job then runs only with `/run` (`next_due` null); 400 together with `every` or `cron` |
| `POST /v1/admin/jobs/{id}/run`, `/cancel` | — | runs now; cancel stops a running job before its next namespace, or drops a pending retry |
| `GET /v1/admin/runs` | `job`, `limit` (default 100, max 1000), `before` (RFC 3339) | run history (`ops/runs.jsonl`), newest first: started, succeeded, failed, cancelled, interrupted. `{runs, next_before}`: `before` returns entries strictly older than that time; `next_before` is the time of the last entry when older entries exist, else null |
| `GET /v1/admin/alerts/history` | `limit` (default 100, max 1000), `before` (RFC 3339) | `{entries, next_before}`, newest first. Events: `raised` (with `level` and `message`), `cleared`, `acknowledged`, `unacknowledged`, `silenced`, `unsilenced`, `silence_expired`; each with `time`, `id` (alert id, or the silence's matcher) and `by` (token id) for the actions of an administrator. Kept in `data/ops/alerts.jsonl` (the newest 5,000 entries are kept when the file passes 10,000); in memory only without a persistent control plane. A restricted administrator sees entries of alerts on its namespaces and its own actions |
| `POST /v1/admin/alerts/ack` | `{id, note?}` (note ≤ 500 characters) | acknowledges an alert raised now (404 `alert_not_found` otherwise, or when the token cannot see it). It stays in `overview.alerts` with `acknowledged: {by, at, note}`; the acknowledgement is dropped when the alert clears. Audited as `alert.acknowledge` |
| `POST /v1/admin/alerts/unack` | `{id}` | removes the acknowledgement (404 `ack_not_found`). Audited as `alert.unacknowledge` |
| `POST /v1/admin/alerts/silences` | `{matcher, for, reason}` | `matcher` is an alert id (`kind:target`) or a kind alone (every alert of that kind); `for` a duration from `1m` to `30d`; `reason` required (≤ 500 characters). A kind alone, or an alert that is not about a namespace, needs a `*` administrator; others may silence alerts of their namespaces only (403). At most 200 active silences (409 `too_many_silences`). Matching alerts stay in `overview.alerts` with `silenced: {id, until, reason, by}`. The answer is the silence `{id, matcher, until, reason, by, at}`. Audited as `alert.silence` |
| `POST /v1/admin/alerts/silences/{id}/remove` | — | ends a silence now (404 `silence_not_found`). Audited as `alert.unsilence`; an expired silence is removed by the server and recorded as `silence_expired` |
| `GET /v1/admin/schedule/preview` | `cron` (five fields, UTC) or `every` (duration); `count` (1–20, default 5); `from` (RFC 3339, default now) | `{valid: true, timezone: "UTC", next: [RFC 3339…], normalized}` computed with the scheduler's own parser and next-run code (each time from the previous one; fewer than `count` when a cron stops matching within five years). 400 `invalid_schedule` with a message for an invalid or missing schedule; 400 `invalid_request` for `count` or `from` |
| `GET /v1/admin/metrics/history` | `range` = `5m` \| `1h` (default) \| `24h` \| `7d`; `*` administrators (else 403 `global_admin_required`) | `{range, step_seconds, collecting_since, points}`. Points `{t, records_per_second, accepted, rejected, hot_bytes, disk_free, failed_namespaces, cpu_percent, memory_bytes}`, oldest first: 10 s steps for `5m`/`1h`, 5 min steps for `24h`/`7d`. Rates and deltas cover the step ending at `t` (`rejected` sums every reason of `ingest.rejected`); the others are read at `t`. Kept in memory: at most 360 + 2,016 points. Without a persistent control plane: `{points: [], collecting_since: null, reason: "scheduler_off"}` |
| `POST /v1/admin/remote/check` | `*` administrators (403 `global_admin_required`); 409 `remote_not_configured` without `--remote-backup` | writes, reads back and deletes a probe object, as `latticelog-server remote check`: `{ok, target, location, checked_at, error}` (200 also when the check fails: `ok: false`, `error` without credentials). Audited as `remote.check`; allowed on a replica |
| `GET /v1/admin/backups` | `ns` | backups of a namespace with their manifests (`key_id` when encrypted), `local` and `remote` (null without a remote target, or when the remote copy cannot be listed) per backup, the `remote` target, and `remote_error` when the remote copy could not be listed (the local backups are still returned) |
| `POST /v1/admin/backups/verify` | `ns`, `backup`, `source`, `deep` | `source=remote` checks the remote copy: every object exists with its size, and with `deep=true` every object is downloaded and its SHA-256 compared (`issues` lists what differs). Otherwise checks sizes, SHA-256 of every segment against `BACKUP.json`, readability and record count; for an encrypted backup also `encrypted`, `key_id` and `contents_checked` (false when the server lacks that key: only sizes and hashes were checked) |

**Encrypted backups and archives** (cargo feature `encryption`, server option `--encryption-key-file` /
`LATTICELOG_ENCRYPTION_KEY_FILE`; ADR-0015). Every backup file except `BACKUP.json` is written as `<name>.enc`
(XChaCha20-Poly1305 in STREAM, 64 KiB chunks), and `BACKUP.json` gains `encryption: {algorithm, key_id}` and, per
segment, `plain_bytes`, `plain_sha256` and `footer_crc`. Archived segments and the archive's `STORE.json` are
encrypted the same way, and their `ARCHIVE.jsonl` lines carry `key_id` and `plain_sha256`. An encrypted backup also
holds `BACKUP.json.enc`, its manifest encrypted with the same key; verify with the key requires it to match
`BACKUP.json` (`manifest_authenticated`). Restoring an encrypted backup without its key is refused with 409
`encryption_key_missing`. `whoami.features.encrypted_backups` and
`overview.storage.encryption` (`backups_and_archives`, `key_id`, `keys`, `live_data: false`) report the state. Live
data is not encrypted.

**Remote copies on S3-compatible storage** (server option `--remote-backup s3://bucket/prefix` /
`LATTICELOG_REMOTE_BACKUP`, requires `--backup-dir`; ADR-0016). After a backup is complete and verified locally, every
local backup of the namespace that is not complete remotely is uploaded, then `keep` is applied to the remote copies
and unreferenced objects older than the grace period are deleted; the result gains `remote: {target, uploaded,
uploaded_bytes, reused_bytes, remote_backups, pruned, swept_objects}`. If the upload fails the backup request answers
502 `remote_backup_failed` with `local_backup` (the local backup is complete) and the next backup uploads it.
Layout under the prefix, per namespace (`/` → `~`): `objects/<sha256>` (file contents, stored once),
`backups/<name>/FILES.json` (path, size, SHA-256 per file) and `backups/<name>/BACKUP.json`, written last: a backup
without it is incomplete and neither listed nor restored. Retention archives are uploaded to `archive/…`; a segment
counts as archived only when its upload succeeded. Job options: `restore_test` `source: "remote"` (downloads the
newest remote backup; `restore_seconds` includes the download), `verify_backups` `deep: true` (also checks remote
copies, which it always lists). `whoami.features.remote_backups` and `overview.storage.remote` (`target`, `location`,
`sweep_grace_seconds`) report the target to `*` administrators (others see neither the target nor `key_id`). Paths
in `FILES.json` are limited to `[A-Za-z0-9._-]` segments. Configuration comes from the environment: `LATTICELOG_S3_ENDPOINT` (any
S3-compatible endpoint; path-style addressing), `LATTICELOG_S3_REGION`/`AWS_REGION`, `LATTICELOG_S3_PATH_STYLE`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `LATTICELOG_S3_SWEEP_GRACE` (default `24h`).
Requests are signed with AWS Signature Version 4, with the SHA-256 of each payload; credentials never appear in
responses, errors or the audit log.

**High availability: one primary, one replica** (server options `--replicate-to`, `--replica` /
`LATTICELOG_REPLICA=1`, `--replicated-ack-timeout`; ADR-0017, `docs/operations/replication.md`).

- `data/ha.json` (`latticelog.ha.v1`, written atomically) holds:
  - `role`: `standalone`, `primary`, `replica` or `fenced`;
  - `epoch`, `applied_revision`, `promoted_at`, `fenced_at` and `fenced_by_epoch`.
- Replication requests (ingest and control) carry `LatticeLog-Epoch` and need a token with the scope `replicate`.
  - That scope is accepted in the tokens file only, and a managed token can never carry it.
  - The token must cover every namespace (`*`) when the header is present; the token is checked before the epoch is
    looked at, so an unauthenticated request never moves it.
  - Epochs are at most 2^53 (400 `invalid_epoch` above it); a promotion that would pass it is refused.
  - A server answers an older epoch with 409 `stale_epoch` and adopts a newer one.
- A replica answers producers with 409 `not_primary`. It answers admin changes with 409 `not_primary` too, except
  `ha/…`, `backups/verify`, `verify`, `erase`, `retention` and `compact`, which act on its own copy.
- A fenced server answers both with 409 `fenced`, with `fenced_by_epoch`.
- `control.json` gains a `revision` counter.

| endpoint | body / parameters | effect |
|---|---|---|
| `GET /v1/ha/status` | `replicate` or admin token | `role`, `epoch`, `applied_revision`, `promoted_at`, `fenced_at`, `fenced_by_epoch` |
| `POST /v1/ha/control` | `replicate` token (tokens file, `*`); `{epoch, revision, state}` | the primary's control plane; a replica applies it (namespace deletion, recovery and purge in its own copy, including a namespace deleted and purged between two pushes) and answers `{applied, epoch, revision}`. One apply runs at a time; if some namespace could not be changed it answers 409 `control_partially_applied` and keeps its revision, so the next push retries |
| `GET /v1/admin/ha` | `*` administrators | the status above plus `replication` (per namespace), `control` (last push: revision, time, error) and `replicated_ack_timeout_seconds` |
| `POST /v1/admin/ha/promote` | `confirm=promote` (428 without it); `*` administrators | a replica becomes the primary with the next epoch (409 `not_replica` otherwise); audited as `ha.promote`. With a witness the promotion goes through it: 409 `lease_held` (with `remaining_ms`) while the primary's lease runs, 503 `witness_unavailable` |
| `POST /v1/ha/lease` | witness only (`--witness-server`); `replicate` token for `*`; `{node, epoch, ttl_ms (100-600000), takeover}` | `{granted: true, epoch, ttl_ms}`, or `{granted: false, reason: "held", epoch, holder, remaining_ms}`, or `{granted: false, reason: "stale_epoch", epoch, holder}`. A takeover is granted only from an earlier holder whose lease ran out; the grant is on disk before the answer. 404 `not_witness` on other servers |
| `GET /v1/ha/witness` | `replicate` or admin token; witness only | `epoch`, `holder`, `granted_at`, `lease_remaining_ms` |

With `--witness`, a primary without a valid lease refuses ingestion and administrative changes with
`503 lease_lost` (`Retry-After: 1`), also after writing a batch whose lease ran out meanwhile (the batch is not
acknowledged). `GET /v1/admin/ha` then adds `lease` (`witness`, `ttl_ms`, `automatic_failover`, `held`,
`valid_for_ms`, `last_renewal`, `last_error`, `automatic_promotions`), `node` and `promoted_by`
(`manual` or `automatic`), and on a witness `witness`.

Security, keys and storage tiers (an admin token for the namespace unless noted):

| endpoint | parameters | result |
|---|---|---|
| `GET /v1/admin/security` | admin token (namespaces it may administer) | per namespace: data keys, segments in plaintext, by key ID, to migrate; key provider for `*` administrators only |
| `POST /v1/admin/keys/rotate` | `ns`; admin for the namespace | new data key; the active segment is sealed and the next one uses it |
| `POST /v1/admin/keys/rewrap` | `*` administrators | every data key wrapped again with the provider's current key-encryption key |
| `POST /v1/admin/keys/migrate` | `ns`, `dry_run` | rewrites segments in plaintext or under an older key; same sequence numbers and references |
| `GET /v1/admin/tiers` | `ns` | per segment: tier (hot, warm, cold), bytes, records, storage class; totals; the block cache (hits, misses, joined downloads, evictions, errors) |
| `POST /v1/admin/tiers/run` | `ns`, `dry_run`; 409 `no_tiering` without a policy | moves segments past `warm_after` to object storage and past `cold_after` to the cold class, then sweeps unreferenced objects; audited `tiers.run` |
| `POST /v1/admin/tiers/recall` | `ns`, `segment` | brings a remote segment back to local disk (from the cold class first); audited `tiers.recall` |
| `GET /v1/admin/retention/history` | `ns`, `limit` | what each retention run removed, per rule |

Search and export statistics gain `remote_segments_read`, `remote_bytes_read` and `cold_segments_skipped`; a query
that skipped cold segments returns `partial_results: true` with the reason.

`LatticeLog-Ack: replicated` on `POST /v1/ingest` answers 200 only when the replica has confirmed the batch up to its
`server_seq_last`: `ack` is `ReplicatedConfirmed` and `replicated_through` is that sequence. Otherwise:

- 503 `replication_timeout` after the timeout; the batch is durable on the primary, and a retry is deduplicated;
- 409 `replication_not_configured` on a server without `--replicate-to`;
- 409 `fenced`.

**Console measurements** (`GET /v1/admin/overview`, in memory since the process started). Added to the fields above:

- `server`: `started` (RFC 3339), `uptime_seconds`, `tls` (`--certificate` given), `insecure_http_allowed`
  (`--allow-insecure-http`), `scheduler` (`running`, or `off` without a persistent control plane).
- `ingest.accepted_records`: records stored by ingestion since start (duplicates excluded). `ingest.rejected`: ingest
  requests refused since start, by reason: `rate_limited` (429), `quota_exceeded` (507), `forbidden` (403),
  `unauthorized` (401), `invalid` (400, 408, 413, 415), `unavailable` (503), `namespace_disabled`, `namespace_deleted`,
  `namespace_not_found`, `conflict` (409, e.g. `sequence_gap`, `not_primary`), `auth_rate_limited` (the brute-force
  brake), `other`. Requests, not records. Both are null for administrators of only some namespaces.
- Each alert: `id` (`kind:target`, target empty when there is none), `since` (first time this process saw the alert;
  forgotten when it clears) and `section` (`overview`, `namespaces`, `access`, `retention`, `backups`, `operations`,
  `storage`, `availability`, `security`), `acknowledged` (`{by, at, note}` or null) and `silenced` (`{id, until,
  reason, by}` or null). `silences`: the active silences the token can see. The server evaluates the alerts every
  30 seconds also when nobody asks (not on a replica) and records each change in the alert history.
- `server.process` (`*` administrators): `{cpu_percent, cpu_seconds, memory_bytes, cores}` of the server process.
  `cpu_percent` is the average over the last 10 s step of the metrics history (100 = one core busy); `memory_bytes`
  is the resident memory. Measured on Linux (`/proc/self`) and Windows; null elsewhere and before the first step.
- `storage.dirs`: `{backups, archive, trash: {bytes, files} | null, measured_at}`, walked in the background at start
  and every 5 minutes; null when the directory is not configured; `measured_at` null before the first walk; a directory
  that cannot be read gives `{bytes: null, files: null, error}`. Hard links count once on Unix, once per link
  elsewhere. Null for administrators of only some namespaces.
- `storage.remote.last_upload` (`*` administrators): `{time, ok, backup, namespace, error}` of the last upload by a
  backup, or null.

`whoami.features.ha_role` reports the role. `overview.alerts` gains `fenced` (critical) and
`control_replication_failed` (warning). Offline: `latticelog-server ha rejoin --data <dir>` (refused while a server
holds `data/server.lock`; writes `REJOIN.json` into the set-aside copy).

Ingestion checks, in this order and only when configured: the namespace state (a namespace that is deleted, or being
deleted, answers 410 `namespace_deleted` and is never reopened), `require_explicit_namespaces` (404
`namespace_not_found`), the namespace rate quota (429 `namespace_rate_limited`), and the storage quota (507
`quota_exceeded`, checked against a size refreshed every 5 s, so a namespace can exceed it by what arrives in that
time).

`POST /v1/admin/retention` without `max_age`/`max_mb` applies the namespace's policy or the server default; any
retention, erasure, deletion or purge is refused with 409 `legal_hold` while the hold is set.

## 6. Operations

- `GET /metrics`: Prometheus text format, admin token required (or `--metrics-anonymous` on a trusted network).
  Per namespace: `latticelog_store_last_sequence`, `latticelog_ingest_records_stored_total`, `…_batches_stored_total`,
  `…_batches_duplicate_total`, `…_flushes_total`, `…_queue_depth`, `…_producers`, `…_failed`. Global:
  `latticelog_queries_running`, `latticelog_audit_events_dropped_total`, `latticelog_process_working_set_bytes`,
  `latticelog_gc_heap_bytes`, `latticelog_operations_runs_total{outcome}`; with replication,
  `latticelog_replication_lag_records` per namespace. The server does
  not log about itself into its own stores (no feedback loop, P24-T02).
- `GET /ui`: the web console (P23), static files embedded in the server with
  `Content-Security-Policy: default-src 'self'…; frame-ancestors 'none'`, `X-Frame-Options: DENY`. It calls the read
  API with the token the user types (kept in `sessionStorage` of that tab) and renders log content only as text.
- Every response carries `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`.
- **Audit log** (`data/audit/audit-YYYYMMDD.jsonl`): one JSON object per line prefixed with its CRC-32. It records admin
  calls, reads (path and filters, never results), and authentication failures. Lines are written by a bounded
  background queue; if it overflows, events are counted in `latticelog_audit_events_dropped_total` rather than slowing
  requests. The file is append-only for the process but **not tamper-proof** against someone with access to the disk;
  ship it elsewhere if that matters. Note: the filters of reads and erasures are recorded and may contain personal data.
- **Brute-force brake**: 20 failed authentications from one address within a minute → 429 for that address until
  the window passes, whichever token it then presents.
- **Replication** (`--replicate-to <url>`, token in `LATTICELOG_REPLICA_TOKEN`): every namespace is forwarded to the
  same namespace on another server with the ingest protocol, with `LatticeLog-Epoch` and a `replicate` token when the
  replica runs with `--replica` (§5a); see `docs/operations/replication.md`.

## 7. Not yet

- gRPC read API; query snapshots pinned across requests; per-tenant byte quotas for reads.
- Cluster: sharding, routing, consensus, automatic failover and more than one replica (P19); object storage tiers that queries read (P20; backups and archives can be copied to S3); encryption of live data (backups and archives are covered).
- Retention by severity, service or attribute (needs segments split by those values first).
- An `admin` token cannot run reads outside its namespaces unless they include `*`.
