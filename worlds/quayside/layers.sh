set -eu
cd "$(dirname "$0")/../.."
. ./tools/common.sh
S="$(cd .. && pwd)"
APP="${QUAYSIDE_APP:-$(pwd)/worlds/quayside/app}"
STAGE="${STAGE:-target/quayside-stage}"
ALPINE_DIR="${ALPINE_DIR:-$S/downloads/alpine}"
ROOTFS="${ROOTFS:-$ALPINE_DIR/rootfs-quayside}"
KERNEL="${KERNEL:-$S/downloads/debian-kernel/linux}"
DIST=.sandbox/glimpse-next
BASE=http://127.0.0.1:3100
READY='document.documentElement.dataset.ready === "true"'
export GLIMPSE_RAM_MB="${GLIMPSE_RAM_MB:-4096}"
if [ "$(uname -s)" = Darwin ]; then
  codesign -d --entitlements - target/release/linux 2>/dev/null | grep -q hypervisor || codesign -f -s - --entitlements entitlements.plist target/release/linux 2>/dev/null
fi
CPIO="${CPIO:-target/quayside.cpio}"
step="$1"
shift
case "$step" in
  initrd)
    preflight_build
    require_kernel "$KERNEL"
    [ -x "$ROOTFS/usr/bin/node" ] || ROOTFS="$ROOTFS" ALPINE_DIR="$ALPINE_DIR" sh worlds/quayside/rootfs.sh
    GUEST_TARGET="$(glimpse_musl_target)"
    (cd guest-init && "$CARGO" build --release --quiet --target "$GUEST_TARGET")
    python3 -I tools/mkinitrd.py "guest-init/target/$GUEST_TARGET/release/guest-init" "$CPIO" --rootfs "$ROOTFS"
    ls -la "$CPIO"
    ;;
  base)
    GLIMPSE_GUEST_INIT_HASH="$(guest_init_hash)" target/release/linux boot "$KERNEL" "$CPIO" jump --snapshot "$1" --after 3 \
      launch:about:blank "act:viewport 1280 800" "act:media prefers-reduced-motion=reduce prefers-color-scheme=light"
    ;;
  svc)
    from="$1"
    to="$2"
    target/release/linux layer "$from" "$to" jump "put:$STAGE /qs" world:/qs/world-svc.txt
    ;;
  code)
    from="$1"
    to="$2"
    shift 2
    if [ -d "$APP/public" ]; then
      set -- "put:$APP/$DIST/standalone /app" "put:$APP/$DIST/static /app/$DIST/static" "put:$APP/public /app/public" "$@"
    else
      set -- "put:$APP/$DIST/standalone /app" "put:$APP/$DIST/static /app/$DIST/static" "$@"
    fi
    target/release/linux layer "$from" "$to" jump "$@"
    ;;
  app)
    from="$1"
    to="$2"
    if [ -n "${QUAYSIDE_BUGS:-}" ]; then
      mkdir -p target/qs-bugs
      { echo "envfile /qs/app.env"; echo "env QUAYSIDE_BUGS=$QUAYSIDE_BUGS"; grep -v '^envfile' "$STAGE/world-app.txt"; } > target/qs-bugs/world-app.txt
      set -- "put:target/qs-bugs /qsbugs" world:/qsbugs/world-app.txt
    else
      set -- world:/qs/world-app.txt
    fi
    target/release/linux layer "$from" "$to" jump "$@" "act:navigate $BASE/login" "act:until 60000 $READY" "act:navigate about:blank"
    ;;
  user)
    from="$1"
    to="$2"
    lines="$(target/release/linux case lines "$3")"
    IFS='
'
    set -- $lines
    unset IFS
    target/release/linux layer "$from" "$to" jump "$@" "act:navigate about:blank"
    ;;
esac
if [ -z "${SKIP_GC:-}" ]; then
  case "$step" in
    base) python3 -I tools/gc.py target --keep "$1" ;;
    svc | code | app | user) python3 -I tools/gc.py target --keep "$to" ;;
  esac
fi
