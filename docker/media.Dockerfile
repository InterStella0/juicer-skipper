# yt-dlp + Deno + ffmpeg. Shared base for the analysis worker.
FROM denoland/deno:bin AS deno

FROM python:3.13-slim-trixie
RUN apt-get update \
 && apt-get install -y --no-install-recommends ffmpeg ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=deno /deno /usr/local/bin/deno
RUN pip install --no-cache-dir "yt-dlp[default]==2026.12.12"
RUN useradd --create-home --uid 1000 worker
USER worker
WORKDIR /work
