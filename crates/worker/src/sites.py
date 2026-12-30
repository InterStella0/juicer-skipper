"""Asks a downloader website for a video in Chrome, as its own short-lived process.

    python3 sites.py <savefrom|turboscribe|ytsave> <video-id>

prints one ``SITE_RESULT {...}`` line and exits 0. Exits 3 if the site turned us away or has changed, so the
video is not to blame, and 1 for anything else. The last line of stderr says why.

Adapted from zegraph-tracker's pollings/cf_solver.py. As there, the browser runs in a process of its own because
seleniumbase leaks, and the user agent is returned because the links only work for the browser that got them.
"""
import json
import re
import sys
import time
from urllib.parse import parse_qs, urlsplit

RESULT_PREFIX = "SITE_RESULT "
REFUSED = 3
# The detector needs no more, and was tuned on it.
HEIGHT = 360
# Nothing else resolves in the browser. This keeps out the sites' ad networks, and stops ytsave's page from
# downloading the finished file itself.
HOSTS = {
    "savefrom": ["*.savefrom.net"],
    # The captions are savefrom's.
    "turboscribe": ["turboscribe.ai", "challenges.cloudflare.com", "cdnjs.cloudflare.com", "*.savefrom.net"],
    "ytsave": ["app.ytsave.to", "challenges.cloudflare.com", "*.worker02.com", "*.worker03.com", "*.worker04.com",
               "*.proc4.me"],
}


class Refused(Exception):
    """The site turned us away or no longer looks as expected."""


def seconds(clock):
    """"1:02:03" or "02:03" as seconds, 0 if there is no time in it, as for a live stream."""
    total = 0
    for part in str(clock or "0").split(":"):
        if not part.isdigit():
            return 0
        total = total * 60 + int(part)
    return total


def nearest(heights):
    """The position of the best height: the tallest that is not above HEIGHT, else the smallest."""
    fitting = [h for h in heights if h <= HEIGHT]
    return heights.index(max(fitting) if fitting else min(heights))


class Page:
    def __init__(self, driver):
        self.driver = driver

    def js(self, expression):
        """The value of a JavaScript expression, passed as JSON."""
        return json.loads(self.driver.evaluate(f"JSON.stringify(({expression}) ?? null)") or "null")

    def wait(self, expression, limit):
        """The expression's value once it is truthy, or None after `limit` seconds."""
        end = time.monotonic() + limit
        while time.monotonic() < end:
            try:
                if value := self.js(expression):
                    return value
            except Exception:
                pass  # The page is still loading, or being replaced.
            time.sleep(0.5)
        return None

    def submit(self, field, button, video):
        self.driver.type(field, f"https://www.youtube.com/watch?v={video}")
        self.driver.click(button)


def savefrom(page, video):
    if not page.wait("window.sf && sf.videoResult && sf.result && document.querySelector('#sf_url') && 1", 30):
        raise Refused("savefrom.net did not show its form")
    # The page is handed the links as an object. Keep it instead of reading the buttons made from it.
    page.js("""(() => {
        for (const [owner, name] of [[sf.videoResult, 'show'], [sf.result, 'show'], [sf.result, 'showEmptyResult']]) {
            const show = owner[name];
            owner[name] = function (answer) { window.answer ??= answer; return show.apply(this, arguments); };
        }
    })()""")
    page.submit("#sf_url", "#sf_submit", video)
    answer = page.wait("window.answer", 60)
    if not answer:
        raise Refused("savefrom.net did not answer")
    if answer.get("invalid_request"):
        raise Refused("savefrom.net rejected the request")
    # Only YouTube's own files with sound. The site makes the others on request, and one of those had another voice.
    files = [f for f in answer.get("url") or []
             if f.get("ext") == "mp4" and not f.get("no_audio") and not f.get("isConverterUI")
             and str(f.get("quality")).isdigit()]
    if not files:
        raise RuntimeError(f"savefrom.net has no file: {plain(answer.get('html'))}")
    meta = answer["meta"]
    return {
        "title": meta["title"],
        "duration": seconds(meta.get("duration")),
        "url": files[nearest([int(f["quality"]) for f in files])]["url"],
        "lines": savefrom_lines(page, video),
    }


