#!/bin/bash
# Runs the network program and the HTTPS proxy. Arguments go to `alan gateway`. If either ends, the container ends,
# and Docker starts it again.
#
# GAME_HOST and GAME_PORTS (such as 11000,11011-11013) are TCP ports that are passed on as they are.
set -euo pipefail
cert=/tls/server.pem
config=(--config /etc/caddy/Caddyfile --adapter caddyfile)

# The proxy listens inside this container only: players reach it through Alan, which limits connections per player.
ports=${GAME_PORTS:-}
forward=(--forward tcp:443=127.0.0.1:8443 --forward tcp:80=127.0.0.1:8080)
for range in ${ports//,/ }; do
    for port in $(seq "${range%-*}" "${range#*-}"); do
        forward+=(--forward "tcp:$port=$GAME_HOST:$port")
    done
done

proxy() {
    until [ -s "$cert" ]; do
        echo "waiting for $cert" >&2
        sleep 10
    done
    exec caddy run "${config[@]}"
}

# A renewed certificate is taken without a restart. If the new file is bad, the old one stays in use.
watch_cert() {
    local used now
    used=$(cksum "$cert" 2> /dev/null || true)
    while sleep 5; do
        now=$(cksum "$cert" 2> /dev/null || true)
        if [ -n "$now" ] && [ "$now" != "$used" ] && caddy reload --force "${config[@]}" --address unix//run/alan/caddy.sock; then
            used=$now
            echo "new certificate in use" >&2
        fi
    done
}

# shellcheck disable=SC2046
trap 'trap - TERM INT; kill $(jobs -p) 2> /dev/null; wait; exit 0' TERM INT
alan gateway --state /state "${forward[@]}" "$@" &
proxy &
watch_cert &
wait -n
echo "a program ended" >&2
# shellcheck disable=SC2046
kill $(jobs -p) 2> /dev/null
wait
exit 1
