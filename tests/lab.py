"""What the tests in containers share: run.py here, and gateway/test.py. Python's standard library only.

The front desk runs on this PC, at 127.0.0.1. Alan takes no other address without https, so in every container a small program
(tools/desk.py) passes that address on to this PC.
"""
import functools, json, os, pathlib, subprocess, time

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
TUN = ["--cap-add", "NET_ADMIN", "--device", "/dev/net/tun", "--sysctl", "net.ipv4.ip_forward=0"]
fails = []


def sh(*args, timeout=110, ok=True, env=None):
    r = subprocess.run([str(a) for a in args], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout,
                       env={**os.environ, **(env or {})})
    if ok and r.returncode: raise SystemExit(f"{' '.join(map(str, args))[:300]}\n{r.stdout}{r.stderr}")
    return r.stdout.strip()


def docker(*args, **k): return sh("docker", *args, **k)


def report(title): print(f"\n== {title}", flush=True)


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


def end():
    print(f"\n{len(fails)} failed" + "".join(f"\n  {f}" for f in fails))
    raise SystemExit(len(fails) > 0)


class Lab:
    """Everything in Docker that it makes has a name with this start."""

    def __init__(self, prefix, run, port, network, tools):
        self.prefix, self.run, self.port, self.network = prefix, run, port, network
        self.control, self.desk_process = f"http://127.0.0.1:{port}", None
        # Mounts for the containers with tools
        self.tools = [x for source, to in tools.items() for x in ("-v", f"{source}:{to}:ro")]

    # The front desk

    def start_desk(self, keep=False):
        with open(self.run / "front-desk.log", "a") as log:
            self.desk_process = subprocess.Popen(["node", str(HERE / "front-desk.mjs"), str(self.port)], env={**os.environ, "KEEP": "1" if keep else ""},
                                           stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        link = HERE / f"run/front-desk-{self.port}/setup-link"
        if not until(90, lambda: "Setup link" in (self.run / "front-desk.log").read_text(encoding="utf-8", errors="replace")) or not link.exists():
            raise SystemExit("the front desk does not start: see front-desk.log")
        return link.read_text()

    def stop_desk(self):
        if self.desk_process is None: return
        if os.name == "nt": sh("taskkill", "/T", "/F", "/PID", self.desk_process.pid, ok=False)
        else: self.desk_process.terminate()
        self.desk_process.wait()
        self.desk_process = None

    # Containers

    def name(self, n): return f"{self.prefix}-{n}"

    def clean(self):
        for list_, remove in ((["ps", "-aq"], ["rm", "-f", "-v"]), (["network", "ls", "-q"], ["network", "rm"]), (["volume", "ls", "-q"], ["volume", "rm"])):
            found = docker(*list_, "--filter", f"name=^/?{self.prefix}-").split()
            if found: docker(*remove, *found)

    def build(self, tag, file, context=ROOT):
        print("building", tag, flush=True)
        docker("build", "-q", "-t", self.name(tag), "-f", file, context, timeout=1800)

    def folder(self, n):
        f = self.run / "nodes" / n
        f.mkdir(parents=True, exist_ok=True)
        return f

    @functools.cached_property
    def host(self):
        """The address of this PC, for containers."""
        return docker("run", "--rm", "--name", self.name("host-once"), "--add-host", "host.docker.internal:host-gateway", "--entrypoint", "getent",
                      self.name("node"), "ahostsv4", "host.docker.internal").split()[0]

    def beside(self, container, name, *more):
        """Tools in the network of a container, and the way to the front desk."""
        docker("rm", "-f", name, ok=False)
        docker("run", "-d", "--name", name, "--network", f"container:{container}", *self.tools, "-v", f"{HERE / 'tools'}:/tools:ro", *more,
               self.name("tools"), "python3", "/tools/desk.py", self.port, self.host)

    def node(self, n, *args, entry="alan", extra=()):
        docker("rm", "-f", self.name(f"{n}-tools"), self.name(n), ok=False)
        docker("run", "-d", "--name", self.name(n), "--network", self.name(self.network), *TUN, "-v", f"{self.folder(n)}:/state", *extra,
               "--entrypoint", entry, self.name("node"), *args)
        # /state has authority.crt, which this device trusts.
        self.beside(self.name(n), self.name(f"{n}-tools"), "--cap-add", "NET_RAW", "-v", f"{self.folder(n)}:/state:ro")

    def daemon(self, n, *more, on=True):
        self.node(n, "daemon", "--state", "/state", "--control", self.control, *more)
        if not until(15, lambda: self.ask(n, "hello", protocol=2)["ok"]): raise SystemExit(self.logs(n))
        if on: self.switch_on(n)

    def switch_on(self, n):
        # The one that switches on must stay connected.
        docker("exec", "-d", self.name(n), "alan", "ctl", "--hold", '{"do":"on"}')
        if not until(30, lambda: self.state(n)["power"] == "on"): raise SystemExit(f"{n} does not switch on\n{self.logs(n)}")

    def restart(self, n, seconds=3):
        docker("restart", "-t", seconds, self.name(n))
        docker("restart", "-t", "0", self.name(f"{n}-tools"))

    def logs(self, n):
        r = subprocess.run(["docker", "logs", self.name(n)], capture_output=True, text=True, encoding="utf-8", errors="replace")
        return r.stdout + r.stderr

    # What a daemon is asked

    def ask(self, n, do, **fields):
        out = docker("exec", self.name(n), "alan", "ctl", json.dumps({"do": do, **fields}), ok=False)
        return json.loads(out) if out else {"ok": False, "error": "no answer"}

    def want(self, n, do, **fields):
        a = self.ask(n, do, **fields)
        if not a["ok"]: raise SystemExit(f"{n}: {do}: {a}")
        return a

    def state(self, n): return self.want(n, "hello", protocol=2)["state"]

    def room_of(self, n, room): return next(r for r in self.state(n)["rooms"] if r["id"] == room)

    def invite(self, n, room): return self.want(n, "invite", room=room, label="", hours=24)["link"]

    def join(self, n, link, name, on=True):
        self.daemon(n, on=False)
        self.want(n, "set_name", name=name)
        room = self.want(n, "join", code=link)["room"]
        if on: self.switch_on(n)
        return room

    # Tools

    def tool(self, n, *args, **k): return docker("exec", self.name(f"{n}-tools"), *args, ok=False, **k)

    def tool_ok(self, n, *args): return subprocess.run(["docker", "exec", self.name(f"{n}-tools"), *map(str, args)], capture_output=True, timeout=100).returncode == 0

    def background(self, n, *args): docker("exec", "-d", self.name(f"{n}-tools"), *args)

    def look(self, n, name):
        """What the system of this container finds."""
        return docker("exec", self.name(n), "getent", "ahostsv4", name, ok=False).split(" ")[0]
