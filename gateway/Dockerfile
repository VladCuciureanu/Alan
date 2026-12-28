# Context: the folder above gateway/. The network program, a small HTTPS proxy, and the guard that starts both.
FROM rust:1.99-slim-trixie AS build
WORKDIR /w
COPY Cargo.toml Cargo.lock ./
COPY crates/core crates/core
COPY crates/net crates/net
# The other members of the workspace are not needed here.
RUN sed -i 's/^members = .*/members = ["crates\/core", "crates\/net"]/; s/^exclude = .*//' Cargo.toml
# Cargo compares dates, and the cache can hold a build of other sources that is newer than these files.
RUN --mount=type=cache,id=alan-gateway-cargo,target=/usr/local/cargo/registry \
    --mount=type=cache,id=alan-gateway-target,target=/target \
    find crates -type f -exec touch {} + && CARGO_TARGET_DIR=/target cargo build --release -p alan-net && cp /target/release/alan /alan

FROM caddy:2-alpine AS caddy

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates iproute2 nftables \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --no-create-home alan \
    && useradd --uid 10002 --no-create-home caddy \
    && install -d -o 10001 -m 700 /state \
    && install -d -o 10002 -m 700 /proxy && mkdir /proxy/tls \
    && find / -xdev -perm /6000 -type f -exec chmod a-s {} +
COPY --from=build /alan /usr/local/bin/alan
COPY --from=caddy /usr/bin/caddy /usr/local/bin/caddy
COPY gateway/guard.sh gateway/proxy.sh /usr/local/bin/
COPY gateway/common.caddy /etc/caddy/common.caddy
VOLUME /state
ENTRYPOINT ["bash", "/usr/local/bin/guard.sh"]
