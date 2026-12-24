# Administering `latticelog-server`

This guide covers the server's configuration, namespaces, tokens, retention, backups and scheduled jobs. The HTTP
API is in `specs/server-api.md` §5a; design decisions are in ADR-0012 (control plane), ADR-0013 (operations engine),
ADR-0014 (backups) and ADR-0018 (configuration from the console, secret store). Everything here is optional: a server started with only `--data` and `--tokens` works as before.

## What the server keeps

| path | contents | written |
|---|---|---|
| `data/control.json` | namespaces, managed tokens (hashes only), settings, jobs | atomically on every change |
| `data/server.lock` | held by the running server; a second server, `ha rejoin` or an offline `restore` on the same directory is refused | at start |
| `data/ha.json` | role and epoch (`docs/operations/replication.md`) | at start, on promotion and fencing |
| `data/ns/…` | stores | by ingestion |
| `data/trash/…` | deleted namespaces until purged | by `delete` |
| `data/ops/runs.jsonl` | job history, one CRC-checked line per run | by the operations engine |
| `data/audit/` | administrative audit log, CRC per line | on every administrative action |
| `data/server.toml` | start-up configuration (or `--config`); `server.toml.previous` is the version before the console's last change | by hand, `init`, or Admin → Configuration |
| `data/secrets/` | S3 keys and the replica token set from the console: DPAPI-encrypted on Windows, owner-only files elsewhere (ADR-0018) | Admin → Configuration |
| `--backup-dir` | one directory per backup, `BACKUP.json` manifest | backups |
| `--archive-dir` | segments archived by retention, `ARCHIVE.jsonl` | retention with `archive` |
| `--encryption-key-file` | keys that encrypt backups and archives (optional) | `latticelog-server keygen` |
| `--remote-backup s3://…` | remote copies of backups and archives (optional) | backups, retention with `archive` |
| `data/ops/work` | scratch space for verification and the active segment's copy | backups, verification |

If `control.json` does not parse, the server refuses to start rather than run with an empty configuration. Restore it
from a copy (include it in your host backups) or move it away deliberately.

## The command line

```sh
export LATTICELOG_ADMIN_TOKEN=…      # never passed as an argument
latticelog-server admin overview --server https://logs.example.internal:7400
```

`latticelog-server admin` with no command prints every command. The console's **Admin** tab shows the same data and
appears only for tokens with the `admin` scope.

The tab is grouped as System, Data management, Protection and Automation. Every page has its own address
(`/ui#admin/<section>`, `/ui#admin/namespaces/<namespace>` for one namespace), so it can be bookmarked or shared, and a
shortcut: `g` then the key shown in the sidebar, `/` to search the table on the page, `[` to fold the sidebar and `?`
for the list. The other tabs have addresses too (`/ui#search/<namespace>`), and a reload stays on the page with its
filters; the filters are kept in the browser tab's history, not in the address. A restricted admin sees only their namespaces; pages that need a global admin are hidden. Figures the
server does not measure are shown as unknown, never estimated.

The console speaks English and Spanish. It follows the browser's language until the **EN/ES** button in the top bar
picks one, which is remembered in that browser. Log data and the messages the server sends back, such as errors and
alerts, are shown as they come, in English.

## Server configuration from the console

**Admin → Configuration** (`/ui#admin/configuration`, administrators of every namespace) sets what the server reads
when it starts, so a server installed with only a data folder and a port (the Windows installer, `init`) can be
finished from the browser:

