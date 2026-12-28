# Context: the folder above gateway/. The network program and a small HTTPS proxy, for one game.
FROM rust:1.99-slim-trixie AS build
WORKDIR /w
COPY Cargo.toml Cargo.lock ./
COPY crates/core crates/core
COPY crates/net crates/net
# The other members of the workspace are not needed here.
RUN sed -i 's/^members = .*/members = ["crates\/core", "crates\/net"]/; s/^exclude = .*//' Cargo.toml
RUN --mount=type=cache,id=alan-gateway-cargo,target=/usr/local/cargo/registry \
    --mount=type=cache,id=alan-gateway-target,target=/target \
    CARGO_TARGET_DIR=/target cargo build --release -p alan-net && cp /target/release/alan /alan

FROM caddy:2-alpine AS caddy

FROM debian:trixie-slim
# With the capability on the file, the program needs no root. Nothing else may gain rights.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libcap2-bin \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --no-create-home alan \
    && install -d -o alan -m 700 /state \
    && find / -xdev -perm /6000 -type f -exec chmod a-s {} +
COPY --from=build /alan /usr/local/bin/alan
COPY --from=caddy /usr/bin/caddy /usr/local/bin/caddy
RUN setcap cap_net_admin+ep /usr/local/bin/alan && setcap -r /usr/local/bin/caddy 2>/dev/null || true
COPY gateway/start.sh /usr/local/bin/start.sh
COPY gateway/common.caddy /etc/caddy/common.caddy
USER alan
VOLUME /state
ENTRYPOINT ["bash", "/usr/local/bin/start.sh"]
