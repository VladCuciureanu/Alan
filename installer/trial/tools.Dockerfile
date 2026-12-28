FROM node:26-trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends nftables curl iproute2 && rm -rf /var/lib/apt/lists/*
COPY trial.mjs /
ENTRYPOINT ["node", "/trial.mjs"]
