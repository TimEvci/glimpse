import io, lzma, os, sys, tarfile, urllib.request

CACHE, OUT = sys.argv[1], sys.argv[2]
ROOTS = sys.argv[3:]
MIRROR = "https://deb.debian.org/debian"


def index():
    pkgs = {}
    for block in lzma.open(os.path.join(CACHE, "Packages.xz"), "rt").read().split("\n\n"):
        f = dict(line.split(": ", 1) for line in block.splitlines() if ": " in line and not line.startswith(" "))
        if "Package" in f:
            pkgs[f["Package"]] = f
    return pkgs


def members(deb):
    data = open(deb, "rb").read()
    pos = 8
    while pos < len(data):
        name = data[pos:pos + 16].decode().strip().rstrip("/")
        size = int(data[pos + 48:pos + 58].decode().strip())
        yield name, data[pos + 60:pos + 60 + size]
        pos += 60 + size + (size & 1)


def main():
    pkgs = index()
    os.makedirs(os.path.join(CACHE, "deb"), exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    todo, done = list(ROOTS), set()
    while todo:
        name = todo.pop()
        if name in done or name not in pkgs:
            continue
        done.add(name)
        f = pkgs[name]
        deb = os.path.join(CACHE, "deb", os.path.basename(f["Filename"]))
        if not os.path.exists(deb):
            urllib.request.urlretrieve(f"{MIRROR}/{f['Filename']}", deb + ".part")
            os.rename(deb + ".part", deb)
        for member, blob in members(deb):
            if not member.startswith("data.tar"):
                continue
            if member.endswith(".zst"):
                sys.exit(f"{deb}: zstd data is not supported")
            with tarfile.open(fileobj=io.BytesIO(blob)) as tar:
                for entry in tar:
                    base = os.path.basename(entry.name)
                    if ".so" not in base or not (entry.isfile() or entry.issym()):
                        continue
                    target = os.path.join(OUT, base)
                    if os.path.lexists(target):
                        continue
                    if entry.issym():
                        os.symlink(os.path.basename(entry.linkname), target)
                    else:
                        with open(target, "wb") as out:
                            out.write(tar.extractfile(entry).read())
                        os.chmod(target, 0o755)
        for dep in f.get("Depends", "").split(","):
            first = dep.split("|")[0].strip().split(" ")[0].split(":")[0]
            if first:
                todo.append(first)
    print(f"packages: {len(done)}")
    print(" ".join(sorted(done)))


main()
