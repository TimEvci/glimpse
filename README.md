# Glimpse

Glimpse is a prototype deterministic VMM for fast agent verification of web apps on Apple silicon macOS via Hypervisor.framework. Running the same suite on free GitHub CI runners is a goal, and that path does not work yet.

Design rule: agents verify like humans, in real time, on one timeline, through pixels; Glimpse must not. A port of a human-style test suite settles instead of polling, shares start prefixes through the world trie, and checks structured state (database, ledgers, outbox), with pixels only where a human or a visual rule needs them.

## How it works

```mermaid
flowchart TD
  kernelRootfs["Debian kernel + Alpine rootfs"]
  coldBoot["cold boot"]
  qsBase["qs-base"]
  qsSvc["qs-svc"]
  qsCode["qs-code"]
  qsAnon["qs-anon"]
  qsUsers["qs-admin / qs-member"]
  caseTrie["case trie"]
  forkVm["fork"]
  actions["actions"]
  settle["settle"]
  idleJump["WFI idle clock jump"]
  expectOnce["one-shot expect"]
  verdict["verdict"]

  kernelRootfs --> coldBoot --> qsBase --> qsSvc --> qsCode --> qsAnon --> qsUsers --> caseTrie --> forkVm --> actions --> settle --> idleJump --> expectOnce --> verdict
```

### VMM and backend trait

The VMM lives in `src/bin/linux.rs`. Each hypervisor implements `backend::Backend` in its own file. The Mac back end is `src/hvf.rs`. The VMM talks only to the trait. Snapshots record the back end id and refuse a snapshot from another back end.

### Clock jump

The guest clock is virtual. When the guest executes WFI and the virtual timer is armed, Glimpse moves the guest counter to the timer deadline instead of sleeping. `GLIMPSE_CLOCK=real` turns the jump off and sleeps until the deadline. `results.txt` records the clock-jump claims from `check.sh`.

### Snapshot layers and `put`

`linux layer <parent> <child> <jump|real> [cmd ...]` restores a snapshot, runs commands, and writes only the changed memory, cloned from the parent's `mem.raw`. `put:<host dir> <guest dir> [skip ...]` copies a file tree into the guest through its page tables and sends only what changed since the snapshot's `files.tsv`. `check.sh` proves a diff layer equals a full snapshot and that the guest tree hash equals the host's.

### Case files

`cases/*.json` and `worlds/quayside/app/cases/**/*.json` are test cases as data: world, seed, typed actions, typed properties. Targets name a role, label, text, test id, data attribute, or tag, scoped with `in`. CSS selectors are not allowed. `target/release/linux case run <file>` validates (exit 2), runs (exit 0 pass, 1 fail), and caches by case and world hash.

### Settle

After each action the guest settles: it samples the page, sleeps 400 ms of guest time, and samples again, until no request waits for its response, the main thread is idle, fonts are loaded, and the DOM did not change. `GLIMPSE_SETTLE=off` turns settle off.

### Trie

`python3 tools/cases.py <dir>` runs `linux case trie`. Cases are grouped by world into a trie of compiled lines. Shared start steps run once. At each branch the process saves the vCPU, destroys its VM, and forks one child per branch, at most `--jobs` running at once. Hypervisor.framework lets a forked child create a VM only after the parent's VM is gone.

### Offline worlds

A web case (one with `world.base`) fails when its page requests anything outside loopback. Quayside's world files include a `loopback` line. The guest app is started with `NODE_OPTIONS=--require /qs/no-network.cjs`.

## Benchmarks

Quayside lever measurements from `results-levers.md` and `results-levers.tsv`. Host: M2 Pro. Three runs per arm. Wall seconds as min / median / max. All runs passed every case.

