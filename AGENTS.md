# glimpse-proto

Prototype on a local branch. Never push.

Check command: `sh check.sh`. It exits non-zero when a clock-jump or snapshot claim fails.

Kernel: Debian 6.12.117+deb13-arm64 netboot `linux` Image, sha256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`, from deb.debian.org stable installer-arm64. `boot.sh` reads it from `../downloads/debian-kernel/linux` or `$KERNEL`.

Browser test: `sh browser.sh`. It builds an Alpine v3.25 root filesystem with `chromium-headless-shell` 159.0.8154.58-r0 in `../downloads/alpine/rootfs` (`rootfs.sh`), boots it, and runs `guest/journey.html` cold and from snapshot worlds.

Cases: `cases/*.json` are test cases as data: world, seed, typed actions, typed properties. `target/release/linux case run <file>` validates (exit 2), runs (exit 0 pass, 1 fail) and caches by case and world hash. `sh cases.sh` proves the valid, failing and passing paths and the mutants.

Back ends: each hypervisor implements `backend::Backend` in its own file, such as `src/hvf.rs`; the VMM in `src/bin/linux.rs` talks only to the trait.
