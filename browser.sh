set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
preflight_build
KERNEL="${KERNEL:-../downloads/debian-kernel/linux}"
require_kernel "$KERNEL"
ALPINE_DIR="${ALPINE_DIR:-../downloads/alpine}"
ROOTFS="${ROOTFS:-$ALPINE_DIR/rootfs}"
export ALPINE_DIR ROOTFS
[ -d "$ROOTFS/usr/lib/chromium" ] || sh rootfs.sh
echo "== cold boot, real clock"
run_filtered -E "glimpse-init: browser|^boot|^  |FAIL" -- sh boot.sh real browser
echo "== cold boot, clock jump, snapshot at ready"
run_filtered -E "glimpse-init: browser|^boot|^  |snapshot|FAIL" -- sh boot.sh jump --snapshot target/snap-browser browser
echo "== worlds from snapshot"
export GLIMPSE_READY_LIMIT_MS=20
run_filtered -E "^worlds|^  |FAIL" -- target/release/linux worlds target/snap-browser jump 5 browser
run_filtered -E "^worlds|^  |FAIL" -- target/release/linux worlds target/snap-browser real 2 browser
echo "== warm snapshot: browser started and page loaded"
run_filtered -E "glimpse-init: browser|^boot|^  |snapshot|FAIL" -- sh boot.sh jump --snapshot target/snap-warm --after 1 launch run
echo "== 100 warm worlds: verdict and screenshot consistency"
run_filtered -vE "^  " -- env GLIMPSE_READY_LIMIT_MS=50 target/release/linux worlds target/snap-warm jump 100 run
run_filtered -E "^worlds|^  |FAIL" -- target/release/linux worlds target/snap-warm real 2 run
echo "== mutation run"
run_filtered -E "^==|SURVIVED|mutation score|^clean" -- sh mutate.sh
echo "== cases"
sh cases.sh
