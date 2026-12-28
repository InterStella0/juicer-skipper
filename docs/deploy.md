# Deploying

## Before going public

- **YouTube's terms** forbid downloading and automated access without written permission. Expect that the worker may be blocked, or that you may be asked to stop.
- **The voiceprint is biometric data.** Laws such as Illinois's BIPA name voiceprints explicitly. Get legal advice, and consider asking xQc's team for permission.
- Set `CONTACT_EMAIL` so removal requests don't have to be public.

## How it fits together

| File | Where | What |
|---|---|---|
| `compose.yaml` | Your computer | Everything, with its own database |
| `compose.staging.yaml` | Staging server | Site and API on a host port, hidden from search engines |
| `compose.prod.yaml` | Production server | Site and API, no host ports |
| `compose.worker.yaml` | Any always-on machine | The worker by itself |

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
   | `CONTACT_EMAIL` | Shown on the privacy and support pages |
   | `STAGING_PORT` | Staging only, 3110 unless set |

5. Production: point the domain at the service `nginx`, port 80. Staging: proxy its domain to `STAGING_PORT`.

## Worker

The worker only makes outgoing connections. Run it away from the production server if you can: YouTube often refuses addresses that belong to hosting companies, and analysis is the only heavy part.

Put this in `worker.env`, which git ignores:

```sh
API_URL=https://example.com
WORKER_TOKEN=            # the same value as on that site
VOICEPRINT_FILE=/full/path/to/voiceprint.txt
```

```sh
docker compose -f compose.worker.yaml --env-file worker.env up -d --build
```

It uses about 1 GB of memory and 4 threads while analysing. `VOICE_THREADS` and `WORKER_MEMORY` change the limits.

## Running it

| Task | Command |
|---|---|
| Stop all analysis | Set `ANALYSIS_PAUSED=true` and redeploy |
| Back up | Include the `juicer_skipper` database in the server's PostgreSQL backups. A replica is not a backup |
| Spots viewers skip that we missed | `curl -H "Authorization: Bearer $ADMIN_TOKEN" https://DOMAIN/admin/missed` |
| Hide a wrong skip | `curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" --json '"rejected"' https://DOMAIN/admin/segments/ID/review` |
| Analyse a video again | `curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" https://DOMAIN/admin/videos/ID/reanalyse` |
| Health check for monitoring | `https://DOMAIN/healthz` |

Update `yt-dlp` in the `Dockerfile` when downloads start failing. YouTube changes often.

## Browser stores

Build with `API_URL=https://DOMAIN npm run zip` in `extension/`. Then put the store links in `web/src/site.ts`.

- **Both:** describe the single purpose, link to `/privacy/`, and declare that video IDs on supported channels are sent, plus skips and watched parts for people who agree.
- **Chrome:** developer account, 128×128 icon (`extension/public/icon/128.png`) and at least one 1280×800 screenshot.
- **Firefox:** upload the source zip that `npm run zip` creates, because the code is bundled.
