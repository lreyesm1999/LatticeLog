# Changelog

## 0.3.0-alpha.11 — 2026-12-29

### Changed

- Durable ingest is faster, with the same bytes on disk. The block index and the Contextual codec of 0.3 had made it
  13–17 % slower than 0.2.0-alpha.5; both now cost less than half, and common JSONL records are encoded without an
  intermediate JSON tree. Measured on Linux with the Rust SDK, `fsync` acknowledgement and data in memory: 1.58× the events
  per second of 0.2.0-alpha.5 with one producer and 1.39× with four, for about half the server CPU.

### Fixed

- `latticelog-server`: on Linux and macOS, `init` and the other commands that need the server stopped could report
  "in use by a running server" with no server running, when a child process was starting at that moment. The data
  folder's lock is now retried for up to 2 s, as the store lock already was. With a server really running, these
  commands (and `doctor`) take up to 2 s longer to say so.

## 0.3.0-alpha.10 — 2026-12-24

### Changed

- Queries that read blocks are faster, with the same results and the same bytes on disk. Measured on 1 M events
  (warm cache, 4 CPUs): `text CONTAINS` 1.50×, `stats --by service` 1.23×, `level >= ERROR` and `event = …` scans
  1.20×, `overview` 1.16×. Blocks are now inflated with zlib-rs (already a flate2 dependency; writers keep flate2);
  `text CONTAINS` and `STARTSWITH` skip formatting numbers whose text cannot contain the needle; `stats --by` no
  longer copies the group key of every record.
- Console: every page has its own address (`#search/<source>`, `#stats/<source>`, `#sources/<folder>`, …), not only
  Administration, and Back and Forward go through pages, folders and searches. The filters of a search stay in the
  tab's history, not in the address.

### Fixed

- Console: after a visit to Administration, reloading any other page went back to Administration. A reload now stays on
  the page, with its source, filters and time range; reloading Administration with no source chosen no longer shows an
  empty page.
- Console: the "⋯" menus of a table opened under the rows below, the chart's tooltip under the top bar, explanations of
  terms were cut by their table, and notices showed behind an open dialog. Menus, tooltips and notices now open over
  everything, stay inside the window, and Escape or a click elsewhere closes them (the Columns menu too).
- Console: the top bar stays in place when a long page scrolls.

## 0.3.0-alpha.9 — 2026-12-12

### Fixed

- `latticelog mcp` no longer stays in-process for the whole session when the service answers late. At logon an
  editor often starts before the service has opened its registered roots; the shim gave up after about 30 seconds
  (`background service unavailable … os error 10060`) and served in-process until the editor restarted. It now looks
  for the service every 20 seconds and moves the session to it, between two calls.
- `latticelog mcp` could freeze when the service connection was lost with requests in flight: the main thread held
  the lock on standard error for the whole command, and the shim logged the loss from another thread while holding
  its own state lock.
- The service log now says when the service starts opening its registered roots and how long that took
  (`starting: …`, `registered roots opened in N s`): clients reach the port during that time but get no answer yet.

## 0.3.0-alpha.8 — 2026-12-12

### Publishing the SDKs

- `.github/workflows/sdk-publish.yml` publishes the Python SDK to PyPI, the Node.js SDK to npm and the Rust SDK to
  crates.io, all as `latticelog`, with Trusted Publishing (no stored token), when a tag `python-v*`, `node-v*` or
  `rust-v*` on main names the package's version. Each job runs the SDK's tests first. Guide:
  `docs/operations/publishing-sdks.md`.
- The packages now carry the MIT license file and links to the repository; the READMEs show the registry installs
  (`pip install --pre latticelog`, `npm install latticelog@alpha`, `latticelog = "0.1.0-alpha.1"`).
- PHP SDK `latticelog/latticelog` v0.1.0-alpha.2 on Packagist: the package now includes the MIT license file. No code
  change since v0.1.0-alpha.1.

### Fixed

- `latticelog update` (and `setup` run again) no longer registers the service again when the registration it would
  write is already in place: on Windows it skips `schtasks /Create` for an unchanged task. Re-creating a logon task
  right after replacing the executable made Microsoft Defender remove `latticelog.exe` as
  `Behavior:Win32/Persistence.A!ml` (a false positive) on 0.3.0-alpha.6.
- The local service no longer shares its port with another program. On macOS and Windows a second listener could
  take the same port when one listened on all addresses (remote access) and the other on 127.0.0.1, and local
  clients then reached the wrong one. The service now refuses a port that already answers on 127.0.0.1 and, after
  starting, checks that local connections reach it. If they do not, a local-only service moves to a free port the
  system picks, and remote access stays off with the reason in the log.
- Opening a store retries a held lock for up to 2 seconds before reporting it in use. A child process started by
  another thread could briefly hold the store's lock while it was starting. A store another process really has open
  is still refused.

## 0.3.0-alpha.7 — 2026-12-12

### Server configuration from the console

- **Admin → Configuration** sets what `latticelog-server` reads at start: backup and archive folders, S3 remote
  copies and storage tiers (target, endpoint, region, addressing, keys) and replication (primary with its replica's
  address and token, or replica; the replicated acknowledgement wait). Each change is checked as the next start would
  check it, written to `server.toml` atomically (the previous version kept as `server.toml.previous`) and audited
  (`server.config.update`). API: `GET`/`PUT /v1/admin/server-config`, administrators of every namespace only.
- **Secret store** (ADR-0018): S3 keys and the replica token set from the console never go in `server.toml`. They
  are kept in `secrets/` of the data folder, encrypted with DPAPI for the machine on Windows in a folder only SYSTEM,
  Administrators and the server's account can open, and as owner-only files (0600) elsewhere. Write-only: never shown
  again. The environment and `*_FILE` still win.
- **Restart from the console** (`POST /v1/admin/server-config/restart`) where a service manager starts the server
  again: the Windows service, a systemd unit, or a container that sets `LATTICELOG_SUPERVISED=1` (the Compose files
  now do). The server exits with code 75 after a clean stop.
- `server.toml` gains `replicate_to`, `replica`, `replicated_ack_timeout` and an `[s3]` table (`endpoint`, `region`,
  `path_style`).
- The Windows installer's wizard now points to Admin → Configuration for backups, S3 and replication.

## 0.3.0-alpha.6 — 2026-12-12

### Windows installer for the server

- **`latticelog-server-win-x64.msi`**: installs the central server as a Windows service with a setup wizard
  (program folder; data folder, port and remote access), like the per-user installer does for `latticelog`. The
  service `LatticeLogServer` runs as LocalService, starts with Windows and restarts after a failure. With remote
  access it listens over HTTPS with a self-signed certificate naming the computer and opens the port in Windows
  Firewall. No admin token is created during installation: the finish page opens the console with the one-time
  setup code, where the first administrator is created. Uninstalling keeps the data folder. Attached to every
  release and tested by CI (install, service, first-run setup, restart after a crash, remote access, uninstall).
  Guide: `docs/deploy/windows-server.md`.
- `latticelog-server install`, `uninstall`, `start`, `stop`, `restart` and `logs --data <dir>` work on Windows too
  (they managed only a systemd unit). The service's output goes to `logs\server.log` in the data folder.
- `latticelog-server init --no-admin` prepares a data folder without an admin token, leaving the first
  administrator to the console's first-run setup.
- `latticelog-server open-console --data <dir>` opens the local server's console; while it has no administrator,
  the link carries the setup code in its #fragment and the console fills it in.

### Access tab

- The Access tab of the console (remote access) looks like the rest of the console and shows one thing at a time:
  a short header with its state and listening address, then four tabs: addresses, keys, certificate and connect.
  A new access key is shown once in a dialog; revoking a key and renewing the certificate ask first and say what
  they do. The PFX file picker is the console's own, so it follows the console's language.
- Tab bars in the console and the administration no longer show a needless vertical scroll bar.

### Development

- CI caches compiled Rust dependencies and builds its tests without LTO; a pull request's CI takes about half as
  long. Release binaries are built as before.

## 0.3.0-alpha.5 — 2026-12-12

### Fixed

- The Access tab of the console (remote access, allowed addresses, access keys, certificate) is shown in Spanish
  when the console is in Spanish; it was always in English. The Copy buttons of the Sources panel are translated
  again: the Access tab had replaced them with its own, untranslated ones.

## 0.3.0-alpha.4 — 2026-12-12

Enterprise second round: retention by record class, encryption of live data, storage tiers on S3 and automatic
failover through a witness; guided server installation and first run; acknowledged and silenced alerts, producers and
resource use in the administration. Everything is optional: a server started as before behaves as before. Segments of
an encrypted store are format 0.5 and earlier versions refuse them.

### Enterprise, second round (ADR-0015, ADR-0016, ADR-0017)

- **Retention by record class**: policies with rules (`where` filter, `max_age` or `keep`, first match wins) and
  holds on records (`add_hold`). A segment with records to keep is rewritten without the expired ones, keeping
  sequence numbers and event references. History per rule in `RETENTION-HISTORY.jsonl`
  (`GET /v1/admin/retention/history`).
- **Encryption of live data** (`--encrypt-data`, feature `encryption`):
  - each frame is sealed with XChaCha20-Poly1305 under a per-namespace data key;
  - data keys are wrapped by a key-encryption key from the key file, a command (OS secret stores), Vault Transit or
    AWS KMS (`--key-command`, `--kms`);
  - sealed block indexes;
  - `GET /v1/admin/security`; `POST /v1/admin/keys/rotate|rewrap|migrate`;
  - backups carry the wrapped data keys.
  - Format 0.5 (`specs/llog-format-v0.md`). Vault Transit is tested end to end against OpenBao in CI. AWS KMS has
    unit tests only. Measured cost (`reports/live-encryption-and-tiers.md`, tmpfs, 2 CPUs): about +2 % on
    ingestion, +7 % on a full scan, +0.5 % on disk.
