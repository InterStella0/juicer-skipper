# Juicer Skipper

He yaps, it skips. A free browser extension that skips the parts of xQc's YouTube reaction videos where he pauses the video to talk. For Chrome and Firefox.

**[Website](https://juicer.queeniemella.cc/)** · [FAQ](https://juicer.queeniemella.cc/faq/) · [How it works](https://juicer.queeniemella.cc/how-it-works/) · [Privacy](https://juicer.queeniemella.cc/privacy/) · [Support and removals](https://juicer.queeniemella.cc/support/)

- **Auto** skips his pauses, and Undo takes you back. **Ask me** shows a Skip button instead.
- When it isn't sure, you get a Skip button.
- When he talks over a playing video, you get a Skip button too. It can skip those parts for you if you turn that on.
- It works on videos with "React" in the title, on xQc's channel and [the fan channels it supports](https://juicer.queeniemella.cc/faq/#channels).

## Install the extension

**Chrome:** [add it from the Chrome Web Store](https://chromewebstore.google.com/detail/juicer-skipper/ifpkmjeipjfjeklnhnhffgchdlhaaogf).

**Firefox:** it isn't in Firefox's store yet, so you build it yourself, as below.

### Build it yourself

You need Git and [Node.js](https://nodejs.org) 24.

```sh
git clone https://github.com/InterStella0/juicer-skipper.git
cd juicer-skipper/extension
npm install
API_URL=https://juicer.queeniemella.cc npm run build
```

On Windows, run these in Git Bash. Then load it:

- **Chrome:** open `chrome://extensions`, turn on Developer mode, choose Load unpacked and pick the folder `extension/.output/chrome-mv3`.
- **Firefox (142 or newer):** open `about:debugging#/runtime/this-firefox`, choose Load Temporary Add-on and pick `extension/.output/firefox-mv3/manifest.json`. Firefox removes it when it closes.

`API_URL` is the server it gets skips from. Without it, the extension looks for one [on your own computer](#run-your-own-server).

## How it works

1. **The server analyses each video once.** A pause has to pass two tests, checked four times a second: the picture is frozen (or only drifts, because an editor added a slow zoom), and the voice is xQc's. Captions raise or lower the confidence.
2. **The extension gets the times.** It skips the sure pauses and offers a button for likely ones.
3. **Viewers' browsers fill in.** While a video has no full analysis, the extensions of people who agree look for a frozen picture as they watch. Only the times are sent. When two browsers find the same pause, it becomes a Skip button.
4. **Viewers correct it.** For people who agree to share, skips and undos adjust the results. An automatic skip becomes a button once 3 people undo it, if they are at least 30% of those it was skipped for. 
5. **Reports change skips by themselves.** Anyone can report a mistake with the logo under the video, and nobody has to read it. It takes 3 people, counted by connection:
   - *Skipped something good* counts as an undo, by the same rule.
   - *Missed a pause* offers a button at the part they mean, if the server had one it wasn't sure about or took for talking over the video. Otherwise the worker looks there again, going by the picture alone.
   - *Started or ended wrong* moves that end by a second, at most five in total.

The rules are in [`detect.rs`](crates/worker/src/detect.rs) (server), [`detect.ts`](extension/lib/detect.ts) (browser) and [`rules.rs`](crates/api/src/rules.rs) (viewers).

### Known limits

- A skip can end a second or two late when the picture barely moves after the video resumes.
- Talking over a web page or still image can count as a pause.
- Reactions without "React" in the title are missed.
- Browsers can't tell who is talking, so a pause they find may be a still picture with the video's own narrator. They also only find pauses that people watch to the end, plus 10 seconds.
- People are counted by their internet connection. Someone with several connections or a VPN counts more than once, and people who share a connection count as one.

### Accuracy

These are small checks, not a benchmark. How many pauses the server misses has not been measured.

- **Server:** on three videos not used for tuning, 50 automatic skips were checked by eye, five frames each. One ran about 1.5 seconds into the source.
- **Browsers:** they only count pauses of 6 seconds or more. On five videos they found 26: 23 that the server also found and 3 it did not. They missed 4 of the server's 28. The 6 seconds was chosen on those same videos.

## Run your own server

For development, or if you'd rather not use ours. You need Docker and a voiceprint.

First copy the settings and fill in the three secrets:

```sh
cp .env.example .env
```

Then make the voiceprint. Find a stretch of at least 5 seconds where only the target speaker talks, and give the video's ID and the start and end in seconds:

```sh
mkdir -p data && touch data/voiceprint.txt
docker compose run --rm -v ./data:/enrol -e VOICEPRINT=/enrol/voiceprint.txt worker enrol xeEUPV25hcI 224 272
```

A voiceprint is biometric data about a real person. `data/` is ignored by git; keep it private.

Then start everything:

```sh
docker compose up -d --build
```

The site and API are at http://localhost:8090. Build the extension without `API_URL` to use them. The API queues recent reaction uploads every 15 minutes, so the worker starts on those right away.

| Command | What it does |
|---|---|
| `docker compose up -d nginx` | Starts everything except the worker |
| `docker compose run --rm worker analyze <video-id>` | Analyses one video and prints the result |
| `docker compose logs -f worker` | Shows what is being analysed |
| `docker compose stop worker` | Stops all downloads and analysis |

To put it on a server, see [docs/deploy.md](docs/deploy.md).

## Layout

| Path | Contents |
|---|---|
| `crates/worker` | Downloads, analyses and deletes videos. Contacts YouTube and the downloader sites |
| `crates/api` | Public API, job queue, review endpoints (Poem, Postgres, Redis as a cache). Asks YouTube's API for titles, channels and new uploads |
| `crates/core` | Types shared by both |
| `extension` | The browser extension (WXT) |
| `web` | The website (Astro) |
| `nginx` | The only way in: serves the website and passes API requests on |

## Tests

GitHub Actions runs all of these on every pull request and on every push to `main`.

| Tests | Command |
|---|---|
| Unit: detector and API rules | `cargo test --workspace` |
| Unit: skipping and recording | `npm test` in `extension/` |
| Integration: nginx, API, database and cache | `export COMPOSE_FILE=compose.yaml:tests/compose.yaml`, then `docker compose up -d --build --wait nginx && docker compose stop worker && python3 tests/api.py` |
| End to end: the extension in Chromium | `npm run build && npx playwright install chromium && npm run e2e` in `extension/` |
| End to end: the extension in Firefox | `npm run build && npm run e2e:firefox` in `extension/` (needs Docker) |

The end-to-end tests use a stand-in for YouTube's page, so they won't notice when YouTube changes. `tests/api.py` empties the Redis cache and restarts the API, so don't point it at production.

No Rust on your computer? Run it in a container:

```sh
docker build -t juicer-skipper-dev -f docker/dev.Dockerfile docker
docker run --rm -v "$PWD:/src" -v juicer-skipper-cargo:/cargo juicer-skipper-dev cargo test
```

## Disclaimer

This is an unofficial project. It is not affiliated with or endorsed by xQc, YouTube or Google. YouTube's terms do not allow downloading videos or automated access without permission, and the worker does both. It can also use three downloader websites ([docs/deploy.md](docs/deploy.md#downloader-sites)), which does not change that. Running it is your decision and your risk.

## License

Copyright (c) 2026 InterStella0. [AGPL-3.0](LICENSE): if you run a changed version as a service, you must offer its users your source code.
