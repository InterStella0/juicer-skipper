"""Exercises a running stack over HTTP, playing the part of the worker.

Usage: python3 tests/api.py [base-url]   (reads the tokens from .env; needs the worker stopped)
The stack must have been started with tests/compose.yaml, which stands in for YouTube's API.
"""

import http.client
import json
import os
import pathlib
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://localhost:8090"
ROOT = pathlib.Path(__file__).parent.parent
ENV = dict(l.split("=", 1) for l in (ROOT / ".env").read_text().split() if "=" in l)
os.environ["COMPOSE_FILE"] = "compose.yaml:tests/compose.yaml"
VIDEO = "test_" + uuid.uuid4().hex[:6]


def call(method, path, body=None, token=None, ip=None):
    """`ip` is the visitor's address, as Traefik would say it."""
    request = urllib.request.Request(BASE + path, method=method)
    if ip:
        request.add_header("X-Forwarded-For", ip)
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
    check("pages are checked for a newer one", fetch("/")[1].get("cache-control"), "no-cache")
    check("compressed", fetch("/", Accept_Encoding="gzip")[1].get("content-encoding"), "gzip")
    check("too large", fetch("/v1/events", b"x" * 3_000_000)[0], 413)
    fetch(f"/v1/videos/{VIDEO}/request", b"", X_Forwarded_For="203.0.113.5", X_Real_IP="6.6.6.6")
    check("only the proxy says who is calling", redis("--scan", "--pattern", "limit:request:*"), "limit:request:203.0.113.5")
    sql(f"DELETE FROM videos WHERE id = '{VIDEO}'")
    redis("FLUSHALL")

    handles = {c["handle"] for c in call("GET", "/v1/channels")[1]}
    check("channels", (len(handles), {"@xqcow", "@xqc_reacts", "@dragonaire"} <= handles), (15, True))
    listed = set(re.findall(r'href="https://www\.youtube\.com/(@[^"]+)"', fetch("/faq/", Accept_Encoding="identity")[2]))
    check("the site lists the same channels", listed, handles)
    check("unknown video", segments()["status"], "unknown")
    check("bad id", call("GET", "/v1/videos/nope/segments")[0], 400)
    check("worker needs a token", call("POST", "/internal/lease")[0], 401)
    check("worker token is not an admin token", call("GET", "/admin/missed", token=WORKER)[0], 401)

    check("request", call("POST", f"/v1/videos/{VIDEO}/request")[0], 202)
    check("request again", call("POST", f"/v1/videos/{VIDEO}/request")[0], 202)
    check("queued once", sql(f"SELECT count(*) FROM analyses WHERE video_id = '{VIDEO}'"), "1")
    check("a viewer moves it up", sql(f"SELECT priority FROM analyses WHERE video_id = '{VIDEO}'"), "10")
    check("queued", segments()["status"], "queued")

    # Anyone can call the API without the extension, so it checks videos itself.
    def lookups():
        return redis("GET", "limit:lookup:all")

    pause = {"clientId": str(uuid.uuid4()), "durationMs": 600000, "pauses": [{"startMs": 1000, "endMs": 9000}]}
    redis("DEL", "limit:lookup:all")
    for name, video, status in [("not a reaction", "test_gaming", "not_reaction"),
                                ("another channel", "test_others", "unknown"), ("no such video", "test_absent", "unknown")]:
        check(f"{name}: refused", call("POST", f"/v1/videos/{video}/request")[0], 404)
        check(f"{name}: status", call("GET", f"/v1/videos/{video}/segments")[1]["status"], status)
        call("POST", f"/v1/videos/{video}/request")
        call("POST", f"/v1/videos/{video}/pauses", pause)
    check("each is looked up once", lookups(), "3")
    check("and none is queued", sql("SELECT count(*) FROM analyses WHERE status = 'queued' AND video_id LIKE 'test\\_%'"), "1")
    check("only xQc's are kept", sql("SELECT count(*) FROM videos WHERE id IN ('test_others', 'test_absent')"), "0")
    check("no pauses for them either", sql("SELECT count(*) FROM found_pauses WHERE video_id LIKE 'test\\_%'"), "0")
    check("nothing is queued unchecked", call("POST", "/v1/videos/test_broken/request")[0], 503)
    redis("SET", "limit:lookup:all", "8000")
    check("daily limit", call("POST", "/v1/videos/test_unseen/request")[0], 503)
    redis("DEL", "limit:lookup:all")

    job = lease()
    check("lease", job["videoId"], VIDEO)
    check("not leased twice", (lease() or {}).get("videoId") == VIDEO, False)
    path = f"/internal/analyses/{job['analysisId']}"
    check("heartbeat", call("POST", f"{path}/heartbeat", job["leaseToken"], WORKER)[0], 204)
    check("heartbeat with a wrong lease", call("POST", f"{path}/heartbeat", "other", WORKER)[0], 409)

    # YouTube refuses the worker: the video waits without losing one of its attempts.
    blocked = {"detectorVersion": 1, "video": None, "outcome": {"status": "blocked"}}
    call("POST", f"{path}/result", {"leaseToken": job["leaseToken"], "report": blocked}, WORKER)
    check("a refused worker gives the job back", sql(
        f"SELECT status, attempts, available_at > now() FROM analyses WHERE id = {job['analysisId']}"), "queued|0|t")
    sql(f"UPDATE analyses SET available_at = now() WHERE id = {job['analysisId']}")
    job = lease()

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
    check("cached for an hour", int(redis("TTL", f"segments:1:{VIDEO}")) > 3500, True)
    redis("FLUSHALL")
    check("survives losing the cache", segments(), ready)

    def share(person, *events, video=VIDEO, ip=None):
        body = {"videoId": video, "clientId": str(uuid.uuid4()), "events": list(events)}
        return call("POST", "/v1/events", body, ip=ip or person)[0]

    first, unsure = ready["segments"][0]["id"], ready["segments"][1]["id"]
    people = ["203.0.113.1", "203.0.113.2", "2001:db8:1:2::1"]

    def restart():
        """What viewers share is counted on start, and then every ten minutes."""
        subprocess.run(["docker", "compose", "restart", "-t", "5", "api"], cwd=ROOT, check=True, capture_output=True)
        subprocess.run(["docker", "compose", "up", "-d", "--wait", "api"], cwd=ROOT, check=True, capture_output=True)
        time.sleep(1)
        redis("DEL", f"segments:1:{VIDEO}")

    for ip in ["2001:db8:1:2::7", "2001:db8:1:2::8", "2001:db8:1:2::9"]:
        share(None, {"kind": "auto_skip", "fromMs": 60000, "toMs": 90000, "segmentId": first},
              {"kind": "undo", "fromMs": 60000, "toMs": 90000, "segmentId": first},
              {"kind": "manual_skip", "method": "keyboard", "fromMs": 204000, "toMs": 221000}, ip=ip)
    restart()
    check("made-up browsers behind one connection change nothing", segments(), ready)
    sql(f"DELETE FROM viewer_events WHERE video_id = '{VIDEO}'")
    for person in people:
        check("events", share(
            person,
            {"kind": "manual_skip", "method": "keyboard", "fromMs": 204000, "toMs": 221000},
            {"kind": "manual_skip", "method": "scrub", "fromMs": 500000, "toMs": 530000},
            {"kind": "auto_skip", "fromMs": 60000, "toMs": 90000, "segmentId": first},
            {"kind": "undo", "fromMs": 60000, "toMs": 90000, "segmentId": first},
        ), 202)
    # In "Ask me" mode nothing is skipped automatically, so going back says nothing about that.
    redis("DEL", f"segments:1:{VIDEO}")
    sql(f"UPDATE viewer_events SET kind = 'watched' WHERE video_id = '{VIDEO}' AND kind = 'auto_skip'")
    check("undos count only after an automatic skip", segments()["segments"][0]["action"], "skip")
    redis("DEL", f"segments:1:{VIDEO}")
    sql(f"UPDATE viewer_events SET kind = 'auto_skip' WHERE video_id = '{VIDEO}' AND kind = 'watched'")
    check("backwards event", share(people[0], {"kind": "watched", "fromMs": 9, "toMs": 3}), 400)
    check("event for an unknown video", share(people[0], {"kind": "watched", "fromMs": 1, "toMs": 3}, video="nosuchvideo"), 404)
    restart()
    queued = "SELECT string_agg(video_id || ' ' || priority, ',') FROM analyses WHERE video_id IN ('test_upload', 'test_stream')"
    for _ in range(20):  # New uploads are looked for on start.
        if sql(queued):
            break
        time.sleep(0.5)
    check("new uploads are queued, if they are reactions", sql(queued), "test_upload 0")
    redis("DEL", f"segments:1:{VIDEO}")  # Leads are recalculated on start.
    actions = {s["id"]: s["action"] for s in segments()["segments"]}
    check("three undos turn a skip into a button", actions[first], "button")
    check("three skips turn a button into a skip", actions[unsure], "skip")
    sql(f"DELETE FROM viewer_events WHERE video_id = '{VIDEO}'")  # As after 90 days.
    redis("DEL", f"segments:1:{VIDEO}")
    check("it stays a button without the events", {s["id"]: s["action"] for s in segments()["segments"]}[first], "button")
    spots = [s for s in call("GET", "/admin/missed", token=ADMIN)[1] if s["videoId"] == VIDEO]
    check("missed spot is reported", [(s["startMs"], s["skippers"]) for s in spots], [(490000, 3)])
    check("but no segment is invented", len(segments()["segments"]), 3)

    def flag(video=VIDEO, ip=None, **changes):
        body = {"problem": "wrong_skip", "atMs": 91000, "durationMs": 600000, "segmentId": first}
        return call("POST", f"/v1/videos/{video}/reports", {**body, **changes}, ip=ip)[0]

    before = segments()
    check("reports", (flag(), flag(problem="missed_pause", atMs=500000, segmentId=None)), (202, 202))
    check("a segment that is not this video's is left out", flag(problem="bad_timing", segmentId=999999999), 202)
    check("report after the end", flag(atMs=700000), 400)
    check("unknown problem", flag(problem="other"), 400)
    check("report on another channel", flag("test_others"), 404)
    check("reports need the admin token", call("GET", "/admin/reports", token=WORKER)[0], 401)
    flagged = [r for r in call("GET", "/admin/reports", token=ADMIN)[1] if r["videoId"] == VIDEO]
    check("reports can be reviewed", [(r["problem"], r["segmentId"], r["startMs"], r["link"][-6:]) for r in flagged],
          [("bad_timing", None, None, "&t=91s"), ("missed_pause", None, None, "t=500s"), ("wrong_skip", first, 60000, "&t=60s")])
    check("one person's reports change nothing", segments(), before)

    check("reject", call("POST", f"/admin/segments/{first}/review", "rejected", ADMIN)[0], 204)
    check("rejected is hidden at once", first in [s["id"] for s in segments()["segments"]], False)

    # Reports act by themselves once three connections agree.
    def analysed(*found):
        """Starts the video over, analysed with these segments. Returns their IDs."""
        sql(f"DELETE FROM videos WHERE id = '{VIDEO}'")
        redis("FLUSHALL")
        call("POST", f"/v1/videos/{VIDEO}/request")
        finish(found)
        return [int(i) for i in sql(f"SELECT s.id FROM segments s JOIN analyses a ON a.id = s.analysis_id WHERE a.video_id = '{VIDEO}' ORDER BY s.start_ms").split()]

    def finish(found, length=600000):
        job = lease()
        check("the job is for this video", job["videoId"], VIDEO)
        video = {**report["video"], "durationMs": length}
        done = {**report, "video": video, "outcome": {"status": "done", "segments": list(found)}}
        call("POST", f"/internal/analyses/{job['analysisId']}/result", {"leaseToken": job["leaseToken"], "report": done}, WORKER)
        return job

    def all_flag(**changes):
        for person in people:
            check("reported", flag(ip=person, **changes), 202)

    def shown():
        return [(s["startMs"], s["endMs"], s["kind"], s["action"]) for s in segments()["segments"]]

    skip = (60000, 90000, "paused_talk", "skip")
    [sure] = analysed(segment(60000, 90000, 0.95))
    for _ in range(4):
        flag(ip=people[0], segmentId=sure)
    flag(ip=people[1], segmentId=sure)
    check("two people, however often, are not enough", shown(), [skip])
    flag(ip=people[2], segmentId=sure)
    check("a third makes a wrong skip a button at once", shown(), [(60000, 90000, "paused_talk", "button")])

    [sure] = analysed(segment(60000, 90000, 0.95))
    for n in range(10):
        share(f"198.51.100.{n}", {"kind": "auto_skip", "fromMs": 60000, "toMs": 90000, "segmentId": sure})
    all_flag(segmentId=sure)
    check("three among many are not enough", shown(), [skip])
    all_flag(problem="bad_timing", segmentId=sure)
    check("nor is saying it twice", shown(), [skip])

    [sure] = analysed(segment(60000, 90000, 0.95))
    all_flag(problem="ends_late", segmentId=sure)
    check("the end moves by a second", shown(), [(60000, 89000, "paused_talk", "skip")])
    flag(ip=people[0], problem="ends_late", segmentId=sure)
    check("used reports do not count again", shown(), [(60000, 89000, "paused_talk", "skip")])
    all_flag(problem="starts_early", segmentId=sure)
    check("the start too", shown(), [(61000, 89000, "paused_talk", "skip")])
    all_flag(problem="starts_late", segmentId=sure)
    check("and back", shown(), [(60000, 89000, "paused_talk", "skip")])

    [sure, over, hidden] = analysed(segment(60000, 90000, 0.95), segment(120000, 150000, 0.95, "talk_over"),
                                    segment(300000, 310000, 0.3))
    all_flag(problem="missed_pause", atMs=312000, segmentId=None)
    check("a missed pause we were unsure about is offered", shown()[2:], [(300000, 310000, "paused_talk", "button")])
    all_flag(problem="missed_pause", atMs=140000, segmentId=sure)
    check("one we took for talking over is too, but not skipped", shown()[1:2], [(120000, 150000, "paused_talk", "button")])
    all_flag(problem="missed_pause", atMs=95000, segmentId=None)
    check("a pause we already skip stays as it is", shown()[0], skip)

    looks = f"SELECT look_ms, status FROM analyses WHERE video_id = '{VIDEO}' AND look_ms IS NOT NULL ORDER BY id"
    for person, at in zip(people, (500000, 508000, 520000)):
        flag(ip=person, problem="missed_pause", atMs=at, segmentId=None)
    check("where there is nothing, the worker looks again", sql(looks), "520000|queued")
    before = segments()
    check("while the skips stay", (before["status"], len(before["segments"])), ("ready", 3))
    job = finish([segment(480000, 495000, 0.5), segment(125000, 130000, 0.5)])
    check("the worker knows where", job["lookMs"], 520000)
    check("what it found is offered", shown()[3:], [(480000, 495000, "paused_talk", "button")])
    check("the rest is kept", segments()["segments"][:3], before["segments"])
    for person in people:
        flag(ip=person, problem="missed_pause", atMs=599000, segmentId=None)
    finish([segment(570000, 580000, 0.5)], length=700000)
    check("another edit of the video adds nothing", len(shown()), 4)
    sql(f"DELETE FROM reports WHERE video_id = '{VIDEO}'")  # Room for more from the same people.
    all_flag(problem="missed_pause", atMs=599000, segmentId=None)
    check("it does not look twice at one place", sql(looks), "520000|done\n599000|done")

    # Reports from before the analysis count when it is done.
    sql(f"DELETE FROM videos WHERE id = '{VIDEO}'")
    redis("FLUSHALL")
    call("POST", f"/v1/videos/{VIDEO}/request")
    all_flag(problem="missed_pause", atMs=130000, segmentId=None)
    finish([segment(120000, 150000, 0.95, "talk_over")])
    check("early reports are not lost", shown(), [(120000, 150000, "paused_talk", "button")])
    for _ in range(25):
        flag(ip=people[0], problem="missed_pause", atMs=10000, segmentId=None)
    check("one person cannot use up the room", sql(f"SELECT count(*) FROM reports WHERE video_id = '{VIDEO}'"), "22")

    # Browsers fill in while the worker has not analysed a video.
    sql(f"DELETE FROM videos WHERE id = '{VIDEO}'")
    redis("FLUSHALL")

    def find(person, *pauses, length=600000, ip=None):
        body = {"clientId": str(uuid.uuid5(uuid.NAMESPACE_URL, person)), "durationMs": length,
                "pauses": [{"startMs": a, "endMs": b} for a, b in pauses]}
        return call("POST", f"/v1/videos/{VIDEO}/pauses", body, ip=ip or person)[0]

    check("one browser is not enough", (find(people[0], (60000, 90000)), find(people[0], (60000, 90000))), (202, 202))
    find("made up", (60000, 90000), ip=people[0])
    check("nor another one behind the same connection", segments()["status"], "unknown")
    sql(f"DELETE FROM found_pauses WHERE video_id = '{VIDEO}'")
    find(people[0], (60000, 90000)), find(people[0], (60000, 90000), ip="203.0.113.9")
    check("nor the same one on another connection", segments()["status"], "unknown")
    check("another edit of the video does not count", find(people[1], (60000, 90000), length=700000), 202)
    check("still nothing", segments()["status"], "unknown")
    check("a second browser agrees", find(people[1], (60500, 89750), (300000, 310000)), 202)
    guess = segments()
    check("offered as a button", [(s["startMs"], s["endMs"], s["action"]) for s in guess["segments"]],
          [(60500, 89750, "button")])
    check("marked as partial", (guess["status"], guess["partial"], guess["durationMs"]), ("ready", True, 600000))
    check("a third browser adds one", find(people[2], (60250, 90000), (300250, 310000)), 202)
    more = segments()["segments"]
    check("and keeps the first", (len(more), more[0]["id"]), (2, guess["segments"][0]["id"]))
    check("backwards pause", find(people[0], (9000, 3000)), 400)
    check("pause after the end", find(people[0], (590000, 610000)), 400)

    check("the worker is still asked", call("POST", f"/v1/videos/{VIDEO}/request")[0], 202)
    job = lease()
    check("and gets the job", job["videoId"], VIDEO)
    call("POST", f"/internal/analyses/{job['analysisId']}/result", {"leaseToken": job["leaseToken"], "report": report}, WORKER)
    full = segments()
    check("its analysis replaces the guesses", (full["partial"], len(full["segments"])), (False, 3))
    find(people[0], (500000, 520000)), find(people[1], (500000, 520000))
    check("which browsers no longer change", segments(), full)
    redis("FLUSHALL")

    codes = [call("POST", f"/v1/videos/{VIDEO}/request")[0] for _ in range(31)]
    check("rate limit", (codes[0], codes[-1]), (202, 429))
    redis("FLUSHALL")
    codes = [call("POST", f"/v1/videos/test_{n:06}/pauses", pause)[0] for n in range(31)]
    check("rate limit for new videos", (codes[0], codes[-1]), (202, 429))
finally:
    redis("FLUSHALL")
    sql("DELETE FROM videos WHERE id LIKE 'test\\_%'")
print("all passed")
