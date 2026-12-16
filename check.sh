set -eu
set -o pipefail
cd "$(dirname "$0")"
TC="$(cd .. && pwd)/.toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
if grep -rnE "hv_[a-z]|mach_|cntfrq_el0|syndrome" src | grep -v "^src/hvf.rs:" | grep -v "^src/main.rs:"; then
  echo "FAIL: Hypervisor.framework details outside src/hvf.rs"; exit 1
fi
"$CARGO_HOME/bin/cargo" build --release --quiet
"$CARGO_HOME/bin/cargo" test --release --quiet --bin linux 2>&1 | grep -E "test result"
codesign -f -s - --entitlements entitlements.plist target/release/glimpse-proto 2>/dev/null
target/release/glimpse-proto "$@"
sh boot.sh jump --snapshot target/snap 1 16 16 100 1000 60000 3600000 2>/dev/null | grep -E "^ |^boot|snapshot|stopped|FAIL"
sh boot.sh worlds target/snap jump 20 1 16 16 100 1000 60000 3600000 2>/dev/null | grep -E "^worlds|stopped|FAIL|note"
rm -rf target/snap-other && cp -R target/snap target/snap-other && echo kvm-arm64 > target/snap-other/backend.txt
set +e
out=$(target/release/linux worlds target/snap-other jump 1 1 2>&1)
code=$?
set -e
echo "$out" | grep "made by back end" || true
[ "$code" -eq 2 ] && echo "$out" | grep -q "made by back end" || { echo "FAIL: a snapshot from another back end was not refused"; exit 1; }
sed 's|target/snap-warm|target/snap-other|' cases/pay-double-click.json > target/case-other.json
set +e
out=$(target/release/linux case run target/case-other.json 2>&1)
code=$?
set -e
[ "$code" -eq 2 ] && echo "$out" | grep -q "made by back end" || { echo "FAIL: case run did not refuse a snapshot from another back end"; exit 1; }
echo "case run refuses a snapshot from another back end"
rm -rf target/snap-other target/case-other.json
