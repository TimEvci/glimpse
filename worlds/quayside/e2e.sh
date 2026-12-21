set -eu
cd "$(dirname "$0")/../.."
S="$(cd .. && pwd)"
APP="${QUAYSIDE_APP:-$(pwd)/worlds/quayside/app}"
t() { python3 -c 'import time; print(time.time())'; }
t0=$(t)
(cd "$APP" && NEXT_TELEMETRY_DISABLED=1 NEXT_OUTPUT=standalone NEXT_DIST_DIR=.sandbox/glimpse-next pnpm exec next build > /dev/null)
t1=$(t)
NO_NEXT_BUILD=1 sh worlds/quayside/build.sh code
t2=$(t)
cases_out=$(mktemp "${TMPDIR:-/tmp}/quayside-cases.XXXXXX")
trap 'rm -f "$cases_out"' EXIT
set +e
python3 tools/cases.py "$APP/cases" --jobs "${JOBS:-10}" >"$cases_out"
cases_rc=$?
set -e
grep -v "^pass" "$cases_out" || true
t3=$(t)
python3 -c 'import sys; a=[float(x) for x in sys.argv[1:]]; n=["build","layers (code, server, sign-ins)","28 cases"]; [print(f"{n[i]}: {a[i+1]-a[i]:.2f} s") for i in range(3)]; print(f"total: {a[3]-a[0]:.2f} s")' $t0 $t1 $t2 $t3
exit "$cases_rc"
