"""Asks the friend's game server 10 times a second, to time a kick.
probe.py LOCAL SERVER SECONDS OUT : each line of OUT is "time new|old", one per answer.
"old" is one long-lived flow, "new" uses a fresh source port for each question."""
import select, socket, sys, time
src, dst, secs, out = sys.argv[1], sys.argv[2], float(sys.argv[3]), open(sys.argv[4], "w", buffering=1)
def sock():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind((src, 0)); return s
old = sock(); fresh = []; end = time.time() + secs; nxt = 0
while time.time() < end:
    if time.time() >= nxt:
        nxt = time.time() + 0.1; fresh.append(sock())
        if len(fresh) > 20: fresh.pop(0).close()
        for s in (old, fresh[-1]):
            try: s.sendto(b"\x03\x00\x00", (dst, 3979))
            except OSError: pass
    for s in select.select([old] + fresh, [], [], 0.02)[0]:
        try: s.recvfrom(100)
        except OSError: continue
        out.write(f"{time.time():.3f} {'old' if s is old else 'new'}\n")
