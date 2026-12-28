FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends firefox-esr libnss3-tools python3 && rm -rf /var/lib/apt/lists/*
COPY browser.py /
CMD ["sleep", "infinity"]
