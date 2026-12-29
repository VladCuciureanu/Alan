"""Stands in for a game's server. Usage: standin.py NAME PORT...

Answers a web request with its name and what it was asked, anything else with its name and the same bytes. Every
connection is written to the log, so that a decoy can show that nobody came. A port such as 47624/udp answers each
datagram with the port that it came from and the same bytes; `later` is answered twice more, without being asked.
"""
import socket, sys, threading, time
name = sys.argv[1]


def serve(c, port):
    try:
        data = c.recv(65536)
        if data.split(b" ")[0] in (b"GET", b"POST", b"HEAD"):
            while b"\r\n\r\n" not in data: data += c.recv(65536)
            body = b"<!doctype html>STANDIN " + name.encode() + b"\n" + data
            c.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
            return
        while data:
            c.sendall(b"%s:%d:" % (name.encode(), port) + data)
            data = c.recv(65536)
    except OSError: pass
    finally: c.close()


def listen(port):
    s = socket.create_server(("0.0.0.0", port), backlog=512)
    while True:
        c, who = s.accept()
        print("hit", port, flush=True)
        threading.Thread(target=serve, args=(c, port), daemon=True).start()


def datagrams(port):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4_000_000)
    s.bind(("0.0.0.0", port))
    def later(who):
        for n in (1, 2): time.sleep(1); s.sendto(b"%d later %d" % (who[1], n), who)
    known = set()
    while True:
        data, who = s.recvfrom(65535)
        if who not in known: known.add(who); print(f"hit {port}/udp", flush=True)
        s.sendto(b"%d " % who[1] + data, who)
        if data == b"later": threading.Thread(target=later, args=(who,), daemon=True).start()


for port in sys.argv[2:]:
    udp = port.endswith("/udp")
    threading.Thread(target=datagrams if udp else listen, args=(int(port.removesuffix("/udp")),)).start()
