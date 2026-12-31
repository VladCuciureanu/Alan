# Context: the folder above tests/. Holds the ordinary program and the dishonest one.
FROM rust:1.99-slim-trixie AS build
WORKDIR /w
COPY Cargo.toml Cargo.lock ./
COPY crates/core crates/core
COPY crates/net crates/net
COPY crates/pki crates/pki
COPY tests/evil tests/evil
# The other members of the workspace are not needed here.
RUN sed -i 's/^members = .*/members = ["crates\/core", "crates\/net", "crates\/pki"]/' Cargo.toml
# Cargo compares dates, and the cache is shared: without new dates, a program made from other sources would be kept.
RUN --mount=type=cache,id=alan-net-cargo,target=/usr/local/cargo/registry \
    --mount=type=cache,id=alan-net-target,target=/target \
    find crates tests -type f -exec touch {} + && export CARGO_TARGET_DIR=/target && cargo build --release -p alan-net && cp /target/release/alan /alan \
    && cp Cargo.lock tests/evil/ && cd tests/evil && cargo build --release && cp /target/release/evil /evil

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates iproute2 iputils-ping \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /alan /evil /usr/local/bin/
ENTRYPOINT ["alan"]