- **Storage tiers** (`--tier-storage s3://bucket/prefix`, policy `tiering: {warm_after, cold_after,
  cold_storage_class}`):
  - sealed segments move to object storage and stay queryable through HTTP Range reads;
  - a bounded disk cache (`--tier-cache-mb`) shares a single download among concurrent readers;
  - cold segments move to an archival storage class; queries skip them with `partial_results` until a recall;
  - rewrites, retention, backups and verification work on remote segments;
  - each step of the move, and a recall, was interrupted on purpose in a test;
  - `GET /v1/admin/tiers`, `POST /v1/admin/tiers/run|recall`, job kind `tiering`, `admin tiers`.
  - Tested against SeaweedFS only. Measured (`reports/live-encryption-and-tiers.md`): a full scan with an empty
    cache is about 6× slower than local (one request per block, fetched one after another); with the blocks cached
    it costs the same as local.
- **Automatic failover through a witness**: `--witness-server` runs a witness that grants one lease. A primary with
  `--witness <url>` (`LATTICELOG_WITNESS_TOKEN`, `--lease-ttl`) stops writing (`503 lease_lost`) when it cannot renew.
  A replica with `--auto-failover` takes over with the next epoch once the lease ran out, and the old primary is
  fenced. Tested: a killed primary, an asymmetric partition (never two writers), and a stopped witness (no writer
  and no promotion). With `fsync` acknowledgement, a failover still loses what the replica had not received.

### Server installation and first run (`docs/guides/quickstart-server.md`)

- **First-run setup.** A server with no admin token starts *unconfigured*: nothing can be read, written or
  administered. It writes a one-time setup code to `setup-code` in its data folder (owner-only, one hour) and logs
  only where it is. The console shows *Set up this server*; the code creates the first admin token, shown once
  (`GET/POST /v1/setup`, `specs/server-api.md` §2a). `latticelog-server setup-code [--new]` prints the code. Ten
  wrong codes delete it. No default password exists.
- **`latticelog-server init`**: prepares a data folder headless (`server.toml`, self-signed certificate, first admin
  token, optional ingest token with `--namespace`). Idempotent; refuses while a server runs on the folder.
- **TLS modes**: `--tls self-signed|pem|pfx|off`. Self-signed certificates are made once in `tls/` (rcgen; ECDSA
  P-256, RSA 2048 on Windows and macOS, 397 days, extra names with `--tls-name`); PEM chain and PKCS#8 key with `--tls-cert`/`--tls-key`; PFX as
  before. An explicit certificate wins over `LATTICELOG_TLS`. `docs/deploy/tls.md`.
- **`server.toml`** in the data folder (or `--config`): optional declarative configuration; command line and
  environment win. Unknown keys are refused. `latticelog-server config validate`.
- The tokens file is optional: managed tokens work alone.
- **Operator commands**: `doctor` (configuration, data folder, disk, certificate, port, tokens, admin, running
  server; ok/warn/error with fixes; `--json` report without secrets), `status`, `healthcheck`, and on Linux
  `install`/`uninstall`/`start`/`stop`/`restart`/`logs` for a systemd unit (preview: not yet run on a systemd host in
  CI). Every command takes `--json`; exit codes 0 ok, 1 failure, 2 usage, 3 nothing to do. `--version`.
- Secrets as files: `NAME_FILE` for `LATTICELOG_CERT_PASSWORD`, `LATTICELOG_ADMIN_TOKEN`, `LATTICELOG_REPLICA_TOKEN`
  and the S3 credentials. `latticelog-server admin` trusts `LATTICELOG_CA_FILE` (a self-signed server).
- **Image**: starts on an empty volume with HTTPS (self-signed) and the first-run setup; `HEALTHCHECK`; entry point
  that keeps pre-0.3 mounts (`/config/tokens.json`, `/run/secrets/server.pfx`) working; OCI labels.
  `deploy/quickstart-test.sh` runs the whole first-run path in CI.
