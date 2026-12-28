"""Opens every server in a real Firefox, driven over its Marionette protocol. A fresh profile per case."""
import json, os, shutil, socket, subprocess, sys, tempfile, time


def call(sock, name, params):
    text = json.dumps([0, 1, name, params])
    sock.sendall(f"{len(text)}:{text}".encode())
    return receive(sock)


def receive(sock):
    size = b""
    while not size.endswith(b":"):
        size += sock.recv(1)
    left, data = int(size[:-1]), b""
    while len(data) < left:
        data += sock.recv(left - len(data))
    return json.loads(data)


def check(name, host, port, marionette):
    profile = tempfile.mkdtemp()
    for file in os.listdir(f"/tmp/nss-{name}"):
        shutil.copy(f"/tmp/nss-{name}/{file}", profile)
    with open(profile + "/user.js", "w") as prefs:
        prefs.write(f'user_pref("marionette.port", {marionette});\nuser_pref("network.trr.mode", 5);\n')
    browser = subprocess.Popen(
        ["firefox-esr", "--headless", "--no-remote", "--profile", profile, "--marionette"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        for _ in range(300):
            try:
                sock = socket.create_connection(("127.0.0.1", marionette), 60)
                break
            except OSError:
                time.sleep(0.1)
        receive(sock)
        call(sock, "WebDriver:NewSession", {})
        error = call(sock, "WebDriver:Navigate", {"url": f"https://{host}:{port}/"})[2]
        if error is None:
            return "accept"
        # The error page names the exact code.
        page = call(sock, "WebDriver:ExecuteScript", {"script": "return document.documentURI", "args": []})
        return f"refuse {error['error']} {(page[3] or {}).get('value', '')}"
    finally:
        browser.kill()
        browser.wait()
        shutil.rmtree(profile, ignore_errors=True)


for number, line in enumerate(open(sys.argv[1])):
    name, host, port = line.split()
    print("firefox", name, check(name, host, port, 3000 + number), flush=True)
