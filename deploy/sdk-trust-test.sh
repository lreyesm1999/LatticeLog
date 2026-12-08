#!/usr/bin/env bash
# Which SDKs ship to a server with the image's self-signed certificate, trusting it through the environment only
# (never with verification turned off): TypeScript/Node (NODE_EXTRA_CA_CERTS) and PHP (SSL_CERT_FILE).
# Runs each SDK in the llog-interop image (node, php) on the server container's network.
# Usage: deploy/sdk-trust-test.sh <server-image> [sdk-image]      Needs: docker, curl, python3 (PYTHON overrides).
set -euo pipefail
export MSYS_NO_PATHCONV=1
IMAGE="$1"; SDK_IMAGE="${2:-llog-interop:latest}"
PY="${PYTHON:-python3}"
NAME="latticelog-sdktrust-$$"; PORT="${PORT:-7404}"; URL="https://localhost:$PORT"; NS="acme/prod"
WORK="$(mktemp -d)"
command -v cygpath >/dev/null && WORK="$(cygpath -m "$WORK")"
ROOT="$(pwd)"; command -v cygpath >/dev/null && ROOT="$(cygpath -m "$ROOT")"
cleanup() { status=$?; [ $status -ne 0 ] && docker logs "$NAME" 2>&1 | tail -20; docker rm -f "$NAME" >/dev/null 2>&1 || true
  rm -rf "$WORK"; exit $status; }
trap cleanup EXIT
json() { "$PY" -I -c 'import json,sys; print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }

docker run -d --name "$NAME" -p "127.0.0.1:$PORT:7400" "$IMAGE" >/dev/null
for _ in $(seq 1 60); do [ "$(docker inspect -f '{{.State.Health.Status}}' "$NAME")" = healthy ] && break; sleep 1; done
docker exec "$NAME" cat /data/tls/cert.pem > "$WORK/cert.pem"
CODE="$(docker exec "$NAME" latticelog-server setup-code --json | json code)"
ADMIN="$(curl -sf --cacert "$WORK/cert.pem" -H 'Content-Type: application/json' -d "{\"code\":\"$CODE\"}" "$URL/v1/setup" | json token)"
TOKEN="$(curl -sf --cacert "$WORK/cert.pem" -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
  -d "{\"scopes\":[\"ingest\",\"read\"],\"namespaces\":[\"$NS\"]}" "$URL/v1/admin/tokens" | json token)"
count() { curl -sf --cacert "$WORK/cert.pem" -H "Authorization: Bearer $TOKEN" "$URL/v1/search?ns=acme%2Fprod&limit=1000&where=service%20%3D%20%27$1%27" \
  | "$PY" -I -c 'import json,sys; print(len(json.load(sys.stdin)["events"]))'; }
sdk() { docker run --rm --network "container:$NAME" -v "$ROOT:/w" -v "$WORK:/work" -e TOKEN="$TOKEN" "$@"; }

echo "--- TypeScript (Node): NODE_EXTRA_CA_CERTS"
sdk -e NODE_EXTRA_CA_CERTS=/work/cert.pem "$SDK_IMAGE" sh -c '
  set -e; cp -r /w/sdks/typescript /tmp/ts && cd /tmp/ts
  npm ci --no-audit --no-fund >/dev/null 2>&1 && npm run -s build >/dev/null
  node examples/smoke.mjs ship /tmp/spool https://localhost:7400 "$TOKEN" >/dev/null'
N="$(count ts-orders)"; [ "$N" -gt 0 ] || { echo "no TypeScript records"; exit 1; }
echo "TypeScript: $N records shipped over the self-signed certificate"
if sdk "$SDK_IMAGE" sh -c 'cp -r /w/sdks/typescript /tmp/ts && cd /tmp/ts && npm ci --no-audit --no-fund >/dev/null 2>&1 && npm run -s build >/dev/null &&
  timeout 20 node -e "fetch(\"https://localhost:7400/v1/health\").then(()=>process.exit(0),()=>process.exit(1))"'; then
  echo "Node accepted the certificate without being told to trust it"; exit 1
fi
echo "TypeScript without NODE_EXTRA_CA_CERTS: refused"

echo "--- Rust: LATTICELOG_CA_FILE (feature tls)"
RUST() { sdk -v llog-cargo:/cargo-cache -v llog-sdk-target:/target -e CARGO_TARGET_DIR=/target "$@" "$SDK_IMAGE" sh -c '
  set -e; rm -rf /usr/local/cargo/registry; ln -s /cargo-cache /usr/local/cargo/registry; cd /w/sdks/rust
  cargo build -q --example smoke --features server,tls -j 2 2>/dev/null
  timeout 30 /target/debug/examples/smoke ship /tmp/rs https://localhost:7400 "$TOKEN"'; }
RUST -e LATTICELOG_CA_FILE=/work/cert.pem >/dev/null
N="$(count rs-orders)"; [ "$N" -gt 0 ] || { echo "no Rust records"; exit 1; }
echo "Rust: $N records shipped over the self-signed certificate"
if RUST >/dev/null 2>&1; then echo "Rust accepted the certificate without LATTICELOG_CA_FILE"; exit 1; fi
echo "Rust without LATTICELOG_CA_FILE: refused"

echo "--- PHP: SSL_CERT_FILE"
sdk -e SSL_CERT_FILE=/work/cert.pem "$SDK_IMAGE" sh -c '
  set -e; cd /w/sdks/php
  php -r "require \"src/autoload.php\";
    \$log = new LatticeLog\Logger(\"/tmp/phpspool\", [\"service\" => \"php-trust\", \"namespace\" => \"acme/prod\", \"ship_on_shutdown\" => false]);
    for (\$i = 0; \$i < 20; \$i++) { \$log->info(\"php {i}\", [\"i\" => \$i]); }"
  LATTICELOG_TOKEN="$TOKEN" php bin/latticelog-ship.php /tmp/phpspool https://localhost:7400 acme/prod'
N="$(count php-trust)"; [ "$N" = 20 ] || { echo "PHP: $N of 20 records"; exit 1; }
echo "PHP: $N records shipped over the self-signed certificate"
echo "SDK TRUST TEST PASSED"
