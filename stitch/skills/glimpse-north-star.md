# Glimpse north star

Use for every Glimpse insight, solution and code patch. It sets the target, the scoreboard and the scope.

## Aim

Glimpse is a test runner that works on free CI. Every PR in any public repo gets its e2e verdicts from Glimpse on a free GitHub-hosted runner, faster than a human could notice.

Facts from `probes/kvm` (`.github/workflows/kvm-probe.yml`, December 2026):
- `ubuntu-latest` (x86-64, 4 vCPU, free for public repos): KVM works. Without an in-kernel irqchip, HLT exits to userspace in 0.01 ms, so the clock jump is possible.
- `ubuntu-24.04-arm`: no `/dev/kvm`.
- `macos-latest`: `kern.hv_support=0`, no Hypervisor.framework.
- arm64 KVM nested in QEMU: works, but the CPU is emulated, so it is slow.

So the free CI runner is an x86-64 KVM back end with an x86-64 guest (kernel, Alpine root file system with Chromium, guest-init for `x86_64-unknown-linux-musl`). The Mac back end stays for local runs. Both must give the same verdicts.

## Target

Glimpse makes the agent check loop for web apps faster than a human could notice. The target is far past today on purpose. Measure each change against it.

| Axis | Today (M2 Pro, 10 cores) | Target |
| --- | --- | --- |
| Glimpse on free `ubuntu-latest` | does not run; only `probes/kvm` | full CI job, push to green verdicts, under 60 s including setup |
| Full Quayside suite on `ubuntu-latest` | does not run | under 2 s wall |
| Full Quayside e2e suite, 28 cases, warm worlds | 3.8 s wall, 21.6 CPU s (since #16, which also adds a 29th case) | under 0.5 s |
| 27 cases without the 2-hour clock move | 2.7 s wall, 18.5 CPU s | under 0.2 s wall, under 1 CPU s |
| Code change to all verdicts (build, layers, cases) | about 21 s | under 1 s |
| Guest time moved per host second, idle world | about 550x | 1,000,000x |
| Flaky verdicts | not measured past 3 runs | 0 in 10,000 runs, byte-identical frames |
| Planted bugs caught | 2 of 2 worlds, 12 of 13 wrong expectations (one mutant is invalid, #23) | every mutant of every case caught |
| Hosts | macOS Hypervisor.framework | also Linux KVM at parity, same verdicts |
| Test format | Glimpse JSON cases | also unchanged Playwright specs in the VM under the jump clock |

## Scope: the 20% that gives 80%

Measured on 2026-12-17, one lever off at a time (27 cases, all on 3.0 s):
- parallel VM copies from a snapshot: 17.3 s without them;
- clock jump at idle: 8.9 s without it, and the 2-hour case needs 2 real hours;
- case trie: 4.6 s without it;
- settle: 3.3 s without it, which is noise.

Work only on these, in this order of value:
0. The x86-64 KVM back end on `ubuntu-latest`: boot, clock jump at HLT, snapshots, VM copies, then the browser cases, then the Quayside world. Cache kernels, root file systems and worlds with `actions/cache`. This comes first because nothing else runs on free CI without it.
1. CPU work per case. The suite is CPU-bound: 22 CPU s on 10 cores. Less guest and host work per case is the main path to the target.
2. The clock jump, including moving many guest hours without running every idle timer.
3. VM copies: restore and fork cost, memory sharing, dirty-page tracking.
4. The thin driver: actions, checks, and running Playwright specs in the guest.
5. Robustness of all the above.

Out of scope: new test languages, dashboards, UI, cloud services, new world types, and any feature that does not move a number in the table. Prefer deleting code over adding it. A change that adds a concept must remove one.

## Choosing work

Pick the largest measured cost first. Name the row of the table the change moves and the number you expect. A change with no expected number is out of scope.
