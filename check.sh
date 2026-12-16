set -eu
set -o pipefail
cd "$(dirname "$0")"
TC="$(cd .. && pwd)/.toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
"$CARGO_HOME/bin/cargo" build --release --quiet
"$CARGO_HOME/bin/cargo" test --release --quiet --bin linux 2>&1 | grep -E "test result"
codesign -f -s - --entitlements entitlements.plist target/release/glimpse-proto 2>/dev/null
target/release/glimpse-proto "$@"
sh boot.sh jump --snapshot target/snap 1 16 16 100 1000 60000 3600000 2>/dev/null | grep -E "^ |^boot|snapshot|stopped|FAIL"
sh boot.sh worlds target/snap jump 20 1 16 16 100 1000 60000 3600000 2>/dev/null | grep -E "^worlds|stopped|FAIL|note"
