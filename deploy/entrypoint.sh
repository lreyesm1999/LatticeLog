#!/bin/sh
# Entry point of the latticelog-server image: runs `latticelog-server "$@"` (default `serve`).
# Compatibility with images before 0.3: a tokens file mounted at /config/tokens.json and a PFX at
# /run/secrets/server.pfx are used when no other tokens file or certificate is configured.
set -eu
if [ -z "${LATTICELOG_TOKENS:-}" ] && [ -f /config/tokens.json ]; then
  export LATTICELOG_TOKENS=/config/tokens.json
fi
if [ -z "${LATTICELOG_CERT:-}" ] && [ -z "${LATTICELOG_TLS_CERT:-}" ] && [ -f /run/secrets/server.pfx ]; then
  export LATTICELOG_CERT=/run/secrets/server.pfx
fi
exec /usr/local/bin/latticelog-server "$@"
