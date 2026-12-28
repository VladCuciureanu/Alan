FROM golang:1-trixie
RUN apt-get update \
 && apt-get install -y --no-install-recommends openssl libnss3-tools firefox-esr python3 \
 && rm -rf /var/lib/apt/lists/*
COPY verify.go /verify/verify.go
RUN cd /verify && go build -o /usr/local/bin/verify-go verify.go
COPY verify.sh firefox.py /verify/
CMD ["bash", "/verify/verify.sh"]
