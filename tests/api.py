"""Exercises a running stack over HTTP, playing the part of the worker.

Usage: python3 tests/api.py [base-url]   (reads the tokens from .env; needs the worker stopped)
"""

import http.client
import json
import pathlib
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
import uuid

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://localhost:8090"
ROOT = pathlib.Path(__file__).parent.parent
ENV = dict(l.split("=", 1) for l in (ROOT / ".env").read_text().split() if "=" in l)
VIDEO = "test_" + uuid.uuid4().hex[:6]


def call(method, path, body=None, token=None):
    request = urllib.request.Request(BASE + path, method=method)
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    if body is not None:
        request.data = json.dumps(body).encode()
        request.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            text = response.read().decode()
            return response.status, json.loads(text) if text.startswith(("{", "[")) else text
    except urllib.error.HTTPError as error:
        return error.code, None


def fetch(path, body=None, **headers):
    """Status and headers, without following redirects."""
    host = urllib.parse.urlparse(BASE)
    connection = http.client.HTTPConnection(host.hostname, host.port, timeout=20)
    connection.request("GET" if body is None else "POST", path, body, {k.replace("_", "-"): v for k, v in headers.items()})
    response = connection.getresponse()
    return response.status, {k.lower(): v for k, v in response.getheaders()}, response.read().decode(errors="replace")


def sql(query):
    command = ["docker", "compose", "exec", "-T", "postgres", "psql", "-U", "skipper", "-Atc", query]
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()


def redis(*args):
    command = ["docker", "compose", "exec", "-T", "redis", "redis-cli", *args]
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()


def check(name, got, want):
    print(("ok  " if got == want else "FAIL"), name, "" if got == want else f"got {got!r}, want {want!r}")
    if got != want:
        sys.exit(1)


def segments():
    return call("GET", f"/v1/videos/{VIDEO}/segments")[1]


def lease():
    """Ours comes first even if other videos are queued: requests outrank new uploads."""
    status, job = call("POST", "/internal/lease", token=WORKER)
    return job if status == 200 else None


WORKER, ADMIN = ENV["WORKER_TOKEN"], ENV["ADMIN_TOKEN"]
sql("DELETE FROM videos WHERE id LIKE 'test\\_%'")
redis("FLUSHALL")  # Forget earlier rate limits.