| field | `server.toml` key | command line / environment that wins over it |
|---|---|---|
| Backup folder | `backup_dir` | `--backup-dir`, `LATTICELOG_BACKUP_DIR` |
| Archive folder | `archive_dir` | `--archive-dir`, `LATTICELOG_ARCHIVE_DIR` |
| Remote copies | `remote_backup` | `--remote-backup`, `LATTICELOG_REMOTE_BACKUP` |
| Storage tiers, tier cache | `tier_storage`, `tier_cache_mb` | `--tier-storage`, `--tier-cache-mb`, `LATTICELOG_TIER_*` |
| Endpoint, region, addressing | `[s3] endpoint`, `region`, `path_style` | `LATTICELOG_S3_ENDPOINT`, `LATTICELOG_S3_REGION` (or `AWS_REGION`), `LATTICELOG_S3_PATH_STYLE` |
| Role: primary, replica address | `replicate_to` | `--replicate-to`, `LATTICELOG_REPLICATE_TO` |
| Role: replica | `replica = true` | `--replica`, `LATTICELOG_REPLICA=1` |
| Replicated acknowledgement wait | `replicated_ack_timeout` (`10s`, `500ms`, `2m`) | `--replicated-ack-timeout` |
| S3 keys, replica token | never in the file: the secret store | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `LATTICELOG_REPLICA_TOKEN` and their `*_FILE` |

- **Saving checks what the next start would check** and refuses with the field marked: the folders are created and
  must be writable (not the data folder, its `ns/` or `secrets/`); S3 targets must be valid and have keys; remote
  copies need a backup folder; a primary needs the replica token; a server is not both a primary and a replica.
  Nothing is written when anything is refused.
- **The file is replaced atomically.** Other keys (`listen`, `[tls]`, encryption, …) are kept, comments are not; the
  version before the change stays as `server.toml.previous`. A `server.toml` that does not parse is never
  overwritten: fix it by hand first.
- **The command line and the environment win** over the file, as always: the page marks those fields as not applying.
- **Secrets are write-only.** Typing a value replaces the stored one; *Remove the stored value* deletes it; the value
  is never shown again, and never written to `server.toml` or the audit log. On Windows the store encrypts with DPAPI
  for the machine in a folder only SYSTEM, Administrators and the server's account can open; elsewhere it keeps files
  only the server's user can read (0600), like a Docker secret. A secret the environment gives (`NAME` or
  `NAME_FILE`) wins, and the console refuses to change it.
- **Audit**: `server.config.update` lists each changed key with its old and new value, and which secrets were set or
  removed.
- **Applying**: the values are read at start. The page lists what waits for a restart. Where a service manager starts
  the server again, **Restart now** stops it cleanly (exit code 75) and the console reconnects when it is back: the
  Windows service, a systemd unit (`latticelog-server install`), or a container with a restart policy that sets
  `LATTICELOG_SUPERVISED=1` (the Compose files in `deploy/compose` do). Otherwise the page says to restart it the way
  it was started. The restart is audited (`server.restart`).

`latticelog-server config validate --data <dir>` checks the file the same way offline.

## Namespaces

```sh
latticelog-server admin namespaces create shop/prod/orders --description "orders API" --max-mb 50000 --rate 20000 \
    --retention-age 30d --archive
latticelog-server admin namespaces disable shop/prod/orders    # ingestion refused (403 namespace_disabled), reads work
latticelog-server admin namespaces delete shop/prod/orders --confirm shop/prod/orders
latticelog-server admin namespaces recover shop/prod/orders    # within trash_days (default 7)
```

- Names are `org/project/env/...` paths; nothing enforces the levels, but tokens restrict by prefix, so keep them.
- Without `require_explicit_namespaces`, ingesting into an unknown namespace creates it as before. With it, only
  created namespaces accept data.
- **Quotas**: `max_mb` refuses ingestion with 507 once the store is that large (checked against a size refreshed every
  few seconds, so it can overshoot by a few seconds of ingestion); `rate` is a token bucket in records per second,
  shared by all producers of the namespace (429 with `Retry-After`).
- **Delete** moves the store to `data/trash` and is reversible until it is purged by hand or by a `purge_trash` job
  after `trash_days`. Purge is permanent.
- **Legal hold** blocks retention, erasure and delete for that namespace. Backups are still made, and none is pruned by
  `keep` (locally or remotely) while the hold is set: the result says `pruning_skipped: legal_hold`.
  Setting it records when (`legal_hold_since`) and by which token (`legal_hold_by`), and optionally why
  (`legal_hold_reason`, up to 500 characters, sent with `legal_hold: true`); setting it again only replaces the reason,
  and lifting it clears all three. The reason is also written to the audit entry (`namespace.update`).
