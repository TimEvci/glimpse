import os, struct, subprocess, sys, urllib.request

ALPINE = sys.argv[1]
OUT = sys.argv[2]
ROOTS = [a for a in sys.argv[3:] if ":" not in a]
PICKS = [a.split(":", 1) for a in sys.argv[3:] if ":" in a]
MIRROR = "https://dl-cdn.alpinelinux.org/alpine/latest-stable"


def index():
    pkgs, provides = {}, {}
    for repo in ("main", "community"):
        for block in open(os.path.join(ALPINE, f"idx-{repo}", "APKINDEX")).read().split("\n\n"):
            f = {}
            for line in block.splitlines():
                if len(line) > 2 and line[1] == ":":
                    f[line[0]] = line[2:]
            if "P" not in f:
                continue
            pkgs[f["P"]] = (f["V"], repo)
            for p in f.get("p", "").split():
                provides.setdefault(p.split("=")[0], f["P"])
    return pkgs, provides


def fetch(name, version, repo):
    path = os.path.join(ALPINE, "apk", f"{name}-{version}.apk")
    if not os.path.exists(path):
        url = f"{MIRROR}/{repo}/aarch64/{name}-{version}.apk"
        urllib.request.urlretrieve(url, path + ".part")
        os.rename(path + ".part", path)
    return path


def needed(path):
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] != b"\x7fELF" or data[4] != 2:
        return []
    phoff, = struct.unpack_from("<Q", data, 0x20)
    phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
    loads, dynamic = [], None
    for i in range(phnum):
        p_type, _, p_offset, p_vaddr, _, p_filesz, _, _ = struct.unpack_from("<IIQQQQQQ", data, phoff + i * phentsize)
        if p_type == 1:
            loads.append((p_vaddr, p_offset, p_filesz))
        elif p_type == 2:
            dynamic = (p_offset, p_filesz)
    if dynamic is None:
        return []
    entries, strtab = [], None
    for off in range(dynamic[0], dynamic[0] + dynamic[1], 16):
        tag, val = struct.unpack_from("<qQ", data, off)
        if tag == 0:
            break
        if tag == 1:
            entries.append(val)
        elif tag == 5:
            strtab = val
    base = next(o + (strtab - v) for v, o, s in loads if v <= strtab < v + s)
    return [data[base + e:data.index(b"\0", base + e)].decode() for e in entries]


def main():
    pkgs, provides = index()
    os.makedirs(os.path.join(ALPINE, "apk"), exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    todo, done, missing = list(ROOTS), set(), set()
    while todo:
        name = todo.pop()
        if name in done:
            continue
        done.add(name)
        version, repo = pkgs[name]
        apk = fetch(name, version, repo)
        files = subprocess.run(["tar", "-tzf", apk], capture_output=True, text=True).stdout.split()
        subprocess.run(["tar", "-xzf", apk, "-C", OUT, "--exclude", ".PKGINFO", "--exclude", ".SIGN*",
                        "--exclude", ".pre-*", "--exclude", ".post-*", "--exclude", ".trigger"],
                       check=True, stderr=subprocess.DEVNULL)
        for rel in files:
            full = os.path.join(OUT, rel)
            if os.path.isfile(full) and not os.path.islink(full):
                for lib in needed(full):
                    owner = provides.get("so:" + lib)
                    if owner is None:
                        missing.add(lib)
                    elif owner not in done:
                        todo.append(owner)
    for name, path in PICKS:
        version, repo = pkgs[name]
        subprocess.run(["tar", "-xzf", fetch(name, version, repo), "-C", OUT, path], check=True,
                       stderr=subprocess.DEVNULL)
    print(f"packages: {len(done)}")
    print("\n".join(sorted(done)))
    if missing:
        print("unresolved:", " ".join(sorted(missing)))


main()
