# Targets: nginx (with the site inside), api, worker
FROM rust:1-slim-trixie AS rust
RUN apt-get update \
 && apt-get install -y --no-install-recommends g++ pkg-config ca-certificates curl bzip2 \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations

# Built apart, so a change to one does not rebuild the other image.
FROM rust AS build-api
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p api && cp target/release/api /usr/local/bin/api

FROM rust AS build-worker
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p worker && cp target/release/worker /usr/local/bin/worker

FROM debian:trixie-slim AS api
COPY --from=build-api /usr/local/bin/api /usr/local/bin/api
USER nobody
HEALTHCHECK --interval=10s --timeout=3s --start-period=20s \
    CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/3000 && printf 'GET /healthz HTTP/1.0\\r\\n\\r\\n' >&3 && head -1 <&3 | grep -q 200"]
CMD ["api"]

FROM denoland/deno:bin-2.9.10 AS deno

FROM python:3.13-slim-trixie AS worker
RUN apt-get update \
 && apt-get install -y --no-install-recommends ffmpeg ca-certificates curl xvfb xauth python3-tk \
 && rm -rf /var/lib/apt/lists/*
# For the downloader sites. Google's build, because Debian's crashed in zegraph-tracker. x86 only.
RUN curl -fsSLo /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb \
 && apt-get update \
 && apt-get install -y --no-install-recommends /tmp/chrome.deb \
 && rm -rf /tmp/chrome.deb /var/lib/apt/lists/*
COPY --from=deno /deno /usr/local/bin/deno
RUN pip install --no-cache-dir "yt-dlp[default]==2026.12.12" "seleniumbase==4.49.2" "pyvirtualdisplay==3.0"
# Created first, because ADD would give the directory the file's permissions.
RUN mkdir /models
ADD --chmod=644 --checksum=sha256:ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e \
    https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_small.onnx \
    /models/voice.onnx
COPY --from=build-worker /usr/local/bin/worker /usr/local/bin/worker
RUN useradd --create-home --uid 1000 worker && install -d -o worker /scratch
USER worker
ENV VOICE_MODEL=/models/voice.onnx VOICEPRINT=/voice/voiceprint.txt SCRATCH_DIR=/scratch
ENTRYPOINT ["worker"]
CMD ["run"]

FROM node:24-slim AS site
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-fund --no-audit
COPY web .
ARG SITE_URL PUBLIC_CONTACT_EMAIL
ENV SITE_URL=$SITE_URL PUBLIC_CONTACT_EMAIL=$PUBLIC_CONTACT_EMAIL ASTRO_TELEMETRY_DISABLED=1
RUN npm run build

FROM nginx:stable-alpine AS nginx
ENV API_ADDRESS=api:3000 ROBOTS=all NGINX_ENVSUBST_FILTER='^(API_ADDRESS|ROBOTS)$'
COPY nginx/default.conf.template /etc/nginx/templates/default.conf.template
COPY --from=site /web/dist /srv
HEALTHCHECK --interval=5s --timeout=3s --start-period=10s \
    CMD ["wget", "-q", "-O", "/dev/null", "http://127.0.0.1/robots.txt"]
