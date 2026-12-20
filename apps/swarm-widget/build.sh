#!/bin/bash
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
APP="$DIR/SwarmWidget.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$DIR/Info.plist" "$APP/Contents/Info.plist"

# Build multi-resolution macOS AppIcon.icns from icon/control.png if present
ICON_SRC="$DIR/icon/control.png"
if [ -f "$ICON_SRC" ]; then
  TMPD="/tmp/swarm_icns_$$"
  rm -rf "$TMPD"
  mkdir -p "$TMPD"
  for sz in 16 32 64 128 256 512 1024; do
    sips -s format png -z "$sz" "$sz" "$ICON_SRC" --out "$TMPD/${sz}.png" >/dev/null
  done
  python3 - "$TMPD" "$APP/Contents/Resources/AppIcon.icns" << 'PY'
import os, struct, sys
tmpd, out_path = sys.argv[1], sys.argv[2]
# Standard Apple PNG-embedded ICNS chunk types (1x & 2x Retina sizes)
mapping = [
    (b"icp4", "16.png"),
    (b"icp5", "32.png"),
    (b"ic11", "32.png"),
    (b"icp6", "64.png"),
    (b"ic12", "64.png"),
    (b"ic07", "128.png"),
    (b"ic08", "256.png"),
    (b"ic13", "256.png"),
    (b"ic09", "512.png"),
    (b"ic14", "512.png"),
    (b"ic10", "1024.png"),
]
chunks = []
for code, fname in mapping:
    data = open(os.path.join(tmpd, fname), "rb").read()
    chunks.append(code + struct.pack(">I", len(data) + 8) + data)
body = b"".join(chunks)
with open(out_path, "wb") as f:
    f.write(b"icns" + struct.pack(">I", len(body) + 8) + body)
PY
  rm -rf "$TMPD"
fi

swiftc -O \
  -framework Cocoa \
  -framework Carbon \
  -framework Speech \
  -framework AVFoundation \
  "$DIR/SwarmWidget.swift" \
  -o "$APP/Contents/MacOS/SwarmWidget"

# Refresh Finder icon cache timestamp on the .app bundle
touch "$APP"
echo "Built $APP"
