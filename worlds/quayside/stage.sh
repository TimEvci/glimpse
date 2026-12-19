set -eu
cd "$(dirname "$0")/../.."
S="$(cd .. && pwd)"
APP="${QUAYSIDE_APP:-$(pwd)/worlds/quayside/app}"
STAGE="${STAGE:-target/quayside-stage}"
PG=/usr/libexec/postgresql18
if [ "${1:-}" = build ]; then
  (cd "$APP" && NEXT_TELEMETRY_DISABLED=1 NEXT_OUTPUT=standalone NEXT_DIST_DIR=.sandbox/glimpse-next pnpm exec next build > /dev/null)
fi
mkdir -p "$STAGE"
node worlds/quayside/bundle.mjs "$APP" "$STAGE"
cp "$APP"/prisma/migrations/*/migration.sql "$STAGE/migration.sql"
(cd "$APP" && NODE_OPTIONS= pnpm exec tsx -e 'import { profileConfig } from "./scripts/profiles"; const e = profileConfig("dev").env; delete e.XDG_CACHE_HOME; e.NODE_OPTIONS = "--require /qs/no-network.cjs"; for (const [k, v] of Object.entries(e)) console.log(`${k}=${v}`)') > "$STAGE/app.env"
cp "$APP/scripts/no-network.cjs" "$STAGE/no-network.cjs"
cat > "$STAGE/world-svc.txt" <<EOT
clock 1796115600
loopback
user 70
exec initdb / $PG/initdb -D /tmp/pg -U quayside --auth=trust --encoding=UTF8 --locale=C -N
run pg / $PG/postgres -D /tmp/pg -p 54329 -k /tmp -c listen_addresses=127.0.0.1 -c fsync=off -c synchronous_commit=off -c full_page_writes=off
wait-port 54329
exec createdb / $PG/createdb -h 127.0.0.1 -p 54329 -U quayside quayside
exec migrate / $PG/psql -h 127.0.0.1 -p 54329 -U quayside -d quayside -v ON_ERROR_STOP=1 -q -f /qs/migration.sql
user 0
envfile /qs/app.env
env NODE_ENV=production
env HOSTNAME=127.0.0.1
exec seed /qs /usr/bin/node /qs/seed.mjs
run fakepay /qs /usr/bin/node /qs/fakepay.mjs
run mail /qs /usr/bin/node /qs/mail.mjs
wait-port 4010
wait-port 1080
run worker /qs /usr/bin/node /qs/worker.mjs
EOT
cat > "$STAGE/world-app.txt" <<EOT
envfile /qs/app.env
env NODE_ENV=production
env HOSTNAME=127.0.0.1
run app /app /usr/bin/node server.js
wait-http http://127.0.0.1:3100/login
EOT
ls "$STAGE"