def savefrom_lines(page, video):
    """The automatic English captions from the site's subtitles page, or None: a video can do without."""
    try:
        page.driver.open("https://en1.savefrom.net/114-youtube-subtitles-download-1sl.html")
        page.wait("document.readyState === 'complete' && document.querySelector('.transcript-widget__input') && 1", 20)
        page.js("""(() => {
            const ask = window.fetch;
            window.fetch = async function (url) {
                const reply = await ask.apply(this, arguments);
                if (String(url.url || url).includes('/transcript'))
                    reply.clone().json().then(data => { window.captions = data.result ?? {}; }, () => {});
                return reply;
            };
        })()""")
        page.submit(".transcript-widget__input", ".transcript-widget__submit", video)
        captions = page.wait("window.captions", 30) or {}
        tracks = captions.get("availableLanguages") or []
        if not any(t["code"] == "en" and t["kind"] == "asr" for t in tracks):
            raise RuntimeError("no automatic English captions")
        if captions["language"] != "en":
            # Dubbed videos can start with another language.
            page.wait("document.querySelector('.transcript-widget__track-select option[value=en]') && 1", 5)
            page.js("""(() => {
                const tracks = document.querySelector('.transcript-widget__track-select');
                tracks.value = 'en';
                tracks.dispatchEvent(new Event('change'));
            })()""")
            captions = page.wait("window.captions.language === 'en' && window.captions", 30) or {}
        return [{"start_ms": s["startMs"], "text": s["text"]} for s in captions["segments"]]
    except Exception as error:
        print(f"savefrom.net captions: {type(error).__name__}: {error}", file=sys.stderr, flush=True)
        return None


def pass_cloudflare(page, form, site):
    """Waits for `form`. Cloudflare may ask first. One more go before giving up, as it does not always take."""
    for _ in range(2):
        if page.wait(form, 5):
            return
        page.driver.solve_captcha()
        if page.wait(form, 20):
            return
    raise Refused(f"{site} did not get past Cloudflare")


def turboscribe(page, video):
    field = "form[hx-post] input[name=url]"
    ready = f"document.readyState === 'complete' && document.querySelector('{field}') && 1"
    pass_cloudflare(page, ready, "turboscribe.ai")
    page.js("""document.addEventListener('htmx:afterRequest', event => {
        const { status, responseText } = event.detail.xhr;
        const reply = new DOMParser().parseFromString(responseText, 'text/html');
        window.answer = { status, url: reply.querySelector('a[href*=".googlevideo.com/"]')?.href,
                          text: reply.body.innerText };
    })""")
    # It fails about a third of the time, also for videos that it has given before.
    for _ in range(3):
        page.js(f"(() => {{ window.answer = null; document.querySelector('{field}').value = ''; }})()")
        page.submit(field, "form[hx-post] button[type=submit]", video)
        answer = page.wait("window.answer", 60)
        if not answer:
            raise Refused("turboscribe.ai did not answer")
        if answer["status"] != 200:
            raise Refused(f"turboscribe.ai answered {answer['status']}")
        if answer.get("url"):
            break
    else:
        raise RuntimeError(f"turboscribe.ai has no file: {plain(answer['text'])}")
    # The page may call the file Arabic or Bangla. It is not: the voice is the original one.
    length = parse_qs(urlsplit(answer["url"]).query).get("dur", ["0"])[0]
    return {"duration": round(float(length)), "url": answer["url"], "lines": savefrom_lines(page, video)}


