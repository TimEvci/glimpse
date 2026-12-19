import argparse
import os
import shutil
import sys
import time

PROTECTED = {"snap", "snap-browser", "snap-warm"}


def size(path):
    total = 0
    for root, _, files in os.walk(path):
        for f in files:
            try:
                total += os.lstat(os.path.join(root, f)).st_blocks * 512
            except OSError:
                pass
    return total


def last_used(path):
    stamps = [os.path.join(path, n) for n in ("used", "world.txt")]
    return max((os.path.getmtime(p) for p in stamps if os.path.exists(p)), default=0)


def main():
    ap = argparse.ArgumentParser(description="Delete unused snapshots and old screenshot runs under target/.")
    ap.add_argument("target")
    ap.add_argument("--keep", action="append", default=[], help="snapshot dir to keep, with its parents")
    ap.add_argument("--hours", type=float, default=float(os.environ.get("GLIMPSE_KEEP_HOURS", 24)))
    ap.add_argument("--frames", type=int, default=int(os.environ.get("GLIMPSE_KEEP_FRAMES", 3)))
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    target = os.path.abspath(a.target)
    names = sorted(os.listdir(target))
    snaps = {n for n in names if os.path.isfile(os.path.join(target, n, "mem.raw"))}
    keep_file = os.path.join(target, "keep.txt")
    pinned = set(PROTECTED)
    pinned |= {os.path.basename(os.path.normpath(k)) for k in a.keep}
    if os.path.exists(keep_file):
        pinned |= {line.strip() for line in open(keep_file) if line.strip()}
    now = time.time()
    live = {n for n in snaps if n in pinned or now - last_used(os.path.join(target, n)) < a.hours * 3600}
    todo = list(live)
    while todo:
        n = todo.pop()
        p = os.path.join(target, n, "parent.txt")
        if os.path.exists(p):
            parent = os.path.basename(os.path.normpath(open(p).read().strip()))
            if parent in snaps and parent not in live:
                live.add(parent)
                todo.append(parent)
    doomed = [n for n in sorted(snaps - live)]
    runs = sorted(
        (n for n in names if n.startswith("frames") and os.path.isdir(os.path.join(target, n))),
        key=lambda n: os.path.getmtime(os.path.join(target, n)),
        reverse=True,
    )
    old_runs = runs[a.frames:]
    freed = 0
    verb = "would delete" if a.dry_run else "deleted"
    for n in doomed:
        p = os.path.join(target, n)
        b = size(p)
        freed += b
        print(f"gc: {verb} snapshot {n} ({b / 2**30:.1f} GB, last used {(now - last_used(p)) / 3600:.1f} h ago)")
        if not a.dry_run:
            shutil.rmtree(p)
    for n in old_runs:
        paths = [os.path.join(target, n)] + [os.path.join(target, f) for f in names if f.startswith(n + ".") and f.endswith(".log")]
        for p in paths:
            freed += size(p) if os.path.isdir(p) else os.lstat(p).st_blocks * 512
            if not a.dry_run:
                shutil.rmtree(p) if os.path.isdir(p) else os.remove(p)
    print(
        f"gc: {verb} {len(doomed)} snapshots and {len(old_runs)} screenshot runs, up to {freed / 2**30:.1f} GB (clones share blocks); "
        f"kept {len(live)} snapshots and {min(len(runs), a.frames)} runs"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
