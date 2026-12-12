# Images and executables

## Container image

`ghcr.io/lreyesm1999/latticelog-server`, for `linux/amd64` and `linux/arm64`, published by
[`.github/workflows/image.yml`](../../.github/workflows/image.yml) when a version tag is pushed. Each architecture is
built on a native runner, scanned (Trivy: fixable HIGH or CRITICAL vulnerabilities stop the release) and passes
`deploy/quickstart-test.sh` before anything is pushed.

| tag | points at | moves |
|---|---|---|
| `0.3.0-alpha.4` (exact version) | that build | never |
| `alpha`, `beta`, `rc` | the newest pre-release of that kind | on each such release |
| `1.2`, `1`, `latest` | the newest stable release | only on a stable release; **a pre-release never moves `latest`** |

Until the first stable release there is no `latest`: use `alpha` to follow pre-releases, or pin an exact version
(recommended for anything you keep).

The image runs as UID/GID 1654 (not root), keeps everything in the `/data` volume, has a `HEALTHCHECK`
(`latticelog-server healthcheck`), stops cleanly on SIGTERM, and reads secrets from files through `*_FILE` variables
(`LATTICELOG_CERT_PASSWORD_FILE`, `LATTICELOG_ADMIN_TOKEN_FILE`, `LATTICELOG_REPLICA_TOKEN_FILE`,
`AWS_ACCESS_KEY_ID_FILE`, `AWS_SECRET_ACCESS_KEY_FILE`, `AWS_SESSION_TOKEN_FILE`).

Every published image is signed with cosign (keyless, GitHub OIDC) and carries an SBOM and SLSA provenance:

```bash
cosign verify ghcr.io/lreyesm1999/latticelog-server:0.3.0-alpha.4 \
  --certificate-identity-regexp '^https://github.com/lreyesm1999/LatticeLog/.github/workflows/image.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
gh attestation verify oci://ghcr.io/lreyesm1999/latticelog-server:0.3.0-alpha.4 --owner lreyesm1999
docker buildx imagetools inspect ghcr.io/lreyesm1999/latticelog-server:0.3.0-alpha.4 --format '{{ json .SBOM }}'
```

Docker Hub: the workflow also pushes the same tags to `docker.io/<user>/latticelog-server` once the repository
variable `DOCKERHUB_USERNAME` and secret `DOCKERHUB_TOKEN` exist. They do not exist yet.

**Status:** the workflow first runs on the next version tag; until then no image is published and the
commands above have nothing to verify. Before 0.3 the image was only built and tested in CI.

## Executables

Each GitHub release attaches `latticelog-server-win-x64.exe`, `latticelog-server-linux-x64`,
`latticelog-server-linux-arm64` and `latticelog-server-macos-arm64` (each one started from an empty folder over TLS in
the release workflow), next to the per-user `latticelog` executables, and `latticelog-server-win-x64.msi`, the
server's Windows installer (a Windows service; installed, checked and uninstalled in the release workflow;
[guide](windows-server.md)). Linux builds need glibc 2.36+ (Debian 12, Ubuntu 22.04 or newer) and OpenSSL 3.

```bash
sha256sum -c SHA256SUMS --ignore-missing
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --certificate-identity-regexp '^https://github.com/lreyesm1999/LatticeLog/.github/workflows/release.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
gh attestation verify latticelog-server-linux-x64 --owner lreyesm1999
```

The executables and installers are not code-signed for Windows SmartScreen or macOS Gatekeeper (macOS: `xattr -d
com.apple.quarantine latticelog-server-macos-arm64`). Other platforms (linux-musl, macOS x64, Windows arm64) are not
built because they are not tested.
