# Juicer Skipper

A browser extension that skips the parts of xQc reaction videos where the video is paused and he talks. Chrome and Firefox.

> **Status: working, not released.** It runs on your own machine. It is not in the browser stores and there is no public server yet.

## How it works

1. **The server analyses each video once.** It only looks at videos on xQc's channels with "React" in the title.
2. **The extension gets the times.** It jumps over sure pauses, offers a Skip button for likely ones (or for all, if you set it to ask), and leaves him talking over a playing video alone unless you ask.
3. **Viewers can improve it.** If they agree to share, their skips and undos adjust the results. An automatic skip becomes a button for good once 3 people undo it, if they are at least 30% of those it was skipped for.
4. **Viewers can flag mistakes.** Pressing the logo under the video reports a wrong skip, a missed pause or bad timing. Reports wait for you at `/admin/reports` and change nothing by themselves.
5. **Viewers' browsers fill in.** While a video has no full analysis, the extensions of people who agree look for a frozen picture as they watch. Only the times are sent. When two browsers find the same pause, it becomes a Skip button.

A pause has to pass two tests, four times a second:

| Question | How it is answered |
|---|---|
| Is the video paused? | The source picture is frozen, or drifts at one steady rate because an editor added a slow zoom |
| Is xQc talking? | The sound matches his voiceprint |

Browsers only do the first test, with a minimum of 6 seconds ([`detect.ts`](extension/lib/detect.ts)). On five videos this found 26 pauses: 23 that the server also found and 3 it did not. It missed 4 of the server's 28 pauses of that length. Those are the same videos the 6 seconds was chosen on, measured from the server's copies.

The automatic captions raise or lower the confidence. The rules are in [`detect.rs`](crates/worker/src/detect.rs), and what viewers' skips can change is in [`rules.rs`](crates/api/src/rules.rs).

### Known limits

- A skip can end a second or two late when the picture barely moves after the video resumes.
- Talking over a web page or still image can count as a pause.
- A pause found by browsers may be a still picture with the source's own narrator, so it is only offered as a button.
- Browsers only find pauses that people watch to the end, plus 10 seconds.
- Two browsers are enough to publish a pause, and nothing proves that they belong to different people.
- Reactions without "React" in the title are missed.
- How many pauses it misses has not been measured. On three videos not used for tuning, five frames from each of 50 automatic skips were checked by eye; one ran about 1.5 seconds into the source.

## Run it

You need Docker, and a voiceprint (see below).

```sh
cp .env.example .env     # then fill in the three secrets
docker compose up -d --build
```

The site and API are at http://localhost:8090. The API also queues recent reaction uploads every 15 minutes, so the worker starts on those right away. To run everything else without the worker, use `docker compose up -d nginx`.

| Command | What it does |
|---|---|
| `docker compose run --rm worker analyze <video-id>` | Analyses one video and prints the result |
| `docker compose logs -f worker` | Shows what is being analysed |
| `docker compose stop worker` | Stops all downloads and analysis |

### Make a voiceprint

Find a stretch of at least 5 seconds where only the target speaker talks, and give its start and end in seconds:

```sh
mkdir -p data && touch data/voiceprint.txt
docker compose run --rm -v ./data:/enrol -e VOICEPRINT=/enrol/voiceprint.txt worker enrol xeEUPV25hcI 224 272
```

A voiceprint is biometric data about a real person. `data/` is ignored by git; keep it private.

### Install the extension

```sh
cd extension
npm install
npm run build
```

- **Chrome:** open `chrome://extensions`, turn on Developer mode, choose Load unpacked and pick `extension/.output/chrome-mv3`.
- **Firefox:** open `about:debugging#/runtime/this-firefox`, choose Load Temporary Add-on and pick `extension/.output/firefox-mv3/manifest.json`.

It talks to `http://localhost:8090` unless you build with `API_URL=https://your-domain`.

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

## Deploy

See [docs/deploy.md](docs/deploy.md).

## Disclaimer

This is an unofficial project. It is not affiliated with or endorsed by xQc, YouTube or Google. YouTube's terms do not allow downloading videos or automated access without permission, and the worker does both. It can also use three downloader websites ([docs/deploy.md](docs/deploy.md#downloader-sites)), which does not change that. Running it is your decision and your risk.

## License

Copyright (c) 2026 InterStella0. [AGPL-3.0](LICENSE): if you run a changed version as a service, you must offer its users your source code.
