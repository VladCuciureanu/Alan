"""Stands in for a game's server. Usage: standin.py NAME PORT...

Answers a web request with its name and what it was asked, anything else with its name and the same bytes. Every
connection is written to the log, so that a decoy can show that nobody came.
"""
import socket, sys, threading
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


for port in map(int, sys.argv[2:]): threading.Thread(target=listen, args=(port,)).start()