def ytsave(page, video):
    shown = "document.querySelector('[data-dl-out]')?.innerText"
    pass_cloudflare(page, "document.querySelector('[data-dl-form]') && 1", "ytsave.to")
    # Submitting sooner sometimes got no answer. The page makes a token (`__d`) for the request when it is ready.
    page.wait("document.readyState === 'complete' && window.__d", 20)
    page.js("""(() => {
        const ask = window.fetch;
        window.fetch = async function (url) {
            const reply = await ask.apply(this, arguments);
            if (String(url.url || url).includes('proxy.php') && !window.answer)
                reply.clone().json().then(data => data, () => ({ api: null }))
                    .then(data => { window.answer = { ...data, status: reply.status }; });
            return reply;
        };
    })()""")
    page.submit("#mn-url", "[data-dl-submit]", video)
    answer = page.wait("window.answer", 60)
    if not answer:
        raise Refused(f"ytsave.to did not answer: {plain(page.js(shown))}")
    api = answer.get("api")
    if answer["status"] in (403, 429, 503) or not api:
        raise Refused(f"ytsave.to answered {answer['status']}: {plain(answer.get('error'))}")
    items = page.wait("""[...document.querySelectorAll('[data-dl-act=get]')]
        .map(b => [b.dataset.dlI, /(\\d+)p$/.exec(b.getAttribute('aria-label'))?.[1]]).filter(b => b[1])""", 10)
    if not items:
        raise RuntimeError(f"ytsave.to has no file: {plain(api.get('message'))}")
    item = items[nearest([int(height) for _, height in items])][0]
    captions = page.js("""[...document.querySelectorAll('.dl-item a')]
        .find(a => a.getAttribute('aria-label') === 'VTT, English (auto-generated)')?.href""")
    # Their server puts picture and sound together first, which takes longer for long videos.
    page.js(f"document.querySelector('[data-dl-act=get][data-dl-i=\"{int(item)}\"]').click()")
    url = page.wait(f"document.querySelector('a[data-dl-act=saved][data-dl-i=\"{int(item)}\"]')?.href", 600)
    if not url:
        raise RuntimeError("ytsave.to did not finish the file")
    return {
        "title": api["title"],
        "channel_id": api["userInfo"]["userId"],
        "duration": max((seconds(m.get("mediaDuration")) for m in api["mediaItems"]), default=0),
        "url": url,
        "captions": captions,
    }


def plain(message):
    return re.sub(r"<[^>]*>|\s+", " ", str(message or "no reason given")).strip()[:200]


SITES = {
    "savefrom": ("https://en1.savefrom.net/1-youtube-video-downloader-26it/", savefrom),
    "turboscribe": ("https://turboscribe.ai/downloader/youtube/video/free", turboscribe),
    "ytsave": ("https://app.ytsave.to/en4/", ytsave),
}


def ask(site, video):
    from pyvirtualdisplay import Display
    from seleniumbase import sb_cdp

    url, steps = SITES[site]
    rules = "MAP * ~NOTFOUND, " + ", ".join(f"EXCLUDE {host}" for host in HOSTS[site])
    with Display(visible=False, size=(1920, 1080)):
        # headed, or seleniumbase would start a display of its own.
        driver = sb_cdp.Chrome(
            url,
            xvfb=False,
            headed=True,
            headless=False,
            binary_location="/usr/bin/google-chrome",
            browser_args=["--no-sandbox", "--disable-dev-shm-usage", f"--host-resolver-rules={rules}"],
        )
        try:
            page = Page(driver)
            found = steps(page, video)
            return {**found, "user_agent": page.js("navigator.userAgent")}
        finally:
            try:
                driver.quit()
            except Exception:
                pass


if __name__ == "__main__":
    try:
        print(RESULT_PREFIX + json.dumps(ask(*sys.argv[1:])), flush=True)
    except Exception as error:
        print(f"{type(error).__name__}: {error}".replace("\n", " "), file=sys.stderr, flush=True)
        sys.exit(REFUSED if isinstance(error, Refused) else 1)
