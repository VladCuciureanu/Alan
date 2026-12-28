#!/bin/bash
# The HTTPS proxy, as a user of its own. If it ends, the container ends, and Docker starts it again.
set -uo pipefail
cert=/proxy/tls/server.pem
config=(--config /etc/caddy/Caddyfile --adapter caddyfile)

until [ -s "$cert" ]; do
    echo "waiting for server.pem" >&2
    sleep 10
done
used=$(cksum "$cert")
caddy run "${config[@]}" &

# A renewed certificate is taken without a restart. If the new file is bad, the old one stays in use.
while kill -0 $! 2> /dev/null; do
    now=$(cksum "$cert" 2> /dev/null || true)
    if [ -n "$now" ] && [ "$now" != "$used" ] && caddy reload --force "${config[@]}" --address unix//run/caddy/caddy.sock; then
        used=$now
        echo "new certificate in use" >&2
    fi
    sleep 5
done
exit 1