- **Who may change limits**: an administrator of only some namespaces may tighten a quota or set a legal hold on them,
  but only an administrator of every namespace (`*`) may raise or remove a quota or lift a hold (403 `forbidden`).

## Tokens

```sh
latticelog-server admin tokens create --scopes ingest --namespaces shop/prod/orders --producers api-1,api-2 \
    --rate 5000 --expires-in 90d --description "orders API, eu-west"
latticelog-server admin tokens rotate tok_… --grace 1h
latticelog-server admin tokens revoke tok_…
```

- The secret is printed **once**. The server keeps its SHA-256 only; it never appears in logs, responses or the audit.
- A token can only create tokens weaker than itself: no scope, namespace, producer, rate or lifetime it does not have
  (403 `forbidden`).
- `rotate` issues a new secret with the same grants; the old one keeps working for `--grace`, then expires.
- Tokens from the `--tokens` file keep working, are listed read-only and are changed by editing the file (reloaded
  without a restart, as before).
- `--producers` restricts which `producer` ids the token may ingest as.
- Lifetimes (`--expires-in`, `--grace`) and every other duration are at most 100 years.
- **Last use**: the token list shows `last_used` for managed and file tokens: the last successful authentication, to
  the minute. It is kept in memory only, so it starts empty at every restart (`last_used_since` is the start time). A
  token with `last_used: null` has not been used **since then**, which does not prove it is unused.

## Retention

```sh
latticelog-server admin retention shop/prod/orders --dry-run     # what would go, nothing deleted
latticelog-server admin namespaces set shop/prod/orders --retention-age 30d --retention-mb 20000 --archive
latticelog-server admin settings set --default-retention-age 90d --min-free-mb 5000
```

- Retention deletes **whole sealed segments** that are entirely older than the age limit, or the oldest ones while the
  namespace is over the size limit. The open segment and anything newer is never touched.
- With `archive`, each segment is copied to `--archive-dir`, read back and checked before it is deleted; a segment
  whose archive fails is kept.
- A namespace without its own policy uses the default policy; with neither, retention does nothing.
- Retention by severity, service or attribute is **not available**: segments mix them, and deleting part of a segment
  needs a rewrite (ADR-0016).
- `min_free_mb` raises an alert in the overview when the data disk has less free space; it does not delete anything on
  its own.

## Backups

Start the server with `--backup-dir /backups` (a directory on the same file system makes incremental backups cheap).

```sh
latticelog-server admin backups create shop/prod/orders
latticelog-server admin backups verify shop/prod/orders <backup>
latticelog-server admin backups restore shop/prod/orders-restored <backup> --from shop/prod/orders \
    --confirm shop/prod/orders-restored
```

- A backup is consistent up to the moment it starts; what is written afterwards is not in it.
- Sealed segments already present in the previous backup are hard-linked and re-checked (ADR-0014). Every backup
  directory is complete on its own, so any of them can be deleted.
- `BACKUP.json` records size, records and SHA-256 per file. `verify` recomputes all of it.
- Restore never overwrites: it restores into a namespace that does not exist. Offline, with the server stopped:
  `latticelog-server verify-backup <dir>` and `latticelog-server restore --backup <dir> --data <data> --ns <ns>`.
- Copies off the machine: see *Remote copies on S3-compatible storage* below, or copy the backup directory with your
  own tools (`rsync`, `rclone`); a hard-linked file copied elsewhere becomes an ordinary file, which is fine.
- **Not available**: bandwidth limits for backups and uploads.

### Encrypted backups and archives

Builds with the cargo feature `encryption` (the container image and CI builds have it) encrypt backups and retention
archives when the server has a key file (ADR-0015).

```sh
latticelog-server keygen /etc/latticelog/backup.key            # prints the key ID; chmod 600 is set for you
latticelog-server serve --data /var/lib/latticelog --tokens tokens.json --backup-dir /backups \
    --archive-dir /archive --encryption-key-file /etc/latticelog/backup.key
```

