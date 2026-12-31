"""names.py NAME [tcp] : asks Alan's name server itself and prints the address, or the error code."""
import socket, struct, sys
q = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0" + b"".join(bytes([len(l)]) + l.encode() for l in sys.argv[1].split(".")) + b"\0\0\x01\0\x01"
if "tcp" in sys.argv:
    s = socket.create_connection(("10.213.0.53", 53), timeout=3); s.sendall(struct.pack("!H", len(q)) + q)
    f = s.makefile("rb"); a = f.read(struct.unpack("!H", f.read(2))[0]); s.close()
else:
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.settimeout(3); s.sendto(q, ("10.213.0.53", 53)); a = s.recv(600)
print(socket.inet_ntoa(a[-4:]) if a[7] else f"error {a[3] & 15}")
