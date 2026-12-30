"""desk.py PORT HOST : passes on 127.0.0.1:PORT of this container to the front desk at HOST."""
import socket, sys, threading
port, host = int(sys.argv[1]), sys.argv[2]


def pump(a, b):
    try:
        while data := a.recv(65536): b.sendall(data)
    except OSError: pass
    for s in (a, b):
        try: s.shutdown(socket.SHUT_RDWR)
        except OSError: pass


def serve(c):
    try: s = socket.create_connection((host, port), 5)
    except OSError: return c.close()
    s.settimeout(None)
    threading.Thread(target=pump, args=(s, c), daemon=True).start()
    pump(c, s)


listener = socket.create_server(("127.0.0.1", port), backlog=64)
while True: threading.Thread(target=serve, args=(listener.accept()[0],), daemon=True).start()