- **Compose files** in `deploy/compose/`: standalone, local (loopback HTTP), production (own certificate, encrypted
  backups, secrets as files), reverse proxy (Caddy with Let's Encrypt).
- **Publishing** (runs on the next tag): `.github/workflows/image.yml` builds `linux/amd64` and `linux/arm64`
  natively, scans and tests each, pushes `ghcr.io/lreyesm1999/latticelog-server` with SBOM and provenance and signs it
  with cosign; `latest` only moves on stable releases. Releases also attach `latticelog-server` for win-x64,
  linux-x64, linux-arm64 and macos-arm64, with a cosign-signed `SHA256SUMS` and provenance attestations. CI starts
  the server from an empty folder over TLS on Windows, macOS and Linux arm64 on every push.
- SDKs and a private certificate: verified that TypeScript (`NODE_EXTRA_CA_CERTS`), PHP (`SSL_CERT_FILE`) and Python
  (`SSL_CERT_FILE`) ship to the self-signed server and are refused without being told to trust it
  (`deploy/sdk-trust-test.sh`). The Rust SDK gains `LATTICELOG_CA_FILE` (feature `tls`), which trusts that PEM
  certificate instead of the bundled roots.
- New dependencies: `rcgen` (feature `server-pilot`, with `ring`); on Windows and macOS `aws-lc-rs` through rcgen, for RSA key generation (SChannel and the Security framework cannot load ECDSA PKCS#8 keys).

### Administration

- Alerts can be acknowledged (with a note) and silenced for 1 minute to 30 days with a reason, one alert or every
  alert of a kind. They stay listed, marked, and stop counting as needing attention. The server evaluates its alerts
  every 30 seconds, also with nobody watching, and keeps a history of raised, cleared, acknowledged and silenced
  alerts in `data/ops/alerts.jsonl` (`GET /v1/admin/alerts/history`). Acknowledgements and silences are stored in the
  control plane, replicated, and audited.
- A namespace lists its producers: the last sequence of each, and the batches, records and last batch since the
  server started. It also reports its compression ratio, measured on up to 512 block headers.
- The overview and the metrics history report the CPU and resident memory of the server process (Linux and Windows).
- Older job runs can be paged with `before` on `GET /v1/admin/runs` (answer: `next_before`); the console loads them
  on request.
- `PATCH /v1/admin/jobs/{id}` accepts `manual: true` to turn a scheduled job into a manual-only one.

## 0.3.0-alpha.3 — 2026-12-08

Enterprise administration, phase 1 (`docs/enterprise/README.md`). Everything is optional: a server started as before
behaves as before. The only new dependencies are the optional `chacha20poly1305` and `aead-stream` (feature
`encryption`).

### Server: control plane and namespaces

- `data/control.json` holds namespaces, managed tokens, settings and jobs, replaced atomically on every change
  (ADR-0012).
- Namespaces can be created with a description, labels, a storage quota (`max_mb`, 507) and a rate quota
  (`records_per_second`, 429), disabled, enabled, deleted into a trash, recovered and purged. Destructive operations
  need `confirm=<namespace>` (428 otherwise). `require_explicit_namespaces` stops implicit creation.
- Legal hold per namespace blocks retention, erasure and deletion.

### Server: managed tokens

- Tokens created, rotated (with a grace period) and revoked through the API; only their SHA-256 is stored and the
  secret is returned once. Restrictions by scope, namespace, producer, rate and expiry. A token cannot grant more than
  it has. Tokens from the tokens file keep working.
- Administrative actions are written to the audit log with a checksum per line; `GET /v1/admin/audit` reads it.

### Server: operations engine, retention and backups

- Scheduled jobs (interval or UTC cron) for retention, verification, backups, backup verification, restore tests,
  compaction and trash purge, with one run per job, a concurrency limit, per-namespace mutual exclusion, retries with
  backoff, recovery of runs cut by a restart, cancellation and a history (ADR-0013).
- Retention policies per namespace with a global default; `archive` copies and verifies segments in `--archive-dir`
  before deleting them; dry runs show what would go.
- Backups are incremental: sealed segments already in the previous backup are hard-linked and re-verified; every
  backup stays complete by itself (ADR-0014). `keep` deletes old backups only after the new one is verified. Backups
  can be listed, verified and restored into a new namespace through the API, the CLI or offline
  (`latticelog-server verify-backup`, `latticelog-server restore`).
- `GET /v1/admin/overview` with health, ingest rate, namespaces, disk, alerts and recent runs;
  `latticelog_operations_runs_total{outcome}`.
- `latticelog-server admin …` command line (token from `LATTICELOG_ADMIN_TOKEN`).

### Server: encrypted backups and archives

- With the cargo feature `encryption` and `--encryption-key-file`, backups and retention archives are encrypted with
  XChaCha20-Poly1305 in the STREAM construction (RustCrypto `chacha20poly1305` and `aead-stream`; ADR-0015). Every
  encrypted file is decrypted again after writing and checked against the plaintext's SHA-256; backups stay
  incremental under the same key.
- `latticelog-server keygen [--rotate]` creates a key file or adds a new key in front of the old ones;
  `latticelog-server decrypt` decrypts one file; `verify-backup` and `restore` take `--key-file`.
- Verification without the key checks sizes and hashes (`contents_checked: false`); with it, every file is
  authenticated and every segment read back. Restoring without the key is refused (`encryption_key_missing`).
- The container image and CI builds include the feature; live data is not encrypted (use disk encryption).

### Server: remote copies on S3-compatible storage

- `--remote-backup s3://bucket/prefix` (or `LATTICELOG_REMOTE_BACKUP`) copies every backup, after it is verified
  locally, and every retention archive to S3 or a compatible store (ADR-0016). Our own AWS Signature Version 4 client
  on the existing `ureq`, `hmac` and `sha2` crates: no AWS SDK, no new dependency. Credentials and endpoint come from
  the environment (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `LATTICELOG_S3_ENDPOINT`,
  `LATTICELOG_S3_REGION`, `LATTICELOG_S3_PATH_STYLE`) and never appear in responses, errors or the audit log.
- Files are stored once by SHA-256, so a sealed segment shared by many backups is uploaded once; each backup's
  manifest is uploaded last and marks it complete. A failed upload fails the backup with `remote_backup_failed`
  (naming the complete local backup) and is caught up by the next backup.
- `keep` applies to the remote copies; objects no backup uses are deleted after a grace period
  (`LATTICELOG_S3_SWEEP_GRACE`, default 24 h).
- Verification of remote copies (`source=remote`, sizes; `deep=true`, every SHA-256), restore from the remote
  (`source=remote`; offline `latticelog-server restore --remote-backup … --backup <name>`), and restore drills from the
  remote (`restore_test` with `source: remote`). `latticelog-server remote check [--create-bucket]` and
  `remote list <ns>` check a target. `admin backups verify|restore --remote [--deep]` and jobs with `--remote`/`--deep`.
- Integration tests against SeaweedFS with signatures enforced, including objects overwritten or deleted behind the
  server's back, a removed remote manifest, wrong credentials and the sweep (`tests/s3/`). Other providers were not
  tested.

### Server: primary and replica with fencing

These ship in the open-source server, with no new dependency (ADR-0017, `docs/operations/replication.md`).

- **Roles and epochs.** `data/ha.json` holds each server's role (`standalone`, `primary`, `replica`, `fenced`) and
  its epoch. Start the replica with `--replica` (or `LATTICELOG_REPLICA=1`).
- **Replication requests.** They carry `LatticeLog-Epoch` and need a token with the new `replicate` scope. That scope
  can only be set in the tokens file, not on a managed token.
  - A replica refuses producers and admin changes (`409 not_primary`).
  - It refuses an older epoch (`409 stale_epoch`).
- **Control-plane replication.** The primary pushes `control.json` (namespaces and their settings, managed tokens,
  policies, jobs) with a revision number. The replica applies it and reconciles deleted, recovered and purged
  namespaces in its own copy.
  - Backups and their checks run only on the primary.
  - Erasure is still not replicated.
- **Manual promotion.** Any of:
  - `POST /v1/admin/ha/promote?confirm=promote`;
  - `latticelog-server admin ha promote --confirm promote`;
  - the console.

  Promotion raises the epoch. The old primary fences itself when it reaches the promoted server, or at startup, and
  answers `409 fenced` from then on, also after a restart.
- **Rejoining.** `latticelog-server ha rejoin --data <dir>` turns a fenced or old primary into an empty replica. It
  keeps the old data aside and reports, per namespace, how many records were never replicated.
- **Opt-in replicated ack.** `LatticeLog-Ack: replicated` answers only once the replica confirmed the batch
  (`ReplicatedConfirmed`, `replicated_through`). Otherwise it answers `503 replication_timeout` after
  `--replicated-ack-timeout` (default 10 s). The default ack stays local `fsync`.
- **Tests.** The integration tests kill the primary while a producer writes with `replicated`: every confirmed record
  was on the replica. They also cover a returning old primary, restarts while fenced, and rejoining. Automatic
  failover, more than one replica and partition tests beyond killing processes are not done.
- **Upgrading.** Existing pairs keep working as before: a replica started without `--replica` stays `standalone` and
  accepts an `ingest` token. It has no fencing until it is restarted with `--replica` and a `replicate` token.

### Security review and upgrade test

A review of everything above, with a test for each finding (`docs/enterprise/README.md` §7):

- Only an authenticated primary with a `replicate` token for `*` can move a server's epoch; epochs stop at 2^53.
- Malformed or huge durations are refused instead of crashing a request.
- An administrator of only some namespaces can tighten quotas and set legal holds, but not raise, remove or lift
  them. The remote target and key id are shown to `*` administrators only.
- Jobs stop when their creator's token is revoked or expires (`creator_revoked`; rotation carries them over).
- `keep` never prunes backups of a namespace under legal hold (`pruning_skipped`).
- `data/server.lock`: one server, `ha rejoin` or offline restore per data directory at a time.
- Remote manifests cannot write outside the restore directory, and objects larger than declared are refused.
- The replica's control plane applies one push at a time, reports partial failures (`409
  control_partially_applied`) and retries them, never reopens a deleted namespace, and reconciles a namespace deleted
  and purged between pushes. A primary purges a namespace only after the replica applied its deletion (`409
  replica_behind` until then). `ha rejoin` writes `REJOIN.json` and counts never-replicated namespaces in full.
- `replicated` acks no longer hold the ingest slot while waiting, and track a recreated namespace separately.
- Encrypted backups carry `BACKUP.json.enc`, an authenticated copy of the manifest. A plaintext backup on a server with
  a key is restored only with `allow_plaintext` (`--allow-plaintext`, a checkbox in the console).
- Files decrypted by the CLI are private to their owner.
- New CI job `upgrade`: the 0.3.0-alpha.2 server writes data, tokens, a replica and a backup; this build opens them;
  the old server opens what this build wrote.

### Console: Admin tab

- Shown only to admin tokens and grouped as System (overview, alerts, activity, high availability), Data management
  (namespaces, storage, retention), Protection (backup and recovery, security, access) and Automation (operations).
  Each page has its own address (`#admin/<section>/<namespace>`), states its scope, and has a keyboard shortcut
  (`g` then a key; `?` lists them). Record of the redesign: `docs/product/admin-console.md`.
- Overview with health per component and its reason, ingest and refused-request history kept in memory since the
  server started, alerts with why they matter and what to do, a namespace detail page, retention preview before
  applying, protection by namespace with a three-step restore, token profiles with last use and rotation with a grace
  period, a schedule builder with the next runs, and runs diagnostics. Destructive actions ask for the resource name.
- New, additive server endpoints and fields: `GET /v1/admin/metrics/history`, `GET /v1/admin/schedule/preview`,
  `POST /v1/admin/remote/check`, audit filters and paging, token `last_used`, legal hold reason, author and time,
  uptime, TLS state, refused requests by reason and directory sizes in the overview.
- Compaction and erasure by filter are written to the audit log (`namespace.compact`, `namespace.erase` with its
  filter); before, neither left an entry.
- `GET /v1/admin/backups` still lists the local backups when the remote copy cannot be reached (`remote` null per
  backup, the reason in `remote_error`); before, the whole request failed and nothing could be restored from the
  console while the remote copy was down.

### Console: English and Spanish

- The whole console, including the Admin tab, is translated into Spanish. The language follows the browser until the
  **EN/ES** button picks one; dates and numbers follow it too. Log data and the server's own messages stay as they
  are. A test checks that every text of the console has its translation and that the catalog holds nothing unused.

### Not in this release

- Encryption of live data, object storage tiers, automatic failover and more than one replica, retention by severity
  or attribute, and job throttling: proposals in ADR-0015, ADR-0016 and ADR-0017.
- Ingest overhead measured in `reports/enterprise-ingest-overhead.md`: no difference above the noise of the setup.

## 0.3.0-alpha.2 — 2026-12-07

Console fixes and a `serde_json` security update. No format or API change since 0.3.0-alpha.1.

### Dependencies

- `serde_json` 1.0.157 in the engine, the Rust SDK and the fuzz targets, for RUSTSEC-2026-0649 and RUSTSEC-2026-0650
  (parsing a `Value` from untrusted input could overflow the stack).

### Console: the event panel shows the whole event

- The Fields and Attributes tables and the exception box no longer cut their rows when the panel is full; the panel
  scrolls as a whole instead.
- Stack traces wrap long lines instead of cutting them at the right edge.
- Attributes whose value is `null` are left out of the Attributes table and of the event list's summary text. Raw JSON
  still shows them.

### Console: folders named after their project

- The Sources explorer names a root or a migrated log folder after the last part of its path that says something,
  skipping generic log folder names (`var`, `latticelog`, `logs`, …): `D:\work\orders\var\latticelog` shows as
  `orders` instead of `latticelog`. When two folders still share a name, each shows the nearest parent folder where
  their paths differ (`platform-api · Desktop`, `platform-api · work`); a git worktree shows its project. The full path
  is still the row's tooltip.
### Fixes

- `latticelog service start --port N` and `service restart --port N` start the service on port N. The port was
  ignored and the service came up on 7462 (or on a random port when 7462 was taken). A port also bypasses the service
  registered with the OS, which listens on its own port; `start` with a port while a service already runs elsewhere
  leaves it there and prints the `restart --port` that moves it.
### Remote access to the per-user service

- One mode: this machine is always allowed, and other machines are let in by an allowlist of addresses and networks
  (IPv4 and IPv6, CIDR). With the first entry the service also listens on the network, on the same port; with none it
  stays on `127.0.0.1`. Connections from other addresses are closed at once.
- Other machines connect over HTTPS, with a self-signed certificate made by LatticeLog (pinned by its SHA-256) or your
  own from a PFX file, and an access key (`llk_…`). Keys are stored as hashes, read only, and can be revoked one by
  one; the console shows when and from where each was last used.
- The console has an **Access** tab, on the machine that runs LatticeLog, for the allowlist, keys and certificate, with
  ready-to-copy client settings. Remote browsers sign in with a key. `latticelog access` does the same from the
  command line.
- MCP over HTTP: `POST /mcp` with a key. `latticelog mcp --url https://HOST:PORT --fingerprint …` bridges any stdio MCP
  client to a service on another machine (key in `LATTICELOG_KEY`).

## 0.3.0-alpha.1 — 2026-12-07

**Compatibility:** stores that receive records through `latticelog-server` now write segments in format 0.4 (compact
ingest contexts, below). Earlier versions refuse to open them. Stores written by earlier versions are read as they are.
The Rust SDK's API is unchanged; depend on it with `tag = "v0.3.0-alpha.1"` (see `sdks/rust/README.md`).

### Read commands take a source name

- `query`, `tail`, `stats`, `export`, `verify`, `inspect`, `schema`, `event`, `related`, `trace`, `context`, `overview`
  and `errors` take the name of a source, as `latticelog sources` lists it, wherever they took a store folder:
  `latticelog query orders-api --where "level >= ERROR"`. A service's SDK folder is indexed first, so what it wrote
  since the last pass is included. A path that exists is still read as a path.

### Compact ingest contexts (format 0.4)

- Each ingested batch records its producer and first sequence number (the deduplication cursors) as a context. New
  segments store it as a reference to the previous one plus a difference: about 30 bytes per batch instead of 92
  before compression, so sealed segments of one-record batches are 29 % smaller (19 % with batches of 20). Cursors,
  export and queries are unchanged.
- **Compatibility:** such segments set the first required feature bit and format 0.4. Earlier versions refuse them
  with an unsupported-feature error, so a store written by this version cannot be opened by an older one. Format 0.3
  segments are still read and kept as they are. `specs/llog-format-v0.md` §5 and the Python reader describe the new
  entry; golden files in `tests/GoldenFiles/v0.4/`.

### Fuzzing

- Six cargo-fuzz targets cover the readers of untrusted input: segment files, records blocks, block indexes, LLIB
  ingest bodies, JSONL documents and queries (`tools/llog-scan-rust/fuzz`). CI runs every target on its seeds and damaged
  copies; the `fuzz` workflow runs them for a set time, a minute on pull requests that change them.

### Recent records found without a full scan

- Queries over the segment still being written use its block index, which the writer already kept in memory and only
  wrote to disk when sealing. A trace lookup over 1 M records in the active segment goes from 136 ms to 3.4 ms; keeping
  the index current costs readers about 0.07 ms per 1,000 appends. Answers are the same as a full scan's.

### Compaction rewrites less

- Compaction no longer rewrites a large segment to absorb a few small ones next to it: a group is merged only when its
  largest segment is at most twice the others together. In a simulation of a steady stream of small segments, bytes
  written by compaction per byte ingested drop from 15.1 to 3.6; segments end up smaller on average (about 90 MB
  instead of about 255 MB with the default 256 MB target).

### Assisted repair

- `latticelog repair <dir>` handles an active segment with damage followed by complete blocks, which the store refuses
  to open. Without `--confirm` nothing changes: it reports the blocks a repair keeps, the stretches it loses, the
  missing sequence numbers and the records lost, and exits with 3. With `--confirm`, the readable blocks stay as they
  are, with their sequence numbers, and the original file goes to `recovered/`. A block that needs catalog entries
  from the damaged bytes is lost rather than kept with the wrong context.

### Smaller blocks on write

- Ingest and import compress blocks at DEFLATE level 2 instead of 1: about 11 % fewer bytes on Loghub-2.0 and on the
  synthetic workload, for about 4 % more import CPU. Freshly written Loghub stores go from 10.6 % above to 1.7 % below
  JSONL + zstd-3. Compaction keeps its policy's level. Same format, same dependency (`miniz_oxide`).
### PHP SDK: PSR-3, Monolog and Laravel

- `LatticeLog\PsrLogger` is a PSR-3 `LoggerInterface` (psr/log 2 or 3) over a `Logger`: every PSR-3 level,
  `{placeholder}` replacement, `Stringable` messages. The values stay typed attributes.
- `LatticeLog\Monolog\LatticeLogHandler` (Monolog 3) maps the level, time, message, context (exceptions included),
  `extra` and channel of each record. A record that cannot be written is reported with `error_log()` and never throws
  into the application.
- Laravel 12 and 13 (auto-discovered): a `latticelog` log channel (`LOG_CHANNEL=latticelog`, or
  `LOG_STACK=single,latticelog` next to the current channels), `config/latticelog.php` (`LATTICELOG_ENDPOINT`,
  `LATTICELOG_TOKEN`, `LATTICELOG_NAMESPACE`...), `php artisan latticelog:ship`, shipping in queue and Octane workers,
  and an optional `RequestOperation` middleware that gives a request's records its `X-Request-Id` as `operation_id`.
- `Logger` gains `notice()`, `alert()` and `emergency()`, accepts `Stringable` messages and an explicit record time.
  Under its special keys, a value of another type is now kept as an attribute: a string `exception`, a non-date
  `time`, or a `trace_id`/`span_id` that is not 32/16 hex digits used to be dropped or sent as is.
- CI runs the PHP SDK's PHPUnit tests on PHP 8.1 to 8.5 and on Laravel 12 and 13 (Orchestra Testbench), and the
  PHP interop checks on every runner, macOS included (they were skipped there).

### Writer goes on after a full disk

- An append that fails to write (for example on a full disk) is undone, in memory and in the segment file, and the
  writer keeps accepting appends: the same batch is stored once space is freed, without a restart. A failed `fsync`
  still stops the writer, since what the file holds is then unknown.

### Verify: the footer's catalog copy

- `verify` compares the catalog blocks of every sealed segment with its footer's catalog copy, as format §3.6 requires,
  and reports `CatalogMismatch` or `CorruptCatalogBlock`, with no record lost.
- A full scan of a sealed segment (`verify`, server verification) now decodes its records with the footer's copy, as
  the indexed path already did: a damaged catalog block no longer made the whole segment unreadable to `verify`.
- Issues name their file as text; they used to show `{"Unix": [bytes]}`.

### MCP 2026-07-28

- `latticelog mcp` speaks MCP 2026-07-28: no `initialize` and no session. Each request states its version and
  capabilities in `_meta`; the server answers `server/discover`, adds `resultType` to its results and caching hints
  (`ttlMs`, `cacheScope`) to `server/discover` and `tools/list`, and rejects an unknown revision with `-32022` and the
  supported ones. An unknown tool is a protocol error (`-32602`) in that revision.
- Clients of 2025-11-25, 2025-06-18 and 2025-03-26 keep their handshake and replies unchanged, on the same process.

### MCP: compact replies

- `compact: true` on every tool that returns events: the store's reference prefix once (`ref_prefix`), one source at
  the top, no fields that repeat another, and only the untrusted paths the reply has. Opt-in; without it, replies are
  unchanged. Context packs, traces and deltas compact before spending their budget, so the same budget holds more
  events. In the investigation benchmark: 6 to 22 % fewer tokens with the same or more causes found.

### MCP: rare events

- `get_rare_events` lists the kinds of event (service and event name, or message shape) seen at most `max_count` times
  in a scope, with the first occurrence and the count of each. In the investigation benchmark it lets the tools find
  an INFO-level configuration change they missed before: 8 of 8 known causes with 16 k tokens, against 7 of 8 with 25 k
  for a context pack and 8 of 8 with 24.7 k for a careful shell user (1 M events with background warnings).

### Investigation benchmark (research)

- `research/next-generation/experiments/mcp_bench.py` measures tokens, calls and known causes found for four injected
  incidents, with text strategies (tail, grep, a careful shell user) against the MCP tools. Scripted, not a language
  model. Result: the tools find more than tail or grep at 26–56 % fewer tokens, but not more than a careful shell user,
  who needs one to three times fewer; the −80/−95 % goal is not met. Details in `docs/next-generation/BENCHMARKS.md`.

### MCP: deliveries without repetition and query costs

- `get_evidence_delta` returns a context pack without the events already delivered in a chain of calls, within a
  total budget for the chain. The state travels in `delivered_token`; the server keeps none, and the scope may change
  between calls.
- `explain_query_cost` says what a query would read (blocks, records at most, bytes, which index rules out what)
  without reading an event. `LocalStore::cost` gives the same from the library.

### Hostile log text

- Evidence and search documents list every field a log writer controls in `trust.untrusted_fields`: event and service
  names, contexts, operation and correlation ids, exception types and the summaries keyed by event or service were
  missing.
- Error groups with equal counts are ordered by their last occurrence instead of by fingerprint, which a log writer
  could choose through the message to push another group out of the top ones, or to take a context pack's budget
  from another error.
- A regression test sends a corpus of hostile log text through every MCP read tool (`tests/injection.rs`).

### Queries read only the blocks that can match

- A [block index](specs/block-index-v1.md) (`index/seg-*.lidx`) is written when a segment is sealed, recovered or
  compacted. Lookups by trace, operation or correlation id, exception type and attribute value or range skip the blocks
  that cannot match. It is optional and can be rebuilt: `latticelog index <dir> [--rebuild | --check]`.
- The native engine now uses what the footer already stated: the id filter of the segment, the events and services of
  each block, the catalog copy and the counts (`stats --by event|level` without a filter decodes nothing). 0.2.0-alpha.1
  to alpha.5 wrote them without reading them.
- Query replies add `stats.pruned_by`, `bytes_read`, `bytes_decompressed`, `index_bytes_read` and
  `segments_without_block_index`; `--explain` lists the index of each condition.

### Writing and opening

- Appending no longer copies the directory of the active segment, so the cost of small batches does not grow with it.
- Durable ingest flushes outside the writer lock: appends continue during a flush and join the next one.
- Imports, ingest and compaction write Contextual blocks (a block dictionary, deltas and inherited ids) instead of Raw
  ones. Every reader of format 0.1 onwards reads them.
- Opening a store reads its footers. The ingest checkpoint is saved when a segment is sealed, and a segment whose records
  add nothing to it is not decoded. Block contents are verified when they are read and by `verify`.
- The footer's copy of the catalog is compressed, which matters in segments with many schemas or contexts (−13 % on a
  dataset with 338 templates). Every reader since format 0.2 reads it.
- Compaction merges small blocks (up to 4,096 records) across segments, also inside a single segment that was written in
  small batches. Records are copied without going through JSON, and every one is read back and compared before the
  originals are deleted.
- Indexing a source that grows slowly continues one segment instead of sealing a new one in every pass. `verify` reports
  it as `open_segments`, and the list of sources counts its events.
- The background service no longer opens the index of a source whose files have not grown.

### Fixes

- A store whose newest segment was left without its header, or with a tail of zeros or garbage (a power cut), opens
  again. What was not a complete block is kept in `recovered/` and reported. Damage followed by complete blocks still
  stops the store, unchanged. Before, any damaged tail did.
- A server backup reads the ingest checkpoint before its snapshot, so a restored store never has cursors newer than its
  records.

## 0.2.0-alpha.5 — 2026-11-29

### Durable ingestion

- Durable HTTP ingest requests waiting for a synchronization share one commit per namespace. Each request receives
  `FsyncConfirmed` after its records are synchronized. `latticelog_ingest_flushes_total` counts the active-segment
  synchronizations performed by the ingest groups.

## 0.2.0-alpha.4 — 2026-11-28

### MCP context reports

- Context pages avoid constructing timeline rows that cannot fit. Continued
  requests reuse exact counts within the session when the source's files
  through the query watermark still match the original scan.

## 0.2.0-alpha.3 — 2026-11-28

### MCP Evidence v2

- MCP context packs and trace evidence accept byte or estimated token budgets
  for the entire structured document, three detail levels, event and group
  limits, and continuation across candidate windows.
- Multi-source MCP reads run in parallel within a shared worker limit.
  Evidence merges preserve source labels, stable event references, and the
  basis for explicit operation relationships.

### Fixes

- **Python SDK: processes that start together on an empty folder no longer crash.** The first process created
  `latticelog.source.json` and wrote it afterwards, so another process could read it empty and fail with
  `JSONDecodeError`. The manifest is now written whole and then linked into place, and readers wait up to 5 s for a
  manifest that an older SDK is still writing, then raise an error that names the file.
- **Service restart and stop wait for the old service.** A restart waits up to 10 s for the old service to release
  its lock, and a stop waits up to 5 s for it to remove its endpoint file. Before this, a start that followed at once
  could fail or find the old service's endpoint.
- Dependencies updated: `sha2` 0.11, `hmac` 0.13, `getrandom` 0.4, `base64` 0.23 and `toml` 1.2 in the native build;
  TypeScript 7, `pino` 10 and `winston` 3.19 in the TypeScript SDK.

## 0.2.0-alpha.2 — 2026-11-28

- **Linux: the executable runs on Debian 12 without a warning.** The 0.2.0-alpha.1 Linux executable was built
  against glibc 2.39, so on Debian 12 (glibc 2.36) it printed `weak version 'GLIBC_2.39' not found` on every
  start. It is now built inside Debian 12 and needs at most glibc 2.34.

## 0.2.0-alpha.1 — 2026-11-28

### Native implementation only

- **The .NET implementation is removed.** Its CLI, MCP server, per-user service and `latticelog-server`, the .NET SDK
  (`LatticeLogger`, the `[LatticeEvent]` source generator, the `ILogger` bridge, the NuGet packages), and their tests,
  benchmarks, lab and examples are gone; the native build provides the CLI, MCP server, service, web console and
  server. See [ADR-0001](docs/decisions/ADR-0001.md) for the historical SDK snapshot. Stores written by it keep working: the `.llog`
  format is unchanged.
- **The native Rust build is the only build** (`tools/llog-scan-rust`). Releases ship it under the standard asset names
  `latticelog-win-x64.exe`, `latticelog-linux-x64` and `latticelog-win-x64.msi`, with `SHA256SUMS`; the
  `latticelog-native-*` assets are gone, and `latticelog update` looks for the standard names.
  `scripts/install.sh --build` and `scripts/install.ps1 -Build` build with cargo.
- **`latticelog demo <dir> [--orders N]`** writes a deterministic demo store: a simulated `orders-api` service with one
  injected incident (2,000 orders → 8,042 records), and prints the incident's trace ID. It replaces the
  `examples/dotnet-console` demo.
- **SDK interop checks** moved to `tests/sdk/interop.py`: the Python, Rust, TypeScript and PHP SDKs ship to a real
  `latticelog-server` and write local sources that the MCP server finds by name.
- **CI rewritten** for the native build: `cargo fmt`, cargo tests on four OSes, the SDK test suites, golden files with
  `tools/pyllog`, the documented examples, the interop checks, a release build with a smoke test, the container,
  a backup drill, and `cargo audit` / `npm audit` with a CycloneDX SBOM. CodeQL analyzes Rust, Python,
  JavaScript/TypeScript and the workflows.
- **The Windows executable carries the LatticeLog icon** (Explorer, the Start menu shortcut and the MSI show it).

## 0.1.0-alpha.2 to 0.1.0-alpha.12 — 2026-11-21 to 2026-11-25

These versions were published in quick succession. Their changes are grouped by topic, the newest first.

### Public repository under the MIT license

- **Plain-text logs: lines before a file's first timestamp take the next timestamp instead of the import time.** A
  banner such as `# Run: … | Started: …` at the top of each file was dated at the moment of the import. That pushed the
  source's newest event to "now", and the console's default 24-hour view showed only those banners. Such lines now get
  the time of the first timestamped line after them (`latticelog.parse = timestamp_not_found_inherited_next`, looking
  ahead at most 10,000 lines). Input with no timestamp at all keeps the import time, now labelled
  `timestamp_not_found_import_time`. Sources migrated earlier keep their dates until they are migrated again.

- **Plain-text logs coloured by the terminal (ANSI escape codes) read correctly.** Console loggers such as structlog's
  wrap the timestamp and level in codes like `ESC[2m…ESC[0m`, and they stay in the file when the output is redirected.
  The text importer missed the timestamp and level of such lines: every line got the import time and no level. The
  console showed the body as `{"$bytes":"…"}`, and text search matched nothing.
  - The importer skips the codes when it reads the timestamp and level. The stored bytes are unchanged, so a raw export
    still gives back the original file byte for byte.
  - Friendly JSON (console, MCP, query output) shows a raw line that is valid UTF-8 as text, without colour codes or the
    CRLF `\r`. Other bytes keep the lossless `$bytes` form.
  - Text search, MCP messages and error-group fingerprints use the same text.
  - The console shows `—` for events without a level ("UNSPECIFIED" did not fit the column).
  - Sources migrated before this fix keep the import time as their timestamp. Delete and migrate them again.

- **Windows: a service started by Claude desktop is reachable from a terminal again.** Claude desktop is a packaged
  (MSIX) app, and Windows gives the processes it starts a private copy of what they create under AppData. A service
  auto-started by its MCP shim wrote `service.json` (and `config.json` changes) there. A `llog ui` from a terminal then
  read the real, stale token: the service refused it ten times a second, and the CLI started the scheduled task (which
  could not take the port) and waited 30 s + 30 s before failing.
  - The endpoint file and the lock for the default data folder now live in `%USERPROFILE%\.latticelog\service`, which
    Windows never redirects. Clients fall back to the old place, and the service also holds the old lock, so it
    still meets 0.1.0-alpha.9 during an upgrade.
  - A service whose writes are not redirected adopts what such a copy holds on start. Missing roots, allowlist entries
    and retention go into the real `config.json`, and the copy is renamed to `config.json.adopted-<time>`.
  - When a service answers but refuses the token, `llog ui`, `service start` and the MCP shim give up at once with a
    message, instead of starting another service and polling. The service logs refusals at most once a minute
    (previously one line per attempt). A service started from inside a package logs a warning.
  - Tests: rendezvous paths, legacy endpoint fallback, fail-fast on a refused token, adoption of a package copy.

- **TypeScript / Node.js SDK** (`sdks/typescript`, npm package `latticelog`, ESM + type declarations, Node.js ≥ 20, no
  runtime dependencies):
  - Local mode writes the same service folders as the Python and Rust SDKs, so the CLI and MCP server find a Node.js
    service by name. `list_sources` reports it as `typescript-local`, and the console labels it *Service (Node.js)*.
  - Node.js has no portable file lock. A process claims `p-N` with an exclusive `LOCK` holding its pid, host and start
    time, and takes over only a LOCK whose process is certainly gone.
  - Server mode ships each process folder's own lines byte for byte with ingest protocol v1.
  - Typed values: safe integers → Int64, other numbers → Double, `bigint` → Int64/UInt64/Decimal, NaN bits, `Date`,
    bytes, `Map`, lone surrogates, and wrappers for UUID/decimal/duration/timestamps. Errors keep their class name,
    stack and `cause` chain.
  - Contexts and operations follow async code through `AsyncLocalStorage`.
  - Integrations: a pino destination that keeps the call's values typed, a pino transport (worker thread) and a
    winston transport.
  - The logging call only encodes. Batched writes and fsync run on libuv's thread pool, and records still queued are
    written at process exit.
  - Measured on one machine (`reports/typescript-sdk-v1.md`): 318–430 ns per call, against 1,216–1,395 ns for pino's
    async destination; p50 300 ns. Under a flood on an HDD, the bounded queue dropped records (counted) during writer
    stalls. On the SSD, and at a steady 100k records/s on the HDD, it dropped none.
  - Tests: node:test suites (32 tests), plus `SdkTests`/`SourcesTests` against the real server and catalog, and a
    `typescript-sdk` CI job (Node.js 20 and 24, Linux and Windows).
- **Rust SDK** (`sdks/rust`, crate `latticelog`, Rust ≥ 1.89): local mode writes the same service folders as the
  Python SDK (`latticelog.source.json`, `p-N`, dense sequences, recovery, retention), so the CLI and MCP server find a
  Rust service by name; `list_sources` reports it as `rust-local` and the console labels it *Service (Rust)*. Server
  mode ships each process folder's own lines byte for byte with ingest protocol v1 (gzip, CRC-32, retries with jitter,
  413 split, 409 resend, `cursor.json`). Integrations: a `tracing` layer (spans → contexts, `operation_id` →
  operations) and a `log` bridge with typed key-values; typed values (UInt64, Decimal with scale, UUID, timestamps,
  bytes, ordered maps, raw UTF-16). Hot path: encoding into a reused thread-local buffer and one short lock per record;
  file I/O and fsync on background threads. Measured on one machine: 4.6 M records/s end to end with one thread, 216 ns
  per call, 0.18 ns for a disabled level (`reports/rust-sdk-v1.md`). Tests: the crate's own (33) plus
  `SdkTests`/`SourcesTests` against the real server and catalog; a `rust-sdk` CI job (fmt, clippy, tests on Linux and
  Windows).