try:
    status, headers, home = fetch("/", Accept_Encoding="identity")
    check("home page", (status, "<h1" in home), (200, True))
    check("security headers", "default-src 'self'" in headers.get("content-security-policy", ""), True)
    status, headers, _ = fetch("/privacy")
    check("redirects keep the visitor's address", (status, headers["location"]), (301, "/privacy/"))
    status, headers, page = fetch("/nope")
    check("missing page", (status, "<h1" in page), (404, True))
    asset = re.search(r"/_astro/[^\"' )]+", home)[0]
    check("assets are cached for good", "immutable" in fetch(asset)[1].get("cache-control", ""), True)
    check("pages are not", fetch("/")[1].get("cache-control"), None)
    check("compressed", fetch("/", Accept_Encoding="gzip")[1].get("content-encoding"), "gzip")
    check("too large", fetch("/v1/events", b"x" * 3_000_000)[0], 413)
    fetch(f"/v1/videos/{VIDEO}/request", b"", X_Forwarded_For="203.0.113.5", X_Real_IP="6.6.6.6")
    check("only the proxy says who is calling", redis("--scan", "--pattern", "limit:*"), "limit:request:203.0.113.5")
    sql(f"DELETE FROM videos WHERE id = '{VIDEO}'")
    redis("FLUSHALL")

    handles = {c["handle"] for c in call("GET", "/v1/channels")[1]}
    check("channels", (len(handles), {"@xqcow", "@xqc_reacts", "@dragonaire"} <= handles), (15, True))
    check("unknown video", segments()["status"], "unknown")
    check("bad id", call("GET", "/v1/videos/nope/segments")[0], 400)
    check("worker needs a token", call("POST", "/internal/lease")[0], 401)
    check("worker token is not an admin token", call("GET", "/admin/missed", token=WORKER)[0], 401)

    upload = {"videoId": VIDEO, "channelId": "UCtest", "title": "Test | xQc Reacts"}
    game = {**upload, "videoId": "test_gaming", "title": "xQc plays a game"}
    check("new uploads", call("POST", "/internal/uploads", [upload, game], WORKER)[0], 204)
    check("only reactions are queued", sql("SELECT string_agg(id, ',') FROM videos WHERE id LIKE 'test\\_%'"), VIDEO)
    check("request", call("POST", f"/v1/videos/{VIDEO}/request")[0], 202)
    check("request again", call("POST", f"/v1/videos/{VIDEO}/request")[0], 202)
    check("queued once", sql(f"SELECT count(*) FROM analyses WHERE video_id = '{VIDEO}'"), "1")
    check("a viewer moves it up", sql(f"SELECT priority FROM analyses WHERE video_id = '{VIDEO}'"), "10")
    check("queued", segments()["status"], "queued")

    job = lease()
    check("lease", job["videoId"], VIDEO)
    check("not leased twice", (lease() or {}).get("videoId") == VIDEO, False)
    path = f"/internal/analyses/{job['analysisId']}"
    check("heartbeat", call("POST", f"{path}/heartbeat", job["leaseToken"], WORKER)[0], 204)
    check("heartbeat with a wrong lease", call("POST", f"{path}/heartbeat", "other", WORKER)[0], 409)

    # The worker disappears: the lease runs out and the job can be taken again.
    sql(f"UPDATE analyses SET lease_until = now() - interval '1 second' WHERE id = {job['analysisId']}")
    again = lease()
    check("retried after a lost worker", again["analysisId"], job["analysisId"])

    def segment(start, end, confidence, kind="paused_talk"):
        signals = {"picture": 1, "transcript": 1, "voice": 1}
        return {"startMs": start, "endMs": end, "kind": kind, "confidence": confidence, "signals": signals}

    report = {
        "detectorVersion": 1,
        "video": {"title": "Test | xQc Reacts", "channelId": "UCtest", "durationMs": 600000},
        "outcome": {"status": "done", "segments": [
            segment(60000, 90000, 0.95), segment(200000, 220000, 0.6),
            segment(300000, 310000, 0.9, "talk_over"), segment(400000, 410000, 0.3)]},
    }
    call("POST", f"{path}/result", {"leaseToken": job["leaseToken"], "report": report}, WORKER)
    check("old lease cannot publish", segments()["status"], "running")
    call("POST", f"{path}/result", {"leaseToken": again["leaseToken"], "report": report}, WORKER)
    ready = segments()
    check("ready", (ready["status"], ready["durationMs"]), ("ready", 600000))
    check("actions", [s["action"] for s in ready["segments"]], ["skip", "button", "marker"])
    check("cached", redis("EXISTS", f"segments:1:{VIDEO}"), "1")
    redis("FLUSHALL")
    check("survives losing the cache", segments(), ready)

    def share(client, *events, video=VIDEO):
        body = {"videoId": video, "clientId": str(client), "events": list(events)}
        return call("POST", "/v1/events", body)[0]

    first, unsure = ready["segments"][0]["id"], ready["segments"][1]["id"]
    people = [uuid.uuid4() for _ in range(3)]
    for person in people:
        check("events", share(
            person,
            {"kind": "manual_skip", "method": "keyboard", "fromMs": 204000, "toMs": 221000},
            {"kind": "manual_skip", "method": "scrub", "fromMs": 500000, "toMs": 530000},
            {"kind": "auto_skip", "fromMs": 60000, "toMs": 90000, "segmentId": first},
            {"kind": "undo", "fromMs": 60000, "toMs": 90000, "segmentId": first},
        ), 202)
    check("backwards event", share(people[0], {"kind": "watched", "fromMs": 9, "toMs": 3}), 400)
    check("event for an unknown video", share(people[0], {"kind": "watched", "fromMs": 1, "toMs": 3}, video="nosuchvideo"), 404)
    subprocess.run(["docker", "compose", "restart", "-t", "5", "api"], cwd=ROOT, check=True, capture_output=True)
    subprocess.run(["docker", "compose", "up", "-d", "--wait", "api"], cwd=ROOT, check=True, capture_output=True)
    redis("DEL", f"segments:1:{VIDEO}")  # Leads are recalculated on start.
    actions = {s["id"]: s["action"] for s in segments()["segments"]}
    check("three undos turn a skip into a button", actions[first], "button")
    check("three skips turn a button into a skip", actions[unsure], "skip")
    spots = [s for s in call("GET", "/admin/missed", token=ADMIN)[1] if s["videoId"] == VIDEO]
    check("missed spot is reported", [(s["startMs"], s["skippers"]) for s in spots], [(490000, 3)])
    check("but no segment is invented", len(segments()["segments"]), 3)

    check("reject", call("POST", f"/admin/segments/{first}/review", "rejected", ADMIN)[0], 204)
    check("rejected is hidden at once", first in [s["id"] for s in segments()["segments"]], False)

    codes = [call("POST", f"/v1/videos/{VIDEO}/request")[0] for _ in range(31)]
    check("rate limit", (codes[0], codes[-1]), (202, 429))
finally:
    redis("FLUSHALL")
    sql("DELETE FROM videos WHERE id LIKE 'test\\_%'")
print("all passed")
