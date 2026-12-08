# latticelog-server container image. Built and smoke-tested in CI (deploy/smoke-test.sh, deploy/quickstart-test.sh);
# published for linux/amd64 and linux/arm64 by .github/workflows/image.yml.
#
# Zero configuration: an empty /data volume starts an HTTPS server with a self-signed certificate and no
# administrator. Finish the setup in the console (https://<host>:7400/ui) with the one-time code that
#   docker exec <container> latticelog-server setup-code
# prints, or headless with `docker run --rm -v <volume>:/data <image> init` before the first start.
# See docs/guides/quickstart-server.md.
#
# Build from the repository root:
#   docker build -f deploy/Dockerfile -t latticelog-server:dev .

FROM rust:1.100-slim-bookworm AS build
ARG LATTICELOG_VERSION=
# Optional cap on parallel compiler jobs (--build-arg CARGO_BUILD_JOBS=2 on a machine that must not use every core).
ARG CARGO_BUILD_JOBS=
WORKDIR /src
RUN apt-get update \
 && apt-get install -y --no-install-recommends libssl-dev pkg-config \
 && rm -rf /var/lib/apt/lists/*
COPY tools/llog-scan-rust tools/llog-scan-rust
# Cache mounts keep downloaded crates and compiled dependencies between local builds (no effect on the result).
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/tools/llog-scan-rust/target \
    [ -n "$LATTICELOG_VERSION" ] || unset LATTICELOG_VERSION; \
    cargo build ${CARGO_BUILD_JOBS:+-j "$CARGO_BUILD_JOBS"} --locked --release --manifest-path tools/llog-scan-rust/Cargo.toml \
      --features server-pilot,encryption --bin latticelog-server \
 && install -D -m 0755 tools/llog-scan-rust/target/release/latticelog-server /out/latticelog-server \
 && mkdir /data-template

FROM debian:bookworm-slim
ARG LATTICELOG_VERSION=
LABEL org.opencontainers.image.title="latticelog-server" \
      org.opencontainers.image.description="LatticeLog server: receives logs from the LatticeLog SDKs, stores and queries them" \
      org.opencontainers.image.source="https://github.com/lreyesm1999/LatticeLog" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${LATTICELOG_VERSION}"
# Security updates of the base image first: the CI scan fails on fixable HIGH or CRITICAL vulnerabilities.
RUN apt-get update \
 && apt-get upgrade -y --no-install-recommends \
 && apt-get install -y --no-install-recommends ca-certificates libssl3 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/latticelog-server /usr/local/bin/latticelog-server
COPY deploy/entrypoint.sh /usr/local/bin/latticelog-entrypoint
# The data directory must belong to the non-root user, or the server cannot create its stores. A named volume mounted
# on /data takes this ownership the first time it is used.
COPY --from=build --chown=1654:1654 /data-template /data
ENV LATTICELOG_DATA=/data \
    LATTICELOG_LISTEN=https://0.0.0.0:7400 \
    LATTICELOG_TLS=self-signed
VOLUME ["/data"]
EXPOSE 7400
USER 1654:1654
# Healthy when GET /v1/health answers 200 over TLS, trusting the self-signed certificate in /data/tls (with your own
# certificate set LATTICELOG_HEALTH_URL to a name it covers).
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s --start-interval=1s --retries=3 CMD ["latticelog-server", "healthcheck"]
# SIGTERM (docker stop) shuts the server down cleanly: in-flight requests finish and the active segments are sealed.
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/latticelog-entrypoint"]
CMD ["serve"]