- **Docs and onboarding for a public launch:**
  - the README is now a short landing page: a real incident investigated in three commands, a five-minute quick start,
    measured benefits with links to their reports, a comparison with Serilog/NLog/Seq/OpenTelemetry/Loki, benchmarks
    with their hardware and limits, an architecture diagram and a status table. The long sections moved to
    `docs/guides/install.md` and `docs/features.md`;
  - new guides in `docs/guides/`: getting started, ASP.NET Core and `ILogger`, MCP setup (Claude Code, Cursor, Claude
    Desktop, VS Code), investigating an incident with an agent, migrating from text logs, troubleshooting; plus
    `docs/benchmarks.md`, `docs/comparison.md` and a docs index;
  - new example `examples/aspnetcore`: a minimal API with the `ILogger` bridge and `[LatticeEvent]` side by side, and
    a `--smoke` self-check;
  - `scripts/check-examples.sh` runs the commands the docs show; CI runs it on every platform, and the independent
    reader now also verifies the `v0.3` golden files;
  - logo, GitHub social preview image and real console screenshots in `docs/assets/`
    (`scripts/render-assets.ps1`, `scripts/screenshots/`);
  - the web console updates itself: the service pushes a change (Server-Sent Events on `/v1/changes`, same token)
    after a background pass that found new events, a new source or an error, and every open tab refreshes only what
    it shows, in place. The Search list refreshes when you are at the top; while you read an event or scroll further
    down, a "New events · Show" button waits instead. Busy sources refresh at most every 3 s; hidden tabs catch up when
    shown. While a console is open the service checks every 2 s instead of 5 s. The status reads "Live";
  - the console opens in Sources, and a reload keeps the tab, folder and source you were on. Clicking the tab you are
    already on no longer reloads it;
  - new visual identity: the `//` mark on a blue-to-violet tile is the icon of the executable, the installer and the
    console's top bar; a new README banner, and the `//log` wordmark in `docs/assets/wordmark.png` (light backgrounds)
    and `wordmark-dark.png`;
  - `llog update`, `llog setup` and `setup --uninstall` print a styled summary on a terminal: the brand mark, aligned
    fields, ✓/!/› status lines, a download progress bar and a "Next" list. Redirected output and `NO_COLOR` get the same
    words with no escape codes. On Windows, colors in Windows Terminal, VS Code and other modern terminals; the classic
    console window gets plain output. The console code page is never changed;
  - `SUPPORT.md`, a Question issue template, and a first-contribution path in `CONTRIBUTING.md`.
