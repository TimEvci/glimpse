if (set -o pipefail) 2>/dev/null; then
  set -o pipefail
fi

GLIMPSE_TMPDIR=""

glimpse_cleanup_tmp() {
  if [ -n "${GLIMPSE_TMPDIR:-}" ] && [ -d "$GLIMPSE_TMPDIR" ]; then
    rm -rf "$GLIMPSE_TMPDIR"
  fi
}

glimpse_init_tmp() {
  if [ -z "${GLIMPSE_TMPDIR:-}" ]; then
    GLIMPSE_TMPDIR=$(mktemp -d "${TMPDIR:-/tmp}/glimpse.XXXXXX")
    trap glimpse_cleanup_tmp EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
  fi
}

resolve_cargo() {
  TC="$(cd .. && pwd)/.toolchain"
  if [ -n "${CARGO:-}" ]; then
    if ! command -v "$CARGO" >/dev/null 2>&1; then
      printf 'FAIL: CARGO=%s is not executable or not found on PATH.\n' "$CARGO" >&2
      printf 'Set CARGO to a valid cargo binary or unset it to auto-detect.\n' >&2
      exit 1
    fi
  elif [ -x "$TC/cargo/bin/cargo" ]; then
    export RUSTUP_HOME="${RUSTUP_HOME:-$TC/rustup}"
    export CARGO_HOME="${CARGO_HOME:-$TC/cargo}"
    CARGO="$TC/cargo/bin/cargo"
  elif command -v cargo >/dev/null 2>&1; then
    CARGO=$(command -v cargo)
  else
    printf 'FAIL: cargo not found.\n' >&2
    printf 'Checked: $CARGO, %s/cargo/bin/cargo, and cargo on PATH.\n' "$TC" >&2
    printf 'Install Rust (https://rustup.rs) or set CARGO=/path/to/cargo.\n' >&2
    exit 1
  fi
  export CARGO
}

require_cmd() {
  cmd=$1
  hint=${2:-}
  if ! command -v "$cmd" >/dev/null 2>&1; then
    printf 'FAIL: required command not found: %s\n' "$cmd" >&2
    if [ -n "$hint" ]; then
      printf '%s\n' "$hint" >&2
    fi
    exit 1
  fi
}

require_rust_target() {
  target=$1
  cargo_dir=$(dirname "$CARGO")

  rustup_bin=""
  if [ -x "$cargo_dir/rustup" ]; then
    rustup_bin="$cargo_dir/rustup"
  elif command -v rustup >/dev/null 2>&1; then
    rustup_bin=$(command -v rustup)
  fi

  if [ -n "$rustup_bin" ]; then
    if "$rustup_bin" target list --installed 2>/dev/null | grep -qx "$target"; then
      return 0
    fi
  fi

  rustc_bin=""
  if [ -x "$cargo_dir/rustc" ]; then
    rustc_bin="$cargo_dir/rustc"
  elif command -v rustc >/dev/null 2>&1; then
    rustc_bin=$(command -v rustc)
  fi

  if [ -n "$rustc_bin" ]; then
    sysroot=$("$rustc_bin" --print sysroot 2>/dev/null || true)
    if [ -n "$sysroot" ] && [ -d "$sysroot/lib/rustlib/$target" ]; then
      return 0
    fi
  fi

  printf 'FAIL: Rust target %s is not installed (required by guest-init/.cargo/config.toml).\n' "$target" >&2
  printf 'Install it with:\n' >&2
  printf '  rustup target add %s\n' "$target" >&2
  exit 1
}

glimpse_arch() {
  case "${GLIMPSE_ARCH:-$(uname -m)}" in
    arm64 | aarch64) printf 'aarch64\n' ;;
    x86_64 | amd64) printf 'x86_64\n' ;;
    *)
      printf 'FAIL: unsupported architecture: %s\n' "${GLIMPSE_ARCH:-$(uname -m)}" >&2
      exit 1
      ;;
  esac
}

