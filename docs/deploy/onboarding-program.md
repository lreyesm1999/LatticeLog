# Program: simpler deployment, installation and onboarding of the server

Goal: install, configure, administer and upgrade `latticelog-server` without compiling, with security by default.
Branch `deploy/onboarding` (2026-12-08). This page records the audit, the decisions, what was built and tested,
and what is still open. Nothing here is marked done without a test that runs.

## 1. Audit (before this program)

| area | state | notes |
|---|---|---|
| Server binary, `serve` options, env variables | **exists** | `--data --tokens --listen --cert(PFX)`, HTTPS required off loopback, graceful SIGTERM shutdown |
| Admin API, managed tokens (SHA-256, shown once, rotate, revoke, expiry, last used), audit | **exists** | `specs/server-api.md` §5a; kept as is |
| Admin console (`ui/`, en/es) with token management | **exists** | gained the first-run setup screen only |
| Namespaces, storage, backups (local, encrypted, S3), HA with manual promotion and fencing | **exists** | not touched; HA stays manual (owner decision) |
| `deploy/Dockerfile` | **partial** | non-root, `/data`, scanned and smoke-tested in CI, but needed a hand-made tokens file and PFX; no healthcheck; not published |
| `deploy/smoke-test.sh` | **exists** | kept: now covers the pre-0.3 compatibility path |
| TLS | **partial** | PFX only, made by hand with openssl |
| First run | **missing** | no way to start without writing hashes by hand; no setup flow |
| `init`, `doctor`, `status`, config file | **missing** | |
| Release executables of the server | **missing** | releases shipped only the per-user `latticelog` (win-x64, linux-x64) |
| Image registry, multi-arch, signing, SBOM, provenance | **missing** | |
| Compose files | **missing** | |
| systemd / Windows Service / launchd for the central server | **missing** | `latticelog service` is the per-user service, a different thing |
| Server quickstart | **missing** | `docs/deploy/single-node.md` started from `cargo build` |

## 2. Decisions

- **Setup secret on disk, never in logs.** The one-time code is in `setup-code` in the data folder (0600, one hour);
  reading it proves control of the machine or container. Logs say where it is. Ten wrong codes delete it; failures
  also feed the existing per-address brake. No default password exists anywhere.
- **Unconfigured means no token at all**, so every protected route answers 401 as before; no special-case code paths
  in the API. Only `/v1/health`, the console files and `/v1/setup` work.
- **`init` is the headless twin of the web setup** and needs the server stopped (data folder lock): no race with a
  web setup. Idempotent; it never prints an existing secret again.
- **Self-signed by default in the image**, HTTPS from the first start; certificates made by `rcgen` (ECDSA P-256; RSA 2048 on Windows, made by the `rsa` crate, because SChannel refuses ECDSA PKCS#8 keys; 397
  days) and served by the platform TLS library. No cryptography of our own. An explicit certificate wins over the
  image default; HTTPS with nothing configured still fails outside the image.
- **ACME via a reverse proxy** (Caddy Compose file), not inside the server: less code to secure, renewals handled by
  a tool built for it.
- **`server.toml`** in the data folder is optional; command line > environment > file. Unknown keys are refused.
  Secrets never go in it (`*_FILE` variables or files named by `password_file`).
- **Image tags**: exact versions never move; `alpha`/`beta`/`rc` follow pre-releases; `latest` only moves on a stable
  release.
- **No auto-upgrade.** Upgrades are documented manual steps with a backup first.

## 3. Built

| item | where | verified by |
|---|---|---|
| First-run setup (`GET/POST /v1/setup`, `setup-code`) | `src/server/setup.rs` | `tests/setup.rs` (takeover attempts, guessing, restart, audit, no secret in logs), quickstart test |
| `init` | `setup.rs`, `manage.rs` | unit tests (idempotent, refuses while running, no secret stored), `tests/setup.rs` |
| TLS modes self-signed / PEM / PFX / off | `src/server/tls.rs`, `server_main.rs` | unit tests (made once, key 0600, damaged PEM named), `tests/setup.rs` (trusted only with the certificate) |
| `server.toml` | `src/server/config.rs` | unit test, `config validate`, `tests/setup.rs` |
| `doctor` (ok/warn/error, fixes, JSON without secrets) | `manage.rs` | `tests/setup.rs` (busy port, bad certificate, healthy server) |
| `status`, `healthcheck` | `manage.rs` | `tests/setup.rs`, image `HEALTHCHECK` in the quickstart test |
| `install`/`uninstall`/`start`/`stop`/`restart`/`logs` (systemd) | `manage.rs` | unit test of the unit file and of the purge confirmation only (see pending) |
| `*_FILE` secrets | `server_main.rs` | used by the Compose production file; not covered by an automated test yet |
| Console setup screen (en/es) | `ui/` | console i18n test; manual check pending |
| Image: entry point, healthcheck, labels, compatibility with pre-0.3 mounts | `deploy/` | `smoke-test.sh` (old path), `quickstart-test.sh` (new path) |
| Compose: standalone, local, production, reverse proxy | `deploy/compose/` | `compose.yaml`'s path is what `quickstart-test.sh` runs with `docker run`; the others are not run by CI |
| Image workflow (amd64+arm64, scan, quickstart per arch, SBOM, provenance, cosign, Docker Hub optional) | `.github/workflows/image.yml` | runs on the next tag; not run yet |
| Server executables in releases (win-x64, linux-x64, linux-arm64, macos-arm64), signed SHA256SUMS, provenance | `release.yml` | the same empty-folder TLS start runs on every PR in CI (`server-platforms`) |
| Docs | `docs/guides/quickstart-server.md`, `docs/deploy/{tls,distribution,upgrade,services}.md` | |

## 4. Measurements

First run: `docs/guides/quickstart-server.md#measurements` (reference machine, 2026-12-08).

Upgrade and before/after (`deploy/upgrade-test.sh latticelog-server:before latticelog-server:quickstart`, run
locally on 2026-12-08; "before" is the image built from `main` at 0.3.0-alpha.2, run the pre-0.3 way with a tokens
file and a PFX, written to by that release's Python SDK):

| | before (`main`) | after (this branch) |
|---|---|---|
| upgrade on the same volume and mounts | — | 100 old records readable, same token and PFX accepted, 100 more written |
| image size (linux/amd64, uncompressed) | 133 MiB | 159 MiB |
| server memory after 100 records | 4.6 MiB | 7.1 MiB |

The difference is not only this program: this branch also carries the unreleased enterprise administration and
console work (PRs #104–#106). The upgrade test is not in CI yet (it needs the previous release's image).

## 5. Pending

- **Setup wizard beyond the first administrator** (security, storage, first namespace, connect an app as console
  steps): today the console does the first step; the rest is the existing Administration pages.
- **"Connect an app" section and connectivity checks** in the console (reachable / certificate / token / namespace /
  producer / first record / last activity): not built.
- **SDK trust**: PHP with the curl extension (`curl.cainfo`) not verified; `deploy/sdk-trust-test.sh` runs locally
  only (it needs the `llog-interop` image).
- **Windows Service and launchd**; systemd `install` on a real systemd host in CI.
- **`upgrade` command** (channels, signature check, backup before migration): not built; manual procedure documented.
- **HA install UX** on top of the existing manual promotion: not started (no automatic failover will be added).
- **Tests still to automate**: full disk, wrong permissions on the volume, interrupted `init` by a kill (the steps are
  atomic renames and idempotent, but no kill test), `*_FILE` secrets, the non-default Compose files.
- **Upgrade test in CI** against the previous release's published image (possible once images are published).
- **Docker Hub** account and secrets (owner).
