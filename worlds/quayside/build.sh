set -eu
cd "$(dirname "$0")/../.."
S="$(cd .. && pwd)"
CASES="${CASES:-$(pwd)/worlds/quayside/app/cases}"
L=worlds/quayside/layers.sh
if [ "$(uname -s)" = Darwin ]; then
  codesign -d --entitlements - target/release/linux 2>/dev/null | grep -q hypervisor || codesign -f -s - --entitlements entitlements.plist target/release/linux 2>/dev/null
fi
from="${1:-base}"
step() { name="$1"; shift; SKIP_GC=1 sh "$L" "$@" > "target/build-$name.log" 2>&1 || { tail -20 "target/build-$name.log"; exit 1; }
  if grep -q "^FAIL" "target/build-$name.log"; then grep "FAIL\|error" "target/build-$name.log" | head; exit 1; fi
  echo "$name: $(grep -h 'layer total\|^boot' "target/build-$name.log" | tail -1)"; }
w="${QUAYSIDE_SUFFIX:+-$QUAYSIDE_SUFFIX}"
x="${QUAYSIDE_BUGS:+-$QUAYSIDE_BUGS}$w"
export CPIO="target/quayside$w.cpio"
order="base svc code app"
from="$(echo "$order" | sed "s/.*\($from\)/\1/")"
fresh_svc=
for layer in $from; do
  case "$layer" in
    base) sh worlds/quayside/stage.sh > /dev/null; sh "$L" initrd > /dev/null; step base base "target/qs-base$w" ;;
    svc) step svc svc "target/qs-base$w" "target/qs-svc$w"; fresh_svc=1 ;;
    code) [ -n "${NO_NEXT_BUILD:-}" ] || (cd "$(pwd)/worlds/quayside/app" && NEXT_TELEMETRY_DISABLED=1 NEXT_OUTPUT=standalone NEXT_DIST_DIR=.sandbox/glimpse-next pnpm exec next build > /dev/null)
      if [ -z "$fresh_svc" ] && [ -f "target/qs-code$w/files.tsv" ]; then
        rm -rf "target/qs-code$w.prev"
        mv "target/qs-code$w" "target/qs-code$w.prev"
        if ! (step code code "target/qs-code$w.prev" "target/qs-code$w"); then
          rm -rf "target/qs-code$w"
          mv "target/qs-code$w.prev" "target/qs-code$w"
          exit 1
        fi
        printf '%s\n' "target/qs-svc$w" > "target/qs-code$w/parent.txt"
        rm -rf "target/qs-code$w.prev"
      else
        step code code "target/qs-svc$w" "target/qs-code$w"
      fi ;;
    app)
      step "anon$x" app "target/qs-code$w" "target/qs-anon$x"
      step "admin$x" user "target/qs-anon$x" "target/qs-admin$x" "$CASES/setup/sign-in-admin.json" &
      a=$!
      step "member$x" user "target/qs-anon$x" "target/qs-member$x" "$CASES/setup/sign-in-member.json" &
      m=$!
      wait $a
      wait $m ;;
  esac
done
python3 -I tools/gc.py target --keep "target/qs-code$w" --keep "target/qs-anon$x" --keep "target/qs-admin$x" --keep "target/qs-member$x"
