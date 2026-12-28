"""Raw requests that curl and browsers do not make.

client.py echo IP PORT...                 what each game port answers
client.py http IP SNI|- REQUEST           one TLS request, sent as it is; SNI "plain" is port 80 without TLS
client.py cert IP SNI                     serial number of the certificate
client.py hold IP PORT COUNT [SECONDS]    opens connections and tells how many are served
client.py ws IP HOST PATH ORIGIN SECONDS  a WebSocket that asks once a second, and how many answers came
client.py h2 IP HOST PROTOCOL              CONNECT with a protocol over HTTP/2 (RFC 8441): is it offered, and the answer
"""
import base64, os, socket, ssl, struct, sys, time
what, ip, *rest = sys.argv[1:]


def tls(name, trust=False):
    c = ssl.create_default_context(cafile="/pki/root.crt") if trust else ssl._create_unverified_context()
    return c.wrap_socket(socket.create_connection((ip, 443), 8), server_hostname=name)


def everything(s):
    data = b""
    try:
        while part := s.recv(65536): data += part
    except OSError as e: data += f" [{type(e).__name__}]".encode() if not data else b""
    return data.decode(errors="replace")


if what == "echo":
    for port in rest:
        try:
            with socket.create_connection((ip, int(port)), 5) as s:
                s.sendall(b"hello"); print(s.recv(100).decode())
        except OSError as e: print("closed", port)
elif what == "http":
    sni, request = rest
    try:
        s = socket.create_connection((ip, 80), 8) if sni == "plain" else tls(None if sni == "-" else sni)
        s.sendall(request.encode().decode("unicode_escape").encode("latin1"))
        print(everything(s) or "[closed]")
    except OSError as e: print(f"[{type(e).__name__}]")
elif what == "cert":
    print(tls(rest[0], trust=True).getpeercert()["serialNumber"])
elif what == "hold":
    held = []
    for _ in range(int(rest[1])):
        try: held.append(socket.create_connection((ip, int(rest[0])), 5))
        except OSError: pass
    served = 0
    for s in held:
        try:
            s.settimeout(5); s.sendall(b"x"); served += bool(s.recv(100))
        except OSError: pass
    print(served, flush=True)
    time.sleep(float(rest[2]) if len(rest) > 2 else 0)
elif what == "ws":
    host, path, origin, seconds = rest
    s = tls(host, trust=True)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall(f"GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nOrigin: {origin}\r\n"
              f"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n".encode())
    head = b""
    while b"\r\n\r\n" not in head and (part := s.recv(1)): head += part
    status = head.split(b" ")[1].decode() if head else "none"
    answers, last = 0, ""
    if status == "101":
        def send(kind, text):
            mask = os.urandom(4)
            s.sendall(struct.pack("!BB", 0x80 | kind, 0x80 | len(text)) + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(text)))

        for _ in range(int(seconds)):
            try:
                send(2, b"hello"); frame = s.recv(1000)
                if frame and frame[0] & 15 == 9: send(10, frame[2:2 + frame[1]]); frame = frame[2 + frame[1]:] or s.recv(1000)
            except OSError: break
            if not frame or frame[0] & 15 == 8: break
            answers += 1; last = frame[2:].decode(errors="replace")
            time.sleep(1)
    print(status, answers, last)
elif what == "h2":
    c = ssl._create_unverified_context(); c.set_alpn_protocols(["h2"])
    s = c.wrap_socket(socket.create_connection((ip, 443), 8), server_hostname=rest[0]); s.settimeout(3)
    def frame(kind, flags, stream, data): s.sendall(struct.pack("!I", len(data))[1:] + bytes([kind, flags]) + struct.pack("!I", stream) + data)
    s.sendall(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"); frame(4, 0, 0, b"")
    fields = ((":method", "CONNECT"), (":protocol", rest[1]), (":scheme", "https"), (":path", "/browser/socket/6112"), (":authority", rest[0]))
    frame(1, 4, 1, b"".join(b"\0" + bytes([len(a)]) + a.encode() + bytes([len(b)]) + b.encode() for a, b in fields))
    offered, answer, data = False, "none", b""
    try:
        while answer == "none":
            while len(data) < 9 or len(data) < 9 + int.from_bytes(data[:3], "big"):
                part = s.recv(65536)
                if not part: raise OSError
                data += part
            size = int.from_bytes(data[:3], "big"); kind, flags, body = data[3], data[4], data[9:9 + size]; data = data[9 + size:]
            if kind == 4 and not flags & 1:
                offered = any(body[i:i + 6] == b"\0\x08\0\0\0\x01" for i in range(0, size, 6))
            if kind == 1: answer = {0x88: "200", 0x8c: "400"}.get(body[0], body[:12].hex())
            if kind in (3, 7): answer = f"refused, code {body[-1]}"
    except OSError: pass
    print("offered" if offered else "not offered", answer)
