# A gateway whose network program was taken over: the guard is the real one.
FROM alan-gw-gateway
RUN apt-get update && apt-get install -y --no-install-recommends python3 && rm -rf /var/lib/apt/lists/*
COPY taken.py /usr/local/bin/alan
RUN chmod +x /usr/local/bin/alan
