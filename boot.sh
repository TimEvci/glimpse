set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
preflight_build
KERNEL="${KERNEL:-../downloads/debian-kernel/linux}"
if [ "${1:-}" != case ] && [ "${1:-}" != worlds ]; then
  require_kernel "$KERNEL"
fi
GUEST_TARGET="$(glimpse_musl_target)"
(cd guest-init && "$CARGO" build --release --quiet --target "$GUEST_TARGET")
mkdir -p target
ROOTFS="${ROOTFS:-}"
if [ -n "$ROOTFS" ]; then
  python3 -I tools/mkinitrd.py "guest-init/target/$GUEST_TARGET/release/guest-init" target/initrd.cpio --rootfs "$ROOTFS" --file journey.html=guest/journey.html --file pay.html=guest/pay.html
else
  python3 -I tools/mkinitrd.py "guest-init/target/$GUEST_TARGET/release/guest-init" target/initrd.cpio
fi
"$CARGO" build --release --quiet --bin linux
if [ "$(uname -s)" = Darwin ]; then
  run_quiet codesign -f -s - --entitlements entitlements.plist target/release/linux
fi
if [ "${1:-}" = case ]; then
  shift
  target/release/linux case "$@"
elif [ "${1:-}" = worlds ]; then
  shift
  target/release/linux worlds "$@"
else
  GLIMPSE_GUEST_INIT_HASH="$(guest_init_hash)" target/release/linux boot "$KERNEL" target/initrd.cpio "$@"
fi
