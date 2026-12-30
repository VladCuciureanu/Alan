#!/bin/bash
# Closes the network, then starts the programs of the gateway, each as a user of its own without any right: `alan`, and a web
# proxy if there is a Caddyfile.
# Arguments go to `alan gateway`. If one program ends, the container ends, and Docker starts it again.
#
#   GAME_HOST, GAME_PORTS   ports that are passed on, such as 11000,11011-11013. They are TCP; 47624/udp is UDP.
#                           11100=11000: players use 11100, the game has 11000
#   BACKENDS                <host>:<port>, separated by commas: the web servers that the proxy uses
#   ALLOW_LOCAL             tcp:<IPv4>:<port> or udp:..., separated by commas: exceptions to the closed addresses
set -euo pipefail
alan=10001 proxy=10002
address_file=/run/alan/address

wrong() { echo "guard: wrong $1" >&2; exit 1; }
is_port() { [[ $1 =~ ^[1-9][0-9]{0,4}$ ]] && ((10#$1 <= 65535)); }

# <user> <host> <protocol> <port> of everything that this gateway may reach on the game's network
targets=()
# The proxy listens inside this container only: players reach it through Alan, which limits connections per player.
# `alan` speaks TLS with them, and each player's own Alan makes the certificate.
forward=() website=
if [ -f /etc/caddy/Caddyfile ]; then
    website=yes
    forward=(--forward https:443=127.0.0.1:8443 --forward tcp:80=127.0.0.1:8080)
fi
ranges=${GAME_PORTS:-} backends=${BACKENDS:-} exceptions=${ALLOW_LOCAL:-}
for range in ${ranges//,/ }; do
    protocol=tcp
    [[ $range =~ ^(.*)/(tcp|udp)$ ]] && range=${BASH_REMATCH[1]} protocol=${BASH_REMATCH[2]}
    if [[ $range == *=* ]]; then
        is_port "${range%=*}" && is_port "${range#*=}" || wrong GAME_PORTS
        forward+=(--forward "$protocol:${range%=*}=$GAME_HOST:${range#*=}")
        targets+=("$alan $GAME_HOST $protocol ${range#*=}")
        continue
    fi
    is_port "${range%-*}" && is_port "${range#*-}" || wrong GAME_PORTS
    for port in $(seq "${range%-*}" "${range#*-}"); do
        forward+=(--forward "$protocol:$port=$GAME_HOST:$port")
        targets+=("$alan $GAME_HOST $protocol $port")
    done
done
for backend in ${backends//,/ }; do
    is_port "${backend##*:}" || wrong BACKENDS
    targets+=("$proxy ${backend%:*} tcp ${backend##*:}")
done
is_port "${ALAN_PORT:-}" || wrong ALAN_PORT
local_rules=
for exception in ${exceptions//,/ }; do
    IFS=: read -r protocol ip port <<< "$exception"
    [[ $protocol =~ ^(tcp|udp)$ && $ip =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] && is_port "$port" || wrong ALLOW_LOCAL
    local_rules+="meta skuid $alan ip daddr $ip $protocol dport $port accept;"
    echo "guard: exception for $exception" >&2
done

internet=$(ip -4 route show default | sed -n 's/.* dev \([^ ]*\).*/\1/p')
[[ $internet =~ ^[a-z0-9]+$ ]] || wrong "network: no way to the internet"

nft -f - << R
table inet guard {
    counter injected {}
    counter closed {}
    counter rest {}
    # The game's containers: who may reach which address, by TCP or UDP, and port
    set game { type uid . ipv4_addr . inet_proto . inet_service; }

    # Whoever holds the adapter can write any packet into it. One with a foreign sender would make the kernel take a
    # later connection to that address for an answer, and let it out.
    chain injection {
        type filter hook prerouting priority raw; policy accept;
        iifname "alan" ip saddr 10.213.0.0/16 ip daddr { 10.213.0.0/16, 255.255.255.255 } accept
        iifname "alan" counter name injected drop
    }
    chain in {
        type filter hook input priority filter; policy drop;
        iifname { "lo", "alan" } accept
        ct state established,related accept
        iifname "$internet" udp dport $ALAN_PORT accept
    }
    chain out {
        type filter hook output priority filter; policy drop;
        oifname "lo" accept
        oifname != "alan" ip daddr 10.213.0.0/16 counter name closed drop
        # UDP has no end that the kernel sees, so each datagram is checked: the game's address may be another's by now
        oifname != { "lo", "alan", "$internet" } meta skuid $alan meta l4proto udp meta skuid . ip daddr . meta l4proto . th dport != @game counter name closed drop
        ct state established,related accept
        meta skuid . ip daddr . meta l4proto . th dport @game accept
        $local_rules
        # This PC, the home network, Docker's networks, Tailscale, and everything else that is not the internet
        ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.0.0.0/24,
            192.0.2.0/24, 192.88.99.0/24, 192.168.0.0/16, 198.18.0.0/15, 198.51.100.0/24, 203.0.113.0/24,
            224.0.0.0/3 } counter name closed drop
        meta nfproto ipv6 counter name closed drop
        oifname "$internet" meta skuid $alan meta l4proto { tcp, udp } accept
        counter name rest
    }
}
R

# The adapter belongs to alan, which can use it but not change it.
ip tuntap add dev alan mode tun user $alan
ip link set dev alan mtu 1150 up

# alan learns its address only after registering. It may choose one of ours, and nothing else.
address=
set_address() {
    local wanted
    wanted=$(timeout 1 head -c 16 "$address_file" 2> /dev/null | tr -d '\0') || return 0
    [ "$wanted" != "$address" ] || return 0
    [[ $wanted =~ ^10\.213\.([1-9][0-9]{0,2})\.([1-9][0-9]{0,2})$ ]] || return 0
    ((BASH_REMATCH[1] <= 254 && BASH_REMATCH[2] <= 254)) || return 0
    ip addr flush dev alan
    ip addr add "$wanted/16" dev alan
    address=$wanted
    echo "guard: address $address" >&2
}

# Containers change their address when they are made again. Only direct neighbours on the game's network count.
game=
follow_game() {
    local target uid host protocol port ip route found=
    for target in "${targets[@]}"; do
        # Names that nobody has yet take seconds each, and `alan` gives up when its address takes 10.
        set_address
        read -r uid host protocol port <<< "$target"
        for ip in $(timeout 3 getent ahostsv4 "$host" | cut -d' ' -f1 | sort -u); do
            route=$(ip -4 route get "$ip") || continue
            [[ $route == local* || $route == *" via "* || $route == *" dev $internet "* ]] || found+="$uid . $ip . $protocol . $port, "
        done
    done
    [ "$found" != "$game" ] || return 0
    nft "flush set inet guard game; ${found:+add element inet guard game { $found \}}"
    game=$found
}

follow_game || true
trap 'trap - TERM INT; kill $(jobs -p) 2> /dev/null; wait; exit 0' TERM INT
as() { setpriv --reuid "$1" --regid "$1" --clear-groups --no-new-privs "${@:2}"; }
as $alan alan gateway --state /state --address-file "$address_file" "${forward[@]}" "$@" &
programs=($!)
if [ "$website" ]; then
    env -u ALAN_JOIN -u ALAN_CONTROL XDG_CONFIG_HOME=/run/caddy XDG_DATA_HOME=/run/caddy \
        setpriv --reuid $proxy --regid $proxy --clear-groups --no-new-privs \
        caddy run --config /etc/caddy/Caddyfile --adapter caddyfile &
    programs+=($!)
fi
running() { local program; for program in "${programs[@]}"; do kill -0 "$program" || return 1; done; }
rounds=0
while running; do
    set_address
    ((rounds++ % 4)) || follow_game || true
    sleep 0.5 &
    wait $! || true
done 2> >(grep -v 'No such process' >&2)
echo "guard: a program ended" >&2
# shellcheck disable=SC2046
kill $(jobs -p) 2> /dev/null || true
wait
exit 1
