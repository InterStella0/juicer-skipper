"""Runs the built Firefox extension in a real Firefox, on a stand-in for YouTube.

Playwright cannot install extensions in Firefox, so this drives geckodriver directly.
Needs firefox, geckodriver and openssl, and permission to listen on port 443 with
www.youtube.com pointing at this machine. Run it through docker/firefox.sh.
"""

import base64
import http.server
import json
import pathlib
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).parent
BUILD = HERE.parent / ".output/firefox-mv3"
DRIVER = "http://127.0.0.1:4444"
ID = "xeEUPV25hcI"
SEGMENTS = {
    "videoId": ID, "status": "ready", "durationMs": 120_000,
    "segments": [
        {"id": 1, "startMs": 10_000, "endMs": 30_000, "kind": "paused_talk", "action": "skip"},
        {"id": 2, "startMs": 50_000, "endMs": 60_000, "kind": "paused_talk", "action": "button"},
        {"id": 3, "startMs": 80_000, "endMs": 90_000, "kind": "talk_over", "action": "marker"},
    ],
}
calls = []
#: Set to have the API say the video was never analysed.
unknown = []


class Quiet(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, body, kind, status=200):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Youtube(Quiet):
    def do_GET(self):
        if self.path == "/clip.webm":
            return self.answer((HERE / "clip.webm").read_bytes(), "video/webm")
        self.answer((HERE / "watch.html").read_bytes(), "text/html")


class Api(Quiet):
    def do_GET(self):
        path = urllib.parse.urlparse(self.path).path
        calls.append((path, None))
        segments = {"videoId": ID, "status": "unknown", "segments": []} if unknown else SEGMENTS
        found = [{"id": "UC1", "handle": "@xqcow", "name": "xQc"}] if path == "/v1/channels" else segments
        self.answer(json.dumps(found).encode(), "application/json")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        calls.append((self.path, json.loads(body) if body else None))
        self.answer(b"", "text/plain", 202)


def serve(handler, port, certificate=None):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    if certificate:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certificate)
        server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def driver(method, path, body=None):
    data = None if method == "GET" else json.dumps(body or {}).encode()
    request = urllib.request.Request(DRIVER + path, data, {"Content-Type": "application/json"}, method=method)
    try:
        return json.load(urllib.request.urlopen(request, timeout=60))["value"]
    except urllib.error.HTTPError as error:
        raise RuntimeError(error.read().decode()[:400]) from None


def until(what, test, seconds=15):
    end = time.time() + seconds
    while time.time() < end:
        if value := test():
            return value
        time.sleep(0.2)
    raise AssertionError(f"never happened: {what}")


def check(name, passed):
    print("ok  " if passed else "FAIL", name, flush=True)
    if not passed:
        sys.exit(1)


