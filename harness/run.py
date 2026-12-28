"""Alan in containers, with the control service running on this PC. Needs Docker, Node and Python 3.

    python run.py                runs every step and removes everything again
    python run.py --as-built     with the images of the last run, whatever the sources say now
    python run.py --relays       only what concerns relays
    python run.py --keep         leaves the containers running
    python run.py clean          only removes what an earlier run left

Containers: one (created the rooms), two (hosts OpenTTD), three (another room), gateway (in front of a web server on a
network of its own), attacker (a member without a filter), outsider (a stranger without a filter). Every name starts
with alan-net-.
"""
import base64, datetime, json, os, pathlib, re, shutil, subprocess, sys, time

HERE = pathlib.Path(__file__).resolve().parent
RUN = HERE / "run"
PORT = 8792
CONTROL = f"http://host.docker.internal:{PORT}"
ADDRESS_KEY = "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd"  # public half of worker.mjs's
BROADCAST = "10.213.255.255"
fails, worker, alan = [], None, ""


def sh(*args, timeout=110, ok=True, quiet=True):
    r = subprocess.run([str(a) for a in args], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if ok and r.returncode:
        raise SystemExit(f"{' '.join(map(str, args))[:300]}\n{r.stdout}{r.stderr}")
    return r.stdout.strip()


def docker(*args, **k): return sh("docker", *args, **k)


def check(what, good):
    print(("PASS  " if good else "FAIL  ") + what, flush=True)
    if not good: fails.append(what)
    return good


def until(seconds, condition):
    """Seconds until it is true, or None."""
    start = time.time()
    while time.time() - start < seconds:
        if condition(): return round(time.time() - start, 1) or 0.1
        time.sleep(0.3)


def folder(n):
    f = RUN / "nodes" / n
    f.mkdir(parents=True, exist_ok=True)
    return f


# The control service on this PC

def start_worker(keep=False):
    global worker
    env = {**os.environ, "KEEP": "1" if keep else ""}
    worker = subprocess.Popen(["node", str(HERE / "worker.mjs"), str(PORT), alan, admin], env=env,
                              stdout=open(RUN / "worker.log", "a"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
    ready = until(60, lambda: "ok" in sh("curl", "-s", "-m", "2", f"http://127.0.0.1:{PORT}/v1/health", ok=False))
    if not ready: raise SystemExit("the control service does not start: see run/worker.log")


def stop_worker():
    global worker
    if worker is None: return
    if os.name == "nt": sh("taskkill", "/T", "/F", "/PID", worker.pid, ok=False)
    else: worker.terminate()
    worker.wait()
    worker = None


# Containers

def clean():
    names = docker("ps", "-aq", "--filter", "name=^/alan-net-").split()
    if names: docker("rm", "-f", *names)
    for net in docker("network", "ls", "-q", "--filter", "name=^alan-net-").split(): docker("network", "rm", net, ok=False)


def alan_once(n, *args): return docker("run", "--rm", "--name", f"alan-net-{n}-once", "-v", f"{folder(n)}:/state", "-e", f"ALAN_ADDRESS_KEY={ADDRESS_KEY}",
                                      "alan-net-node", *args)


BOX = ["--cap-add", "NET_ADMIN", "--device", "/dev/net/tun", "--sysctl", "net.ipv4.ip_forward=0"]


def node(n, *args, entry="alan", extra=()):
    docker("rm", "-f", f"alan-net-{n}-tools", f"alan-net-{n}", ok=False)
    docker("run", "-d", "--name", f"alan-net-{n}", "--network", "alan-net-lan", *BOX, "-v", f"{folder(n)}:/state", "-e", f"ALAN_ADDRESS_KEY={ADDRESS_KEY}", *extra,
           "--entrypoint", entry, "alan-net-node", *args)
    docker("run", "-d", "--name", f"alan-net-{n}-tools", "--network", f"container:alan-net-{n}", "--cap-add", "NET_RAW",
           "-v", f"{HERE / 'tools'}:/tools:ro", "-v", f"{RUN / 'caps'}:/caps", "alan-net-tools")


def daemon(n, on=True):
    fixed = ["--port", "4243"] if n == "one" else []
    node(n, "daemon", "--state", "/state", "--control", CONTROL, "--alan", alan, *fixed)
    if not until(15, lambda: "at /run" in logs(n)): raise SystemExit(logs(n))
    if on: switch_on(n)


def switch_on(n):
    # The one that switches on must stay connected.
    docker("exec", "-d", f"alan-net-{n}", "alan", "ctl", "--hold", '{"do":"on"}')
    if not until(30, lambda: state(n)["power"] == "on"): raise SystemExit(f"{n} does not switch on\n{logs(n)}")


def logs(n): return subprocess.run(["docker", "logs", f"alan-net-{n}"], capture_output=True, text=True, encoding="utf-8").stderr


def ask(n, do, **fields):
    out = docker("exec", f"alan-net-{n}", "alan", "ctl", json.dumps({"do": do, **fields}), ok=False)
    return json.loads(out) if out else {"ok": False, "error": "no answer"}


def want(n, do, **fields):
    a = ask(n, do, **fields)
    if not a["ok"]: raise SystemExit(f"{n}: {do}: {a}")
    return a


def state(n): return want(n, "hello", protocol=1)["state"]


def tool(n, *args, **k): return docker("exec", f"alan-net-{n}-tools", *args, ok=False, **k)


def tool_ok(n, *args): return subprocess.run(["docker", "exec", f"alan-net-{n}-tools", *args], capture_output=True, timeout=100).returncode == 0


def background(n, *args): docker("exec", "-d", f"alan-net-{n}-tools", *args)


def room_of(n, room): return next(r for r in state(n)["rooms"] if r["id"] == room)


def online(n, room): return {m["name"]: m["path"] for m in room_of(n, room)["members"] if m["online"] and m["path"] != "none"}


def dropped(n): return want(n, "stats")["dropped"]


def join(n, link, name, on=True):
    daemon(n, on=False)
    want(n, "set_name", name=name)
    a = want(n, "join", code=link)
    if on: switch_on(n)
    return a["room"]


def invite(n, room): return want(n, "invite", room=room, label="", hours=24)["link"]


def finds(n, game): return tool_ok(n, "python3", "/tools/discover.py", ip[n], "--bcast", BROADCAST, "--expect", ip[game])


def page(n, address): return "Alan test page" in tool(n, "curl", "-s", "-m", "6", f"http://{address}/")


def as_root(n, *args):
    """In the network of a container, with the rights to change it."""
    return docker("run", "--rm", "--cap-add", "NET_ADMIN", "--network", f"container:alan-net-{n}", "alan-net-tools", *args)


def block_udp(n):
    """All but questions for names, on every way except Alan's own adapter."""
    as_root(n, "sh", "-c", "for r in 'INPUT -i lo' 'OUTPUT -o lo' 'INPUT -i alan' 'OUTPUT -o alan' 'INPUT -p udp --sport 53' 'OUTPUT -p udp --dport 53';"
            " do iptables -A $r -j ACCEPT; done; iptables -A INPUT -p udp -j DROP; iptables -A OUTPUT -p udp -j DROP")


def through(n, port=3340):
    """Bytes at this TCP port, there and back."""
    out = as_root(n, "iptables", "-nvxL")
    return sum(int(l.split()[1]) for l in out.splitlines() if re.search(rf"tcp (dpt|spt):{port}\b", l))


def moves(n):
    """With whom this device moved a connection to another relay, and how long each time took."""
    found, start = [], {}
    for line in re.sub(r"\x1b\[[0-9;]*m", "", logs(n)).splitlines():
        at = datetime.datetime.fromisoformat(line[:26]) if re.match(r"\d{4}-", line) else None
        if m := re.search(r"moving to the relay \S+ with (\w+)", line): start[m[1]] = at
        elif (m := re.search(r" connected to (\w+)", line)) and m[1] in start: found.append((m[1], (at - start.pop(m[1])).total_seconds()))
    return found + [(other, None) for other in start]


def load(n, address, seconds=60):
    """Loads 3 MB through Alan. Returns the bytes that arrived."""
    out = tool(n, "curl", "-s", "-m", str(seconds), "-o", "/dev/null", "-w", "%{size_download}", f"http://{address}:12346/load")
    return int(out or 0)


def capture(nodes, on=True):
    for n in nodes:
        tool(n, "pkill", "-f", "capture.py")
        if on: background(n, "python3", "/tools/capture.py", f"/caps/{n}.jsonl")
    time.sleep(2)


def report(title): print(f"\n== {title}", flush=True)


args = sys.argv[1:]
clean()
if args == ["clean"]: sys.exit()
shutil.rmtree(RUN / "nodes", ignore_errors=True); shutil.rmtree(RUN / "caps", ignore_errors=True)
(RUN / "caps").mkdir(parents=True); (RUN / "worker.log").write_text("")
for image in () if "--as-built" in args else ("node", "tools", "openttd"):
    print("building", image, flush=True)
    docker("build", "-q", "-t", f"alan-net-{image}", "-f", HERE / f"images/{image}.Dockerfile", HERE.parent, timeout=1800)
ip = {}
try:
    docker("network", "create", "alan-net-lan")
    docker("network", "create", "--internal", "alan-net-web")
    alan = alan_once("one", "alan-key", "create", "--state", "/state")
    admin = alan_once("one", "id", "--state", "/state")
    start_worker()

    report("rooms and invites")
    print(alan_once("one", "alan-key", "publish", "--state", "/state", "--control", CONTROL, "--creator", admin))
    daemon("one", on=False)
    want("one", "set_name", name="One")
    home, other = want("one", "create_room", name="home")["room"], want("one", "create_room", name="other")["room"]
    links = [invite("one", home) for _ in range(3)]
    link_three = invite("one", other)
    docker("stop", "-t", "3", "alan-net-one")
    check("two joins while the creator is offline", join("two", links[0], "Two") == home)
    check("so does the later attacker", join("attacker", links[1], "Attacker") == home)
    check("they connect without the creator", until(40, lambda: "Attacker" in online("two", home) and "Two" in online("attacker", home)))
    daemon("one")
    check("the creator connects to both", until(40, lambda: len(online("one", home)) == 2))
    daemon("three", on=False)
    a = ask("three", "join", code=links[0])
    check(f"an invite works once ({a.get('error')})", not a["ok"])
    check("a third joins another room", join("three", link_three, "Three") == other)
    check("two rooms at once with different members", until(40, lambda: list(online("one", other)) == ["Three"] and len(online("one", home)) == 2))
    print("paths seen by one:", online("one", home), online("one", other))
    ip = {n: state(n)["me"]["ip"] for n in ("one", "two", "three", "attacker")}
    saved = lambda: json.dumps(json.loads((folder("three") / "rooms.json").read_text())["rooms"])
    listed = lambda: base64.b64decode(json.loads(saved())[0]["members"]["payload"])
    check("the creator has written the join into the list", until(20, lambda: b"Three" in listed()))

    report("LAN discovery with the real game")
    docker("run", "-d", "--name", "alan-net-two-game", "--network", "container:alan-net-two", "alan-net-openttd")
    background("two", "python3", "/tools/decoys.py", "/caps/decoys-two.log", "tcp:12345", "tcp:80", "udp:5353")
    background("one", "python3", "/tools/decoys.py", "/caps/decoys-one.log", "tcp:80", "tcp:445", "tcp:3389", "tcp:8080", "udp:5353")
    ports = [{"proto": p, "port": n} for p, n in (("udp", 3979), ("tcp", 3979), ("tcp", 12345))]
    want("two", "host", room=home, label="OpenTTD", ports=ports)
    time.sleep(3)
    check("with two rooms on, broadcasts go nowhere until one is chosen", not finds("one", "two"))
    want("one", "lan_room", room=home)
    check("the game answers a broadcast", finds("one", "two"))
    check("and is shown to the others", room_of("one", home)["hosted"][:1] and room_of("one", home)["hosted"][0]["label"] == "OpenTTD")
    check("the other room does not reach it", not tool_ok("three", "curl", "-s", "-m", "4", f"http://{ip['two']}:12345/"))
    check("control: a member of the room does", "DECOY" in tool("one", "curl", "-s", "-m", "4", f"http://{ip['two']}:12345/"))

    report("gateway and names")
    docker("run", "-d", "--name", "alan-net-web-server", "--network", "alan-net-web", "nginx:alpine", "sh", "-c",
           'echo "Alan test page" > /usr/share/nginx/html/index.html; exec nginx -g "daemon off;"')
    gateway = ["gateway", "--state", "/state", "--control", CONTROL, "--alan", alan, "--join", links[2], "--name", "web-server", "--port", "4242",
               "--external", "auto", "--forward", "tcp:80=alan-net-web-server:80", "--label", "Web"]
    node("gateway", *gateway)
    docker("network", "connect", "alan-net-web", "alan-net-gateway")
    check("the gateway joins by itself", until(40, lambda: "web-server" in online("two", home)))
    m = next(m for m in room_of("one", home)["members"] if m["name"] == "web-server")
    ip["gateway"] = m["ip"]
    check("two opens the page through the gateway", until(15, lambda: page("two", m["ip"])))
    want("one", "set_name_entry", room=home, name="web", device=m["id"])
    look = lambda n, name: docker("exec", f"alan-net-{n}", "getent", "ahostsv4", name, ok=False).split(" ")[0]
    check("web.home.alan is found by the system", until(10, lambda: look("two", "web.home.alan") == m["ip"]))
    check("ordinary names still work", look("two", "example.com") != "")
    check("the other room does not know the name", look("three", "web.home.alan") == "")
    dns = lambda n, *a: tool(n, "python3", "/tools/names.py", *a)
    check("the same answer by UDP and by TCP", dns("two", "web.home.alan") == dns("two", "web.home.alan", "tcp") == m["ip"])
    check("other domains are refused", dns("two", "example.com") == "error 5" and dns("two", "nope.alan") == "error 3")
    want("one", "set_only", room=home, device=m["id"], only=[admin, state("two")["me"]["id"]])
    check("`only` keeps the attacker from the gateway", until(5, lambda: "web-server" not in online("attacker", home)) and not page("attacker", m["ip"]))
    check("but not two", page("two", m["ip"]))
    docker("restart", "-t", "3", "alan-net-gateway")
    docker("restart", "-t", "0", "alan-net-gateway-tools")
    check("a restarted gateway comes back without its invite", until(40, lambda: page("two", m["ip"])))

    report("own relays")
    LOAD = 3_000_000
    background("two", "sh", "-c", f"mkdir -p /srv/load && head -c {LOAD} /dev/urandom > /srv/load/load && cd /srv/load && exec python3 -m http.server 12346")
    want("two", "host", room=home, label="Load", ports=[{"proto": "tcp", "port": 12346}])
    as_root("one", "sh", "-c", "iptables -A INPUT -p tcp --dport 3340; iptables -A OUTPUT -p tcp --sport 3340")
    broken = lambda: sum(logs(n).count("disconnected from") for n in ("one", "two", "attacker"))
    # The gateway has just been restarted.
    until(30, lambda: "web-server" in online("one", home))
    time.sleep(12)
    lost = broken()
    want("one", "relay_host", on=True, url="http://alan-net-one:3340")
    own = lambda n: (state(n)["relay"] or {})
    check("two moves to the relay that one hosts", until(40, lambda: own("two") == {"host": "alan-net-one", "own": True}))
    check("so does three, through its own room", until(20, lambda: own("three").get("own")))
    check("the hosting device uses its own at once", until(20, lambda: own("one").get("own")))
    path = lambda n, name: online(n, home).get(name)
    time.sleep(15)
    check("no direct connection was made anew for it", broken() == lost and not any(map(moves, ("one", "two", "attacker"))))
    check("a direct path stays in use", path("one", "Two") == "direct" and load("one", ip["two"]) == LOAD and path("one", "Two") == "direct")
    block_udp("two")
    check("without UDP they stay in touch", until(60, lambda: path("one", "Two") == path("two", "One") == "relayed"))
    time.sleep(15)
    before = through("one")
    got = load("one", ip["two"])
    moved = through("one") - before
    check(f"the open connection uses the own relay: {got} bytes arrived, {moved} at its port", got == LOAD and moved > LOAD)
    time.sleep(70)
    moved = {n: moves(n) for n in ("one", "two", "attacker", "gateway")}
    every = [(n, *move) for n in moved for move in moved[n]]
    # Two's three connections. Others may have lost their direct path for a while, and then move too.
    check(f"no connection moved twice, seconds without it: {moved}", len(every) >= 3 and len({m[:2] for m in every}) == len(every)
          and all(took is not None and took < 1 for *_, took in every))
    want("one", "off")
    until(20, lambda: state("one")["power"] == "off")
    switch_on("one")
    took = until(100, lambda: own("one").get("own"))
    check(f"after switching on, the hosting device uses its own again within {took} s", took and took < 15)
    until(60, lambda: path("one", "Two"))
    check("two and the later attacker are on the own relay", until(60, lambda: own("two").get("own") and own("attacker").get("own") and path("two", "Attacker") == "relayed"))
    # The relay vanishes without a word.
    docker("kill", "alan-net-one")
    took = until(90, lambda: own("two").get("own") is False and own("attacker").get("own") is False and path("two", "Attacker") == "relayed"
                 and load("attacker", ip["two"], 10) > 100_000)
    check(f"they find each other through a public one within {took} s", took and took < 45)
    docker("start", "alan-net-one"); docker("restart", "-t", "0", "alan-net-one-tools")
    until(15, lambda: ask("one", "hello", protocol=1)["ok"])
    switch_on("one")
    took = until(120, lambda: own("two").get("own") and path("one", "Two"))
    check(f"and use the own one again {took} s after it is back", took and took < 45)
    as_root("one", "tc", "qdisc", "add", "dev", "eth0", "root", "netem", "delay", "2500ms")
    time.sleep(25)
    want("one", "off")
    until(20, lambda: state("one")["power"] == "off")
    as_root("one", "tc", "qdisc", "del", "dev", "eth0", "root")
    docker("exec", "-d", "alan-net-one", "alan", "ctl", "--hold", '{"do":"on"}')
    check("off and on again works with a fixed port, also after a choked network", until(20, lambda: state("one")["power"] == "on"))
    until(60, lambda: path("one", "Two"))
    want("one", "relay_host", on=False, url="http://alan-net-one:3340")
    check("and back to a public one", until(60, lambda: own("two").get("own") is False))
    check("the open connection too", until(60, lambda: load("one", ip["two"], 10) > 100_000))
    as_root("two", "iptables", "-F")
    check("and it becomes direct again", until(90, lambda: path("one", "Two") == "direct"))
    node("relay", "relay", "--state", "/state", "--control", CONTROL, "--alan", alan, "--join", invite("one", home))
    check("a relay on its own joins and answers", until(30, lambda: tool("relay", "curl", "-s", "-o", "/dev/null", "-w", "%{http_code}", "http://127.0.0.1:3340/") == "200"))
    docker("rm", "-f", "alan-net-relay-tools", "alan-net-relay")

    want("two", "unhost", label="Load")

    if "--relays" in args: raise SystemExit()

    report("a member without a filter")
    evil = lambda: node("attacker", "/state", "/state/connected.json", entry="evil")
    connected = lambda n: json.loads((folder(n) / "connected.json").read_text() or "[]") if (folder(n) / "connected.json").exists() else []
    docker("rm", "-f", "alan-net-attacker-tools", "alan-net-attacker")
    evil()
    check("it is connected to one and two, not to the gateway", until(50, lambda: {ip["one"], ip["two"]} <= set(connected("attacker"))) and ip["gateway"] not in connected("attacker"))
    nodes = ["one", "two", "gateway", "attacker"]
    capture(nodes)
    print(tool("attacker", "python3", "/tools/attack.py", "send", ip["attacker"], ip["one"], ip["two"], ip["gateway"]))
    time.sleep(2)
    capture(nodes, on=False)
    out = tool("attacker", "python3", "/tools/attack.py", "verdict", "/caps")
    cases = re.findall(r"^(PASS|FAIL) ", out, re.M)
    check(f"{len(cases)} packet cases", cases and "FAIL" not in cases) or print(out)
    hits = (RUN / "caps/decoys-two.log").read_text()
    check("overlapping fragments did not reach a closed port", "udp:5353" not in hits and "tcp:80 " not in hits)
    print("refused by one:", dropped("one"))

    report("a port scan by that member")
    def scan(n):
        out = tool("attacker", "nmap", "-sS", "-Pn", "-n", "-p-", "--min-rate", "1500", "--max-rate", "1500", "--max-retries", "1",
                   "--initial-rtt-timeout", "1s", "--max-rtt-timeout", "2s", "--host-timeout", "100s", "-oG", "-", ip[n], timeout=118)
        return sorted(re.findall(r"(\d+)/(?:open|closed)/tcp", out)), "Timeout" not in out
    found, done = scan("two")
    check(f"two answers only where it hosts: {found}", found == ["12345", "3979"] and done)
    before = sum(v for k, v in dropped("one").items() if k in ("closed_port", "never_open"))
    lines = (RUN / "caps/decoys-one.log").read_text()
    found, done = scan("one")
    refused = sum(v for k, v in dropped("one").items() if k in ("closed_port", "never_open")) - before
    check(f"one answers nowhere: {found}", found == [] and done)
    check(f"and the probes did arrive: {refused} refused", refused >= 65535)
    check("no program on one was touched", (RUN / "caps/decoys-one.log").read_text() == lines)

    report("a stranger")
    shutil.copy(folder("attacker") / "rooms.json", folder("outsider") / "rooms.json")
    shutil.copy(folder("attacker") / "device.key", folder("outsider") / "device.key")
    (folder("outsider") / "own").mkdir(exist_ok=True)
    docker("run", "--rm", "--name", "alan-net-outsider-once", "-v", f"{folder('outsider') / 'own'}:/state", "alan-net-node", "id", "--state", "/state")
    ip["outsider"] = "10.213.66.66"
    refused = dropped("two").get("refused_connection", 0)
    capture(["one", "two"])
    node("outsider", "/state", "/state/connected.json", "/state/own", ip["outsider"], entry="evil")
    time.sleep(20)
    # The attacker, which refuses nobody, does not count.
    check(f"no honest device lets it in: {connected('outsider')}", not set(connected("outsider")) - {ip["attacker"]})
    check("it finds no game and no open port", not finds("outsider", "two") and not tool_ok("outsider", "curl", "-s", "-m", "4", f"http://{ip['two']}:12345/"))
    more = dropped("two").get("refused_connection", 0) - refused
    check(f"it did try: two refused {more} times", more > 0)
    capture(["one", "two"], on=False)
    # Going out, there are attempts of iroh to reach the address that the stranger names; our filter drops them.
    seen = [json.loads(l) for n in ("one", "two") for l in (RUN / f"caps/{n}.jsonl").read_text().splitlines()]
    check("no packet of it reached an adapter", seen and not [p for p in seen if p.get("dir") == "in" and p.get("src") == ip["outsider"]])
    docker("rm", "-f", "alan-net-outsider-tools", "alan-net-outsider")

    report("removal")
    folder("saved"); shutil.copy(folder("two") / "rooms.json", folder("saved") / "rooms.json")
    background("attacker", "python3", "/tools/probe.py", ip["attacker"], ip["two"], "30", "/caps/probe.txt")
    time.sleep(6)
    bad = next(m["id"] for m in room_of("one", home)["members"] if m["name"] == "Attacker")
    start = float(tool("attacker", "date", "+%s.%N"))
    want("one", "remove_member", room=home, device=bad)
    took = time.time()
    time.sleep(20)
    times = [float(l.split()[0]) for l in (RUN / "caps/probe.txt").read_text().splitlines()]
    after = [t - start for t in times if t > start]
    check(f"two answered it {len(times) - len(after)} times before, and for {max(after, default=0):.2f} s after the request", len(times) - len(after) > 40 and max(after, default=0) < 2)
    check("two still serves the others", finds("one", "two"))

    report("the control service is away")
    stop_worker()
    for n in ("one", "two"):
        docker("restart", "-t", "3", f"alan-net-{n}"); docker("restart", "-t", "0", f"alan-net-{n}-tools")
        switch_on(n)
    docker("restart", "-t", "0", "alan-net-two-game")
    check("known rooms connect after a restart", until(40, lambda: "Two" in online("one", home)))
    check("the problem is shown", until(10, lambda: (state("one")["problem"] or {}).get("code") == "control_down"))
    a = ask("one", "invite", room=home, label="", hours=1)
    check("a change is refused, not kept half", a.get("error") == "control_down")
    time.sleep(10)
    check("the removed member stays out", not set(connected("attacker")) & {ip["one"], ip["two"]})
    # An old copy of the file, as after restoring a backup: two trusts the removed member until it hears more.
    docker("stop", "-t", "3", "alan-net-two")
    shutil.copy(folder("saved") / "rooms.json", folder("two") / "rooms.json")
    docker("start", "alan-net-two"); docker("restart", "-t", "0", "alan-net-two-tools"); docker("restart", "-t", "0", "alan-net-two-game")
    until(10, lambda: ask("two", "hello", protocol=1)["ok"])
    switch_on("two")
    names = lambda n: [m["name"] for m in room_of(n, home)["members"]]
    took = until(30, lambda: "Attacker" not in names("two"))
    check(f"two learns the newer list from another member, {took} s after the start", took)
    start_worker(keep=True)
    check("the problem disappears when the service is back", until(90, lambda: state("one")["problem"] is None))
    docker("restart", "-t", "0", "alan-net-attacker")
    time.sleep(12)
    check("a restart does not help the removed member", not set(connected("attacker")) & {ip["one"], ip["two"]})

    report("the window closes")
    holder = 'for p in /proc/[0-9]*; do [ "$(cat $p/comm)" = alan ] && grep -q hold $p/cmdline && kill ${p#/proc/}; done; true'
    docker("exec", "alan-net-two", "sh", "-c", holder)
    check("closing the connection that switched on switches off", until(10, lambda: state("two")["power"] == "off"))
    check("and resolv.conf is as before", "alan" not in docker("exec", "alan-net-two", "cat", "/etc/resolv.conf"))
except SystemExit as e:
    if e.code: raise
finally:
    if "--keep" not in args:
        for n in ("one", "two", "three", "gateway", "attacker"):
            try: (RUN / f"{n}.log").write_text(logs(n), encoding="utf-8")
            except Exception: pass
        clean()
    stop_worker()
print(f"\n{len(fails)} failed" + "".join(f"\n  {f}" for f in fails))
sys.exit(len(fails) > 0)
