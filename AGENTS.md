# glimpse

Prototype of a deterministic VMM for fast agent verification of web apps.

Check command: `sh check.sh`. It exits non-zero when a clock-jump or snapshot claim fails.

Pre-commit hook: run `git config core.hooksPath .githooks` to activate `.githooks/pre-commit`. It runs fast, portable static checks—the `src/hvf.rs` boundary grep check on every commit and `cargo fmt --check` when `.rs` files are staged—without macOS `codesign` or VM boot steps. Run `sh check.sh` on macOS for full check parity.

PR CI (`.github/workflows/ci.yml`): runs on every pull request and default-branch push. Matching local commands:
- Hypervisor.framework boundary check: `if grep -rnE "hv_[a-z]|mach_|cntfrq_el0|syndrome" src | grep -v "^src/hvf.rs:" | grep -v "^src/main.rs:"; then exit 1; fi`
- Root crate (macOS): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --bin linux`
- Linux crates (`probes/kvm` and `guest-init`, with `rustup target add aarch64-unknown-linux-musl` for `guest-init`): `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo build --release` in each directory.

Kernel: Debian 6.12.117+deb13-arm64 netboot `linux` Image, sha256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`, from deb.debian.org stable installer-arm64. `boot.sh` reads it from `../downloads/debian-kernel/linux` or `$KERNEL`.

Browser test: `sh browser.sh`. It builds an Alpine v3.25 root filesystem with `chromium-headless-shell` 159.0.8154.58-r0 in `../downloads/alpine/rootfs` (`rootfs.sh`), boots it, and runs `guest/journey.html` cold and from snapshot worlds.

Cases: `cases/*.json` are test cases as data: world, seed, typed actions, typed properties. `target/release/linux case run <file>` validates (exit 2), runs (exit 0 pass, 1 fail) and caches by case and world hash. `sh cases.sh` proves the valid, failing and passing paths and the mutants.

Back ends: each hypervisor implements `backend::Backend` in its own file, such as `src/hvf.rs`; the VMM in `src/bin/linux.rs` talks only to the trait.

KVM probe: `probes/kvm` answers whether a Linux KVM back end can keep the clock jump and our userspace GIC. CI runs it on GitHub runners (`.github/workflows/kvm-probe.yml`); results are in the job logs as `probe:` lines.

## Critical paths

Deploys: nothing. This repo has no production.
