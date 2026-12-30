"""The gateways in containers, with stand-ins for the games. Needs Docker, Node and Python 3.

    python test.py               runs every step and removes everything again
    python test.py --keep        leaves the containers running
    python test.py --no-scan     leaves out the port scans, which take 3 minutes
    python test.py clean         only removes what an earlier run left

Every container, network and volume starts with alan-gw-. Two gateways: `private` is the folder of that name, and `game` is
test/game, a game with ports and a website. In the room `home` are one (its owner), two, the attacker and the game; in the
room `den` are only one and the private service.
"""
import concurrent.futures, json, pathlib, re, shutil, socket, subprocess, sys, threading, time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "harness"))
from lab import Lab, check, docker, end, report, sh, until

RUN = HERE / "run"
PORT, OWN_PROGRAM = 8795, 8796
GATEWAYS = {"game": 42431, "private": 42433}
FOLDERS = {"game": HERE / "test/game", "private": HERE / "private"}
ALAN_USER, PROXY_USER = "10001", "10002"
SITE, BOOKS = "shop.home.alan", "books.den.alan"
# Players reach 47624 by TCP and UDP, the game's 11000 at 11100, and by UDP its 47625 at 47700. Nobody may reach the rest.
GAME_PORTS = {11011: 11011, 11012: 11012, 11013: 11013, 47624: 47624, 11100: 11000}
SERVER = [*GAME_PORTS.values(), 11021, 12000, "47624/udp", "47625/udp", "47626/udp", "11000/udp"]
END = "Connection: close\\r\\n\\r\\n"
lab = Lab("alan-gw", RUN, PORT, "members", {HERE / "test": "/test"})
want, state, tool, look, logs = lab.want, lab.state, lab.tool, lab.look, lab.logs
subnets, room = [], {}


def network(name, *args):
    """With a small range of its own: Docker has only about 30 for all networks on this PC."""
    subnets.append(name)
    docker("network", "create", *args, "--subnet", f"10.98.{len(subnets)}.0/24", f"alan-gw-{name}")


def gw(g): return f"alan-gw-{g}-gateway-1"


def compose(g, *args, **env):
    base = {"ALAN_CONTROL": lab.control, "ALAN_JOIN": "", "ALAN_PORT": str(GATEWAYS[g]), "ALAN_BIND": "127.0.0.1",
            "ALAN_EXTERNAL": f"{lab.host}:{GATEWAYS[g]}", "GATEWAY_IMAGE": "alan-gw-gateway", "ALLOW_LOCAL": f"tcp:{lab.host}:{PORT}",
            "GAME_NETWORK": f"alan-gw-{g}-game", "LABEL": "books", "SITE": BOOKS, "UPSTREAM": "server:4567", "PORT_FOLDER": str(RUN / "port")}
    return sh("docker", "compose", "-p", f"alan-gw-{g}", "-f", FOLDERS[g] / "compose.yml", *args, env={**base, **env})


def desk_for(g):
    """The gateway's way to the front desk, with the rights of `alan`: the guard lets only that user through."""
    lab.beside(gw(g), f"alan-gw-{g}-desk", "--user", ALAN_USER)


def client(n, *args, **k): return tool(n, "python3", "/test/client.py", *args, **k)


def http(ip, sni, request, n="two"): return client(n, "http", ip, sni, request)


def first(answer): return (answer.splitlines() or [""])[0].strip()


def member(n, g): return next((m for m in lab.room_of(n, room[g])["members"] if m["name"] == {"game": "my-game", "private": "books"}[g]), {})


def standin(name, net, alias, *ports):
    docker("run", "-d", "--name", f"alan-gw-{name}", "--network", net, "--network-alias", alias, "-v", f"{HERE / 'test'}:/test:ro",
           "python:3.13.15-slim", "python3", "/test/standin.py", alias, *ports)


def curl(n, url, *more, ip=None, root="/state/authority.crt"):
    where = ["--resolve", f"{url.split('/')[2]}:443:{ip}"] if ip else []
    return tool(n, "curl", "-s", "-m", "10", "--cacert", root, *where, *more, url)


def opens(container, ip, port, user="0", protocol="tcp"):
    """For UDP: whether the datagram may leave."""
    send = " && echo x >&3" if protocol == "udp" else ""
    r = subprocess.run(["docker", "exec", "-u", user, container, "timeout", "4", "bash", "-c", f"exec 3<>/dev/{protocol}/{ip}/{port}{send}"], capture_output=True)
    return r.returncode == 0