- **Windows installer (MSI)** with a setup wizard: welcome, license, a *Custom Setup* tree (background service, PATH,
  and the AI tools to connect: Claude Desktop, Claude Code, Cursor, VS Code, preselected when found), install, and a
  finish page that opens the console. Per-user, no administrator rights; it appears in *Settings → Apps*. It runs
  `latticelog setup` with the chosen options and `setup --uninstall` when removed. Built with WiX 5
  (`installer/windows`, `scripts/build-msi.ps1`). Every release now attaches `latticelog-win-x64.msi`, after CI has
  installed and uninstalled it on a clean runner (`scripts/test-msi.ps1`, also run by the new `installer` workflow on
  pull requests). New `setup --uninstall --keep-files`, which leaves the files for the MSI to remove.
- **One-line installer**: `irm .../scripts/install.ps1 | iex` (Windows) and `curl -fsSL .../scripts/install.sh | sh`
  (Linux x64) download the newest release, refuse it unless it matches `SHA256SUMS`, and run `latticelog setup`. From a
  checkout the scripts still prefer a local build; new `-Download`/`--download`, `-Version`/`LATTICELOG_VERSION` and
  `-DryRun`. The Windows script runs in Windows PowerShell 5.1 and never closes the window it was piped into.
- **A histogram that tells you something** (web console, Search):
  - **Errors in red:** each bar shows its errors as a red part, so you see when things went wrong, not only how
    busy it was.
  - **Log scale:** when one period dwarfs the rest, heights switch to a log scale (marked "log scale"), so quiet
    days stay visible.
  - **Summary line:** the header names the busiest period and the total number of errors.
  - **Tooltip:** hovering a bar shows its period, events and errors. Clicking a bar zooms in on that period.
  - **Day labels:** day bars are named by their (UTC) date instead of "May 7 19:00".
  - **Hide:** a button folds the chart away, and the browser remembers it.
  - **Cleaner drawing:**
    - thin columns (at most 24 px) with air between them, rounded tops and square at the baseline;
    - flat colors;
    - errors stacked at the bottom after a 2 px gap;
    - hairline gridlines with value labels (1, 10, 1K… on the log scale);
    - about six dates along the time axis;
    - a legend.
  - **Other charts:** the explorer's spark chart and the Overview bars lose their gradients too.
