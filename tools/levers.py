import os, re, subprocess, sys, time

CASES = "worlds/quayside/app/cases"
REFAPP = "worlds/quayside/app"
SKIP = ["--skip", "relative-time"]
cases = lambda *extra: ["python3", "tools/cases.py", CASES, *extra]
ARMS = {
    "0": (REFAPP, ["pnpm", "e2e:run"], {}),
    "1": (".", cases("--jobs", "10"), {}),
    "1-27": (".", cases("--jobs", "10", *SKIP), {}),
    "2-27": (".", cases("--jobs", "10", *SKIP), {"GLIMPSE_CLOCK": "real"}),
    "3": (".", cases("--jobs", "1"), {}),
    "3-27": (".", cases("--jobs", "1", *SKIP), {}),
    "4": (".", cases("--jobs", "10", "--worlds", "poll"), {"GLIMPSE_SETTLE": "off"}),
    "4-27": (".", cases("--jobs", "10", "--worlds", "poll", *SKIP), {"GLIMPSE_SETTLE": "off"}),
    "5": (".", cases("--jobs", "10", "--runner", "process"), {}),
    "5-27": (".", cases("--jobs", "10", "--runner", "process", *SKIP), {}),
    "6": (
        ".",
        [
            "target/release/linux",
            "cdp",
            "target/qs-anon",
            "jump",
            "--forward",
            "APP_URL=3100:3100",
            "--forward",
            "FAKEPAY_API_URL=0:4010",
            "--forward",
            "MAIL_API_URL=0:1080",
            "--cwd",
            REFAPP,
            "--",
            "pnpm",
            "exec",
            "playwright",
            "test",
            "--config",
            "../pw/playwright.config.ts",
        ],
        {},
    ),
}
arm, runs = sys.argv[1], int(sys.argv[2])
cwd, cmd, env = ARMS[arm]
env = {**os.environ, "PLAYWRIGHT_BROWSERS_PATH": os.path.abspath(REFAPP) + "/.playwright-browsers", "NEXT_TELEMETRY_DISABLED": "1", **env}
if arm in ("0", "6"):
    env["NODE_OPTIONS"] = "--require " + os.path.abspath(REFAPP) + "/scripts/no-network.cjs"
os.makedirs("target/levers", exist_ok=True)
for i in range(runs):
    t0 = time.time()
    r = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    wall = time.time() - t0
    out = r.stdout + r.stderr
    open(f"target/levers/arm{arm}-run{i + 1}.log", "w").write(out)
    m = re.search(r"(\d+) of (\d+) passed", out)
    if m:
        passed, total = m.groups()
    else:
        m = re.search(r"(\d+) passed", out)
        passed, total = (m.group(1) if m else "0"), "28"
    print(f"arm {arm} run {i + 1}: wall {wall:.2f} s, {passed} of {total} passed, exit {r.returncode}", flush=True)
    with open("target/levers/results.tsv", "a") as f:
        f.write(f"{arm}\t{i + 1}\t{wall:.2f}\t{passed}\t{total}\t{r.returncode}\n")
