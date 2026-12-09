# TLS for latticelog-server

The server never serves plain HTTP on a network interface unless you say so (`--allow-insecure-http`), and the SDKs
and command-line clients never turn certificate verification off. Pick one mode; set it with `--tls`, `LATTICELOG_TLS`
or `[tls] mode` in `server.toml`.

| mode | when | how |
|---|---|---|
| `self-signed` | private networks, trials, the container's default | The server makes `tls/cert.pem` and `tls/key.pem` in its data folder once (ECDSA P-256, or RSA 2048 on Windows and macOS, whose TLS libraries need it; valid 397 days; names `localhost`, `127.0.0.1`, `::1` plus `--tls-name`/`LATTICELOG_TLS_NAMES`/`[tls] names`). Clients trust that file. |
| `pem` | your own certificate (company CA, public CA) | `--tls-cert chain.pem --tls-key key.pem` (PKCS#8 key), or `LATTICELOG_TLS_CERT`/`LATTICELOG_TLS_KEY`, or `[tls] cert`/`key` |
| `pfx` | a PKCS#12 file, as before 0.3 | `--cert server.pfx` (or `LATTICELOG_CERT`, `[tls] pfx`), password in `LATTICELOG_CERT_PASSWORD`, `LATTICELOG_CERT_PASSWORD_FILE` or `[tls] password_file` |
| `off` | loopback only (`http://127.0.0.1:7400`, development), or behind a TLS reverse proxy | with a network address it also needs `--allow-insecure-http` (`LATTICELOG_ALLOW_INSECURE_HTTP=1`) |

A certificate given explicitly (`--tls-cert`, `--cert` or their variables) wins over `LATTICELOG_TLS`, so the image's
default `self-signed` does not hide it. `latticelog-server doctor` loads the configured certificate and reports what
fails, naming the file; the server refuses to start with a certificate it cannot load.

## Self-signed: trusting it on clients

```bash
docker cp latticelog:/data/tls/cert.pem ./latticelog-cert.pem     # or <data>/tls/cert.pem for the executable
```

- Python SDK: `SSL_CERT_FILE=./latticelog-cert.pem` (verified in `deploy/quickstart-test.sh`).
- TypeScript SDK (Node): `NODE_EXTRA_CA_CERTS=./latticelog-cert.pem`; Rust SDK (feature `tls`):
  `LATTICELOG_CA_FILE=./latticelog-cert.pem`; PHP SDK: `SSL_CERT_FILE=./latticelog-cert.pem` (stream transport;
  with the curl extension, `curl.cainfo`, not verified). Verified by `deploy/sdk-trust-test.sh`.
- `latticelog-server admin|status|doctor`: `LATTICELOG_CA_FILE=./latticelog-cert.pem`.
- curl: `--cacert ./latticelog-cert.pem`.
- Browsers: accept the warning only after comparing the SHA-256 fingerprint the server logs at start
  (`TLS: self-signed certificate … SHA-256 …`, also printed by `init`).


**Renewal.** `doctor` warns 30 days before the certificate expires. With the server stopped, delete `tls/cert.pem`
and `tls/key.pem`; the next start makes new ones, which clients must trust again. Use `pem` with your own CA or the
reverse proxy to avoid redistributing a file.

## Reverse proxy and ACME

The server does not speak ACME itself. For a public certificate that renews by itself, put a proxy that does in front:
[`deploy/compose/compose.reverse-proxy.yaml`](../../deploy/compose/compose.reverse-proxy.yaml) runs Caddy (Let's
Encrypt) with the server on plain HTTP inside the private Compose network, not published. Behind a proxy every client
has the proxy's address, so the per-address limit on failed authentications applies to all clients together.
