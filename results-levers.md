# Levers, one off at a time

Quayside, M2 Pro, 3 runs per arm, wall seconds as min / median / max. All runs passed every case. Raw rows: `results-levers.tsv` (copied from the local `target/levers/results.tsv` of that measurement), script: `tools/levers.py`. Columns: arm, run, wall seconds, passed, total, exit code.

| Arm | Switch | 27 cases (no relative-time) | 28 cases |
| --- | --- | --- | --- |
| 0 host Playwright | `pnpm e2e:run`, 1 worker | | 18.82 / 19.03 / 19.85 |
| 1 all on | trie, 10 jobs | 2.97 / 3.04 / 3.74 | 12.86 / 12.94 / 15.38 |
| 2 clock jump off | `GLIMPSE_CLOCK=real` | 8.84 / 8.93 / 8.93 | relative-time needs 2 h real time |
| 3 parallel copies off | `--jobs 1` | 16.28 / 17.25 / 19.04 | 26.40 / 27.44 / 27.87 |
| 4 settle off | `GLIMPSE_SETTLE=off`, `-poll` worlds; checks poll up to 10 s, Playwright-style | 3.13 / 3.27 / 3.47 | 12.71 / 13.52 / 14.91 |
| 5 trie off | `--runner process`, one `case run` per case, 10 jobs | 4.12 / 4.63 / 4.78 | 12.42 / 12.46 / 13.88 |
| 6 Playwright in the VM | not finished: guest time ran at about host speed during the Playwright run | | |
