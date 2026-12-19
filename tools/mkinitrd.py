import os, stat, sys

out_chunks = []
ino = [1]


def entry(name, mode, data=b"", rdev=(0, 0)):
    ino[0] += 1
    hdr = "070701" + "".join(f"{v:08x}" for v in [
        ino[0], mode, 0, 0, 1, 0, len(data), 0, 0, rdev[0], rdev[1], len(name) + 1, 0])
    out = hdr.encode() + name.encode() + b"\0"
    out += b"\0" * (-len(out) % 4)
    out_chunks.append(out + data + b"\0" * (-len(data) % 4))


args = sys.argv[1:]
init, dest = args[0], args[1]
rootfs, files, trees = None, [], []
i = 2
while i < len(args):
    if args[i] == "--rootfs":
        rootfs = args[i + 1]
    elif args[i] == "--tree":
        trees.append(args[i + 1].split("=", 1))
    elif args[i] == "--file":
        files.append(args[i + 1].split("=", 1))
    i += 2

seen = set()


def walk(src, prefix):
    for dirpath, dirnames, filenames in os.walk(src):
        dirnames.sort()
        rel = os.path.normpath(os.path.join(prefix, os.path.relpath(dirpath, src)))
        if rel != "." and rel not in seen:
            entry(rel, 0o040755)
            seen.add(rel)
        for fn in sorted(filenames) + sorted(d for d in dirnames if os.path.islink(os.path.join(dirpath, d))):
            full = os.path.join(dirpath, fn)
            name = os.path.normpath(os.path.join(rel, fn))
            if name in seen:
                continue
            seen.add(name)
            st = os.lstat(full)
            if stat.S_ISLNK(st.st_mode):
                entry(name, 0o120777, os.readlink(full).encode())
            elif stat.S_ISREG(st.st_mode):
                entry(name, 0o100000 | (st.st_mode & 0o777), open(full, "rb").read())


if rootfs:
    walk(rootfs, ".")
for guest, host in trees:
    parts = guest.strip("/").split("/")
    for k in range(1, len(parts)):
        d = "/".join(parts[:k])
        if d not in seen:
            entry(d, 0o040755)
            seen.add(d)
    walk(host, guest.strip("/"))

for d in ["dev", "proc", "sys", "tmp", "run"]:
    if d not in seen:
        entry(d, 0o040755)
entry("dev/console", 0o020600, rdev=(5, 1))
entry("dev/kmsg", 0o020644, rdev=(1, 11))
entry("dev/mem", 0o020600, rdev=(1, 1))
for guest, host in files:
    entry(guest, 0o100755, open(host, "rb").read())
entry("init", 0o100755, open(init, "rb").read())
entry("TRAILER!!!", 0)
with open(dest, "wb") as f:
    for c in out_chunks:
        f.write(c)
