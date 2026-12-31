"""capture.py OUT : notes every IP packet on the Alan adapter, before the system judges it. In = from the others."""
import json, re, socket, struct, subprocess, sys, time
def adapter():
    for l in subprocess.check_output(["ip", "-o", "-4", "addr"], text=True).splitlines():
        if " 10.213." in l: return l.split()[1]
    raise SystemExit("no Alan adapter")
if __name__ == "__main__":
    ifc = adapter(); out = open(sys.argv[1], "w", buffering=1)
    s = socket.socket(socket.AF_PACKET, socket.SOCK_DGRAM, socket.ntohs(3)); s.bind((ifc, 3))
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8 << 20)
    out.write(json.dumps({"start": ifc}) + "\n")
    while True:
        d, (_, proto, ptype, _, _) = s.recvfrom(65535)
        if proto == 0x0806: continue
        r = {"t": round(time.time(), 3), "dir": "out" if ptype == 4 else "in"}
        if len(d) >= 20 and d[0] >> 4 == 4:
            h = (d[0] & 15) * 4; frag = struct.unpack("!H", d[6:8])[0]
            r |= {"src": socket.inet_ntoa(d[12:16]), "dst": socket.inet_ntoa(d[16:20]), "proto": d[9]}
            if frag & 0x3fff: r["frag"] = [(frag & 0x1fff) * 8, bool(frag & 0x2000)]
            if d[9] in (6, 17) and not frag & 0x1fff and len(d) >= h + 4: r["ports"] = struct.unpack("!HH", d[h:h + 4])
        m = re.search(rb"<([a-z0-9-]+)>", d)
        if m: r["case"] = m[1].decode()
        out.write(json.dumps(r) + "\n")
