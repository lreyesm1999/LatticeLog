#!/usr/bin/env bash
# The acceptance flow of docs/guides/quickstart-server.md, measured, against the container image:
#   empty volume → `docker run` → healthy → setup refused without the code → setup with the one-time code → admin
#   token → ingest token for a namespace → 200 records from the Python SDK over HTTPS (self-signed certificate
#   trusted explicitly, never verification turned off) → records readable → `docker restart` keeps them → the
#   container is replaced on the same volume (an upgrade's mechanics) and keeps them → no secret in the logs.
# Prints the time from `docker run` to the first record readable, the image size and the server's memory.
# Usage (repository root): deploy/quickstart-test.sh [image]   (default: builds latticelog-server:quickstart)
# Needs: docker, curl, python3 (PYTHON overrides).
set -euo pipefail
export MSYS_NO_PATHCONV=1   # Git Bash on Windows: keep /data paths for docker exec as they are

IMAGE="${1:-}"
PY="${PYTHON:-python3}"
NAME="latticelog-quickstart-$$"
VOLUME="$NAME-data"
PORT="${PORT:-7401}"
WORK="$(mktemp -d)"
command -v cygpath >/dev/null && WORK="$(cygpath -m "$WORK")"   # Git Bash: a path native tools understand
NS="demo/app"
COUNT=200
URL="https://localhost:$PORT"

cleanup() {
  status=$?
  if [ $status -ne 0 ] && docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
    echo "--- container logs"; docker logs "$NAME" 2>&1 | tail -40 || true
  fi
  docker rm -f "$NAME" >/dev/null 2>&1 || true
  docker volume rm "$VOLUME" >/dev/null 2>&1 || true
  rm -rf "$WORK"
  exit $status
}
trap cleanup EXIT

json() { "$PY" -I -c 'import json,sys; v=json.load(sys.stdin)
for k in sys.argv[1].split("."): v=v[k]
print(v)' "$1"; }
now() { "$PY" -I -c 'import time; print(time.time())'; }

if [ -z "$IMAGE" ]; then
  IMAGE="latticelog-server:quickstart"
  docker build -q -f deploy/Dockerfile -t "$IMAGE" . >/dev/null
fi

wait_healthy() {
  for _ in $(seq 1 120); do
    state="$(docker inspect -f '{{.State.Health.Status}}' "$NAME" 2>/dev/null || true)"
    [ "$state" = "healthy" ] && return 0
    sleep 0.5
  done
  echo "the container did not become healthy (last: $state)"; return 1
}

echo "--- start on an empty volume"
T0="$(now)"
docker run -d --name "$NAME" -p "127.0.0.1:$PORT:7400" -v "$VOLUME:/data" "$IMAGE" >/dev/null
wait_healthy
T_HEALTHY="$(now)"
echo "healthy after $("$PY" -c "print(round($T_HEALTHY-$T0,1))") s (Docker HEALTHCHECK, TLS verified against the self-signed certificate)"
docker exec "$NAME" cat /data/tls/cert.pem > "$WORK/cert.pem"

echo "--- an unconfigured server refuses everything but setup"
[ "$(curl -s -o "$WORK/discard" -w '%{http_code}' --cacert "$WORK/cert.pem" "$URL/v1/setup")" = 200 ]
[[ "$(curl -sf --cacert "$WORK/cert.pem" "$URL/v1/setup")" == *'"required":true'* ]]
code="$(curl -s -o "$WORK/discard" -w '%{http_code}' --cacert "$WORK/cert.pem" -H 'Content-Type: application/json' \
  -d '{"code":"AAAAA-BBBBB-CCCCC-DDDDD-EEEEE"}' "$URL/v1/setup")"
[ "$code" = 401 ] || { echo "a wrong setup code got $code"; exit 1; }
code="$(curl -s -o "$WORK/discard" -w '%{http_code}' --cacert "$WORK/cert.pem" -H 'Authorization: Bearer llog_guess' "$URL/v1/admin/overview")"
[ "$code" = 401 ] || { echo "a guessed token got $code"; exit 1; }
if curl -sf "$URL/v1/health" >/dev/null 2>&1; then echo "an untrusted client was accepted"; exit 1; fi
echo "wrong code 401, guessed token 401, untrusted TLS client refused"

echo "--- setup with the one-time code"
SETUP_CODE="$(docker exec "$NAME" latticelog-server setup-code --json | json code)"
ADMIN="$(curl -sf --cacert "$WORK/cert.pem" -H 'Content-Type: application/json' \
  -d "{\"code\":\"$SETUP_CODE\"}" "$URL/v1/setup" | json token)"
code="$(curl -s -o "$WORK/discard" -w '%{http_code}' --cacert "$WORK/cert.pem" -H 'Content-Type: application/json' \
  -d "{\"code\":\"$SETUP_CODE\"}" "$URL/v1/setup")"
[ "$code" = 409 ] || { echo "setup ran twice ($code)"; exit 1; }
echo "admin token created; a second setup is refused (409)"

echo "--- ingest token for $NS"
INGEST="$(curl -sf --cacert "$WORK/cert.pem" -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
  -d "{\"scopes\":[\"ingest\",\"read\"],\"namespaces\":[\"$NS\"],\"description\":\"quickstart app\"}" \
  "$URL/v1/admin/tokens" | json token)"