def together(work, items):
    """Refused connections take 4 seconds each."""
    with concurrent.futures.ThreadPoolExecutor(8) as pool: return list(pool.map(lambda i: work(*i), items))


def as_user(user, command):
    r = subprocess.run(["docker", "exec", "-u", user, gw("game"), "bash", "-c", command], capture_output=True, text=True, encoding="utf-8", errors="replace")
    return r.returncode, r.stdout + r.stderr


def dropped(container, counter="closed"):
    return int(re.search(r"packets (\d+)", docker("exec", container, "nft", "list", "counter", "inet", "guard", counter))[1])


def own_program():
    """A program of this PC that listens on 127.0.0.1 only."""
    s = socket.create_server(("127.0.0.1", OWN_PROGRAM))
    def serve():
        while True: s.accept()[0].close()
    threading.Thread(target=serve, daemon=True).start()


def address(container, network): return docker("inspect", container, "--format", f'{{{{(index .NetworkSettings.Networks "{network}").IPAddress}}}}')


def started(g): return docker("inspect", gw(g), "--format", "{{.State.StartedAt}} {{.RestartCount}}")


def comes_back(g, was, condition):
    """After a new start of the container, whose network is a new one."""
    if not until(20, lambda: started(g) != was): return False
    desk_for(g)
    return until(60, condition)


def build():
    lab.build("gateway", HERE / "Dockerfile")
    for image in "node", "tools": lab.build(image, HERE.parent / f"harness/images/{image}.Dockerfile")
    for image in "browser", "taken": lab.build(image, HERE / f"test/{image}.Dockerfile", HERE / "test")


def start_servers():
    for g in GATEWAYS: network(f"{g}-game", "--internal")
    network("members")
    standin("server", "alan-gw-game-game", "my-game-server", *SERVER)
    standin("site", "alan-gw-game-game", "my-game-website", 3000, 3001)
    standin("client", "alan-gw-game-game", "my-game-client", 8080)
    # In truth these are not even on this network.
    standin("panel", "alan-gw-game-game", "my-game-panel", 7788)
    standin("db", "alan-gw-game-game", "my-game-database", 3306, "47624/udp")
    standin("books", "alan-gw-private-game", "server", 4567)
    standin("books-db", "alan-gw-private-game", "database", 5432)


def scan(n, ip, expected):
    if "--no-scan" in args: return expected
    out = tool(n, "nmap", "-sS", "-Pn", "-n", "-p-", "--min-rate", "1500", "--max-rate", "1500", "--max-retries", "1", "--initial-rtt-timeout", "1s",
               "--max-rtt-timeout", "2s", "--host-timeout", "105s", "-oG", "-", ip, timeout=118)
    return sorted(map(int, re.findall(r"(\d+)/(?:open|closed)/tcp", out))) if "Timeout" not in out else "timeout"


