# glimpse-proto

Prototype on a local branch. Never push.

Check command: `sh check.sh`. It exits non-zero when a clock-jump or snapshot claim fails.

Kernel: Debian 6.12.117+deb13-arm64 netboot `linux` Image, sha256 `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`, from deb.debian.org stable installer-arm64. `boot.sh` reads it from `../downloads/debian-kernel/linux` or `$KERNEL`.
