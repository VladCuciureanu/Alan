#!/bin/bash
# Prints "<verifier> <case> accept|refuse <reason>" for every case in /cases.
cd /cases || exit 1
export HOME=/tmp/home
mkdir -p "$HOME" /tmp/nss
{ openssl version; go version; dpkg-query -W -f '${Package} ${Version}\n' libnss3 firefox-esr; } | sed 's/^/version /'

say() { # verifier case status output
    local word=refuse
    [ "$3" = 0 ] && word=accept
    echo "$1 $2 $word $(echo "$4" | tr '\n' ' ' | cut -c1-300)"
}

certutil -N -d sql:/tmp/nss --empty-password
port=44300
while read -r name host purpose _; do
    port=$((port + 1))
    match=(-verify_hostname "$host")
    [[ $host =~ ^[0-9.]+$|: ]] && match=(-verify_ip "$host")
    use=sslserver
    [ "$purpose" = code ] && use=codesign && match=()
    out=$(openssl verify -x509_strict -no-CApath -no-CAstore -purpose $use "${match[@]}" \
        -CAfile "$name.root.pem" -untrusted "$name.chain.pem" "$name.leaf.pem" 2>&1)
    say openssl "$name" $? "$out"
    [ "$purpose" = code ] && continue

    # A database per case, so that nothing found for one case helps another.
    db=/tmp/nss-$name
    cp -r /tmp/nss "$db"
    certutil -A -d "sql:$db" -n root -t C,, -a -i "$name.root.pem"
    files=()
    csplit -s -z -f "/tmp/$name-" "$name.chain.pem" '/BEGIN CERT/' '{*}'
    for file in "/tmp/$name-"*; do files+=(-a "$file"); done
    out=$(vfychain -u 1 -d "sql:$db" -a "$name.leaf.pem" "${files[@]}" 2>&1)
    say vfychain "$name" $? "$out"

    [[ $host = *:* ]] && continue
    grep -q " $host\$" /etc/hosts || echo "127.0.0.1 $host" >> /etc/hosts
    openssl s_server -quiet -accept "$port" -cert "$name.leaf.pem" -key "$name.key" \
        -cert_chain "$name.chain.pem" -www > /dev/null 2>&1 &
    for _ in $(seq 50); do (: < "/dev/tcp/127.0.0.1/$port") 2> /dev/null && break; sleep 0.1; done
    out=$(timeout 10 tstclnt -h "$host" -p "$port" -d "sql:$db" -Q 2>&1 < /dev/null)
    say tstclnt "$name" $? "$out"
    echo "$name $host $port" >> /tmp/servers
done < cases.txt

verify-go
python3 -I /verify/firefox.py /tmp/servers
kill $(jobs -p)