args = sys.argv[1:]
lab.clean()
if args == ["clean"]: sys.exit()
shutil.rmtree(RUN, ignore_errors=True)
(RUN / "port").mkdir(parents=True)
build()
try:
    setup = lab.start_desk()
    start_servers()

    report("two rooms, with one gateway each")
    lab.daemon("one", on=False)
    want("one", "set_name", name="One")
    want("one", "add_desk", code=setup)
    room = {g: want("one", "create_room", name=name)["room"] for g, name in (("game", "home"), ("private", "den"))}
    lab.switch_on("one")
    for n in ("two", "attacker"): lab.join(n, lab.invite("one", room["game"]), n)
    # The private one reads its address from a file that comes later, as from alan-port.
    for g in GATEWAYS:
        compose(g, "up", "-d", ALAN_JOIN=lab.invite("one", room[g]), **({"ALAN_EXTERNAL": "file:/external/address"} if g == "private" else {}))
        desk_for(g)
    check("a gateway starts without its outside address", until(60, lambda: "on, address" in logs("private-gateway-1")))
    (RUN / "port/address").write_text(f"{lab.host}:{GATEWAYS['private']}\n")
    check("and announces it once it is known", until(20, lambda: "reachable from outside" in logs("private-gateway-1")))
    ip = {}
    for g in GATEWAYS:
        if not check(f"{g} joins with its invite", until(60, lambda: member("one", g).get("path", "none") != "none")): print(logs(f"{g}-gateway-1")[-3000:])
        ip[g] = member("one", g)["ip"]
        check(f"{g} is reached directly, through its one UDP port", until(40, lambda: member("one", g)["path"] == "direct"))
    check("the gateways are marked as machines, and people are not",
          {m["name"] for r in state("one")["rooms"] for m in r["members"] if m["machine"]} == {"my-game", "books"})
    want("one", "set_site", room=room["game"], name="shop", device=member("one", "game")["id"])
    check("the owner's name for it is found", until(20, lambda: look("two", SITE) == ip["game"]))
    check("and the one that every member has", look("two", "my-game.home.alan") == ip["game"] and look("one", BOOKS) == ip["private"])
    check("nothing in the log about names", "names do not work" not in logs("game-gateway-1"))

    report("the container")
    check("it tells its address", ip["game"] in compose("game", "exec", "-T", "gateway", "hostname", "-I").split())
    info = json.loads(docker("inspect", gw("game")))[0]
    h = info["HostConfig"]
    check("read-only, few rights, no socket", h["ReadonlyRootfs"] and h["CapDrop"] == ["ALL"] and "no-new-privileges:true" in h["SecurityOpt"]
          and sorted(c.replace("CAP_", "") for c in h["CapAdd"]) == ["KILL", "NET_ADMIN", "SETGID", "SETUID"] and "docker.sock" not in json.dumps(info["Mounts"]))
    check("one published port", list(h["PortBindings"]) == ["42431/udp"])
    lines = docker("exec", gw("game"), "bash", "-c", 'for p in /proc/[0-9]*; do echo $(cat $p/comm) $(grep -E "^(Uid|Groups|CapPrm|CapEff|CapInh|CapAmb|NoNewPrivs)" $p/status); done')
    for name, user in (("alan", ALAN_USER), ("caddy", PROXY_USER)):
        own = [l for l in lines.splitlines() if l.startswith(name + " ")]
        check(f"{name} runs as {user} without any right", own and all(f"Uid: {user} {user} {user} {user}" in l and "NoNewPrivs: 1" in l
              and len(re.findall(r"Cap\w+: 0{16}", l)) == 4 for l in own)) or print(own)

    report("the website")
    asked = lambda path, *more: re.search(r"STANDIN (\S+)\n\S+ (\S+)", curl("two", f"https://{SITE}{path}", *more))
    for path, answer in {"/": ("my-game-website", "/"), "/shop?pid=1&sas=x": ("my-game-website", "/shop?pid=1&sas=x"),
                         "/play/": ("my-game-client", "/"), "/play/a/b?c": ("my-game-client", "/a/b?c")}.items():
        got = asked(path)
        check(f"{path} -> {got and got.groups()}", got and got.groups() == answer)
    check("a member's own name leads to the gateway, but not to a site that it does not have", curl("two", "https://my-game.home.alan/") == "")
    check("the private one", "STANDIN server" in curl("one", f"https://{BOOKS}/"))
    for path in ("/", "/play/"):
        told = curl("two", f"https://{SITE}{path}", "-H", "X-Forwarded-Proto: http", "-H", "X-Forwarded-Host: evil.example", "-H", "X-Forwarded-For: 1.2.3.4").lower()
        check(f"{path}: the server is told https and its own name, whatever the player says", f"x-forwarded-proto: https" in told
              and f"x-forwarded-host: {SITE}" in told and f"host: {SITE}" in told and "evil" not in told and "1.2.3.4" not in told) or print(told)
    check("http leads to https", tool("two", "curl", "-s", "-m", "8", "-o", "/dev/null", "-w", "%{redirect_url}", f"http://{SITE}/shop") == f"https://{SITE}/shop")
    asked_ = http(ip["game"], SITE, f"GET /play/socket HTTP/1.1\\r\\nHost: {SITE}\\r\\nOrigin: https://{SITE}\\r\\nConnection: Upgrade\\r\\n"
                  "Upgrade: websocket\\r\\nSec-WebSocket-Version: 13\\r\\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\\r\\n\\r\\n").lower()
    check("the server hears of a WebSocket and its Origin", "get /socket " in asked_ and "upgrade: websocket" in asked_ and f"origin: https://{SITE}" in asked_)

    report("certificates")
    check("each player's own PC vouches for it", "STANDIN" in curl("one", f"https://{SITE}/") and "STANDIN" in curl("two", f"https://{SITE}/"))
    shutil.copy(lab.folder("one") / "authority.crt", lab.folder("two") / "of-one.crt")
    check("and for nobody else", curl("two", f"https://{SITE}/", root="/state/of-one.crt") == "")
    check("a browser that does not trust that PC refuses it", tool("two", "curl", "-s", "-m", "8", "-o", "/dev/null", "-w", "%{ssl_verify_result}", f"https://{SITE}/") not in ("", "0"))
    names = tool("two", "sh", "-c", f"curl -sv --cacert /state/authority.crt -o /dev/null https://{SITE}/ 2>&1 | grep -i 'subjectAltName\\|expire'")
    check(f"it is for this name, and short: {names}", SITE in names)
    check("HTTP/1.1 only, where no tunnel can hide", tool("two", "curl", "-s", "--http2", "--cacert", "/state/authority.crt", "-o", "/dev/null", "-w", "%{http_version}", f"https://{SITE}/") == "1.1")
    docker("run", "-d", "--name", "alan-gw-browser", "--network", "container:alan-gw-two", "-v", f"{lab.folder('two')}:/state:ro", "alan-gw-browser")
    out = docker("exec", "alan-gw-browser", "python3", "-I", "/browser.py", f"https://{SITE}/", "done({secure: isSecureContext, text: document.documentElement.textContent})", ok=False)
    check("Firefox: padlock", '"secure": true' in out and "STANDIN my-game-website" in out) or print(out)

    report("the game's ports")
    m, inner_udp = ip["game"], lambda: re.findall(r"hit (?:47626|11000)/udp", logs("server"))
    out = client("two", "echo", m, *GAME_PORTS).split()
    check("by TCP, one of them at another number", out == [f"my-game-server:{p}:hello" for p in GAME_PORTS.values()]) or print(out)
    check("but not that one's inner number", "hello" not in client("two", "echo", m, "11000"))
    # 1122 bytes are the most that Alan's adapter takes in one piece, and 1472 the most on Docker's networks
    sizes = "1 1000 1122 1123 1200 1450 1472 1473 4000 9000"
    out = client("two", "udp", m, "47624", *sizes.split())
    check(f"datagrams come back whole, also the large ones: {out}", out == sizes)
    out = client("two", "udp", m, "47700", "5", "1450")
    check(f"at another port than the game's: {out}", out == "5 1450")
    out = client("two", "later", m, "47624")
    check(f"the game may send without being asked: {out}", out == "later, later 1, later 2")
    both = list(together(lambda n: client(n, "players", m, "47624", "20"), [("one",), ("two",)]))
    check(f"each program of two players at once has a port of its own, and gets its own answers: {both}", both == ["20 20 0"] * 2)
    small, large = together(lambda size: client("two", "stream", m, "47624", size, "3000", "200"), [("1000",), ("1450",)])
    check(f"15 seconds of 200 a second, of 3000: {small} small, {large} large", int(small) >= 2970 and int(large) >= 2970)
    for port in ("47625", "47626", "11000", "3306", "53"):
        check(f"{port}/udp is closed", client("two", "udp", m, port, "5") == "")
    check("nobody came to the game's other UDP ports", not inner_udp())
    def refused(entry):
        r = subprocess.run(["docker", "run", "--rm", "--network", "none", "-e", f"GAME_PORTS={entry}", "-e", "GAME_HOST=game", "-e", "ALAN_PORT=4243",
                            "alan-gw-gateway"], capture_output=True, text=True, timeout=60)
        return r.returncode != 0 and "wrong GAME_PORTS" in r.stderr
    entries = ("47624/sctp", "47624/udp/udp", "0/udp", "70000/udp", "47624/", "/udp")
    for entry, good in zip(entries, together(refused, [(e,) for e in entries])): check(f"GAME_PORTS={entry} is refused", good)

    report("upgrades and tunnels")
    for path in ("/", "/play/x"):
        for method, values in (("GET", ["h2c"]), ("GET", ["H2C"]), ("GET", ["TLS/1.0"]), ("GET", ["websocket, h2c"]), ("GET", ["h2c, websocket"]), ("GET", [""]), ("TRACE", ["websocket"])):
            out = http(m, SITE, f"{method} {path} HTTP/1.1\\r\\nHost: {SITE}\\r\\nConnection: Upgrade, HTTP2-Settings\\r\\nHTTP2-Settings: AAMAAABkAARAAAAAAAIAAAAA\\r\\n"
                       + "".join(f"Upgrade: {v}\\r\\n" for v in values) + "\\r\\n")
            check(f"{method} {path}, Upgrade: {values} is refused: {first(out)}", out.startswith("HTTP/1.1 400"))
        for values in (["h2c", "websocket"], ["websocket", "h2c"]):
            out = http(m, SITE, f"GET {path} HTTP/1.1\\r\\nHost: {SITE}\\r\\nConnection: Upgrade\\r\\n" + "".join(f"Upgrade: {v}\\r\\n" for v in values) + "\\r\\n")
            check(f"two headers {values} at {path}: the server never hears of h2c", out and "h2c" not in out.lower())
    for method in ("CONNECT", "TRACE"):
        out = http(m, SITE, f"{method} / HTTP/1.1\\r\\nHost: {SITE}\\r\\n{END}")
        check(f"{method} with a good name: {first(out)}", out.startswith("HTTP/1.1 4"))

    report("host tricks")
    bare, before = "my-game-website", logs("site").count("hit")
    tricks = {
        "another Host": (SITE, f"GET / HTTP/1.1\\r\\nHost: {bare}\\r\\n{END}"),
        "a member's name": (SITE, f"GET / HTTP/1.1\\r\\nHost: my-game.home.alan\\r\\n{END}"),
        "localhost": (SITE, f"GET / HTTP/1.1\\r\\nHost: localhost\\r\\n{END}"),
        "the address as Host": (SITE, f"GET / HTTP/1.1\\r\\nHost: {m}\\r\\n{END}"),
        "no Host, HTTP/1.1": (SITE, f"GET / HTTP/1.1\\r\\n{END}"),
        "no Host, HTTP/1.0": (SITE, "GET / HTTP/1.0\\r\\n\\r\\n"),
        "empty Host": (SITE, f"GET / HTTP/1.1\\r\\nHost:\\r\\n{END}"),
        "two Hosts": (SITE, f"GET / HTTP/1.1\\r\\nHost: {SITE}\\r\\nHost: {bare}\\r\\n{END}"),
        "absolute form, bare name": (SITE, f"GET http://{bare}/ HTTP/1.1\\r\\nHost: {SITE}\\r\\n{END}"),
        "SNI and Host of a server": (bare, f"GET / HTTP/1.1\\r\\nHost: {bare}\\r\\n{END}"),
        "port 80, bare name": ("plain", f"GET / HTTP/1.1\\r\\nHost: {bare}\\r\\n{END}"),
        "port 80, no Host": ("plain", "GET / HTTP/1.0\\r\\n\\r\\n"),
        "CONNECT": (SITE, f"CONNECT my-game-panel:7788 HTTP/1.1\\r\\nHost: my-game-panel:7788\\r\\n{END}"),
    }
    for what, (sni, request) in tricks.items():
        out = http(m, sni, request)
        # An error of the proxy itself (400) is fine; a page is not.
        check(f"{what}: {first(out)}", "STANDIN" not in out and not re.match(r"HTTP/1.. (2|3|5)", out))
    check("none of them came to the website", logs("site").count("hit") == before)
    out = http(ip["private"], BOOKS, f"GET / HTTP/1.1\\r\\nHost: other.den.alan\\r\\n{END}", n="one")
    check("the private one answers no other name either", "STANDIN" not in out and not out.startswith("HTTP/1.1 2"))
    check("a friend finds neither its name nor its address", look("two", BOOKS) == "" and curl("two", f"https://{BOOKS}/", ip=ip["private"]) == ""
          and not http(ip["private"], BOOKS, f"GET / HTTP/1.1\\r\\nHost: {BOOKS}\\r\\n{END}").startswith("HTTP"))

    report("limit per address")
    served = client("two", "hold", m, "11011", "100")
    check(f"one player gets 64 of 100 connections: {served}", served == "64")
    lab.background("two", "python3", "/test/client.py", "hold", m, "11011", "100", "20")
    lab.background("two", "python3", "/test/client.py", "hold", m, "443", "100", "8")
    time.sleep(3)
    check("others still play and open the website", "hello" in client("one", "echo", m, "11011") and "STANDIN" in curl("one", f"https://{SITE}/"))
    udp_full = time.time()
    out = client("two", "players", m, "47624", "100")
    check(f"by UDP, too, one player gets 64 of 100: {out}", out == "64 64 0")
    check("while others still play", client("one", "udp", m, "47624", "5") == "5" and client("two", "udp", m, "47624", "5") == "")

    report("what a scan finds")
    expected = sorted([80, 443, *GAME_PORTS])
    lab.node("attacker", "/state", "/state/connected.json", entry="evil")
    file = lab.folder("attacker") / "connected.json"
    connected = lambda: json.loads(file.read_text() or "[]") if file.exists() else []
    check("a member without a filter is connected", until(60, lambda: m in connected()))
    of_two, of_attacker, of_private = together(scan, [("two", m, expected), ("attacker", m, expected), ("attacker", ip["private"], [])])
    check(f"a member: {of_two}", of_two == expected)
    check(f"without a filter: {of_attacker}", of_attacker == expected)
    check(f"without a filter, the private one: {of_private}", of_private == [] and ip["private"] not in connected())
    # Its Alan certifies nothing, so it gets no TLS at all.
    out = http(m, SITE, f"GET / HTTP/1.1\\r\\nHost: {bare}\\r\\n{END}", n="attacker")
    check(f"it gets no further with a Host: {first(out)}", "STANDIN" not in out)
    for port in ("47625", "47626", "11000"):
        check(f"without a filter, {port}/udp is closed too", client("attacker", "udp", m, port, "5") == "")
    check("no database or panel was touched", not any("hit" in logs(n) for n in ("db", "books-db", "panel")))
    check("nor the game's other ports", not inner_udp() and not re.search(r"hit (11021|12000|3001)", logs("server") + logs("site")))

    report("gateways among themselves")
    targets = {"game": [(address("alan-gw-server", "alan-gw-game-game"), 11011, ALAN_USER), (address("alan-gw-site", "alan-gw-game-game"), 3000, PROXY_USER)],
               "private": [(address("alan-gw-books", "alan-gw-private-game"), 4567, PROXY_USER)]}
    for g, o in (("game", "private"), ("private", "game")):
        check(f"{g} reaches its own", all(opens(gw(g), *t) for t in targets[g]))
        others = [t[:2] for t in targets[o]] + [(ip[o], 443), (address(gw(o), f"alan-gw-{o}_internet"), 8443)]
        check(f"but not the other: {len(others)} tries by each user", not any(together(lambda *t: opens(gw(g), *t), [(*t, u) for t in others for u in (ALAN_USER, PROXY_USER)])))
    check("on its own network, a gateway offers nothing", not any(opens("alan-gw-site", address(gw("game"), "alan-gw-game-game"), p) for p in (80, 443, 8080, 8443, 2019, 11011)))

    report("a program that was taken over")
    g = gw("game")
    own_program()
    check("control: an ordinary container reaches a program on 127.0.0.1 of this PC", opens("alan-gw-two", lab.host, OWN_PROGRAM))
    server, site_, panel, db = (address(f"alan-gw-{n}", "alan-gw-game-game") for n in ("server", "site", "panel", "db"))
    gateway_of = lambda net: json.loads(docker("network", "inspect", net))[0]["IPAM"]["Config"][0]["Gateway"]
    # Dropped inside the container, so nothing reaches these addresses.
    closed = {"this PC": lab.host, "Docker's bridge": "172.17.0.1", "own bridge": gateway_of("alan-gw-game_internet"), "the game's bridge": gateway_of("alan-gw-game-game"),
              "home network": "192.168.1.1", "10/8": "10.1.2.3", "Tailscale": "100.100.100.100", "link-local": "169.254.169.254", "a foreign 10.213": "10.213.99.99"}
    inner = [(server, 11000), (server, 12000), (server, 11021), (panel, 7788), (db, 3306), (site_, 3001)]
    check("control: the inner ports are there", all(together(lambda *t: opens("alan-gw-client", *t), inner)))
    for user, who in ((ALAN_USER, "alan"), (PROXY_USER, "caddy")):
        got = [n for n, open_ in zip(closed, together(lambda to: opens(g, to, OWN_PROGRAM, user), [(to,) for to in closed.values()])) if open_]
        check(f"{who} reaches none of {len(closed)} closed addresses: {got}", not got)
        before = dropped(g)
        got = [n for n, to in closed.items() if n != "a foreign 10.213" and opens(g, to, 53, user, "udp")]
        check(f"nor by UDP: {got}, {dropped(g) - before} dropped", not got and dropped(g) - before >= len(closed) - 1)
        check("nor by IPv6", not any(opens(g, to, 443, user) for to in ("fdc4:f303:9324::254", "2606:4700:4700::1111", "::ffff:" + lab.host)))
        # `alan` may use 11000, which players have as 11100.
        got = [t for t, open_ in zip(inner, together(lambda *t: opens(g, *t, user), inner)) if open_]
        check(f"{who} reaches no other port of the game, no panel and no database: {got}", got == ([(server, 11000)] if user == ALAN_USER else []))
    check("alan reaches the game's two UDP ports", opens(g, server, 47624, ALAN_USER, "udp") and opens(g, server, 47625, ALAN_USER, "udp"))
    got = [(*t, u) for t in ((server, 47626), (server, 11000), (server, 53), (db, 47624), (site_, 47624)) for u in (ALAN_USER, PROXY_USER) if opens(g, *t, u, "udp")]
    check(f"no other by UDP, nor that port of the database: {got}", not got)
    check("caddy reaches none of them, and alan not 47625 by TCP", not any(opens(g, server, p, PROXY_USER, "udp") for p in (47624, 47625)) and not opens(g, server, 47625, ALAN_USER))
    check("alan reaches the internet and the game", opens(g, "1.1.1.1", 443, ALAN_USER) and opens(g, server, 11011, ALAN_USER))
    check("not what belongs to caddy", not opens(g, site_, 3000, ALAN_USER))
    check("caddy reaches its web servers", opens(g, site_, 3000, PROXY_USER))
    check("not the internet, and not the game ports", not opens(g, "1.1.1.1", 443, PROXY_USER) and not opens(g, server, 11011, PROXY_USER))
    check("caddy cannot start connections to players", not opens(g, ip["private"], 443, PROXY_USER))
    check("the exception is for alan, and one port", opens(g, lab.host, PORT, ALAN_USER) and not opens(g, lab.host, PORT, PROXY_USER))
    for user, who in ((ALAN_USER, "alan"), (PROXY_USER, "caddy")):
        for what, command in {"the rules": "nft flush ruleset", "tc": "tc qdisc add dev alan clsact || tc qdisc add dev lo clsact", "a route": "ip route add 8.8.8.8 dev lo",
                              "an address": "ip addr add 10.213.5.5/16 dev alan", "a new adapter": "ip tuntap add dev evil mode tun", "a namespace": "unshare -Urn true"}.items():
            check(f"{who} cannot change {what}", as_user(user, command)[0] != 0)
    check("caddy cannot read the device's key", as_user(PROXY_USER, "ls /state; cat /state/*")[0] != 0)
    pid = "for p in /proc/[0-9]*; do [ \"$(cat $p/comm)\" = %s ] && echo ${p#/proc/}; done"
    of = lambda name: docker("exec", g, "bash", "-c", pid % name + "; true").split()[0]
    check("neither reads or stops the other", as_user(PROXY_USER, f"cat /proc/{of('alan')}/environ || kill {of('alan')}")[0] != 0
          and as_user(ALAN_USER, f"cat /proc/{of('caddy')}/environ || kill {of('caddy')}")[0] != 0)
    check("caddy's environment has no invite", "ALAN_" not in as_user(PROXY_USER, f"tr '\\0' '\\n' < /proc/{of('caddy')}/environ | grep -v ALAN_PORT=")[1])
    addresses = lambda: docker("exec", g, "ip", "-o", "-4", "addr", "show", "dev", "alan")
    was_ = addresses()
    for bad in ("192.168.1.1", "10.213.0.53", "10.213.255.1", "10.213.1.255", "10.213.1.0", "10.214.1.1", "10.213.01.1", "10.213.1.1/8", "10.213.1.1; id"):
        as_user(ALAN_USER, f"printf %s '{bad}' > /run/alan/address")
        time.sleep(1)
        if not check(f"the guard refuses the address {bad!r}", addresses() == was_): break
    as_user(ALAN_USER, "rm /run/alan/address; mkfifo /run/alan/address")
    time.sleep(4)
    check("and does not hang on a pipe", addresses() == was_ and opens(g, server, 11011, ALAN_USER))
    as_user(ALAN_USER, f"rm /run/alan/address; printf %s {m} > /run/alan/address")

    network("taken")
    udp = "import socket; s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(('', 9000))\nwhile True: d, a = s.recvfrom(100); s.sendto(b'victim:' + d, a)"
    docker("run", "-d", "--name", "alan-gw-victim", "--network", "alan-gw-taken", "--network-alias", "victim", "python:3.13.15-slim", "python3", "-c", udp)
    docker("run", "-d", "--name", "alan-gw-taken", "--network", "alan-gw-taken", "--read-only", "--cap-drop", "ALL", *[x for c_ in ("NET_ADMIN", "SETUID", "SETGID", "KILL") for x in ("--cap-add", c_)],
           "--security-opt", "no-new-privileges:true", "--device", "/dev/net/tun", "--tmpfs", "/run/alan:uid=10001,mode=711", "--tmpfs", "/run/caddy:uid=10002,mode=700",
           "-e", "ALAN_PORT=4243", "alan-gw-taken")
    time.sleep(6)
    check("a forged sender in the adapter opens no way out", "refused" in logs("taken") and "REACHED" not in logs("taken") and dropped("alan-gw-taken", "injected") > 0) or print(logs("taken")[-1500:])
    check("without ALLOW_LOCAL the front desk on this PC is closed too", not opens("alan-gw-taken", lab.host, PORT, ALAN_USER) and opens("alan-gw-taken", "1.1.1.1", 443, ALAN_USER))
    check("without a Caddyfile there is no proxy", "caddy" not in docker("exec", "alan-gw-taken", "bash", "-c", "cat /proc/[0-9]*/comm"))
    docker("exec", "alan-gw-taken", "nft", "flush", "chain", "inet", "guard", "injection")
    check("control: without that rule it does", until(10, lambda: "REACHED victim:hello" in logs("taken")))

    report("the end of a UDP connection")
    time.sleep(max(0, udp_full + 130 - time.time()))
    check("places are free again after two minutes of silence", client("two", "udp", m, "47624", "5") == "5")
    talk = subprocess.Popen(["docker", "exec", "-u", ALAN_USER, g, "bash", "-c", f"exec 3<>/dev/udp/{server}/47624; echo a >&3 && echo first; sleep 6; echo b >&3 && echo second"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    time.sleep(3)
    docker("exec", g, "nft", "flush", "set", "inet", "guard", "game")
    out = talk.communicate(timeout=30)[0].split()
    check(f"one that was open ends when the game's address is no longer allowed: {out}", out == ["first"])

    report("restart")
    page = lambda: "STANDIN" in curl("two", f"https://{SITE}/")
    was = started("game")
    docker("restart", "-t", "10", g)
    check("the gateway comes back without its invite, at the same address", comes_back("game", was, page) and look("two", SITE) == m)
    was = started("game")
    compose("game", "up", "-d", "--force-recreate")
    check("also as a new container, with the invite removed", comes_back("game", was, lambda: "hello" in client("two", "echo", m, "11011")))
    was = started("game")
    docker("exec", g, "bash", "-c", "kill -9 $(cat /proc/1/task/1/children)", ok=False)
    check("and after its guard crashed", comes_back("game", was, page))
    check("closed again", not opens(g, lab.host, OWN_PROGRAM, ALAN_USER) and not opens(g, lab.host, OWN_PROGRAM, PROXY_USER) and opens(g, "1.1.1.1", 443, ALAN_USER))
    check("UDP ports, too", until(20, lambda: client("two", "udp", m, "47624", "5") == "5"))
    playing = subprocess.Popen(["docker", "exec", "alan-gw-two-tools", "python3", "/test/client.py", "stream", m, "47624", "100", "400", "10"], stdout=subprocess.PIPE, text=True)
    time.sleep(5)
    standin("server2", "alan-gw-game-game", "my-game-server", *SERVER)
    docker("rm", "-f", "alan-gw-server")
    check("a game server that is made again is found at its new address", until(20, lambda: "hello" in client("two", "echo", m, "11011")))
    out = playing.communicate(timeout=100)[0].strip()
    check(f"also by somebody who goes on sending by UDP: {out} of 400", int(out or 0) >= 250)
    was = started("game")
    docker("exec", g, "bash", "-c", 'for p in /proc/[0-9]*; do [ "$(cat $p/comm)" = caddy ] && kill -9 ${p#/proc/}; done; true', ok=False)
    check("and after its proxy crashed", comes_back("game", was, page))
finally:
    if "--keep" not in args:
        for g in GATEWAYS: (RUN / f"{g}.log").write_text(logs(f"{g}-gateway-1"), encoding="utf-8")
        lab.clean()
    lab.stop_desk()
end()
