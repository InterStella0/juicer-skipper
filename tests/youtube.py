"""Stands in for YouTube's API in the tests. The video's or playlist's ID says what to answer."""

import http.server
import json
import urllib.parse

XQC = "UCmDTrq0LNgPodDOFZiSbsww"
OTHERS = {
    "test_gaming": {"title": "xQc plays a game", "channelId": XQC},
    "test_others": {"title": "Somebody else reacts", "channelId": "UCsomebodyelse"},
    "test_absent": None,
}
UPLOADS = {"test_upload": "New | xQc Reacts", "test_stream": "xQc plays another game"}


def answer(path, query):
    """The snippets, or None to refuse."""
    if path == "/playlistItems":
        ours = query.get("playlistId") == XQC.replace("UC", "UU", 1)
        return [{"title": t, "resourceId": {"videoId": v}} for v, t in UPLOADS.items() if ours]
    video = query.get("id")
    if path != "/videos" or video == "test_broken":
        return None
    snippet = OTHERS.get(video, {"title": "Test | xQc Reacts", "channelId": XQC})
    return [snippet] if snippet else []


class Api(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        known = self.headers["X-Goog-Api-Key"] == "test"
        snippets = answer(url.path, dict(urllib.parse.parse_qsl(url.query))) if known else None
        body = json.dumps({"items": [{"snippet": s} for s in snippets or []]}).encode()
        self.send_response(403 if snippets is None else 200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("", 8000), Api).serve_forever()