- Every file of a backup except `BACKUP.json` is stored as `<name>.enc` (XChaCha20-Poly1305, STREAM, 64 KiB chunks);
  so are archived segments and their `STORE.json`. `BACKUP.json` keeps names, counts, sizes and hashes, and the key ID.
- **Keep a copy of the key file away from the backups.** Without it, encrypted backups and archives cannot be read by
  anyone, including you.
- `verify` without the key checks sizes and SHA-256 only (`contents_checked: false`); with it, every file is
  decrypted (any change fails authentication) and every segment is read back.
- **The manifest is authenticated**: an encrypted backup also holds `BACKUP.json.enc`, the manifest encrypted with the
  same key. `verify` with the key requires it to decrypt to exactly `BACKUP.json` (`manifest_authenticated: true`), so
  someone who can write where backups are kept but has no key cannot remove, swap or replace files, or change counts,
  without `verify` and `restore` refusing the backup. What it does not prevent: replacing a whole backup with an older,
  genuine backup of the same namespace.
- **Plaintext backups on a server with a key** (taken before encryption was turned on, or downgraded by someone who
  removed the encryption) are restored only with `allow_plaintext=true` (`--allow-plaintext` in the CLI, a checkbox in
  the console); otherwise 409 `plaintext_backup`. A restore also refuses a backup whose manifest names another
  namespace than `from`.
- Files decrypted by the CLI (`decrypt`, `verify-backup --key-file`) are created readable by their owner only (Unix),
  in a new directory with an unpredictable name.
- Offline: `verify-backup <dir> --key-file <file>`, `restore … --key-file <file>`, and
  `latticelog-server decrypt --key-file <file> <in.enc> <out>` for a single file (for example an archived segment, which
  `latticelog verify` or `latticelog read` can then open).
- **Rotation**: `latticelog-server keygen <file> --rotate` puts a new key first and keeps the old ones for reading;
  restart the server. New backups use the new key and copy every segment again; older backups stay readable while the
  old key stays in the file. Remove an old key only once no kept backup or archive uses it (`key_id` in `BACKUP.json`
  and `ARCHIVE.jsonl`).
- On Unix the key file must be readable by its owner only, or the server refuses to start.
- **Not encrypted**: the data directory itself (segments, indexes, `control.json`). Use disk encryption (LUKS,
  BitLocker, encrypted cloud volumes) for it.

### Remote copies on S3-compatible storage

With `--remote-backup s3://bucket/prefix`, every backup is also copied to S3 or a compatible store, and so are
retention archives (ADR-0016). The local backup stays the primary copy: it is made and verified first.

```sh
export LATTICELOG_S3_ENDPOINT=https://s3.example.internal    # omit for AWS S3 (virtual-hosted addressing)
export AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=…            # environment only, never arguments
latticelog-server remote check --remote-backup s3://backups/latticelog     # writes, reads and deletes a probe
latticelog-server serve … --backup-dir /backups --remote-backup s3://backups/latticelog
```

- **What is uploaded**: after each backup, every local backup of the namespace that is not complete remotely. Files are
  stored once by SHA-256 (`<ns>/objects/<sha256>`), so a sealed segment shared by many backups is uploaded once. The
  manifest goes last; a backup without it is incomplete and nobody restores it.
- **Failures**: if the upload fails (network, credentials, permissions), the backup request or job fails with
  `remote_backup_failed` and names the local backup, which is complete. The job's retries, or the next backup, upload
  what was missed. Error messages carry the S3 error code, never the credentials.
- **Encryption**: with `--encryption-key-file` the uploaded files are the encrypted ones; the storage provider sees
  ciphertext, the manifest (names, counts, sizes, hashes) and the key ID. Without it, the provider can read your logs.
- **Retention of remote copies**: the backup job's `keep` applies to both copies. Objects that no remaining backup uses
  are deleted once older than `LATTICELOG_S3_SWEEP_GRACE` (default `24h`). One server writes to a namespace's prefix
  at a time; two servers sharing a prefix for the same namespace are not supported.
