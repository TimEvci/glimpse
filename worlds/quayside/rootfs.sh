set -eu
cd "$(dirname "$0")/../.."
. ./tools/common.sh
require_cmd python3 "Install Python 3 to build the Alpine root filesystem."
ALPINE_DIR="${ALPINE_DIR:-../downloads/alpine}"
ROOTFS="${ROOTFS:-$ALPINE_DIR/rootfs-quayside}"
python3 -I tools/alpine_rootfs.py "$ALPINE_DIR" "$ROOTFS" \
  chromium-headless-shell musl font-opensans fontconfig \
  nodejs postgresql18 postgresql18-client busybox busybox-binsh tzdata icu-data-full \
  chromium-common:usr/lib/chromium/v8_context_snapshot.bin
mkdir -p "$ROOTFS/etc"
printf '%s\n' 'root:x:0:0:root:/root:/bin/sh' 'postgres:x:70:70:postgres:/tmp:/bin/sh' > "$ROOTFS/etc/passwd"
printf '%s\n' 'root:x:0:' 'postgres:x:70:' > "$ROOTFS/etc/group"
