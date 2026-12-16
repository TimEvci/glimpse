set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
preflight_build
KERNEL="${KERNEL:-../downloads/debian-kernel/linux}"
if [ "${1:-}" != case ] && [ "${1:-}" != worlds ]; then
  require_kernel "$KERNEL"
fi
(cd guest-init && "$CARGO" build --release --quiet)
mkdir -p target
ROOTFS="${ROOTFS:-}"
if [ -n "$ROOTFS" ]; then
  python3 -I tools/mkinitrd.py guest-init/target/aarch64-unknown-linux-musl/release/guest-init target/initrd.cpio --rootfs "$ROOTFS" --file journey.html=guest/journey.html --file pay.html=guest/pay.html
else
  python3 -I tools/mkinitrd.py guest-init/target/aarch64-unknown-linux-musl/release/guest-init target/initrd.cpio
fi
"$CARGO" build --release --quiet --bin linux
run_quiet codesign -f -s - --entitlements entitlements.plist target/release/linux
if [ "${1:-}" = case ]; then
  shift
  target/release/linux case "$@"
elif [ "${1:-}" = worlds ]; then
  shift
  target/release/linux worlds "$@"
else
  target/release/linux boot "$KERNEL" target/initrd.cpio "$@"
fi
