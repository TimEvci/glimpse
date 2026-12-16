set -eu
set -o pipefail
cd "$(dirname "$0")"
B=target/release/linux
mkdir -p target/cases
make_case() { sed "s/MUTANT/$1/g; s/GOLDEN/$2/" cases/journey.template.json > "target/cases/journey-$1.json"; }
make_case clean "?"
golden=$($B case run target/cases/journey-clean.json --no-cache 2>/dev/null | sed -n 's/.*frame final recorded: main=\([0-9a-f]*\).*/\1/p')
[ -n "$golden" ] || { echo "could not record the golden frame"; exit 1; }
echo "golden final frame: $golden"
make_case clean "$golden"
$B case run target/cases/journey-clean.json --no-cache 2>/dev/null | grep -E "^(PASS|FAIL|verdict)"
killed=0
total=0
for m in late_animation slow_timer slow_transition wrong_scale shifted_bar dead_button; do
  total=$((total + 1))
  make_case "$m" "$golden"
  if out=$($B case run "target/cases/journey-$m.json" --no-cache 2>/dev/null); then
    echo "SURVIVED: $m"
  else
    killed=$((killed + 1))
    echo "killed $m: $(echo "$out" | grep -E '^FAIL' | cut -c1-60 | tr '\n' ';')"
  fi
done
echo "mutation score: $killed of $total killed"
[ "$killed" -eq "$total" ]
