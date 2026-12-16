import sys

def entry(name, mode, data=b"", rdev=(0, 0)):
    hdr = "070701" + "".join(f"{v:08x}" for v in [
        0, mode, 0, 0, 1, 0, len(data), 0, 0, rdev[0], rdev[1], len(name) + 1, 0])
    out = hdr.encode() + name.encode() + b"\0"
    out += b"\0" * (-len(out) % 4)
    out += data + b"\0" * (-len(data) % 4)
    return out

init = open(sys.argv[1], "rb").read()
blob = b"".join([
    entry("dev", 0o040755),
    entry("dev/console", 0o020600, rdev=(5, 1)),
    entry("dev/kmsg", 0o020644, rdev=(1, 11)),
    entry("dev/mem", 0o020600, rdev=(1, 1)),
    entry("init", 0o100755, init),
    entry("TRAILER!!!", 0),
])
open(sys.argv[2], "wb").write(blob)
