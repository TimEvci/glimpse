set -eu
set -o pipefail
cd "$(dirname "$0")"
TC="$(cd .. && pwd)/.toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
"$CARGO_HOME/bin/cargo" build --release --quiet
codesign -f -s - --entitlements entitlements.plist target/release/glimpse-proto 2>/dev/null
target/release/glimpse-proto "$@"
sh boot.sh jump 1000 1 16 16 100 1000 60000 3600000 | grep -E "glimpse-init|clock=|stopped|FAIL"
