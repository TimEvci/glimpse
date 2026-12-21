set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
preflight_build
KERNEL="${KERNEL:-../downloads/debian-kernel/linux}"
require_kernel "$KERNEL"
if grep -rnE "hv_[a-z]|mach_|cntfrq_el0|syndrome" src | grep -v "^src/hvf.rs:" | grep -v "^src/main.rs:"; then
  echo "FAIL: Hypervisor.framework details outside src/hvf.rs"; exit 1
fi
"$CARGO" build --release --quiet
run_filtered -E "test result" -- "$CARGO" test --release --quiet --bin linux
run_quiet codesign -f -s - --entitlements entitlements.plist target/release/glimpse-proto
target/release/glimpse-proto "$@"
run_filtered -E "^ |^boot|snapshot|stopped|FAIL" -- sh boot.sh jump --snapshot target/snap 1 16 16 100 1000 60000 3600000
run_filtered -E "^worlds|stopped|FAIL|note" -- sh boot.sh worlds target/snap jump 20 1 16 16 100 1000 60000 3600000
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
rm -rf target/snap-l1 target/snap-l1-full target/snap-l2 target/tree
cp -R src target/tree && mkdir -p target/tree/sub/deep && echo hi > target/tree/sub/deep/a.txt && ln -s ../gic.rs target/tree/sub/link
GLIMPSE_ALSO_FULL=target/snap-l1-full target/release/linux layer target/snap target/snap-l1 jump "put:$PWD/target/tree /srv/t" "treehash:/srv/t" > target/layer1.log 2>&1
for f in mem.raw world.txt state.bin hashes.bin; do
  cmp -s "target/snap-l1/$f" "target/snap-l1-full/$f" || { echo "FAIL: diff layer $f differs from a full snapshot"; exit 1; }
done
grep -q "treehash /srv/t $(target/release/linux treehash target/tree | cut -d' ' -f2)" target/layer1.log || { echo "FAIL: guest tree differs after put"; exit 1; }
echo changed >> target/tree/json.rs && rm -rf target/tree/sub/deep target/tree/sub/link && echo file > target/tree/sub/link && echo new > target/tree/new.txt
target/release/linux layer target/snap-l1 target/snap-l2 jump "put:$PWD/target/tree /srv/t" "treehash:/srv/t" > target/layer2.log 2>&1
grep -q "^put /srv/t: 3 of .* entries, 2 deleted" target/layer2.log || { echo "FAIL: delta put did not send only the changes"; grep "^put" target/layer2.log; exit 1; }
grep -q "treehash /srv/t $(target/release/linux treehash target/tree | cut -d' ' -f2)" target/layer2.log || { echo "FAIL: guest tree differs after delta put"; exit 1; }
grep -E "^put|^snapshot: (diff|full)" target/layer1.log target/layer2.log | sed 's/^target\///'
echo "layers: diff snapshot equals full snapshot; put and delta put match the host tree"
rm -rf target/snap-l1-full
G=target/gctest
rm -rf "$G" && mkdir -p "$G"
for n in old recent parent pinned snap-browser; do mkdir "$G/$n" && : > "$G/$n/mem.raw" && : > "$G/$n/world.txt"; done
echo target/parent > "$G/recent/parent.txt"
echo pinned > "$G/keep.txt"
for n in old parent pinned snap-browser; do touch -t 202001010000 "$G/$n/world.txt"; done
for i in 1 2 3 4 5; do mkdir "$G/frames-$i" && : > "$G/frames-$i.x.log" && touch -t "20200101000$i" "$G/frames-$i"; done
python3 -I tools/gc.py "$G" --hours 24 --frames 3 > target/gc.log
expect="old frames-1 frames-1.x.log frames-2 frames-2.x.log"
for n in $expect; do [ ! -e "$G/$n" ] || { echo "FAIL: gc kept $n"; exit 1; }; done
for n in recent parent pinned snap-browser frames-3 frames-4 frames-5 frames-5.x.log; do [ -e "$G/$n" ] || { echo "FAIL: gc deleted $n"; exit 1; }; done
tail -1 target/gc.log
rm -rf "$G"
echo "gc: deletes unused snapshots and old screenshot runs, keeps recent, pinned, protected and parent snapshots"
set +e
out=$(GLIMPSE_MIN_FREE_GB=1000000 target/release/linux layer target/snap target/snap-full jump 1 2>&1)
code=$?
set -e
[ "$code" -eq 3 ] && echo "$out" | grep -q "refusing to write" && [ ! -e target/snap-full ] || { echo "FAIL: snapshot did not refuse a nearly full disk"; exit 1; }
echo "snapshot refuses to write when the disk is nearly full"
CDP_SNAP="${GLIMPSE_CDP_SNAPSHOT:-}"
if [ -z "$CDP_SNAP" ]; then
  WANT_GUEST_INIT="guest-init:$(guest_init_hash)"
  for d in target/qs-anon-pr* target/qs-anon; do
    if [ -f "$d/world.txt" ] && grep -qx "$WANT_GUEST_INIT" "$d/world.txt"; then
      CDP_SNAP="$d"
      break
    fi
  done
fi
if [ -n "$CDP_SNAP" ] && [ -f "$CDP_SNAP/world.txt" ]; then
  python3 -I tools/cdp_check.py "$CDP_SNAP"
else
  echo "cdp_check: skipped (no warm Quayside snapshot matching current guest-init)"
fi