- **Web console redesign** (`llog ui`):
  - **Theme:** follows the system, with a header button that switches between System, Light and Dark (remembered
    per browser). The dark theme is deep graphite and the light one crisp white, both with an indigo accent.
  - **Layout:** a translucent header, segmented tabs and a status pill. Cards have more depth. Stat cards get
    accent lines and larger numbers.
  - **Charts:** histogram and level bars use gradients.
  - **Lists:** level pills carry a status dot. Source icons sit on tinted tiles.
  - **Polish:**
    - shimmering placeholder rows while a search runs;
    - a blurred backdrop behind `Ctrl+K`;
    - thin scrollbars;
    - short entrance animations, turned off when the system asks for reduced motion.
  - **Phone width:** the tabs and level filters scroll sideways instead of widening the page.
  - **Simpler search:**
    - the box just says "Search logs…";
    - **+ Filter** adds a filter without query syntax: pick Service, Event, Exception type or "Has a trace", then
      one of the values found in the current results, with its count;
    - filters show as readable chips ("Service: gateway");
    - the **?** button opens Quick searches, one-click buttons in plain words: Only errors, Errors and warnings,
      With an exception, Part of a trace, Last hour, Start over. The filter syntax is folded under
      "For experts", as what-to-type recipes with a Try button.
  - **Infinite scroll** replaces "Load more":
    - the next page loads as the list nears its end, with placeholder rows meanwhile;
    - the list ends with "End of results · N events";
    - a floating **Top** button (or `Home`) returns to the top.

- **Faster web console and time histograms.**
  - **Time histograms** (`/v1/stats?bucket=`, `latticelog stats --bucket`) now count every block whose records all
    match and fall into one bucket straight from the segment's footer directory, without decoding it. This works
    with no filter, with time bounds and with `level >= X`. Over 1.76 M events, the whole-source histogram the
    console draws on every search went from about 510 ms to 4 ms with daily bars, and to 23 ms with 5-minute bars.
    The counts are unchanged.
  - **Bucket keys** are formatted once per bucket instead of once per record.
  - **Source explorer:** the list only puts the visible rows in the page (virtual scrolling). Per-source search
    text, folder and newest-event time are computed once, and sorting and numbers use shared `Intl` formatters.
    With 3,000 sources, a full redraw went from about 215 ms to 9 ms, and re-sorting from 184 ms to 7 ms.
  - **Overview** draws each count as it arrives, instead of waiting for the slowest (the per-service count reads
    every event).
  - **Counts are reused for 20 s** when moving between views. Search and Refresh always count again.

