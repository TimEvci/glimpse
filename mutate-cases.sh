set -eu
cd "$(dirname "$0")"
. ./tools/common.sh
B=target/release/linux
mkdir -p target/cases
make_case() { sed "s/MUTANT/$1/g; s/GOLDEN/$2/" cases/journey.template.json > "target/cases/journey-$1.json"; }
make_case clean "?"
glimpse_init_tmp
err_file="$GLIMPSE_TMPDIR/mutate-cases-golden.err"
set +e
golden_out=$("$B" case run target/cases/journey-clean.json --no-cache 2>"$err_file")
golden_rc=$?
set -e
if [ "$golden_rc" -ne 0 ]; then
  printf 'FAIL: command failed (exit %d): %s case run target/cases/journey-clean.json --no-cache\n' "$golden_rc" "$B" >&2
  if [ -s "$err_file" ]; then
    cat "$err_file" >&2
  fi
  if [ -n "$golden_out" ]; then
    printf '%s\n' "$golden_out" >&2
  fi
  exit "$golden_rc"
fi
golden=$(printf '%s\n' "$golden_out" | sed -n 's/.*frame final recorded: main=\([0-9a-f]*\).*/\1/p')
if [ -z "$golden" ]; then
  echo "FAIL: could not record the golden frame" >&2
  if [ -s "$err_file" ]; then
    cat "$err_file" >&2
  fi
  exit 1
fi
rm -f "$err_file"
echo "golden final frame: $golden"
make_case clean "$golden"
run_filtered -E "^(PASS|FAIL|verdict)" -- "$B" case run target/cases/journey-clean.json --no-cache
killed=0
total=0
for m in late_animation slow_timer slow_transition wrong_scale shifted_bar dead_button; do
  total=$((total + 1))
  make_case "$m" "$golden"
  glimpse_init_tmp
  err_file="$GLIMPSE_TMPDIR/mutate-cases-$m.err"
  set +e
  out=$("$B" case run "target/cases/journey-$m.json" --no-cache 2>"$err_file")
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "SURVIVED: $m"
  elif [ "$rc" -eq 1 ] && printf '%s\n' "$out" | grep -qE "^FAIL"; then
    killed=$((killed + 1))
    echo "killed $m: $(printf '%s\n' "$out" | grep -E '^FAIL' | cut -c1-60 | tr '\n' ';')"
  else
    printf 'FAIL: unexpected crash on mutant %s (exit %d): %s case run target/cases/journey-%s.json --no-cache\n' "$m" "$rc" "$B" "$m" >&2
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
