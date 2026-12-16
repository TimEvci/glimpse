set -eu
cd "$(dirname "$0")"
TC="$(cd .. && pwd)/.toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
KERNEL="${KERNEL:-../downloads/debian-kernel/linux}"
(cd guest-init && "$CARGO_HOME/bin/cargo" build --release --quiet)
mkdir -p target
ROOTFS="${ROOTFS:-}"
if [ -n "$ROOTFS" ]; then
  python3 -I tools/mkinitrd.py guest-init/target/aarch64-unknown-linux-musl/release/guest-init target/initrd.cpio --rootfs "$ROOTFS" --file journey.html=guest/journey.html --file pay.html=guest/pay.html
else
  python3 -I tools/mkinitrd.py guest-init/target/aarch64-unknown-linux-musl/release/guest-init target/initrd.cpio
fi
"$CARGO_HOME/bin/cargo" build --release --quiet --bin linux
codesign -f -s - --entitlements entitlements.plist target/release/linux 2>/dev/null
if [ "${1:-}" = case ]; then
  shift
  target/release/linux case "$@"
elif [ "${1:-}" = worlds ]; then
  shift
  target/release/linux worlds "$@"
else
  target/release/linux boot "$KERNEL" target/initrd.cpio "$@"
fi
