"""Opens a page in a real Firefox that trusts /state/authority.crt, runs a script there, and prints what it returns.

browser.py URL SCRIPT        the script ends with done(value)
"""
import json, socket, subprocess, sys, tempfile, time
url, script = sys.argv[1:]
profile = tempfile.mkdtemp()
subprocess.run(["certutil", "-N", "-d", f"sql:{profile}", "--empty-password"], check=True)
subprocess.run(["certutil", "-A", "-d", f"sql:{profile}", "-n", "root", "-t", "C,,", "-a", "-i", "/state/authority.crt"], check=True)
open(profile + "/user.js", "w").write('user_pref("network.trr.mode", 5);\n')
firefox = subprocess.Popen(["firefox-esr", "--headless", "--no-remote", "--profile", profile, "--marionette"],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def receive():
    size = b""
    while not size.endswith(b":"): size += s.recv(1)
    data = b""
    while len(data) < int(size[:-1]): data += s.recv(int(size[:-1]) - len(data))
    return json.loads(data)


def call(name, **params):
    text = json.dumps([0, 1, name, params]).encode()
    s.sendall(b"%d:" % len(text) + text)
    return receive()[2:]


try:
    for _ in range(300):
        try: s = socket.create_connection(("127.0.0.1", 2828), 60); break
        except OSError: time.sleep(0.1)
    receive()
    call("WebDriver:NewSession")
    error, _ = call("WebDriver:Navigate", url=url)
    if error: print("ERROR", error["error"])
    else:
        error, value = call("WebDriver:ExecuteAsyncScript", script="const done = arguments[0];" + script, args=[])
        print("ERROR " + error["message"] if error else json.dumps(value["value"]))
finally:
    firefox.kill()