- **Source explorer in the web console** (`llog ui`): the source drop-down is replaced by a Sources view laid out like
  a file explorer. A folder tree (registered roots and their subfolders, latticelog.toml projects, migrated logs by the
  original file's folder, plus All, Pinned and Recent), a sortable list with events, size, newest event and an
  active/idle/no-data marker, a breadcrumb, a search across every folder, and a details pane (events over time, level
  mix, path, retention, last indexing error) with Open logs, Errors and Overview. `Ctrl+K` jumps to a source by name
  from anywhere. With several sources and none chosen, the console starts in the explorer. New service route
  `GET /v1/sources` (`?refresh=1` rescans the roots).

- **`llog update`** installs the newest GitHub release: it downloads the executable for the platform and `SHA256SUMS`,
  refuses a hash mismatch, and runs the new version's own `setup`. Data, config and MCP entries are kept. `--check`
  only reports; `--version` and `--prerelease` pick a release. New workflow `release.yml` publishes a release (Native
  AOT executables for Windows x64 and Linux x64, plus `SHA256SUMS`) when a `v*` tag is pushed. A hyphenated tag
  becomes a pre-release. `latticelog --version` now reports the version the executable was built as.
- **Fixed (found on a real Windows install):**
  - `roots`/`allow` changes made from inside a packaged app (such as Claude Desktop) never reached the service. Windows
    redirected the write into the app's private copy of AppData. Config commands now send the change to the running
    service, which writes the file it reads (new line-protocol operation `config`), and warn when they write from
    inside a package.
  - `setup` failed with "access denied" while an editor was running `latticelog.exe mcp`. It now moves the running
    executable aside and cleans the old copy up later.
  - With `LATTICELOG_CONFIG_DIR`/`LATTICELOG_DATA_DIR` or `--config-dir` set, the MCP shim woke the user's registered
    service and waited about 15 s for it. It now starts its own.
- **Install once: background service and single-file install** ([`specs/local-sources.md` §6](specs/local-sources.md#6-background-service),
  new library `LatticeLog.Service`, README "Install once"):
  - `latticelog service run|start|stop|restart|status|install|uninstall|ui`: one per-user process on 127.0.0.1
    (token-protected, endpoint file in the data folder) that owns the catalogs. It does background refresh and Python
    indexing, follows `follow=true` migrations, and compacts and applies per-source retention
    (`latticelog sources retention`) to LatticeLog's own stores only. All of its writes share one gate, so concurrent
    editors no longer contend for index locks. Registration is per user, with no administrator rights: a Task
    Scheduler logon task running a console-less copy (`latticelogw.exe`) or the Run key, a systemd user unit, or a
    launchd agent.
  - `latticelog mcp` is now a thin stdio shim to the service, which it starts when it is not running. It falls back to
    in-process when the service cannot start (`--no-service` forces it). It survives a service restart by
    reconnecting, replaying `initialize` and resending in-flight requests. Tools and results are unchanged;
    `list_sources` adds `served_by`.
  - `latticelog service status` shows sources, last indexed time, disk use and errors. `/ui` (the web console) and
    `/v1/status` are served on loopback, with Host-header checks against DNS rebinding.
  - `latticelog setup`: copies the Native AOT single-file executable to a per-user folder and onto `PATH`, registers
    and starts the service, and runs `mcp install` for the chosen clients. `latticelog setup --uninstall` undoes it,
    and `mcp uninstall` removes one entry. Scripts: `scripts/publish-aot.ps1`, `scripts/install.ps1`,
    `scripts/install.sh`, `scripts/smoke-aot.ps1|.sh`.
  - Short command `llog` (installed by `setup` next to the executable) and `llog ui`, which opens the web console in
    the browser; one-letter flags `-o`, `-h`, `-y`.
  - CI builds the AOT executable for win-x64 and linux-x64 and smoke-tests list_sources and get_error_groups with
    dotnet removed from PATH, then again in containers without .NET (Windows Server Core, Debian).
  - `StoreWriter.ApplyRetention(..., keepNewest)` and `SourceCatalog` thread safety (snapshot warnings, serialized
    discovery) support the service.

- **Developer flow: logs by service name** ([`specs/local-sources.md`](specs/local-sources.md), new library
  `LatticeLog.Sources`, example [`examples/developer-flow`](examples/developer-flow)):
  - Python **local mode** without a server: `latticelog.open(folder, service=..., environment=...)` writes official
    `latticelog.jsonl` v1 records next to a `latticelog.source.json` manifest, one `p-N` subfolder per live process
    (shown as one source), dense sequence across restarts, durability modes, retention by age/size that never deletes
    the file being written.
  - `latticelog.structlog_processor(log)`: one line in `structlog.configure`; `event` → event name, other keys typed
    attributes, exceptions with their real Python type. `LatticeLogHandler` keeps structlog's event dict under
    `ProcessorFormatter.wrap_for_formatter` instead of flattening it with `getMessage()`.
  - Discovery by name: `latticelog roots add|remove|list`, optional project `latticelog.toml` (`roots`, `[sources]`,
    `[migrate] allow`), `latticelog sources`. Python folders get an incremental `.llog` index (checkpoints per file,
    complete lines only, crash-safe, no duplicates); .NET stores are read directly.
  - MCP: `latticelog mcp` without a store serves every source; new `list_sources`; every tool takes `source` (name,
    list or `*`), results merged by time and tagged with their source; composite cursors page across sources.
    `latticelog mcp <dir>` keeps the single-store, read-only server.
  - Migration on request: `preview_migration` (read-only: format, line count, 5 samples as stored, field mapping,
    estimated size, loss report) and `migrate_logs` (`readOnlyHint: false`, `destructiveHint: false`): only inside the
    registered roots or the allowlist (`latticelog allow add`), originals never modified, staged then registered by one
    rename (a cancelled run leaves nothing), idempotent with rotation/truncation detection, unparsed lines kept as
    text, compaction at the end, progress and cancellation over MCP. CLI parity: `latticelog migrate <path|glob>
    --name <source> [--follow] | --preview`. A copy of a real 378 MB structlog file: 1,762,702 records, 7.9 MB, 7 s.
  - `latticelog mcp install --client claude-desktop|claude-code|cursor|vscode` merges the client configuration, asks
    before overwriting an entry and keeps a backup.
  - `JsonlExchangeReader.ReadLine` parses one line at a time (resumable reads; a malformed line can be kept as text).
- **Format `.llog` 0.3: block summaries.** The footer now records, for each Records block, the severities, events
  and services it contains (`specs/llog-format-v0.md` §7.4), so `level >= ERROR`, `event = '…'` and `service = '…'`
  skip individual blocks instead of only whole segments. The footer gains a tagged extension area that readers skip
  when they don't know a tag, so later additions won't break 0.3 readers. 0.1/0.2 segments stay readable and gain
  summaries when compacted or re-imported; 0.2 readers fall back to a full scan of 0.3 segments, and an older store
  writer must not open a 0.3 store (it keeps every record but moves the 0.3 footers to `recovered/` and rewrites
  them). New golden files in `tests/GoldenFiles/v0.3/`, and `pyllog` recomputes the summaries from the decoded
  records. On a real 1.76M-record structlog store (1 segment, 431 Records blocks), `level >= ERROR AND event = '…'`
  now decodes 4,096 records in ~12 ms to the first hit, down from 1,687,552 records in ~500 ms; the footer grows by
  2.2 KB.

- **MIT** license (`LICENSE`): the project is free and open, with no commercial editions. Package metadata
  (`PackageLicenseExpression`, repository) in `Directory.Build.props`, `pyproject.toml` and `composer.json`.
- Clean-up before publishing: zero build warnings (`CancellationToken` ordering, `Dispose` of the wrapper stream, the
  LL0007 diagnostic message) and a `.gitignore` that no longer hides `sdks/php/bin/`.
- Two timing-sensitive tests made deterministic; whitespace formatting enforced in CI; community files, issue forms,
  PR template, CODEOWNERS and Dependabot.
- All documentation translated to English.
- **TLS tested end to end** (`TlsTests`, on Linux, macOS and Windows): forwarder and read API over HTTPS with a real
  certificate; an untrusted client and plain HTTP are refused.
- **Docker image built, scanned and smoke-tested in CI** (`container` job, `deploy/smoke-test.sh`): Trivy scan, health
  over HTTPS, ingestion with the Python SDK, queries, non-root user, data kept across a restart. The Dockerfile now
  gives `/data` to the non-root user (a fresh volume was not writable) and ignores `global.json` in the image build.
- **Fixed (found by CI on macOS)**: a reader could open a segment that the writer had just created but not yet given
  its header, and `Aggregate` failed with `File shorter than header`. New segments are now staged as `*.llog.tmp` and
  renamed once the header is written; `Aggregate` and `GetBySequence` report an unreadable segment as a coverage issue
  like `Execute` already did.
- **Fixed**: the incremental tail reader treated a frame that was briefly unreadable during a slow fsync as corruption
  after 50 polls and fell back to a full scan. The threshold is now a time (`StoreTail.StallTimeout`, 2 s, replacing
  `StallLimit`), and `StoreTail.LastFullScanReason` says why a full scan happened.
- **Fixed**: when the tail reader moved to the next segment and a segment's index was briefly unreadable (being
  sealed), it could jump to a later sealed segment and skip a range; the gap check then forced a full scan. It now
  reads the older, still-unreadable segment first, and an internal discontinuity resets the incremental position.
- **CI on ARM64** (Linux `ubuntu-24.04-arm`, in addition to macOS ARM64) and **CodeQL** static analysis (C#, Python,
  JavaScript and workflows) on every PR, on `main` and weekly.
- **Backup restore drill on every CI run**: a backup taken on Linux x64 is restored on Windows x64, macOS ARM64 and
  Linux ARM64, verified, compared record by record with the source and written to.
- New tests: a full writer queue answers 503 with `Retry-After` and the refused batches are stored exactly once on
  resend; a full producer spool refuses and counts new records, deletes nothing and still ships what it stored.
- Test stability: the replication test waits for the replica's deduplication cursor, which is published after the
  shared flush, instead of its last sequence.
- Test stability: the token quota test runs with a frozen quota clock (an internal `ServerOptions.QuotaClock`) and the
  bucket arithmetic has its own fake-clock test; the crash test waits for the child's first acknowledgement before its
  random kill delay instead of assuming the process starts within 250 ms.
- **Fixed (found importing a real structlog log)**: JSONL import used structlog's `event` key as the event name even
  when it held free text, so every log sentence became its own event. `event` is now the event name only when it looks
  like an identifier; free text becomes the body.
- **Fixed**: Python tracebacks imported with the exception type "Traceback (most recent call last)". The type and
  message now come from the line after the last frame (`httpx.HTTPStatusError: …`).
- **Fixed**: `overview` reported at most 10,000 `error_events` and `errors` at most 10,000 `matched_events` (the
  grouping candidate limit). Both totals are exact now, and the documents say how many events the groups were built
  from. Error groups without a body show the exception message, and Markdown shows each group's event and exception
  type.
- `query --explain` states that severity, event, service and key filters skip whole segments only.

### Operations, security, replication and SDKs (P17–P24)

- **Retention** by age or size: whole sealed segments, oldest first; journaled before deletion and never touches the
  active segment. CLI `latticelog retention` and `POST /v1/admin/retention`.
- **Online administration** without stopping ingestion: compaction, verification, **privacy erasure**
  (`/v1/admin/erase`, rewrites without leaving a trace, and resends do not bring the data back) and a verified **hot
  backup** (`/v1/admin/backup`, `latticelog backup`).
- **Faster ingestion**: binary body (`body_encoding = 2`, a Lattice-S mini segment), 2.0–3.4× faster than JSONL on
  4 CPUs; decoding moved off the writer thread. Automatic fallback to JSONL when the server answers 415.
- Incremental **Forwarder** (`StoreTail`): no longer re-reads the active segment on every poll.
- **Security**: audit log (`data/audit/*.jsonl`, CRC per line) of admin actions, reads and authentication failures;
  a brake at 20 failures/min per address; `nosniff`/`no-referrer` headers; JSON 500s without internal details;
  `server.key` with mode 0600.
- **Asynchronous replication** (`--replicate-to`): one forwarder per namespace; the replica deduplicates after a
  producer failover using provenance.
- **Operations**: `GET /metrics` (Prometheus), a web console at `/ui` (strict CSP, never renders log text as HTML),
  runbooks.
- **SDKs**: Python (`logging`, durable spool, background shipping) and PHP (spool shared across processes with `flock`,
  shipped at the end of the request).
- **Queries**: `attributes.<name>` is an alias of `attr.<name>`. A segment deleted while a query runs is reported as a
  coverage issue instead of being skipped silently.
- Fixed before release: a retry of the incremental forwarder could declare a false gap and lose data.

### Query server v1 (P17) and multi-producer load

- `latticelog-server` (replaces `latticelog-collector`):
  - **namespaces** `tenant/project/environment`, with an isolated store per namespace;
  - **tokens** with `ingest`/`read`/`admin` scopes and allowed namespaces.
- Read API (`specs/server-api.md`):
  - search with coverage and **HMAC-signed, expiring** cursors;
  - event, related, trace, stats, overview, error groups, context pack and schema;
  - paginated lossless export;
  - segment catalog, and health with details for admins.
- Read/ingest separation: query semaphore, per-token concurrency, timeout and a scanned-records cap with an explicit
  partial result.
- Arrival time (`observed_time`) set by the server and included in the JSON output.
- `deploy/Dockerfile` (chiseled, non-root; not built yet) and `docs/deploy/single-node.md`.
- Measured with 1–64 producers: group commit of up to 27 batches per fsync and a peak of ~600k records/s with 4
  producers. With producers and readers at once, they compete for CPU ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/ingest-v1.md) §3–§4).
