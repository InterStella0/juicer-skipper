# Rust toolchain + ffmpeg for building and running the worker locally.
FROM rust:1-slim-trixie
RUN apt-get update \
 && apt-get install -y --no-install-recommends ffmpeg g++ pkg-config ca-certificates curl bzip2 \
 && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt \
 && useradd --create-home --uid 1000 dev \
 && mkdir -p /cargo && chown dev /cargo
ENV CARGO_HOME=/cargo PATH=/usr/local/cargo/bin:$PATH
USER dev
WORKDIR /src
