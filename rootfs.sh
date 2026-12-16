set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
require_cmd python3 "Install Python 3 to build the Alpine root filesystem."
ALPINE_DIR="${ALPINE_DIR:-../downloads/alpine}"
ROOTFS="${ROOTFS:-$ALPINE_DIR/rootfs}"
python3 -I tools/alpine_rootfs.py "$ALPINE_DIR" "$ROOTFS" chromium-headless-shell musl font-opensans fontconfig \
  chromium-common:usr/lib/chromium/v8_context_snapshot.bin