def main():
    scratch = pathlib.Path(tempfile.mkdtemp())
    certificate, addon = scratch / "both.pem", scratch / "addon.zip"
    subprocess.run(
        ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=www.youtube.com",
         "-addext", "subjectAltName=DNS:www.youtube.com", "-keyout", certificate, "-out", scratch / "cert.pem"],
        check=True, capture_output=True)
    certificate.write_bytes(certificate.read_bytes() + (scratch / "cert.pem").read_bytes())
    subprocess.run([sys.executable, "-m", "zipfile", "-c", addon, *BUILD.iterdir()], check=True)
    serve(Youtube, 443, certificate)
    serve(Api, 8090)
    gecko = subprocess.Popen(["geckodriver", "--allow-system-access"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    session = None
    try:
        until("geckodriver starts", ready)
        options = {"args": ["-headless"], "prefs": {
            "media.autoplay.default": 0,
            "extensions.webextOptionalPermissionPrompts": False,  # Says yes to Firefox's own question.
        }}
        wanted = {"alwaysMatch": {"acceptInsecureCerts": True, "moz:firefoxOptions": options}}
        started = driver("POST", "/session", {"capabilities": wanted})
        session = f"/session/{started['sessionId']}"
        print("Firefox", started["capabilities"]["browserVersion"])
        run(session, base64.b64encode(addon.read_bytes()).decode())
        print("all passed")
    finally:
        if session:
            driver("DELETE", session)
        gecko.terminate()


def ready():
    try:
        return driver("GET", "/status")["ready"]
    except OSError:
        return False


def run(session, addon):
    def js(script, *args):
        return driver("POST", f"{session}/execute/sync", {"script": script, "args": list(args)})

    def go(query=""):
        driver("POST", f"{session}/url", {"url": f"https://www.youtube.com/watch?v={ID}{query}"})

    def play(at):
        js("const v = document.querySelector('video'); v.currentTime = arguments[0]; v.play()", at)

    now = lambda: js("return document.querySelector('video').currentTime")
    panel = lambda: js("return document.querySelector('.juicer-skipper-panel')?.textContent ?? ''")
    marks = lambda: js("return document.querySelectorAll('.juicer-skipper-mark').length")
    press = lambda: js("document.querySelector('.juicer-skipper-panel button').click()")
    windows = lambda: driver("GET", f"{session}/window/handles")
    paths = lambda: [path for path, _ in calls]

    home = driver("GET", f"{session}/window")
    driver("POST", f"{session}/moz/addon/install", {"addon": addon, "temporary": True})
    welcome = until("the welcome page opens", lambda: [w for w in windows() if w != home])[0]

    go("&owner=/@someoneelse")
    until("the channel list is fetched", lambda: calls)
    time.sleep(1.5)
    check("other channels are never sent", paths() == ["/v1/channels"])

    go()
    until("markers", lambda: marks() == 3)
    place = js("""const x = (s) => [...document.querySelectorAll(s)].at(-1).getBoundingClientRect();
        const bar = x('.ytp-progress-bar'); return (x('.juicer-skipper-mark').left - bar.left) / bar.width""")
    check("markers along the whole progress bar", abs(place - 80 / 120) < 0.01)
    play(9)
    until("the skip", lambda: "Skipped 20s" in panel())
    check("skips a pause", now() > 29.8)
    press()
    time.sleep(1)
    check("Undo goes back for good", now() < 13)
    play(49)
    until("the button", lambda: "Paused to talk?" in panel())
    check("only offers a button when unsure", now() < 55)
    press()
    until("the button skips", lambda: now() > 59.8)
    until("Undo goes away", lambda: not panel())
    play(79)
    until("the button for talk-over", lambda: "Just talking?" in panel())
    check("only offers a button for talk-over", now() < 85)
    js("document.querySelector('.juicer-skipper-report').click()")
    js("document.querySelectorAll('.juicer-skipper-menu button')[1].click()")
    until("the report is confirmed", lambda: "Reported" in js("return document.querySelector('.juicer-skipper-menu')?.textContent ?? ''"))
    report = next(body for path, body in calls if path.endswith("/reports"))
    check("the flag reports a problem", (report["problem"], 78_000 < report["atMs"] < 86_000) == ("missed_pause", True))
    go("&again")
    time.sleep(1)
    check("shares nothing without consent", "/v1/events" not in paths())

    driver("POST", f"{session}/window", {"handle": welcome})
    # A real click, because Firefox only asks for permission after one.
    found = driver("POST", f"{session}/element", {"using": "css selector", "value": "[data-question=shareSkips] [data-answer=yes]"})
    driver("POST", f"{session}/element/{next(iter(found.values()))}/click")
    until("the answer is saved", lambda: "will be shared" in js("return document.querySelector('#done').textContent"))
    driver("POST", f"{session}/window", {"handle": home})
    go()
    until("markers", lambda: marks() == 3)
    play(9)
    until("the skip", lambda: "Skipped" in panel())
    js("window.dispatchEvent(new Event('pagehide'))")
    until("skips are shared", lambda: "/v1/events" in paths())
    sent = next(body for path, body in calls if path == "/v1/events")
    check("shares skips after a yes", any(e["kind"] == "auto_skip" and e.get("segmentId") == 1 for e in sent["events"]))

    unknown.append(True)
    driver("POST", f"{session}/window", {"handle": welcome})
    found = driver("POST", f"{session}/element", {"using": "css selector", "value": "[data-question=findPauses] [data-answer=yes]"})
    driver("POST", f"{session}/element/{next(iter(found.values()))}/click")
    until("the answer is saved", lambda: "help find pauses" in js("return document.querySelector('#done').textContent"))
    driver("POST", f"{session}/window", {"handle": home})
    go("&clip")
    time.sleep(2)
    js("const v = document.querySelector('video'); v.playbackRate = 2; v.play()")
    until("the clip is watched", lambda: now() > 31.5, 30)
    js("window.dispatchEvent(new Event('pagehide'))")
    until("the pause is shared", lambda: any(path.endswith("/pauses") for path in paths()))
    pauses = next(body for path, body in calls if path.endswith("/pauses"))["pauses"]
    check("finds a pause in the picture", len(pauses) == 1
          and abs(pauses[0]["startMs"] - 12_000) <= 500 and abs(pauses[0]["endMs"] - 20_000) <= 500)


main()
