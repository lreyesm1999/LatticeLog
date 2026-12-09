# Quickstart: a LatticeLog server in five minutes

One container (or one executable), no compiling, HTTPS from the first start, no default password. At the end an
application sends records with an SDK and you read them in the console.

Measured on the reference machine with `deploy/quickstart-test.sh` (empty volume → first records readable): see
[Measurements](#measurements). The image must already be on the machine or downloadable; the time to pull it depends
on your connection and is not included.

## 1. Start

**Container** (Docker 20.10+ or Podman; `linux/amd64` and `linux/arm64`):

```bash
docker run -d --name latticelog -p 7400:7400 -v latticelog-data:/data --restart unless-stopped \
  ghcr.io/lreyesm1999/latticelog-server:alpha
```

or with Compose: `docker compose -f deploy/compose/compose.yaml up -d` (the [other Compose files](../../deploy/compose)
cover local development, production with your own certificate, and a reverse proxy with automatic Let's Encrypt).

On the first start, with an empty volume, the server:

- makes a self-signed certificate in `/data/tls/` for `localhost`, `127.0.0.1` and `::1` (add names with
  `-e LATTICELOG_TLS_NAMES=logs.internal,10.0.0.5`; it is only read when the certificate is made);
- listens on HTTPS (port 7400) and has **no administrator**: no token exists, so nothing can be read, written or
  administered until you finish the setup;
- writes a one-time **setup code** to `/data/setup-code` (valid one hour). The log says where it is, never the code.

**Executable** (Windows x64, Linux x64/arm64, macOS arm64; from the
[releases](https://github.com/lreyesm1999/LatticeLog/releases), checked against `SHA256SUMS`, see
[distribution](../deploy/distribution.md)):

```bash
latticelog-server init --data ./latticelog-data          # server.toml, certificate, first admin token (shown once)
latticelog-server serve --data ./latticelog-data
```

`init` is the headless path: it creates the admin token directly, so there is no setup code to enter. Run it with the
server stopped; running it again only completes what is missing. `--namespace shop/web` also creates an ingest token.

## 2. Create the administrator

Get the code from the machine that runs the server, which proves you operate it:

```bash
docker exec latticelog latticelog-server setup-code
```

Open `https://<host>:7400/ui`. The browser warns about the self-signed certificate: compare its SHA-256 fingerprint
with the one the server logged (`docker logs latticelog | grep TLS`) before you accept it, or use your own certificate
([TLS](../deploy/tls.md)). The console shows **Set up this server**: enter the code. It creates the first admin token
and shows it **once**: store it in a password manager, then continue into the console.

Without a browser: `curl --cacert cert.pem -d '{"code":"…"}' -H 'Content-Type: application/json' https://localhost:7400/v1/setup`.

Ten wrong codes delete the code (then `setup-code --new` makes another); failed attempts also count towards the
per-address limit on failed authentications.

## 3. A token for your application

In the console: **Administration → Tokens → Create token**, scope `ingest` (add `read` if the application should also
query), namespace for example `shop/web`. Or with the admin API:

```bash
curl --cacert cert.pem -H "Authorization: Bearer $ADMIN_TOKEN" -H 'Content-Type: application/json' \
  -d '{"scopes":["ingest"],"namespaces":["shop/web"],"description":"shop web"}' https://localhost:7400/v1/admin/tokens
```

The secret is in the answer, once.

## 4. Connect the application

With the self-signed certificate, the application must trust that certificate. Copy it out of the server:

```bash
docker cp latticelog:/data/tls/cert.pem ./latticelog-cert.pem
```

**Python** (verified by `deploy/quickstart-test.sh`): the SDK uses Python's standard TLS, which reads `SSL_CERT_FILE`.

```bash
SSL_CERT_FILE=./latticelog-cert.pem python app.py
```

```python
import os, latticelog
log = latticelog.Logger("./spool", endpoint="https://logs.internal:7400", token=os.environ["LATTICELOG_TOKEN"],
                        service="shop-web", namespace="shop/web")
log.info("order {id} paid", event="order.paid", id=42)
```

The other SDKs ship to the same endpoint with the same token (see each SDK's README for its options) and trust the
certificate through the environment, verified by `deploy/sdk-trust-test.sh` (each one is also refused without it):

| SDK | trust the self-signed certificate with |
|---|---|
| [TypeScript](../../sdks/typescript) (Node) | `NODE_EXTRA_CA_CERTS=./latticelog-cert.pem` |
| [Rust](../../sdks/rust) (feature `tls`) | `LATTICELOG_CA_FILE=./latticelog-cert.pem` (replaces the bundled roots) |
| [PHP](../../sdks/php) | `SSL_CERT_FILE=./latticelog-cert.pem` (verified with PHP's stream transport; with the curl extension set `curl.cainfo` in php.ini, not verified) |

A certificate from a public authority (your own, or the
[reverse proxy](../../deploy/compose/compose.reverse-proxy.yaml) with Let's Encrypt) needs nothing on the clients.
TLS verification is never turned off.

## 5. See the records

The console (`/ui`, with the admin token or a `read` token) shows the namespace in **Sources**; open it to search.

## 6. Restart, upgrade, check

- `docker restart latticelog` stops cleanly (SIGTERM) and keeps everything on the volume.
- Upgrading is replacing the container on the same volume after a backup: [upgrade](../deploy/upgrade.md).
- `docker exec latticelog latticelog-server doctor` checks configuration, disk, certificate, tokens and the running
  server and prints fixes; `--json` gives a report without secrets that you can attach to an issue.

## Measurements

`deploy/quickstart-test.sh` runs this guide end to end against the image (the CI `container` job runs it on every
push): wrong setup code refused, setup with the code, ingest token, 200 records from the Python SDK, readable,
`docker restart`, container replaced on the same volume, no secret in the logs.

| | value |
|---|---|
| `docker run` → healthy (HTTPS, certificate made, image already local) | 4.6–8.7 s (3 runs) |
| `docker run` → first records readable (scripted, no human typing) | 12.7–16.6 s (3 runs) |
| Image size (linux/amd64, uncompressed) | 159 MiB |
| Server memory at the end of the test | 5.6–6.7 MiB |

Measured on 2026-12-08 on the Windows 11 reference machine (Docker Desktop, WSL 2 backend, data on an HDD-backed
volume). A person reading the guide and typing takes longer than the script; the guide targets five minutes from a
ready Docker to the first record.
