set -eu
set -o pipefail
cd "$(dirname "$0")"
B=target/release/linux
expect() {
  want=$1; shift
  set +e
  out=$("$B" case run "$@" --no-cache 2>/dev/null)
  got=$?
  set -e
  echo "$out" | grep -E "^(case|PASS|FAIL|verdict|invalid|  )" | cut -c1-160
  [ "$got" -eq "$want" ] || { echo "expected exit $want, got $got for $*"; exit 1; }
}
echo "== invalid case is rejected before it runs (exit 2)"
expect 2 cases/typo.json
echo "== buggy checkout fails (exit 1)"
expect 1 cases/pay-double-click.json
echo "== fixed checkout passes (exit 0)"
expect 0 cases/pay-double-click-fixed.json
echo "== mutants as case files"
sh mutate-cases.sh
