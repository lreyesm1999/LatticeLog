# Single-node deployment (P17-T15)

One machine, no Kubernetes. The native Rust `latticelog-server` receives data from the SDKs and serves queries.

## 1. Prepare

1. **Data** on a disk with plenty of space, ideally not the system disk. It holds `ns/<namespace>/` (one store per
   namespace) and `server.key` (the cursor signing key; include it in backups).
2. **TLS certificate** as a PFX. Off loopback the server refuses to start on plain HTTP unless you pass
   `--allow-insecure-http`, which is not recommended.
3. **Tokens**. For each secret:
   ```bash
   latticelog-server hash-token "<long random secret>"
   ```
   and a `tokens.json` with one token per application (`ingest`, limited to its namespace) and one per person or team
   (`read`). See `specs/server-api.md` §2.

## 2. Start

Build the native binary from the repository root with the same Rust toolchain used in the image.

```bash
cargo +1.100.0 build --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml --features server-pilot --bin latticelog-server
```

Run the binary from `tools/llog-scan-rust/target/release/`:

```bash
export LATTICELOG_CERT_PASSWORD='…'
latticelog-server --data /srv/latticelog --tokens /etc/latticelog/tokens.json --listen https://0.0.0.0:7400 --cert /etc/latticelog/server.pfx
```

Container (`deploy/Dockerfile`, with UID and GID 1654):

```bash
docker build -f deploy/Dockerfile -t latticelog-server:dev .
docker run -d --name latticelog -p 7400:7400 -v /srv/latticelog:/data \
  -v /etc/latticelog/tokens.json:/config/tokens.json:ro -v /etc/latticelog/server.pfx:/run/secrets/server.pfx:ro \
  -e LATTICELOG_CERT_PASSWORD='…' latticelog-server:dev
```

Check: `curl https://host:7400/v1/health` returns `{"status":"ok",…}`. With an `admin` token it also shows the details
of each namespace.

## 3. Applications

Applications write with an SDK in server mode ([Python](../../sdks/python), [Rust](../../sdks/rust),
[TypeScript](../../sdks/typescript), [PHP](../../sdks/php)), which keeps records on local disk and ships them to the
server. If the server is unavailable, data waits on the application's disk, which has its own quota.

## 4. Operations

- **Rotating tokens**: add the new token to the file, switch the clients, then remove the old one. No restart needed.
- **Upgrading**: stop the old server, preserve the data directory and configuration, then start the new binary or
  image. Recovery and deduplication run as namespaces are opened. Store format, event references, and producer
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
- The Docker image is built, scanned and smoke-tested over HTTPS on every CI run (`deploy/smoke-test.sh`, which you
  can also run locally). It is not published to a registry yet: build it from the repository.
