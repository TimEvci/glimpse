# Glimpse robustness

Use when a Glimpse change touches the VMM, the clock, snapshots, forks, the guest driver or verdicts.

## Rules

- Determinism: the same case on the same world gives the same verdict and byte-identical frames, every run. A change that can break this needs a test that runs the case at least 20 times and compares.
- A failing check must fail. Every new check type needs a wrong expectation in `worlds/quayside/wrong.py` that fails.
- A planted bug must be caught. Each bug world under `QUAYSIDE_BUGS` fails only its own case.
- No hangs: every wait has a cap, and a crashed child returns its job token.
- A bug fix comes with a regression test that fails before the fix and passes after. Say in the PR how you showed the "fails before" part, or that the Mac verifier must show it.
- Never weaken, skip or delete a check to make a change pass.