- **From the console**: `POST /v1/admin/remote/check` runs the same probe as `remote check` (administrators of every
  namespace; audited as `remote.check`), and the overview's `storage.remote.last_upload` says when the last backup
  upload ran, which backup, and its error if it failed. Both live in memory: after a restart there is no
  `last_upload` until the next backup.
- **Checking**: `admin backups verify <ns> <backup> --remote` checks that every object exists with its size;
  `--deep` downloads each one and compares its SHA-256. An upload is not re-checked later, so schedule a
  `verify_backups` job with `--deep` (and a `restore_test` with `--remote` to measure a restore from the remote).
- **Restoring**: `admin backups restore <ns> <backup> --confirm <ns> --remote`, or the console's *Restore…*. With the
  server down or on a new machine:
  `latticelog-server restore --remote-backup s3://… --backup <name> --from <ns> --data <dir> --ns <ns> [--key-file …]`.
  Every file is checked against its SHA-256 as it arrives; a mismatch stops the restore.
- **Tested against** SeaweedFS 4.57 (`tests/s3/`), with SigV4 signatures enforced. Other providers (AWS S3, MinIO,
  Ceph, Cloudflare R2, Backblaze B2) use the same protocol but were not tested; run `remote check` and a restore
  drill before you rely on one. Multipart upload is not implemented: one object is at most 5 GiB (the S3 limit for a
  single PUT). Compaction aims at 4 GiB per segment at most; a larger file fails to upload with the provider's error.

### RPO and RTO, honestly
- **RPO** without a replica: the time since the last backup, minus what producers still hold in their spools. With a
  replica: the replica lag at the moment of failure (`latticelog_replication_lag_records`), for batches acknowledged
  with `fsync`. Batches acknowledged with `LatticeLog-Ack: replicated` survive the loss of one of the two servers, not
  of both.
- **RTO**: the `restore_test` job restores the latest backup into a scratch directory and reports `restore_seconds`;
  that is your measured restore time on that machine and disk. Add the time to repoint producers.

## Scheduled jobs

```sh
latticelog-server admin jobs create --kind backup --namespace '*' --cron "0 2 * * *" --keep 14
latticelog-server admin jobs create --kind verify_backups --namespace '*' --every 1d
latticelog-server admin jobs create --kind restore_test --namespace shop/prod/orders --cron "0 4 * * 0"
latticelog-server admin jobs create --kind retention --namespace '*' --every 6h
latticelog-server admin jobs create --kind purge_trash --every 1d
latticelog-server admin jobs runs --limit 20
```

- Cron fields are in **UTC**. `every` is at least `1m`.
- One run of a job at a time; at most `max_concurrent_jobs` runs on the server (default 1). Jobs on the same namespace
  never overlap with each other or with manual backups/compactions.
- A failed run is retried with backoff (30 s, 1 min, 2 min … capped at 1 h) up to `max_retries`; then the job waits
  for its next scheduled time and the overview shows an alert. A run cut by a restart is recorded as `interrupted` and
  retried at start-up.
- Watch `latticelog_operations_runs_total{outcome="failed"}` and the `alerts` of `/v1/admin/overview`; there are no
  e-mail or webhook notifications yet.
- **Alerts** are evaluated by the server every 30 seconds and each change is recorded in `data/ops/alerts.jsonl`
  (`GET /v1/admin/alerts/history`). Acknowledge an alert when someone is on it (`POST /v1/admin/alerts/ack`
  `{"id": "job_failed:nightly", "note": "…"}`), or silence it for a while with a reason (`POST
  /v1/admin/alerts/silences` `{"matcher": "disk_low", "for": "8h", "reason": "planned migration"}`). Both stay
  visible in the overview and stop counting as needing attention; an acknowledgement is dropped when its alert
  clears, a silence when it ends.
- A job can become manual-only (`PATCH /v1/admin/jobs/{id}` `{"manual": true}`): it keeps its settings and history and
  runs only when started with `/run`.
- `cancel` stops a run between namespaces; the namespace in progress finishes.
- **Preview** a schedule before saving it: `GET /v1/admin/schedule/preview?cron=0%202%20*%20*%20*` (or `?every=6h`,
  with `count` up to 20 and an optional `from`) returns the next runs in UTC, computed by the scheduler's own code. An
  `every` schedule counts from the end of each run, so the preview assumes runs take no time.
