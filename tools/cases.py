import argparse, json, os, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor

p = argparse.ArgumentParser(description="Run Glimpse case files as one world trie: shared start steps run once, each branch forks the VM.")
p.add_argument("paths", nargs="+", help="case files or folders")
p.add_argument("--jobs", type=int, default=os.cpu_count())
p.add_argument("--skip", action="append", default=[], help="skip files whose path contains this text")
p.add_argument("--worlds", help="run against target/<world>-SUFFIX snapshots instead of target/<world>")
p.add_argument("--runner", choices=["trie", "process"], default="trie", help="process: one linux case run per case, no shared prefixes")
a = p.parse_args()

files = []
for path in a.paths:
    if os.path.isdir(path):
        for root, _, names in os.walk(path):
            files += [os.path.join(root, n) for n in names if n.endswith(".json")]
    else:
        files.append(path)
files = sorted(f for f in files if not any(s in f for s in a.skip))


def retarget(f):
    c = json.load(open(f))
    c["world"]["snapshot"] += "-" + a.worlds
    out = os.path.join("target/case-tmp", a.worlds, os.path.relpath(f, os.path.commonpath(files)))
    os.makedirs(os.path.dirname(out), exist_ok=True)
    json.dump(c, open(out, "w"))
    return out


run = {retarget(f) if a.worlds else f: f for f in files}


def one(f):
    t0 = time.time()
    r = subprocess.run(["target/release/linux", "case", "run", f, "--no-cache"], capture_output=True, text=True,
                       env={**os.environ, "GLIMPSE_FRAMES": "target/case-frames/" + os.path.basename(f)[:-5]})
    errors = [l.strip() for l in r.stdout.splitlines() if l.strip().startswith("error:")]
    return f, r.returncode, time.time() - t0, errors


if a.runner == "process":
    t0 = time.time()
    with ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(one, sorted(run, key=lambda f: -sum(x.get("ms", 0) for x in json.load(open(f)).get("actions", []) if x.get("do") in ("advance", "warp")))))
    failed = 0
    for f, code, secs, errors in results:
        failed += code != 0
        print(f"{'pass' if code == 0 else 'FAIL':7} {secs:5.2f} s  {run[f]}")
        for e in errors[:3]:
            print(f"          {e[:300]}")
    print(f"{len(results) - failed} of {len(results)} passed, wall {time.time() - t0:.2f} s, {a.jobs} at a time")
    sys.exit(1 if failed else 0)
r = subprocess.run(["target/release/linux", "case", "trie", "--jobs", str(a.jobs), *run], capture_output=True, text=True)
for line in r.stdout.splitlines():
    for ran, shown in run.items():
        line = line.replace(ran, shown)
    print(line[:300])
if r.returncode not in (0, 1) or "did not report" in r.stdout:
    print(r.stderr[-2000:])
sys.exit(r.returncode)
