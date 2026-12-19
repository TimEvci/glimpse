---
name: glimpse-verify
description: Bench and prove each open Stitch loop PR on TimEvci/glimpse on this Mac, post the numbers, and merge the ones that pass. Use in the daily Glimpse verify run, or when asked to verify a Glimpse PR.
---

# Glimpse verify

The Stitch loop writes Glimpse PRs in a cloud sandbox that cannot run Hypervisor.framework. This Mac is the only place that can prove them. Read `stitch/skills/glimpse-north-star.md` and `stitch/skills/glimpse-bench.md` first.

## Setup facts

- Checkout: `glimpse-proto` in the scratch folder, on branch `main` (tracks `origin/main`). Its `target/` holds the built worlds (`qs-*`) and is untracked, so it stays across branch switches.
- Cases: `../glimpse-refapp/cases` (a local repo, not on GitHub).
- Cargo: `../.toolchain`. The `linux` bin must be codesigned with `entitlements.plist` after each build, as `check.sh` does.

## Per PR

Take open PRs on `main` by `google-labs-stitch[bot]`, oldest first. Skip a PR whose comments already hold `glimpse-verify <head sha>`.

1. Wait for a quiet machine: load average under 4. Wait at most 30 minutes, then stop the run and say why.
2. Base numbers: on `main`, build, sign, and run the bench protocol of `glimpse-bench` (3 runs: 28 cases, and 27 with `--skip relative-time`; wall and CPU seconds).
3. Check out the PR head. If it changes `guest-init/` or `worlds/quayside/`, rebuild the worlds with `QUAYSIDE_SUFFIX=pr<N> sh worlds/quayside/build.sh base` and run the cases with `--worlds pr<N>`. Remove those worlds after.
4. On the PR head, run `sh check.sh`, the cases (must be 28 of 28), `python3 worlds/quayside/wrong.py ../glimpse-refapp/cases` (every wrong expectation must fail), and the bench protocol. For a bug fix, run its regression test on the base too and confirm that it fails there.
5. Scan the diff: no real names, emails, keys or customer data, no Eggflame, no new code comments, and the backend boundary grep from CI passes.
6. Post one PR comment. Its first line is `glimpse-verify <head sha>`. Then a table of base against PR (min / median / max, wall and CPU) and each check's result.
7. Squash-merge when all hold: GitHub checks are green, every step above passed, and the PR's median CPU seconds and median wall are each no more than 3% worse than base. Otherwise leave it open and name the failed rule in the comment. Close a PR only when it breaks the scope in `glimpse-north-star`, and say why.
8. Return to `main` and pull.

## End of run

Report one line per PR: number, merged or not, the CPU and wall change, and the reason. When a merged change moved a number, update the "Today" column of the north-star table in a PR of its own, with the numbers you measured.
