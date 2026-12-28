FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends openttd openttd-opengfx && rm -rf /var/lib/apt/lists/*
RUN useradd -m ottd && mkdir -p /ottd && printf '[network]\nserver_game_type = local\nserver_port = 3979\nserver_name = Alan test\n' > /ottd/openttd.cfg \
 && printf '[network]\nserver_name = Alan test\n' > /ottd/private.cfg && chown -R ottd /ottd
USER ottd
CMD ["/usr/games/openttd", "-D", "0.0.0.0:3979", "-c", "/ottd/openttd.cfg", "-x", "-d", "net=3"]
