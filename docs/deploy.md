# Deploying

## Before going public

- **YouTube's terms** forbid downloading and automated access without written permission. Expect that the worker may be blocked, or that you may be asked to stop.
- **The voiceprint is biometric data.** Laws such as Illinois's BIPA name voiceprints explicitly. Get legal advice, and consider asking xQc's team for permission.
- Set `CONTACT_EMAIL` so removal requests don't have to be public.

## Server

1. Point the domain's DNS at the server, and open ports 80 and 443.
2. Copy `.env.example` to `.env`. Fill in the secrets, `DOMAIN`, `SITE_URL` and `CONTACT_EMAIL`.
3. Start it. Caddy gets the certificate by itself.

```sh
docker compose -f compose.yaml -f compose.prod.yaml up -d --build web
```

That starts everything except the worker.

## Worker

The worker only makes outgoing connections, so it can run on a different machine, such as one at home. YouTube often refuses addresses that belong to hosting companies.

On that machine, put `API_URL`, `WORKER_TOKEN` and the other secrets in `.env`, add the voiceprint, then run:

```sh
docker compose up -d --build --no-deps worker
```

## Running it

| Task | Command |
|---|---|
| Stop all analysis | Set `ANALYSIS_PAUSED=true` in `.env`, then `up -d api` |
| Back up | `docker compose exec -T postgres pg_dump -U skipper skipper \| gzip > backup.sql.gz` |
| Restore into an empty database | `gunzip -c backup.sql.gz \| docker compose exec -T postgres psql -U skipper skipper` |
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
