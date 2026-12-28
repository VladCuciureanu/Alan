#!/usr/bin/env python3
"""OpenTTD LAN discovery without the game. Python standard library only; Windows and Linux.

    python discover.py 10.213.1.1 [--bcast 10.213.255.255 ...] [--info] [--expect 10.213.1.2]

Sends the game's own query (OpenTTD 14.1, src/network/network_udp.cpp) from the given local room address:
UDP to port 3979, 3 bytes: 16-bit little-endian length 3, type 0 (CLIENT_FIND_SERVER). A server answers 03 00 01.
The game sends to the subnet broadcast.
--info then asks each server for its name over TCP, as the game does before it lists the server.
"""
import argparse, re, socket, struct, sys, time
PORT = 3979
def info(ip, src):
    s = socket.create_connection((ip, PORT), timeout=5, source_address=(src, 0))
    s.settimeout(5); s.sendall(b"\x03\x00\x07")           # CLIENT_GAME_INFO
    buf = b""
    while len(buf) < 2 or len(buf) < struct.unpack("<H", buf[:2])[0]:
        d = s.recv(4096)
        if not d: break
        buf += d
    s.close()
    if len(buf) < 4 or buf[2] != 6: return f"unexpected answer {buf[:8].hex()}"
    texts = [t.decode() for t in re.findall(rb"[ -~]{4,}", buf[3:])]
    return f"game info v{buf[3]}, {len(buf)} bytes, texts: {texts}"
def ask(src, bcast, wait):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    s.bind((src, 0)); t0 = time.time(); found = {}
    s.sendto(b"\x03\x00\x00", (bcast, PORT))
    while (left := t0 + wait - time.time()) > 0:
        s.settimeout(left)
        try: d, who = s.recvfrom(2048)
        except (TimeoutError, ConnectionResetError): continue
        if d == b"\x03\x00\x01": found.setdefault(who, round((time.time() - t0) * 1000, 1))
        else: print(f"  ignored {d[:8].hex()} from {who}")
    return found
p = argparse.ArgumentParser()
p.add_argument("local"); p.add_argument("--bcast", nargs="*"); p.add_argument("--wait", type=float, default=2)
p.add_argument("--info", action="store_true"); p.add_argument("--expect")
a = p.parse_args(); ok = True
for b in a.bcast or ["10.213.255.255"]:
    try: found = ask(a.local, b, a.wait)
    except OSError as e: print(f"{b}: cannot send: {e}"); ok = False; continue
    print(f"{b}: {len(found)} answer(s)")
    for (ip, port), ms in found.items():
        print(f"  server at {ip}:{port} after {ms} ms")
        if a.info:
            try: print("   ", info(ip, a.local))
            except OSError as e: print("    TCP game info failed:", e); ok = False
    if not found or (a.expect and a.expect not in {ip for ip, _ in found}): ok = False
sys.exit(0 if ok else 1)
