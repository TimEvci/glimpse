set -eu
cd "$(dirname "$0")/../.."
S="$(cd .. && pwd)"
APP="${QUAYSIDE_APP:-$(pwd)/worlds/quayside/app}"
STAGE="${STAGE:-target/quayside-stage}"
ROOTFS="${ROOTFS:-$S/downloads/alpine/rootfs-quayside}"
KERNEL="${KERNEL:-$S/downloads/debian-kernel/linux}"
DIST=.sandbox/glimpse-next
BASE=http://127.0.0.1:3100
READY='document.documentElement.dataset.ready === "true"'
export GLIMPSE_RAM_MB="${GLIMPSE_RAM_MB:-4096}"
codesign -d --entitlements - target/release/linux 2>/dev/null | grep -q hypervisor || codesign -f -s - --entitlements entitlements.plist target/release/linux 2>/dev/null
CPIO="${CPIO:-target/quayside.cpio}"
step="$1"
shift
case "$step" in
  initrd)
    TC="$S/.toolchain"
    export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
    (cd guest-init && "$CARGO_HOME/bin/cargo" build --release --quiet)
    python3 -I tools/mkinitrd.py guest-init/target/aarch64-unknown-linux-musl/release/guest-init "$CPIO" --rootfs "$ROOTFS"
    ls -la "$CPIO"
    ;;
  base)
    target/release/linux boot "$KERNEL" "$CPIO" jump --snapshot "$1" --after 3 \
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
    target/release/linux layer "$from" "$to" jump \
      "put:$APP/$DIST/standalone /app" "put:$APP/$DIST/static /app/$DIST/static" "put:$APP/public /app/public" "$@"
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
case "$step" in
  base) python3 -I tools/gc.py target --keep "$1" ;;
  svc | code | app | user) python3 -I tools/gc.py target --keep "$to" ;;
esac