- **Platform finding**: the reference machine (i9-14900KF, microcode 0x11D) corrupts memory under load on many
  cores, also without LatticeLog (`tools/platform-stress`). Concurrency measurements are taken with a limited CPU set.

### Remote ingestion v1 (P16)

- Protocol v1 (`specs/ingest-protocol.md`, ADR-0009): HTTP `POST /v1/ingest`, a 48-byte binary envelope (producer,
  local sequence range, record count, encoding, compression, CRC-32) and a `latticelog.jsonl` body, optionally gzipped.
- `LatticeLog.Ingest`: `IngestClient` and `Forwarder`. The local store is the spool, with one cursor per endpoint.
  Retries with exponential backoff, jitter and `Retry-After`; oversized batches are split and gaps are resynchronized.
- `LatticeLog.Server` + `latticelog-collector`:
  - **deduplication** by (producer, local sequence), rebuilt from stored data after a crash;
  - **group commit** with the ACK level actually reached and an `ingest` provenance context;
  - **access**: SHA-256-hashed tokens with hot rotation, per-token quotas (429), bounded queue (503);
  - **limits** on size, decompression, ratio and line length; TLS required off loopback.
- Tests: lossy network (request and response), collector crash without a checkpoint, duplicate/overlap/gap rules,
  security and limits, rotation and quotas. Measured: ~180–217k records/s and p50 ACK of 12–15 ms per 5,000-record
  batch on loopback ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/ingest-v1.md)).

### Background durability

- **Root cause of the writer-thread stalls found**: storage latency spikes (fsync up to 5.3 s, seals up to 3.8 s on an
  SSD at 98 % capacity) plus the NTFS rule that a write waits while the same file is being flushed. GC pauses are ruled
  out (≤ 6.6 ms). New instrumentation: `LatticeLoggerOptions.SlowWriterOperationThreshold`,
  `StoreWriterOptions.Diagnostics` and `latency --diag`.
- **Background durability** (`StoreWriterOptions.BackgroundDurability`, on by default): sealing rotated segments and
  the periodic Balanced fsync move to a store-owned thread (FIFO, merged requests, sticky failure).
  `StoreWriter.DurableSequence`, `RequestBackgroundFsync` and `PendingDurabilityWork` are new.
  `IRecordSink.RequestBackgroundFsync` and `IRecordSink.DurableSequence` have default implementations.
  `SegmentWriter` writes with `RandomAccess`.
- Result: 1 producer at 500k/s goes from 4/12 runs with a stall to 0/12. With 4 producers, stalls remain when the disk
  takes seconds to flush ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/latency-v1.md) §4).

### SDK hardening (P14)

- **Real crash tests**: a child process (`tests/LatticeLog.CrashHarness`) is killed mid-write 3 times per mode
  (Fast/Balanced/Durable) with segment rotation; no acknowledged record is lost, the store is left as a prefix with no
  gaps or duplicates, and recovery is clean.
- **Hot path**: the queue becomes a preallocated bounded ring (`BoundedRing`) where the position is the acknowledgement
  ticket (no `SortedSet` on the writer thread); a record pool (`LogRecordPool`) for generated events, `WriteEvent` and
  the free-text API; allocation-free redaction. Typed event: 189 → 56 ns and 417 → 5 B per event; free text:
  252 → 63 ns and 340 → 105 B ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/benchmarks-hotpath.md)).
- `IRecordSink.RetainsRecords` (default `true`): a sink that does not retain records allows them to be recycled.
  `StoreWriter` returns `false`.
- `QueueCapacity` is rounded up to a power of two, the ring is allocated when the logger is created (16 B per slot) and
  the maximum drops from 100 M to 16,777,216.
- `BalancedFsyncBytes` (optional, 0 = off): an extra volume-based fsync in Balanced mode.
- **Fixed-rate latency**: new `latency` mode in the benchmarks project (exact p50/p99/p99.9/max, service and response
  time relative to the schedule). Open finding: writer-thread I/O stalls of 0.1–2 s in Balanced at 500k events/s on the
  reference machine ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/latency-v1.md)).
- **Trimming/AOT**: the `IsAotCompatible` analysis was never active (it was evaluated before `TargetFramework` was
  known); moved to `Directory.Build.targets`, with IL trimming/AOT warnings as errors under `src/`. Fixed reflection-based
  JSON serialization in the CLI, query cursors (source generator, same JSON) and MCP. The trimmed CLI works (verify,
  inspect, query with a cursor, stats, context, MCP). Real Native AOT is verified in CI (Linux).
- Local **NuGet packages** (9 packages + symbols); `LatticeLog.Core` bundles the generator; the CLI as a `dotnet tool`
  (`LatticeLog.Cli`). Not yet published to NuGet.
- **Loghub-2.0** (CC-BY-4.0) downloaded with approval and verified by MD5; new `loghub` lab experiment
  ([historical report](https://github.com/lreyesm1999/LatticeLog/blob/6aaaab040f123cb4ee89c16f33b6f6ad2d8723da/reports/loghub2-v1.md)).
- Open segments: catalog risk analyzed (a crash cut never leaves orphaned records, tested); no format change (ADR-0006).

### `.llog` format 0.2

- **P04-R1 mitigated**: the footer of every sealed segment stores a compressed copy of the schema and context catalogs;
  a corrupt catalog block no longer loses records (it is still reported). Readers check catalog blocks against the copy.
- Catalog blocks are DEFLATE-compressed when the segment uses compression (on the `inventory` workload, with one
  context per operation, total size drops by 30 %).
- Random access to a block no longer needs to read the preceding catalog blocks.
- Compatibility: 0.1 files are still read (frozen `v0.1` golden files); a 0.1 reader treats a 0.2 segment as unsealed
  and walks it sequentially.
- Independent Python reader updated; `verify-golden` accepts several folders.

## 0.1.0-alpha.1 — 2026-11-18 (not published as a release)

First version of the local engine.

- Event model (typed values with exact fidelity, immutable contexts, trace context, exceptions).
- Logger: bounded MPSC queue, writer thread with group commit, Fast/Balanced/Durable modes, verifiable ACK, saturation
  policies, counters for every loss, redaction before persistence, scopes/operations, `Activity`.
- Roslyn generator for typed events with diagnostics LL0001–LL0007 and a schema lock file.
- `.llog` format v0.1 (specified in `specs/llog-format-v0.md`), Raw, Lattice-S and Lattice-C codecs, optional DEFLATE,
  footer index with a bloom filter, frozen golden files and an independent Python reader.
- Local store: rotation, quota without automatic deletion, single-writer lock, journal, recovery of torn tails,
  quarantine, atomic and resumable compaction with record-by-record verification.
- Queries (typed DSL, index pruning, stable cursors, EXPLAIN, aggregations from indexes).
- `latticelog.evidence.v1` evidence: overview, trace, related, error groups, Context Pack with budget and coverage,
  safe Markdown.
- Interoperability: lossless exchange JSONL, OTLP/JSON (export/import with a loss report), structured JSONL
  (CLEF/pino), byte-exact text; `Microsoft.Extensions.Logging` bridge.
- `latticelog` CLI (18 commands) and a read-only MCP server over stdio.