- A job acts with the authority of the token that created it. If that is a managed token and it is revoked or expires,
  the job's runs fail with `creator_revoked` until it is recreated; a rotation passes the job on to the new token.
  Tokens of the tokens file are the operator's own and never stop a job.

## High availability

One primary and one replica, with manual promotion and fencing (ADR-0017). The setup, guarantees and runbook are in
`docs/operations/replication.md`.

```sh
latticelog-server admin ha status
latticelog-server admin ha promote --confirm promote   # on the replica
latticelog-server ha rejoin --data /var/lib/latticelog/data   # offline, on the old primary
```

- The replica receives the control plane from the primary. Change namespaces, tokens, policies and jobs **on the
  primary**: a replica answers those changes with `409 not_primary`.
- On a replica, only retention, compaction and verification jobs run. Backups and their checks run on the primary.
- A server that answers `409 fenced` was replaced by a newer primary. It runs no jobs and accepts nothing until you
  `rejoin` it.
- The console's **Availability** section shows the same and offers the promotion.

## Audit

`latticelog-server admin audit --limit 100` lists the latest administrative actions (actor token id, action, target,
outcome). Lines whose checksum does not match are shown as tampered. The audit records who did what, never secrets.

`GET /v1/admin/audit` filters on the server: `kind=action|request`, `action` (exact, or a prefix ending with a dot such
as `token.`), `actor`, `namespace`, `since`/`until` (RFC 3339), and pages with `before`: pass the previous answer's
`next_before` to get older entries. Only the daily files in the time range are read. With any filter, tampered lines
are left out (they have no time or actor to match) and counted in `tampered`. An administrator of some namespaces
still sees only actions on them, and no requests.

## What the console measures

The overview and the metrics history report what this process measured since it started; nothing here is stored, so
a restart begins again from zero.

- `server`: `started`, `uptime_seconds`, `tls` (started with `--certificate`), `insecure_http_allowed`, and `scheduler`
  (`running`, or `off` in the pilot mode without `control.json`).
- `ingest.accepted_records`: records stored by ingestion (duplicates excluded). `ingest.rejected`: ingest **requests**
  refused, by reason (`rate_limited`, `quota_exceeded`, `forbidden`, `unauthorized`, `invalid`, `unavailable`,
  `namespace_disabled`, `namespace_deleted`, `namespace_not_found`, `conflict`, `auth_rate_limited`, `other`).
  Requests, not records: a refused batch is often never read. A batch stored on a primary whose replica did not confirm
  it in time counts as accepted and as `unavailable`. Both are for administrators of every namespace.
- Alerts carry an `id` (`kind:target`), `since` (when this process first saw it; it starts again if the alert clears
  and comes back) and `section`, the console section where it is resolved.
- `storage.dirs`: bytes and files of the backup, archive and trash directories, walked in the background at start and
  every 5 minutes (`measured_at`). On Linux and macOS a hard-linked file (backups share unchanged segments) counts
  once; on Windows every link counts, so backups look larger than the disk space they take.
- **History**: `GET /v1/admin/metrics/history?range=5m|1h|24h|7d` (administrators of every namespace). The scheduler
  samples every ~2 s and keeps 10 s points for an hour (360) and 5 min points for seven days (2,016): at most 2,376
  points, a few hundred KB. A point's `records_per_second`, `accepted` and `rejected` cover the step that ends at `t`
  (steps run 10–12 s and 300–302 s, as the loop wakes); `hot_bytes` (namespaces open in this process),
  `disk_free` and `failed_namespaces` are read at `t`. After a restart the history is empty and fills as it samples
  (`collecting_since`).

## Not available (see `docs/enterprise/README.md`)
Encryption of live data (ADR-0015; use disk encryption), storage tiers that queries read from S3 (ADR-0016; backups
and archives can be copied there), automatic failover and more than one replica (ADR-0017), selective retention, CPU/IO throttling of jobs, a KMS or HSM for keys.
