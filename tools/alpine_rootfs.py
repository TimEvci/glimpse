import io, os, platform, struct, subprocess, sys, tarfile, urllib.request, zlib

MIRROR = os.environ.get("ALPINE_MIRROR", "https://dl-cdn.alpinelinux.org/alpine/latest-stable")


def normalize_arch(raw):
    arch = raw.lower()
    if arch in ("arm64", "aarch64"):
        return "aarch64"
    if arch in ("x86_64", "amd64"):
        return "x86_64"
    raise SystemExit(f"unsupported arch: {raw}")


def parse_args(argv):
    arch = None
    pos = []
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--arch":
            if i + 1 >= len(argv):
                raise SystemExit("missing value for --arch")
            arch = argv[i + 1]
            i += 2
        elif arg.startswith("--arch="):
            arch = arg.split("=", 1)[1]
            i += 1
        else:
            pos.append(arg)
            i += 1
    if len(pos) < 2:
        raise SystemExit("usage: alpine_rootfs.py [--arch ARCH] ALPINE_DIR OUT_DIR [PKG ...]")
    resolved_arch = normalize_arch(arch or os.environ.get("GLIMPSE_ARCH") or platform.machine())
    return resolved_arch, pos[0], pos[1], pos[2:]


ARCH, ALPINE, OUT, SPEC = parse_args(sys.argv[1:])
ROOTS = [a for a in SPEC if ":" not in a]
PICKS = [a.split(":", 1) for a in SPEC if ":" in a]
CACHE_DIR = os.path.join(ALPINE, ARCH)


def extract_apkindex(archive_path):
    with open(archive_path, "rb") as f:
        rem = f.read()
    while rem:
        decomp = zlib.decompressobj(16 + zlib.MAX_WBITS)
        raw = decomp.decompress(rem) + decomp.flush()
        with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
            for member in tar.getmembers():
                if os.path.basename(member.name) == "APKINDEX":
                    extracted = tar.extractfile(member)
                    if extracted is not None:
                        return extracted.read()
        rem = decomp.unused_data
    raise RuntimeError(f"APKINDEX not found in {archive_path}")


def ensure_index(repo):
    idx_dir = os.path.join(CACHE_DIR, f"idx-{repo}")
    idx_file = os.path.join(idx_dir, "APKINDEX")
    if os.path.exists(idx_file):
        return idx_file
    os.makedirs(idx_dir, exist_ok=True)
    archive = os.path.join(idx_dir, "APKINDEX.tar.gz")
    part = archive + ".part"
    url = f"{MIRROR}/{repo}/{ARCH}/APKINDEX.tar.gz"
    try:
        urllib.request.urlretrieve(url, part)
        os.replace(part, archive)
    except Exception:
        if os.path.exists(part):
            os.remove(part)
        raise
    data = extract_apkindex(archive)
    idx_part = idx_file + ".part"
    with open(idx_part, "wb") as f:
        f.write(data)
    os.replace(idx_part, idx_file)
    return idx_file


def index():
    pkgs, provides = {}, {}
    for repo in ("main", "community"):
        idx_file = ensure_index(repo)
        with open(idx_file, encoding="utf-8") as f:
            content = f.read()
        for block in content.split("\n\n"):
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
    path = os.path.join(CACHE_DIR, "apk", f"{name}-{version}.apk")
    if not os.path.exists(path):
        url = f"{MIRROR}/{repo}/{ARCH}/{name}-{version}.apk"
        urllib.request.urlretrieve(url, path + ".part")
        os.replace(path + ".part", path)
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
    os.makedirs(os.path.join(CACHE_DIR, "apk"), exist_ok=True)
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
