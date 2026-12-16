set -eu
set -o pipefail
cd "$(dirname "$0")"
export GLIMPSE_READY_LIMIT_MS=50
B=target/release/linux
S=target/snap-warm
echo "== clean run, save baseline"
$B worlds $S jump 5 --save-baseline target/baseline.tsv run 2>/dev/null | grep -E "^worlds|baseline|FAIL|VERDICT|shot" 
echo "== clean run against baseline"
if $B worlds $S jump 5 --baseline target/baseline.tsv run 2>/dev/null | grep -E "baseline|FAIL"; then :; fi
$B worlds $S jump 5 --baseline target/baseline.tsv run >/dev/null 2>&1 || { echo "clean run failed against its own baseline"; exit 1; }
killed=0
total=0
for m in late_animation slow_timer slow_transition wrong_scale shifted_bar dead_button; do
  total=$((total + 1))
  echo "== mutant $m"
  if out=$($B worlds $S jump 3 --baseline target/baseline.tsv run:$m 2>/dev/null); then
    echo "SURVIVED: $m"
  else
    killed=$((killed + 1))
    echo "$out" | grep -E "^FAIL" | sort | uniq -c | sed 's/^ */  /' || true
    if echo "$out" | grep -qE "^FAIL: browser VERDICT differs between worlds"; then
      echo "verdict differs between worlds of mutant $m"
      exit 1
    fi
    echo "$out" | grep -E "^browser (VERDICT|DETAIL)" | sed 's/^/  /' || true
  fi
done
echo "mutation score: $killed of $total killed"
[ "$killed" -eq "$total" ]
