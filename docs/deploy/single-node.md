# Single-node deployment (P17-T15)

One machine, no Kubernetes. The native Rust `latticelog-server` receives data from the SDKs and serves queries.

For a first server in a few minutes, follow the [quickstart](../guides/quickstart-server.md). This page is the
reference for a server you keep.

## 1. Prepare

1. **Data** on a disk with plenty of space, ideally not the system disk. It holds `ns/<namespace>/` (one store per
   namespace), `control.json` (namespaces, managed tokens, jobs), `server.key` (the cursor signing key), `server.toml`
   (optional configuration) and `tls/` (the self-signed certificate, when used). Back them all up.
2. **TLS**: self-signed (made by the server), your own PEM certificate, a PFX, or a reverse proxy
   ([TLS](tls.md)). Off loopback the server refuses plain HTTP unless you pass `--allow-insecure-http`.
3. **Administrator and tokens**: `latticelog-server init --data <dir>` creates the first admin token (shown once), or
   start the server and finish the first-run setup in the console with `latticelog-server setup-code`. Application
   tokens are then created in the console or with `latticelog-server admin tokens create`. A `tokens.json` with
   SHA-256 hashes (`latticelog-server hash-token`, `specs/server-api.md` §2) still works next to them.

## 2. Start

**Windows**: `latticelog-server-win-x64.msi` installs it as a Windows service with a setup wizard
([LatticeLog Server on Windows](windows-server.md)).

**Executable** from the [releases](distribution.md) (Windows x64, Linux x64/arm64, macOS arm64):

```bash
latticelog-server init --data /srv/latticelog --tls-name logs.internal
latticelog-server serve --data /srv/latticelog            # reads /srv/latticelog/server.toml
latticelog-server doctor --data /srv/latticelog
```

As a systemd service: [services](services.md).

**Container** (`ghcr.io/lreyesm1999/latticelog-server`, UID and GID 1654): the
[Compose files](../../deploy/compose) for standalone, production (own certificate, backups, secrets as files) and
reverse proxy. With a tokens file and a PFX, as before 0.3:

```bash
docker run -d --name latticelog -p 7400:7400 -v /srv/latticelog:/data \
  -v /etc/latticelog/tokens.json:/config/tokens.json:ro -v /etc/latticelog/server.pfx:/run/secrets/server.pfx:ro \
  -v /etc/latticelog/pfx-password:/run/secrets/pfx-password:ro \
  -e LATTICELOG_CERT_PASSWORD_FILE=/run/secrets/pfx-password ghcr.io/lreyesm1999/latticelog-server:<version>
```

Check: `curl https://host:7400/v1/health` returns `{"status":"ok",…}`. With an `admin` token it also shows the details
of each namespace.

## 3. Applications

Applications write with an SDK in server mode ([Python](../../sdks/python), [Rust](../../sdks/rust),
[TypeScript](../../sdks/typescript), [PHP](../../sdks/php)), which keeps records on local disk and ships them to the
server. If the server is unavailable, data waits on the application's disk, which has its own quota.

## 4. Operations

- **Rotating tokens**: add the new token to the file, switch the clients, then remove the old one. No restart needed.
- **Upgrading**: [upgrade](upgrade.md). In short: back up, stop the old server, keep the data directory, start the
  new binary or image. Recovery and deduplication run as namespaces are opened. Store format, event references, and producer
  acknowledgements carry over from the former .NET server. Start a new search to replace a pagination cursor issued
  by it.
- **Backups**: hot, with `POST /v1/admin/backup?ns=…` (start with `--backup-dir`) or `latticelog backup`; every copy is
  verified. Also keep `server.key` and the tokens file. Details and restore in `docs/operations/runbook.md`.
- **Retention, compaction, verification and privacy erasure**: online, without stopping, with `POST /v1/admin/…`
  (`specs/server-api.md` §5). Offline, `latticelog retention|compact|verify` still exist.
- **Metrics**: `GET /metrics` (Prometheus, admin token). **Console**: `https://host:7400/ui`. **Audit log**:
  `data/audit/`.
- **Capacity**: writes are serialized within each namespace. The native host defaults to eight concurrent reads,
  with at most four per token. Use `--max-readers` to tune the global limit. The
  [mixed workload results](../../tools/llog-scan-rust/README.md#schema-backed-workload) report durable ingestion
  with concurrent searches.

## 5. Known limits

- Optional replica with manual promotion and fencing of the old primary (`docs/operations/replication.md`); no cluster
  and no automatic failover. Without a replica, losing the disk loses whatever is not in a backup or in the producers' local stores.
- The Docker image is built, scanned and tested over HTTPS on every CI run (`deploy/smoke-test.sh`,
  `deploy/quickstart-test.sh`). Publishing to GHCR runs on the next version tag (`docs/deploy/distribution.md`).