echo "--- $COUNT records from the Python SDK"
SSL_CERT_FILE="$WORK/cert.pem" "$PY" -I - "$WORK/spool" "$INGEST" "$NS" "$COUNT" "$URL" <<'PY'
import sys
sys.path.insert(0, "sdks/python")
import latticelog
spool, token, ns, count, url = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), sys.argv[5]
log = latticelog.Logger(spool, endpoint=url, token=token, service="quickstart", namespace=ns, durability="durable")
for i in range(count):
    (log.error if i % 50 == 0 else log.info)("order {i} processed", event="order.processed", i=i)
if not log.flush(timeout=60):
    sys.exit("the server did not acknowledge every record")
log.close()
PY
search() { curl -sf --cacert "$WORK/cert.pem" -H "Authorization: Bearer $INGEST" \
  "$URL/v1/search?ns=demo%2Fapp&limit=1000&order=asc"; }
count_events() { "$PY" -I -c 'import json,sys; print(len(json.load(sys.stdin)["events"]))'; }
N="$(search | count_events)"
T_FIRST="$(now)"
[ "$N" = "$COUNT" ] || { echo "read $N of $COUNT"; exit 1; }
echo "$N records readable"
ELAPSED="$("$PY" -c "print(round($T_FIRST-$T0,1))")"

echo "--- restart keeps the data"
docker restart "$NAME" >/dev/null
wait_healthy
N="$(search | count_events)"; [ "$N" = "$COUNT" ] || { echo "$N after restart"; exit 1; }
echo "$N records after docker restart"

echo "--- a new container on the same volume (how an image upgrade happens) keeps data, tokens and certificate"
docker rm -f "$NAME" >/dev/null
docker run -d --name "$NAME" -p "127.0.0.1:$PORT:7400" -v "$VOLUME:/data" "$IMAGE" >/dev/null
wait_healthy
N="$(search | count_events)"; [ "$N" = "$COUNT" ] || { echo "$N after replacement"; exit 1; }
[[ "$(curl -sf --cacert "$WORK/cert.pem" "$URL/v1/setup")" == *'"required":false'* ]]
echo "$N records, same certificate, setup still complete"

echo "--- doctor inside the container"
docker exec "$NAME" latticelog-server doctor --json > "$WORK/doctor.json" || true
"$PY" -I -c '
import json, sys
r = json.load(open(sys.argv[1]))
print("doctor: %d errors, %d warnings" % (r["errors"], r["warnings"]))
for c in r["checks"]:
    if c["status"] != "ok":
        print("  %s %s: %s" % (c["status"], c["id"], c["message"]))
sys.exit(1 if r["errors"] else 0)' "$WORK/doctor.json"

echo "--- no secret in the logs"
LOGS="$(docker logs "$NAME" 2>&1)"
for secret in "$SETUP_CODE" "$ADMIN" "$INGEST"; do
  if grep -qF -- "$secret" <<< "$LOGS"; then echo "a secret reached the logs"; exit 1; fi
done
grep -qF -- "$SETUP_CODE" "$WORK/doctor.json" && { echo "a secret reached the doctor report"; exit 1; }
echo "none found"

echo "--- measurements"
SIZE="$(docker image inspect -f '{{.Size}}' "$IMAGE")"
MEM="$(docker stats --no-stream --format '{{.MemUsage}}' "$NAME")"
echo "image size: $((SIZE / 1048576)) MiB; server memory after the test: $MEM"
echo "time from docker run to the first records readable: $ELAPSED s"
echo "QUICKSTART TEST PASSED"
