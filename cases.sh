set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
B=target/release/linux
expect() {
  want=$1; shift
  glimpse_init_tmp
  err_file="$GLIMPSE_TMPDIR/cases.err"
  set +e
  out=$("$B" case run "$@" --no-cache 2>"$err_file")
  got=$?
  set -e
  printf '%s\n' "$out" | grep -E "^(case|PASS|FAIL|verdict|invalid|  )" | cut -c1-160 || true
  if [ "$got" -ne "$want" ]; then
    printf 'FAIL: expected exit %d, got %d for: %s case run %s --no-cache\n' "$want" "$got" "$B" "$*" >&2
    if [ -s "$err_file" ]; then
      cat "$err_file" >&2
    fi
    exit 1
  fi
  rm -f "$err_file"
}
echo "== invalid case is rejected before it runs (exit 2)"
expect 2 cases/typo.json
echo "== buggy checkout fails (exit 1)"
expect 1 cases/pay-double-click.json
echo "== fixed checkout passes (exit 0)"
expect 0 cases/pay-double-click-fixed.json
echo "== mutants as case files"
sh mutate-cases.sh
