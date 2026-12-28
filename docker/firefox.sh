#!/bin/sh
# Tests the built Firefox extension in a real Firefox. Build it first: npm run build
set -e
cd "$(dirname "$0")/../extension"
exec docker run --rm --shm-size 1g --add-host www.youtube.com:127.0.0.1 -v "$PWD:/app:ro" \
    --entrypoint python3 selenium/standalone-firefox:162.0 /app/e2e/firefox.py
