---
name: glimpse-verify
description: Bench and prove each open Stitch loop PR on TimEvci/glimpse on this Mac, post the numbers, and merge the ones that pass. Use in the daily Glimpse verify run, or when asked to verify a Glimpse PR.
---

# Glimpse verify

The Stitch loop writes Glimpse PRs in a cloud sandbox that cannot run Hypervisor.framework. This Mac is the only place that can prove them. Read `stitch/skills/glimpse-north-star.md` and `stitch/skills/glimpse-bench.md` first.

## Setup facts

- Checkout: `glimpse-proto` in the scratch folder, on branch `main` (tracks `origin/main`). Its `target/` holds the built worlds (`qs-*`) and is untracked, so it stays across branch switches.
- Cases: `worlds/quayside/app/cases` (vendored).
- Cargo: `../.toolchain`. The `linux` bin must be codesigned with `entitlements.plist` after each build, as `check.sh` does.

## Per PR

Take open PRs on `main` by `google-labs-stitch[bot]`, oldest first. Skip a PR whose comments already hold `glimpse-verify <head sha>`.

1. Wait for a quiet machine: load average under 4. Wait at most 30 minutes, then stop the run and say why.
2. If the PR head does not contain `main`, merge `main` into the PR branch and push. On a conflict, leave the PR open and name the conflicting files in the comment. Verify the new head.
3. Build and sign `main` and the PR head, and keep each `linux` binary. Build fresh worlds for both arms the same way: `QUAYSIDE_SUFFIX=main` and `QUAYSIDE_SUFFIX=pr<N> sh worlds/quayside/build.sh base`. Run each arm with `--worlds main` or `--worlds pr<N>`. Remove both sets of worlds after.
4. If the PR's `target/release/linux` and `guest-init` binaries match main's byte for byte, the bench cannot see the change: skip step 5 and the 3% rule, and put both hashes in the comment.
5. Run the bench protocol of `glimpse-bench` right after the worlds are built, before any other step. Before each run, copy that arm's `linux` binary to `target/release/linux`.
6. On the PR head, run `sh check.sh`, the cases on the PR worlds (must be 28 of 28), and `python3 worlds/quayside/wrong.py worlds/quayside/app/cases` (every wrong expectation must fail, none INVALID). For a bug fix, run its regression test on the base too and confirm that it fails there. For an architecture change, get a review from a separate reviewer thread; a blocking finding fails this step.
7. Scan the diff: no real names, emails, keys or customer data, no Eggflame, no new code comments, and the backend boundary grep from CI passes.
8. Post one PR comment. Its first line is `glimpse-verify <head sha>`. Then a table of base against PR (min / median / max, wall and CPU) and each check's result.
9. Squash-merge when all hold: GitHub checks are green, every step above passed, and (unless step 4 applies) the PR's median CPU seconds and median wall are each no more than 3% worse than base. Otherwise leave it open and name the failed rule in the comment. Close a PR only when it breaks the scope in `glimpse-north-star`, and say why.
10. Return to `main` and pull.

## End of run

Report one line per PR: number, merged or not, the CPU and wall change, and the reason. When a merged change moved a number, update the "Today" column of the north-star table in a PR of its own, with the numbers you measured.
