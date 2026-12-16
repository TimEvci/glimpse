set -eu
set -o pipefail
cd "$(dirname "$0")"
[ -d ../downloads/alpine/rootfs/usr/lib/chromium ] || sh rootfs.sh
export ROOTFS=../downloads/alpine/rootfs
echo "== cold boot, real clock"
sh boot.sh real browser 2>/dev/null | grep -E "glimpse-init: browser|^boot|^  |FAIL"
echo "== cold boot, clock jump, snapshot at ready"
sh boot.sh jump --snapshot target/snap-browser browser 2>/dev/null | grep -E "glimpse-init: browser|^boot|^  |snapshot|FAIL"
echo "== worlds from snapshot"
export GLIMPSE_READY_LIMIT_MS=20
target/release/linux worlds target/snap-browser jump 5 browser 2>/dev/null | grep -E "^worlds|^  |FAIL"
target/release/linux worlds target/snap-browser real 2 browser 2>/dev/null | grep -E "^worlds|^  |FAIL"
echo "== warm snapshot: browser started and page loaded"
sh boot.sh jump --snapshot target/snap-warm --after 1 launch run 2>/dev/null | grep -E "glimpse-init: browser|^boot|^  |snapshot|FAIL"
echo "== 100 warm worlds: verdict and screenshot consistency"
GLIMPSE_READY_LIMIT_MS=50 target/release/linux worlds target/snap-warm jump 100 run 2>/dev/null | grep -vE "^  "
target/release/linux worlds target/snap-warm real 2 run 2>/dev/null | grep -E "^worlds|^  |FAIL"
echo "== mutation run"
sh mutate.sh 2>&1 | grep -E "^==|SURVIVED|mutation score|^clean"
echo "== cases"
sh cases.sh
