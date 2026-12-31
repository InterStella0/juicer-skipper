# Deploying

## Before going public

- **YouTube's terms** forbid downloading and automated access without written permission. Expect that the worker may be blocked, or that you may be asked to stop.
- **The voiceprint is biometric data.** Laws such as Illinois's BIPA name voiceprints explicitly. Get legal advice, and consider asking xQc's team for permission.
- Set `CONTACT_EMAIL` so removal requests don't have to be public.

## How it fits together

| File | Where | What |
|---|---|---|
| `compose.yaml` | Your computer | Everything, with its own database |
| `compose.staging.yaml` | Staging server | Site, API and worker, on a host port and hidden from search engines |
| `compose.prod.yaml` | Production server | Site, API and worker, no host ports |
| `compose.worker.yaml` | A computer at home | Only the worker, for when YouTube refuses the server |

In production, requests go Traefik (Dokploy) → `nginx` (port 80), which serves the site itself and passes API requests to `api`. Nothing else can be reached from outside. Traefik handles HTTPS. Staging and production use the central PostgreSQL, not a database of their own.

## Staging and production

1. Generate a password, then create the role and database on that server's PostgreSQL. The API creates its tables when it starts.

   ```sql
   CREATE ROLE juicer_skipper LOGIN PASSWORD '...';
   CREATE DATABASE juicer_skipper OWNER juicer_skipper;
   ```

2. Let the stack in by its subnet in `pg_hba.conf`, then reload PostgreSQL. Pick a private range that nothing else on that server uses, and keep it out of this repository.

   ```
   host juicer_skipper juicer_skipper SUBNET scram-sha-256
   ```

