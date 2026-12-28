FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends nmap python3 python3-scapy tcpdump curl iproute2 iptables iputils-ping procps && rm -rf /var/lib/apt/lists/*
CMD ["sleep", "infinity"]