| Arm | Switch | 27 cases (no relative-time) | 28 cases |
| --- | --- | --- | --- |
| 0 host Playwright | `pnpm e2e:run`, 1 worker | | 18.82 / 19.03 / 19.85 |
| 1 all on | trie, 10 jobs | 2.97 / 3.04 / 3.74 | 12.86 / 12.94 / 15.38 |
| 2 clock jump off | `GLIMPSE_CLOCK=real` | 8.84 / 8.93 / 8.93 | relative-time needs 2 h real time |
| 3 parallel copies off | `--jobs 1` | 16.28 / 17.25 / 19.04 | 26.40 / 27.44 / 27.87 |
| 4 settle off | `GLIMPSE_SETTLE=off`, `-poll` worlds; checks poll up to 10 s, Playwright-style | 3.13 / 3.27 / 3.47 | 12.71 / 13.52 / 14.91 |
| 5 trie off | `--runner process`, one `case run` per case, 10 jobs | 4.12 / 4.63 / 4.78 | 12.42 / 12.46 / 13.88 |
| 6 Playwright in the VM | not finished: guest time ran at about host speed during the Playwright run | | |

Headline numbers from that table: 12.94 s median for all 28 cases, 19.03 s median for host Playwright, 3.04 s median without `relative-time`, 8.93 s median with the clock jump off.

Other recorded results:

- `results-browser.txt`: 100 warm browser worlds, verdict pass in 100 of 100, identical screenshot hashes; mutation score 6 of 6 killed.
- `results.txt`: snapshot restore median 0.346 ms over 20 worlds.

`worlds/quayside/app/docs/baseline.md` records the Quayside Playwright suite on 2026-12-16 at 17.10 s, 18.10 s, and 18.59 s (`pnpm e2e:run`, 3 runs, M2 Pro). `results-levers.md` records the same Playwright command later at 18.82 / 19.03 / 19.85 s. The two files are separate measurement sessions.

## Requirements