3. In Dokploy, add a compose service for this repository, with `compose.staging.yaml` or `compose.prod.yaml` as its compose path.
4. Set its environment:

   | Variable | Value |
   |---|---|
   | `DATABASE_URL` | `postgres://juicer_skipper:PASSWORD@host.docker.internal:5432/juicer_skipper` |
   | `SKIPPER_SUBNET` | The range you allowed in step 2 |
   | `SITE_URL` | The public address, such as `https://example.com` |
   | `WORKER_TOKEN`, `ADMIN_TOKEN` | `openssl rand -hex 32` for each, different on staging and production |
   | `VOICEPRINT_FILE` | Full path of `voiceprint.txt` on that server |
   | `YOUTUBE_API_KEY` | See [Checking videos](#checking-videos) |
   | `CONTACT_EMAIL` | Shown on the privacy and support pages |
   | `STAGING_PORT` | Staging only, 3110 unless set |

5. Production: point the domain at the service `nginx`, port 80. Staging: proxy its domain to `STAGING_PORT`.

### Checking videos

Anyone can call the API without the extension. With `YOUTUBE_API_KEY` set, the API asks YouTube for the title and channel of every video it doesn't know, and refuses those that are not reactions on a supported channel. Without it, anything is queued and only the worker checks.

To get a key: in [Google Cloud](https://console.cloud.google.com/apis/library/youtube.googleapis.com), enable "YouTube Data API v3", create an API key and restrict it to that API.

- A lookup costs 1 of the 10,000 free units a day. Each video is looked up once; refused ones from other channels again after an hour.
- One address can have 30 videos looked up per hour, and everyone together 8,000 per day. After that, or when YouTube doesn't answer, new requests get a 503.
- The API also looks for new uploads on every channel every 15 minutes, which takes about 1,500 units a day. Without a key, or when YouTube's API fails, it reads the public channel feeds instead. While `ANALYSIS_PAUSED` is set, it does not look.
- YouTube's API terms forbid using it in a service that downloads videos, so Google may withdraw the key.

## Worker

The worker is its own container in every file. It has no port and asks the API for work. It uses about 1 GB of memory and 4 threads while analysing; `VOICE_THREADS` and `WORKER_MEMORY` change the limits.

It needs the voiceprint. Copy `voiceprint.txt` onto the server, outside the checkout because a deploy can wipe that, and make it readable by the container's user (uid 1000).

YouTube often refuses addresses that belong to hosting companies. The worker then says "YouTube refuses this computer", puts the video back in the queue and leaves YouTube alone for 24 hours, then 48, then a week, until YouTube answers again. Restarting it starts that over, so don't restart it to try again.

### Downloader sites

The worker first tries downloader websites in Chrome, and YouTube last. `MEDIA_SOURCES` changes the list or the order; it is `ytsave,turboscribe,savefrom,youtube` unless set. The next one is tried when one fails:

| Source | What it is | Paused seconds it finds, compared with `youtube` |
|---|---|---|
| `youtube` | yt-dlp, straight from YouTube | |
| `ytsave` | app.ytsave.to. It has a Cloudflare check, which seleniumbase passes the way zegraph-tracker does, but not always: on 29 December 2026 it failed many times in a row, then worked again | The same, on two videos |
| `turboscribe` | turboscribe.ai, also behind Cloudflare. It fails about a third of the time, so the worker asks up to three times. A few videos it never gives | 93% on nine videos, and 8% that `youtube` does not find, most of it in one video |
| `savefrom` | en1.savefrom.net | It passes on the same YouTube file as `turboscribe` |

`turboscribe` and `savefrom` do not say whose video it is, so YouTube's oEmbed address, used by link previews, is asked. The captions for both come from savefrom.

Try it on the server before unpausing:

`docker compose -f compose.prod.yaml run --rm worker analyze VIDEO_ID`

- A site that refuses the worker is left alone for an hour. If every source refuses, the worker waits until the first of them may be asked again, so usually an hour.
- The sites see which videos are analysed and the server's address. The browser is not given the worker's token, and only files from hosts listed in [`sites.rs`](../crates/worker/src/sites.rs) are downloaded.
- The files from turboscribe and savefrom come from Google, sometimes slowly at first.
- TurboScribe's page may call a file Arabic or Bangla. The voice is still the original one.
- When a site changes its page, fix [`sites.py`](../crates/worker/src/sites.py).

### Running it at home

1. On the server, set `WORKERS=0` and redeploy. Otherwise its worker takes jobs that only the home one can do.
2. On the computer at home, write `worker.env` outside the checkout, readable only by you (`chmod 600`):

   | Variable | Value |
   |---|---|
   | `API_URL` | The public address, such as `https://example.com` |
   | `WORKER_TOKEN` | The same as on the server |
   | `VOICEPRINT_FILE` | Full path of `voiceprint.txt` on this computer |

3. Try one video: `docker compose -f compose.worker.yaml --env-file /path/to/worker.env run --build --rm worker analyze VIDEO_ID`.
4. Start it with `up -d --build` instead of the `run` part, then set `ANALYSIS_PAUSED=false` on the server and redeploy.

It shares your home's address. If YouTube refuses it, people there may have to sign in to watch.

## Running it

Viewers' reports, skips and undos change skips by themselves; the rules are in [`rules.rs`](../crates/api/src/rules.rs). People are counted by a code made from their address, the video and `ADMIN_TOKEN`. Changing that token makes everyone count anew.

| Task | Command |
|---|---|
| Stop all analysis | Set `ANALYSIS_PAUSED=true` and redeploy |
| Back up | Include the `juicer_skipper` database in the server's PostgreSQL backups. A replica is not a backup |
| Spots viewers skip that we missed | `curl -H "Authorization: Bearer $ADMIN_TOKEN" https://DOMAIN/admin/missed` |
| Problems viewers flagged. They act by themselves, so this is only to look | `curl -H "Authorization: Bearer $ADMIN_TOKEN" https://DOMAIN/admin/reports` |
| Hide a wrong skip | `curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" --json '"rejected"' https://DOMAIN/admin/segments/ID/review` |
| Analyse a video again | `curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" https://DOMAIN/admin/videos/ID/reanalyse` |
| Health check for monitoring | `https://DOMAIN/healthz` |

Update `yt-dlp` in the `Dockerfile` when downloads start failing. YouTube changes often.

## Browser stores

1. Once, in the GitHub repository's settings, under Secrets and variables → Actions → Variables, set `API_URL` to `https://DOMAIN`.
2. Publish a release with a tag such as `v1.0.0`. GitHub Actions builds the extension with that version and attaches the zips to the release.
3. Upload the zips to the stores, then put the store links in `web/src/site.ts`.

To build them yourself, run `API_URL=https://DOMAIN npm run zip` in `extension/`.

- **Both:** describe the single purpose, link to `/privacy/`, and declare that video IDs on supported channels are sent, plus skips and watched parts, and the times of frozen pictures, for people who agree to each. Say that the picture is checked on the device and never sent. In Firefox these are `browsingActivity`, `websiteActivity` and `websiteContent`.
- **Chrome:** developer account, 128×128 icon (`extension/public/icon/128.png`) and at least one 1280×800 screenshot.
- **Firefox:** upload the `sources` zip too, because the code is bundled. Tell the reviewer to build it with `npm ci && API_URL=https://DOMAIN npm run zip`.
