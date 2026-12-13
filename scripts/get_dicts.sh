#!/usr/bin/env bash
# Download word-frequency lists (hermitdave/FrequencyWords, CC BY-SA 4.0) used for OCR correction and text QA.
set -euo pipefail
DIR="${1:-$(dirname "$0")/../dict}"
mkdir -p "$DIR"
for l in en fr de it; do
  curl -sSL -f -o "$DIR/$l.txt" "https://raw.githubusercontent.com/hermitdave/FrequencyWords/master/content/2018/$l/${l}_full.txt"
  echo "$l: $(wc -l < "$DIR/$l.txt") words"
done
