set -eu
cd "$(dirname "$0")"
A=../downloads/alpine
python3 -I tools/alpine_rootfs.py "$A" "$A/rootfs" chromium-headless-shell musl font-opensans fontconfig \
  chromium-common:usr/lib/chromium/v8_context_snapshot.bin