- Apple silicon Mac with Hypervisor.framework
- macOS `codesign`
- Python 3
- Rust edition 2024, which requires Rust 1.85 or later
- the `aarch64-unknown-linux-musl` Rust target (`rustup target add aarch64-unknown-linux-musl`)
- Debian 6.12.117+deb13-arm64 netboot `linux` Image, sha256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`
- for Quayside: Node.js and pnpm (`worlds/quayside/app/package.json` names `pnpm@10.22.0`)

`tools/common.sh` resolves `cargo` from `$CARGO`, then `../.toolchain/cargo/bin/cargo`, then `cargo` on `PATH`.

GitHub-hosted `macos-latest` runners do not expose Hypervisor.framework. `ubuntu-latest` has KVM, and this tree has a KVM probe in `probes/kvm`, not a KVM back end that runs the suite.

## Quickstart

Clone the repo and enter it:

```
git clone https://github.com/TimEvci/glimpse.git
cd glimpse
```

Install the musl target and fetch the kernel. `boot.sh`, `check.sh`, and `browser.sh` read the kernel from `../downloads/debian-kernel/linux` or `$KERNEL`:

```
rustup target add aarch64-unknown-linux-musl
mkdir -p ../downloads/debian-kernel
curl -fsSL -o ../downloads/debian-kernel/linux https://deb.debian.org/debian/dists/stable/main/installer-arm64/current/images/netboot/debian-installer/arm64/linux
```

Confirm the kernel hash:

```
shasum -a 256 ../downloads/debian-kernel/linux
```

Run the check command. It builds the VMM, boots a guest, and checks clock-jump and snapshot claims:

```
sh check.sh
```

Optional browser journey (builds `../downloads/alpine/rootfs` with Chromium if needed):

```
sh browser.sh
```

Quayside world. Build the Alpine root filesystem with Chromium, Node.js, and Postgres 18, install the vendored app, build the snapshot layers, and run the 28 cases:

```
sh worlds/quayside/rootfs.sh
(cd worlds/quayside/app && pnpm install)
sh worlds/quayside/build.sh
python3 tools/cases.py worlds/quayside/app/cases --jobs 10
```

`worlds/quayside/layers.sh initrd` also runs `worlds/quayside/rootfs.sh` when `../downloads/alpine/rootfs-quayside/usr/bin/node` is missing.

One lever arm, 3 runs:

```
python3 tools/levers.py 1 3
```

## Repo map

| Path | Role |
| --- | --- |
| `src/` | VMM, backend trait, Hypervisor.framework back end, cases, trie |
| `src/bin/linux.rs` | `linux` CLI: boot, worlds, case, layer, treehash |
| `guest-init/` | Guest PID 1, Chromium driver, settle |
| `guest/` | Browser journey pages used by `browser.sh` |
| `cases/` | Small case files for `cases.sh` |
| `worlds/quayside/` | Quayside world scripts and vendored app |
| `worlds/quayside/app/cases/` | 28 Quayside cases plus setup sign-in cases |
| `worlds/quayside/rootfs.sh` | Builds `../downloads/alpine/rootfs-quayside` |
| `tools/` | Rootfs builder, initrd, case runner, levers, snapshot GC |
| `probes/kvm/` | KVM probe for GitHub runners |
| `check.sh` | Clock-jump, snapshot, layer, and `put` checks |
| `results-levers.md` | Lever table |
| `results-levers.tsv` | Raw lever rows |
| `results.txt` | Clock-jump and snapshot restore output |
| `results-browser.txt` | Browser journey, 100-world determinism, mutants |
| `AGENTS.md` | Agent notes and the check command |
| `stitch/skills/` | North-star, bench, and robustness notes |

## Current status and roadmap

Working on this Mac:

- Hypervisor.framework VMM, clock jump, snapshots, layers, `put`
- Browser journey and case files
- Quayside world with 28 cases, settle, one-shot `expect`, and the case trie

Not working yet:

- Glimpse on free GitHub CI runners
- An x86-64 KVM back end that boots the guest and runs the suite

Open issue:

- [#10](https://github.com/TimEvci/glimpse/issues/10): Run web e2e suites in a snapshot world with a controlled clock, so a flaky test names its race

Open pull requests (all target `feat/kvm-probe`):

- [#6](https://github.com/TimEvci/glimpse/pull/6): Add tracked portable `.githooks/pre-commit` hook
- [#7](https://github.com/TimEvci/glimpse/pull/7): ci: add concurrency group and job timeouts to kvm-probe workflow
- [#8](https://github.com/TimEvci/glimpse/pull/8): Skip sparse zero pages and scan all memory needles in one pass
- [#9](https://github.com/TimEvci/glimpse/pull/9): Scan snapshot once and track dirty pages per branch

North-star targets from `stitch/skills/glimpse-north-star.md`. Today values are the ones recorded there for the M2 Pro. The planted-bug row is omitted here because this tree has no results file for it.

| Axis | Today (M2 Pro, 10 cores) | Target |
| --- | --- | --- |
| Glimpse on free `ubuntu-latest` | does not run; only `probes/kvm` | full CI job, push to green verdicts, under 60 s including setup |
| Full Quayside suite on `ubuntu-latest` | does not run | under 2 s wall |
| Full Quayside e2e suite, 28 cases, warm worlds | 12.9 s wall | under 0.5 s |
| 27 cases without the 2-hour clock move | 3.0 s wall, 22 CPU s | under 0.2 s wall, under 1 CPU s |
| Code change to all verdicts (build, layers, cases) | about 21 s | under 1 s |
| Guest time moved per host second, idle world | about 550x | 1,000,000x |
| Flaky verdicts | not measured past 3 runs | 0 in 10,000 runs, byte-identical frames |
| Hosts | macOS Hypervisor.framework | also Linux KVM at parity, same verdicts |
| Test format | Glimpse JSON cases | also unchanged Playwright specs in the VM under the jump clock |

## License

MIT. See [LICENSE](LICENSE). Copyright (c) 2026 Tim Evci.
