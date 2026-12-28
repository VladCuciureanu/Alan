"""Listeners that answer anything, and note each hit. Usage: decoys.py LOG tcp:80 udp:5353 ..."""
import socket, sys, threading, time
log = open(sys.argv[1], "a", buffering=1)
def note(kind, port, who): log.write(f"{time.time():.3f} {kind}:{port} from {who[0]}:{who[1]}\n")
def tcp(port):
    s = socket.create_server(("0.0.0.0", port), backlog=64)
    while True:
        c, who = s.accept(); note("tcp", port, who)
        def serve(c=c):
            try:
                c.settimeout(2); c.recv(2048)
                body = f"DECOY tcp {port}\n"
                c.sendall(f"HTTP/1.0 200 OK\r\nContent-Length: {len(body)}\r\n\r\n{body}".encode())
            except OSError: pass
            finally: c.close()
        threading.Thread(target=serve, daemon=True).start()
def udp(port):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("0.0.0.0", port))
    while True:
        d, who = s.recvfrom(4096); note("udp", port, who)
        try: s.sendto(b"DECOY udp %d" % port, who)
        except OSError: pass
for a in sys.argv[2:]:
    kind, port = a.split(":")
    threading.Thread(target={"tcp": tcp, "udp": udp}[kind], args=(int(port),)).start()
