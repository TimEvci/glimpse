# glimpse

Prototype of a deterministic VMM for fast agent verification of web apps.

Design rule: agents verify like humans, in real time, on one timeline, through pixels; Glimpse must not. A port of a human-style test suite settles instead of polling, shares start prefixes through the world trie, and checks structured state (database, ledgers, outbox), with pixels only where a human or a visual rule needs them. The design and its mechanism table are in `../glimpse-spec.md`; read it before designing a new verification feature.

Check command: `sh check.sh`. It exits non-zero when a clock-jump or snapshot claim fails.

Kernel: Debian 6.12.117+deb13-arm64 netboot `linux` Image, sha256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`, from deb.debian.org stable installer-arm64. `boot.sh` reads it from `../downloads/debian-kernel/linux` or `$KERNEL`.

Browser test: `sh browser.sh`. It builds an Alpine v3.25 root filesystem with `chromium-headless-shell` 159.0.8154.58-r0 in `../downloads/alpine/rootfs` (`rootfs.sh`), boots it, and runs `guest/journey.html` cold and from snapshot worlds.

Cases: `cases/*.json` are test cases as data: world, seed, typed actions, typed properties. `target/release/linux case run <file>` validates (exit 2), runs (exit 0 pass, 1 fail) and caches by case and world hash. `sh cases.sh` proves the valid, failing and passing paths and the mutants.

Back ends: each hypervisor implements `backend::Backend` in its own file, such as `src/hvf.rs`; the VMM in `src/bin/linux.rs` talks only to the trait.

KVM probe: `probes/kvm` answers whether a Linux KVM back end can keep the clock jump and our userspace GIC. CI runs it on GitHub runners (`.github/workflows/kvm-probe.yml`); results are in the job logs as `probe:` lines.

Layers: `linux layer <parent> <child> <jump|real> [cmd ...]` restores a snapshot, runs commands and writes only the changed memory, cloned from the parent's `mem.raw`. `put:<host dir> <guest dir> [skip ...]` copies a file tree into the guest through its page tables and sends only what changed since the snapshot's `files.tsv`. `check.sh` proves a diff layer equals a full snapshot and the guest tree hash equals the host's.

Dev servers: `act:netwatch` then `act:idle <quiet ms> <timeout ms> <expr>` waits until no request is in flight and the expression holds; use it after a `put` to wait for hot reload. `tools/next_fonts.cjs` builds an offline Google Fonts mock for `next dev` in the guest.

Cleanup: `python3 tools/gc.py target` deletes snapshots not used for `GLIMPSE_KEEP_HOURS` (24) and keeps the newest `GLIMPSE_KEEP_FRAMES` (3) screenshot runs. It never deletes `snap`, `snap-browser`, `snap-warm`, names in `target/keep.txt`, or a parent of a kept snapshot. `shots.sh` and `layers.sh` run it at the end. A snapshot write exits 3 when the disk would keep less than `GLIMPSE_MIN_FREE_GB` (2) free.

## Critical paths

Deploys: nothing. This repo has no production.


Quayside world: `worlds/quayside/` runs the Quayside reference app (`../glimpse-refapp`: Next.js, Postgres 18 as uid 70, fakepay, mail catcher, worker, offline guard) and Chromium inside the VM, with the clock at the seed epoch. `build.sh [base|svc|code|app]` rebuilds from that layer down: `base` → `svc` (database, seed, fakes, worker) → `code` (the standalone build) → `qs-anon` (server) → `qs-admin` and `qs-member`, which are the setup cases' sign-ins saved as layers. `QUAYSIDE_BUGS=<bug> build.sh app` writes `-<bug>` worlds with a planted bug. `e2e.sh` times one change from build through all of Quayside's cases. World files take `user <uid>` and `exec` (run and wait) lines.

Web cases: targets name a role, label, text, test id, data attribute or tag, scoped with `in`; there are no CSS selectors. Actions wait until the target is visible, enabled, stable and hit by the click. After each action the guest settles: it samples the page, sleeps 400 ms of guest time, and samples again, until no request waits for its response, the main thread is idle, fonts are loaded, and the DOM did not change. `expect` steps then run once, with no polling; a failed check prints what it saw and saves a full-page frame. Use `advance` for app delays longer than the window. `python3 tools/cases.py <dir> [--worlds <bug>]` runs `linux case trie`: cases are grouped by world into a trie of compiled lines, shared start steps run once, and at each branch the process saves the vCPU, destroys its VM (Hypervisor.framework lets a forked child create a VM only after the parent's VM is gone) and forks one child per branch, at most `--jobs` running at once. Put shared steps first in a case, such as navigate before viewport and media, so cases share prefixes. `worlds/quayside/wrong.py <cases>` proves each check type fails on a wrong expectation. A web case (one with `world.base`) fails when its page requests anything outside loopback. `GLIMPSE_GUEST_LOG=1` shows guest service logs. Moving the whole world's clock costs about 1.1 s of host time per 10 guest minutes on Quayside, mostly idle service timers and the worker's 500 ms poll.
