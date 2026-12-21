# Glimpse bench

Use when a Glimpse insight or patch claims a speed, CPU or memory effect.

## The hard limit of this sandbox

Glimpse runs on Apple Hypervisor.framework. This sandbox cannot run it. So you cannot measure here. Never write a measured number you did not measure. Write the expected effect as a prediction and give the exact bench command. A Mac verifier runs it and posts the result on the PR.

What you can run here: `cargo fmt --check`, `cargo clippy`, and `cargo build` for `guest-init` and `probes/kvm` (Linux targets), and the unit tests that do not need a hypervisor. If KVM is available in the sandbox (`/dev/kvm`), you may run `probes/kvm` and the x86-64 back end.

GitHub Actions on `ubuntu-latest` has KVM. For x86-64 back end work, the PR's CI job is the proof: add or extend a job that boots the guest and runs the claims on that runner, and print its numbers in the job log as `bench:` lines. Never mark a claim as proven when the job skipped it.

## Bench protocol (the Mac verifier follows it)

- Quiet machine: load average under 4 before each run.
- 5 rounds. Each round runs both arms back to back, and the arm that goes first alternates between rounds. Report min, median and max per arm.
- Report wall seconds and CPU seconds (`/usr/bin/time -p`: user plus sys). CPU seconds rank first because the suite is CPU-bound.
- Commands:
  - suite: `python3 tools/cases.py worlds/quayside/app/cases --jobs 10`
  - without the 2-hour case: add `--skip relative-time`
  - one lever off: `python3 tools/levers.py <arm> 3`
- Compare against the base commit on the same machine in the same session, never against old numbers.

## In the PR

- Section "Expected effect": the table row, the number now, the number you expect.
- Section "Bench": the commands above, unchanged.
- No claim of a measured effect from this sandbox.
