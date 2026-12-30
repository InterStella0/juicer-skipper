"""Stands in for YouTube's API in the tests. The video's ID says what to answer."""

import http.server
import json
import urllib.parse

XQC = "UCmDTrq0LNgPodDOFZiSbsww"
OTHERS = {
    "test_gaming": {"title": "xQc plays a game", "channelId": XQC},
    "test_others": {"title": "Somebody else reacts", "channelId": "UCsomebodyelse"},
    "test_absent": None,
}


class Api(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        video = urllib.parse.parse_qs(url.query).get("id", [""])[0]
        allowed = url.path == "/videos" and self.headers["X-Goog-Api-Key"] == "test" and video != "test_broken"
        snippet = OTHERS.get(video, {"title": "Test | xQc Reacts", "channelId": XQC})
        body = json.dumps({"items": [{"snippet": snippet}] if snippet else []}).encode()
        self.send_response(200 if allowed else 403)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("", 8000), Api).serve_forever()
