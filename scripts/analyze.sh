#!/usr/bin/env bash
# Usage: scripts/analyze.sh <youtube-id>
# Writes data/results/<id>.json. Everything downloaded is deleted on exit, even on failure.
set -euo pipefail
cd "$(dirname "$0")/.."

id=${1:?usage: scripts/analyze.sh <youtube-id>}
[[ $id =~ ^[A-Za-z0-9_-]{11}$ ]] || { echo "not a YouTube video id: $id" >&2; exit 2; }

mkdir -p data/results
dir=$(mktemp -d data/tmp.XXXXXX)
trap 'rm -rf "$dir"' EXIT

media() { docker run --rm -v "$PWD/$dir:/work" juicer-skipper-media:dev "$@"; }
worker() {
  docker run --rm -v "$PWD:/src" -v juicer-skipper-cargo:/cargo juicer-skipper-dev \
    target/debug/worker "$@"
}
ytdl() { media yt-dlp -q --no-warnings --no-progress --no-playlist "$@" -- "$id"; }

ytdl --skip-download --print-to-file '%(.{id,title,duration})j' info.json

if [[ $(worker is-reaction "$dir") == true ]]; then
  ytdl -f 'ba[ext=m4a]/ba' -o 'audio.%(ext)s' -x --audio-format wav \
    --postprocessor-args 'ExtractAudio:-ac 1 -ar 16000' & audio=$!
  ytdl -f 'bv[height<=360][vcodec^=avc1]/bv[height<=360]' --remux-video mp4 -o 'video.%(ext)s' & video=$!
  ytdl --skip-download --write-auto-subs --sub-langs en-orig --sub-format json3 -o 'captions.%(ext)s' & captions=$!
  wait "$audio"; wait "$video"; wait "$captions"
  worker picture "$dir" 2> /dev/null
  worker voice "$dir" near-pauses
fi

worker detect "$dir" > "$dir/result.json"
mv "$dir/result.json" "data/results/$id.json"
echo "data/results/$id.json"
