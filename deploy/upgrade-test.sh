#!/usr/bin/env bash
# Upgrade of a container deployment made the pre-0.3 way (tokens file at /config/tokens.json, PFX at
# /run/secrets/server.pfx): records written by the OLD image are readable after the container is replaced by the NEW
# image on the same volume and mounts, the same token keeps working, and the new image writes to the same namespace.
# Also prints the memory of each server after the same workload.
# OLD_SDK: the Python SDK folder of the old release (default: this checkout's).
# Usage: deploy/upgrade-test.sh <old-image> <new-image>     Needs: docker, openssl, curl, python3 (PYTHON overrides).
set -euo pipefail
export MSYS_NO_PATHCONV=1
OLD="$1"; NEW="$2"
PY="${PYTHON:-python3}"
NAME="latticelog-upgrade-$$"; VOLUME="$NAME-data"; PORT="${PORT:-7403}"; URL="https://localhost:$PORT"
WORK="$(mktemp -d)"
command -v cygpath >/dev/null && WORK="$(cygpath -m "$WORK")"
SECRET="upgrade-$(openssl rand -hex 16)"; NS="ci/upgrade"
cleanup() { status=$?; [ $status -ne 0 ] && docker logs "$NAME" 2>&1 | tail -30; docker rm -f "$NAME" >/dev/null 2>&1 || true
  docker volume rm "$VOLUME" >/dev/null 2>&1 || true; rm -rf "$WORK"; exit $status; }
trap cleanup EXIT

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost" \
  -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth" \
  -keyout "$WORK/key.pem" -out "$WORK/cert.pem" 2>/dev/null
openssl pkcs12 -export -inkey "$WORK/key.pem" -in "$WORK/cert.pem" -out "$WORK/server.pfx" -passout pass:up-pass
HASH="$(printf %s "$SECRET" | openssl dgst -sha256 -r | cut -d' ' -f1)"
printf '{"tokens":[{"id":"app","sha256":"%s","scopes":["ingest","read"],"namespaces":["%s"]}]}' "$HASH" "$NS" > "$WORK/tokens.json"
chmod 644 "$WORK/server.pfx" "$WORK/tokens.json"

run() {
  docker run -d --name "$NAME" -p "127.0.0.1:$PORT:7400" -v "$VOLUME:/data" \
    -v "$WORK/tokens.json:/config/tokens.json:ro" -v "$WORK/server.pfx:/run/secrets/server.pfx:ro" \
    -e LATTICELOG_CERT_PASSWORD=up-pass "$1" >/dev/null
  for _ in $(seq 1 60); do curl -sf --cacert "$WORK/cert.pem" "$URL/v1/health" -o "$WORK/h" && return 0; sleep 1; done
  echo "$1 did not answer"; return 1
}
send() {
  # The SDK runs in a Linux container on the server container's network (same TLS stack as CI on any host).
  local sdk; sdk="$(cd "${2:-sdks/python}" && pwd)"
  if command -v cygpath >/dev/null; then sdk="$(cygpath -m "$sdk")"; fi
  docker run --rm -i --network "container:$NAME" -v "$sdk:/sdk:ro" \
    -v "$WORK:/work" -e SSL_CERT_FILE=/work/cert.pem "${SDK_IMAGE:-python:3.12-slim}" \
    python3 -I - "/tmp/spool-$1" "$SECRET" "$NS" "https://localhost:7400" "$1" /sdk <<'PY'
import sys
sys.path.insert(0, sys.argv[6])
import latticelog
spool, token, ns, url, phase = sys.argv[1:6]
log = latticelog.Logger(spool, endpoint=url, token=token, service="upgrade", namespace=ns, durability="durable")
for i in range(100):
    log.info("{phase} {i}", event="upgrade.tick", phase=phase, i=i)
if not log.flush(timeout=30):
    sys.exit("not acknowledged: %s" % getattr(log.sender, "last_error", None))
log.close()
PY
}
count() { curl -sf --cacert "$WORK/cert.pem" -H "Authorization: Bearer $SECRET" "$URL/v1/search?ns=ci%2Fupgrade&limit=1000" \
  | "$PY" -I -c 'import json,sys; print(len(json.load(sys.stdin)["events"]))'; }

echo "--- old image: $OLD"
run "$OLD"; send old "${OLD_SDK:-sdks/python}"
[ "$(count)" = 100 ]; MEM_OLD="$(docker stats --no-stream --format '{{.MemUsage}}' "$NAME")"
echo "100 records written by the old image"
docker stop "$NAME" >/dev/null; docker rm "$NAME" >/dev/null

echo "--- new image on the same volume and mounts: $NEW"
run "$NEW"
[ "$(count)" = 100 ] || { echo "old records missing after the upgrade"; exit 1; }
send new
[ "$(count)" = 200 ] || { echo "the new image did not add its records"; exit 1; }
MEM_NEW="$(docker stats --no-stream --format '{{.MemUsage}}' "$NAME")"
echo "old records readable, same token and PFX accepted, 100 more written"
echo "memory after the same workload: old $MEM_OLD; new $MEM_NEW"
echo "image size: old $(( $(docker image inspect -f '{{.Size}}' "$OLD") / 1048576 )) MiB; new $(( $(docker image inspect -f '{{.Size}}' "$NEW") / 1048576 )) MiB"
echo "UPGRADE TEST PASSED"
