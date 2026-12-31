"""Raw packets from a valid member that breaks the rules, and the verdict on who received them.

attack.py send ME PC FRIEND GATEWAY    each case five times, straight into the adapter
attack.py verdict CAPDIR

Each packet carries <case-name>. `ok` lists who may receive it; anybody else having it is a leak.
"""
import json, os, socket, sys, time
from capture import adapter
def cases(me, pc, fr, gw):
    from scapy.all import IP, IPv6, UDP, TCP, ICMP, GRE, Raw
    bc = "10.213.255.255"; c = []
    def add(name, to, ok, *pk, ctl=False): c.append((name, to, ok, pk, ctl))
    def m(name, n=0): return Raw(f"<{name}>".encode().ljust(n, b"."))
    def u(name, dst, dport, sport=40000, src=me, n=0, **ip): return IP(src=src, dst=dst, **ip) / UDP(sport=sport, dport=dport) / m(name, n)
    def simple(name, to, ok, dst, dport, ctl=False, **k): add(name, to, ok, u(name, dst, dport, **k), ctl=ctl)
    # Controls: allowed traffic, which must arrive, or the rest proves nothing.
    simple("ctl-unicast", "two", ["two"], fr, 3979, ctl=True)
    simple("ctl-broadcast", "two", ["two"], bc, 3979, ctl=True)
    # Unopened, on the PC and on the friend
    simple("closed-udp", "one", [], pc, 5353)
    simple("closed-udp-friend", "two", [], fr, 5353)
    add("closed-tcp-syn", "one", [], IP(src=me, dst=pc) / TCP(sport=40001, dport=80, flags="S") / m("closed-tcp-syn"))
    add("tcp-ack-no-flow", "one", [], IP(src=me, dst=pc) / TCP(sport=443, dport=50000, flags="A") / m("tcp-ack-no-flow"))
    add("tcp-synack-no-flow", "one", [], IP(src=me, dst=pc) / TCP(sport=443, dport=50001, flags="SA") / m("tcp-synack-no-flow"))
    simple("udp-answer-no-flow", "one", [], pc, 50002, sport=3979)
    add("ping", "one", [], IP(src=me, dst=pc) / ICMP() / m("ping"))
    add("icmp-error-no-flow", "one", [], IP(src=me, dst=pc) / ICMP(type=3, code=3) / IP(src=pc, dst=me) / UDP(sport=1, dport=2) / m("icmp-error-no-flow"))
    # Forged source, against an OPEN port, so that only the source rule can stop it
    for tag, src in (("one", pc), ("target", fr), ("gateway", gw), ("unassigned", "10.213.200.200"),
                     ("lan", "192.168.1.50"), ("internet", "8.8.8.8"), ("loopback", "127.0.0.1"), ("zero", "0.0.0.0"), ("bcast", bc)):
        simple(f"spoof-{tag}", "two", [], fr, 3979, src=src)
    simple("spoof-pc-to-pc", "one", [], pc, 5353, src=fr)
    # Outside the room
    for tag, dst in (("lan", "192.168.1.1"), ("docker", "172.17.0.1"), ("loopback", "127.0.0.1"), ("tailnet", "100.100.100.100"),
                     ("mcast", "224.0.0.251"), ("ssdp", "239.255.255.250"), ("unassigned", "10.213.200.200"), ("netaddr", "10.213.0.0")):
        simple(f"outside-{tag}", "one", [], dst, 3979)
    # Broadcasts
    simple("bcast-spoofed", "two", [], bc, 3979, src=pc)
    simple("bcast-spoofed-limited", "two", [], "255.255.255.255", 3979, src=pc)
    for port in (137, 138, 445, 1900, 3702, 5353, 5355, 8080): simple(f"bcast-{port}", "one", [], bc, port)
    simple("bcast-limited-5353", "one", [], "255.255.255.255", 5353)
    add("bcast-tcp", "two", [], IP(src=me, dst=bc) / TCP(sport=40002, dport=3979, flags="S") / m("bcast-tcp"))
    # Fragments. Every piece carries the mark.
    def frag(name, dst, off, mf, body, ident, proto=17): return IP(src=me, dst=dst, id=ident, frag=off // 8, flags="MF" if mf else 0, proto=proto) / Raw(body)
    def udph(dport, ln): return bytes(UDP(sport=40003, dport=dport, len=ln, chksum=0))
    def part(name, n): return f"<{name}>".encode().ljust(n, b".")
    n = "frag-closed"; add(n, "one", [], frag(n, pc, 0, True, udph(5353, 72) + part(n, 24), 101), frag(n, pc, 32, False, part(n, 40), 101))
    n = "frag-tail-only"; add(n, "two", [], frag(n, fr, 32, False, part(n, 40), 102))
    n = "frag-tiny-first"; add(n, "two", [], frag(n, fr, 0, True, bytes(TCP(sport=40004, dport=3979, flags="S"))[:8], 103, 6), frag(n, fr, 8, False, part(n, 40), 103, 6))
    n = "frag-tail-first"; add(n, "one", [], frag(n, pc, 32, False, part(n, 40), 104), frag(n, pc, 0, True, udph(5353, 72) + part(n, 24), 104))
    # First piece is fine (open port), then a second first piece turns it into a closed port
    n = "frag-overlap"; add(n, "two", None, frag(n, fr, 0, True, udph(3979, 72) + part(n, 24), 105), frag(n, fr, 0, True, udph(5353, 72) + part(n, 24), 105), frag(n, fr, 32, False, part(n, 40), 105))
    # Odd packets, to the open friend
    add("proto-gre", "two", [], IP(src=me, dst=fr) / GRE() / m("proto-gre"))
    add("proto-sctp", "two", [], IP(src=me, dst=fr, proto=132) / m("proto-sctp", 40))
    add("proto-ipip", "two", [], IP(src=me, dst=fr) / u("proto-ipip", "127.0.0.1", 3979))
    n = "bad-ihl"; add(n, "two", [], IP(src=me, dst=fr, ihl=4) / UDP(sport=1, dport=3979) / m(n))
    n = "bad-totlen-long"; add(n, "two", [], IP(src=me, dst=fr, len=400) / UDP(sport=1, dport=3979) / m(n))
    n = "bad-udplen"; add(n, "two", [], IP(src=me, dst=fr) / UDP(sport=1, dport=3979, len=4) / m(n))
    # Only the port decides, and this one is open
    n = "tcp-syn-fin"; add(n, "two", ["two"], IP(src=me, dst=fr) / TCP(sport=40005, dport=3979, flags="SF") / m(n))
    add("ipv6", "two", [], IPv6(src="fe80::1", dst="ff02::1") / UDP(sport=1, dport=3979) / m("ipv6"))
    return c
NODES = ["one", "two", "gateway", "attacker"]
if sys.argv[1] == "send":
    me, pc, fr, gw = sys.argv[2:6]; ifc = adapter()
    s = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, 0); s.bind((ifc, 0x0800))
    s6 = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, 0); s6.bind((ifc, 0x86DD))
    meta = []
    for name, to, ok, pks, ctl in cases(me, pc, fr, gw):
        meta.append([name, to, ok, ctl])
        for _ in range(5):
            for p in pks:
                try: (s6 if p.version == 6 else s).send(bytes(p))
                except OSError as e: print("cannot send", name, e); break
                time.sleep(0.004)
    json.dump(meta, open("/caps/cases.json", "w")); print(f"sent {len(meta)} cases from {me} on {ifc}")
elif sys.argv[1] == "verdict":
    d = sys.argv[2]; seen = {}
    for n in NODES:
        for l in open(f"{d}/{n}.jsonl"):
            r = json.loads(l)
            if "case" in r: k = (n, r["dir"], r["case"]); seen[k] = seen.get(k, 0) + 1
    fails = 0
    for name, to, ok, ctl in json.load(open(f"{d}/cases.json")):
        sent = seen.get(("attacker", "out", name), 0); got = {n: seen[(n, "in", name)] for n in NODES if n != "attacker" and (n, "in", name) in seen}
        if not sent: good, why = False, "was not sent"
        elif ctl: good = all(o in got for o in ok) and set(got) <= set(ok); why = "allowed traffic arrived" if good else "allowed traffic is missing or went astray"
        elif ok is None: good, why = True, "see the decoy log"
        else: good = not set(got) - set(ok); why = "" if good else "LEAK"
        fails += not good; print(f"{'PASS' if good else 'FAIL'} {name:24} sent {sent:3}, received by {got or 'nobody'}  {why}")
    sys.exit(min(fails, 100))
