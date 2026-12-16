set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
export GLIMPSE_READY_LIMIT_MS=50
B=target/release/linux
S=target/snap-warm
echo "== clean run, save baseline"
run_filtered -E "^worlds|baseline|FAIL|VERDICT|shot" -- "$B" worlds "$S" jump 5 --save-baseline target/baseline.tsv run
echo "== clean run against baseline"
if ! run_filtered_maybe -E "baseline|FAIL" -- "$B" worlds "$S" jump 5 --baseline target/baseline.tsv run; then
  echo "clean run failed against its own baseline" >&2
  exit 1
fi
killed=0
total=0
for m in late_animation slow_timer slow_transition wrong_scale shifted_bar dead_button; do
  total=$((total + 1))
  echo "== mutant $m"
  glimpse_init_tmp
  err_file="$GLIMPSE_TMPDIR/mutate-$m.err"
  set +e
  out=$("$B" worlds "$S" jump 3 --baseline target/baseline.tsv "run:$m" 2>"$err_file")
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "SURVIVED: $m"
  elif [ "$rc" -eq 1 ] && printf '%s\n' "$out" | grep -qE "^FAIL"; then
    killed=$((killed + 1))
    printf '%s\n' "$out" | grep -E "^FAIL" | sort | uniq -c | sed 's/^ */  /' || true
    if printf '%s\n' "$out" | grep -qE "^FAIL: browser VERDICT differs between worlds"; then
      echo "verdict differs between worlds of mutant $m"
      exit 1
    fi
    printf '%s\n' "$out" | grep -E "^browser (VERDICT|DETAIL)" | sed 's/^/  /' || true
  else
    printf 'FAIL: unexpected crash on mutant %s (exit %d): %s worlds %s jump 3 --baseline target/baseline.tsv run:%s\n' "$m" "$rc" "$B" "$S" "$m" >&2
    if [ -s "$err_file" ]; then
      cat "$err_file" >&2
    fi
    if [ -n "$out" ]; then
      printf '%s\n' "$out" >&2
    fi
    exit "$rc"
  fi
  rm -f "$err_file"
done
echo "mutation score: $killed of $total killed"
[ "$killed" -eq "$total" ]
