#!/usr/bin/env bash
# Download Tesseract "best" LSTM models (more accurate than the default ones) and the configs ocrmypdf needs.
# Use with: TESSDATA_PREFIX=<dir> ocrmypdf --force-ocr --oversample 400 -l fra in.pdf out.pdf
set -euo pipefail
DIR="${1:-$(dirname "$0")/../tessdata_best}"
mkdir -p "$DIR"
for l in eng fra deu osd; do
  curl -sSL -f -o "$DIR/$l.traineddata" "https://github.com/tesseract-ocr/tessdata_best/raw/main/$l.traineddata"
done
SYS="$(dirname "$(tesseract --list-langs 2>&1 | head -1 | sed 's/.*"\(.*\)".*/\1/')")"
SYS="${SYS:-/opt/homebrew/share/tessdata}"
cp -RL "$SYS/configs" "$SYS/tessconfigs" "$DIR/" 2>/dev/null || cp -RL /opt/homebrew/share/tessdata/configs /opt/homebrew/share/tessdata/tessconfigs "$DIR/"
echo "models in $DIR"
