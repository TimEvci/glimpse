set -eu
cd "$(dirname "$0")"
TC="$(cd .. && pwd)/.toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
"$CARGO_HOME/bin/cargo" build --release --quiet
codesign -f -s - --entitlements entitlements.plist target/release/glimpse-proto 2>/dev/null
target/release/glimpse-proto "$@"