glimpse_musl_target() {
  printf '%s-unknown-linux-musl\n' "$(glimpse_arch)"
}

guest_init_hash() {
  python3 -I -c 'import hashlib, pathlib; h = hashlib.sha256(); [h.update(p.name.encode() + b"\0" + p.read_bytes()) for p in sorted(pathlib.Path("guest-init/src").iterdir()) if p.is_file()]; print("sha256:" + h.hexdigest())'
}

require_kernel() {
  kernel_path=$1
  if [ ! -f "$kernel_path" ] || [ ! -r "$kernel_path" ]; then
    if [ "$(glimpse_arch)" = x86_64 ]; then
      printf 'FAIL: Debian amd64 kernel image not found: %s\n' "$kernel_path" >&2
      printf 'Set KERNEL=/path/to/linux or download the Debian amd64 netboot linux image:\n' >&2
      printf '  mkdir -p "$(dirname "%s")"\n' "$kernel_path" >&2
      printf '  curl -fsSL -o "%s" https://deb.debian.org/debian/dists/stable/main/installer-amd64/current/images/netboot/debian-installer/amd64/linux\n' "$kernel_path" >&2
    else
      printf 'FAIL: Debian arm64 kernel image not found: %s\n' "$kernel_path" >&2
      printf 'Set KERNEL=/path/to/linux or download Debian 6.12.117+deb13-arm64 netboot linux Image:\n' >&2
      printf '  mkdir -p "$(dirname "%s")"\n' "$kernel_path" >&2
      printf '  curl -fsSL -o "%s" https://deb.debian.org/debian/dists/stable/main/installer-arm64/current/images/netboot/debian-installer/arm64/linux\n' "$kernel_path" >&2
      printf 'Expected sha256: 0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65\n' >&2
    fi
    exit 1
  fi
}

preflight_build() {
  resolve_cargo
  require_cmd python3 "Install Python 3 to build the initrd and Alpine root filesystem."
  if [ "$(uname -s)" = Darwin ]; then
    require_cmd codesign "codesign is required on macOS to sign Hypervisor.framework binaries."
  fi
  require_rust_target "$(glimpse_musl_target)"
}

run_quiet() {
  glimpse_init_tmp
  err_file="$GLIMPSE_TMPDIR/quiet.err"
  set +e
  "$@" 2>"$err_file"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    printf 'FAIL: command failed (exit %d): %s\n' "$rc" "$*" >&2
    if [ -s "$err_file" ]; then
      cat "$err_file" >&2
    fi
    return "$rc"
  fi
  rm -f "$err_file"
  return 0
}

_run_filtered_impl() {
  allow_empty=$1
  grep_flags=$2
  pattern=$3
  shift 3
  if [ "${1:-}" = "--" ]; then
    shift
  fi
  glimpse_init_tmp
  out_file="$GLIMPSE_TMPDIR/filtered.out"
  err_file="$GLIMPSE_TMPDIR/filtered.err"
  set +e
  "$@" >"$out_file" 2>"$err_file"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    grep "$grep_flags" -- "$pattern" "$out_file" || true
    printf 'FAIL: command failed (exit %d): %s\n' "$rc" "$*" >&2
    if [ -s "$err_file" ]; then
      cat "$err_file" >&2
    fi
    rm -f "$out_file" "$err_file"
    return "$rc"
  fi
  set +e
  grep "$grep_flags" -- "$pattern" "$out_file"
  grep_rc=$?
  set -e
  rm -f "$out_file" "$err_file"
  if [ "$allow_empty" -eq 1 ] && [ "$grep_rc" -eq 1 ]; then
    return 0
  fi
  return "$grep_rc"
}

run_filtered() {
  _run_filtered_impl 0 "$@"
}

run_filtered_maybe() {
  _run_filtered_impl 1 "$@"
}
