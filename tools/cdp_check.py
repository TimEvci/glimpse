import base64
import hashlib
import json
import os
import re
import socket
import struct
import subprocess
import sys
import time
import urllib.parse
import urllib.request


def ws_connect(url):
    u = urllib.parse.urlparse(url)
    host = u.hostname or "127.0.0.1"
    port = u.port or 80
    path = u.path or "/"
    if u.query:
        path += "?" + u.query
    sock = socket.create_connection((host, port), timeout=15)
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    req = (
        f"GET {path} HTTP/1.1\r\n"
        f"Host: {host}:{port}\r\n"
        f"Upgrade: websocket\r\n"
        f"Connection: Upgrade\r\n"
        f"Sec-WebSocket-Key: {key}\r\n"
        f"Sec-WebSocket-Version: 13\r\n\r\n"
    )
    sock.sendall(req.encode("ascii"))
    buf = b""
    while b"\r\n\r\n" not in buf:
        chunk = sock.recv(4096)
        if not chunk:
            raise RuntimeError("EOF during WebSocket handshake")
        buf += chunk
    head, rest = buf.split(b"\r\n\r\n", 1)
    status = head.split(b"\r\n", 1)[0].decode("ascii", "replace")
    if "101" not in status:
        raise RuntimeError(f"unexpected handshake status: {status}")
    want = base64.b64encode(
        hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")).digest()
    ).decode("ascii")
    if want.encode("ascii") not in head:
        raise RuntimeError("Sec-WebSocket-Accept mismatch")
    return sock, bytearray(rest)


def ws_send(sock, opcode, payload):
    mask = os.urandom(4)
    hdr = bytearray([0x80 | (opcode & 0x0F)])
    n = len(payload)
    if n < 126:
        hdr.append(0x80 | n)
    elif n <= 0xFFFF:
        hdr.append(0x80 | 126)
        hdr.extend(struct.pack("!H", n))
    else:
        hdr.append(0x80 | 127)
        hdr.extend(struct.pack("!Q", n))
    hdr.extend(mask)
    masked = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    sock.sendall(bytes(hdr) + masked)


def _recv_exact(sock, buf, n):
    while len(buf) < n:
        chunk = sock.recv(max(4096, n - len(buf)))
        if not chunk:
            raise RuntimeError("EOF reading WebSocket frame")
        buf.extend(chunk)
    out = bytes(buf[:n])
    del buf[:n]
    return out


def ws_recv(sock, buf):
    hdr = _recv_exact(sock, buf, 2)
    opcode = hdr[0] & 0x0F
    masked = (hdr[1] & 0x80) != 0
    n = hdr[1] & 0x7F
    if n == 126:
        n = struct.unpack("!H", _recv_exact(sock, buf, 2))[0]
    elif n == 127:
        n = struct.unpack("!Q", _recv_exact(sock, buf, 8))[0]
    mask = _recv_exact(sock, buf, 4) if masked else None
    payload = _recv_exact(sock, buf, n)
    if mask is not None:
        payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    return opcode, payload


def cdp_call(sock, buf, req_id, method, params=None, session_id=None, events=None):
    body = {"id": req_id, "method": method, "params": params or {}}
    if session_id is not None:
        body["sessionId"] = session_id
    ws_send(sock, 0x1, json.dumps(body).encode("utf-8"))
    deadline = time.monotonic() + 15.0
    while time.monotonic() < deadline:
        opcode, payload = ws_recv(sock, buf)
        if opcode == 0x9:
            ws_send(sock, 0xA, payload)
            continue
        if opcode != 0x1:
            continue
        data = json.loads(payload.decode("utf-8"))
        if data.get("id") == req_id:
            if "error" in data:
                raise RuntimeError(f"CDP {method} error: {data['error']}")
            return data["result"]
        if events is not None:
            events.append(data)
    raise RuntimeError(f"timed out waiting for CDP {method}")


def collect_events(sock, buf, duration_s, events):
    deadline = time.monotonic() + duration_s
    while True:
        rem = deadline - time.monotonic()
        if rem <= 0:
            break
        sock.settimeout(min(0.1, rem))
        try:
            opcode, payload = ws_recv(sock, buf)
        except socket.timeout:
            continue
        if opcode == 0x9:
            ws_send(sock, 0xA, payload)
        elif opcode == 0x1:
            events.append(json.loads(payload.decode("utf-8")))
        elif opcode == 0x8:
            break
    sock.settimeout(15.0)


def check_connect_over_cdp(base):
    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    app_dir = os.path.join(repo_root, "worlds", "quayside", "app")
    if not os.path.isdir(os.path.join(app_dir, "node_modules", "@playwright", "test")):
        raise RuntimeError(
            f"@playwright/test not found in {os.path.join(app_dir, 'node_modules')}"
        )
    script = (
        'import { chromium } from "@playwright/test";'
        "const b = await chromium.connectOverCDP(process.env.GLIMPSE_CDP_URL);"
        'const v = b.version(); if (!v) throw new Error("empty browser version");'
        "await b.close();"
        'console.log("cdp_check: connectOverCDP ok, version=" + v);'
    )
    env = dict(os.environ)
    env["GLIMPSE_CDP_URL"] = base
    r = subprocess.run(
        ["node", "--input-type=module", "-e", script],
        cwd=app_dir,
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    if r.returncode != 0:
        raise RuntimeError(f"connectOverCDP failed:\n{r.stdout}{r.stderr}")
    for line in r.stdout.splitlines():
        if line.strip():
            print(line)


def run_client():
    base = os.environ["GLIMPSE_CDP_URL"].rstrip("/")
    with urllib.request.urlopen(f"{base}/json/version/", timeout=10) as resp:
        info = json.loads(resp.read().decode("utf-8"))
    for p in ("/json/", "/json/list/"):
        with urllib.request.urlopen(f"{base}{p}", timeout=10) as resp:
            if resp.status != 200:
                raise RuntimeError(f"unexpected status {resp.status} for {p}")
    ws_url = info["webSocketDebuggerUrl"]

    products = []
    conn1_sid = None
    conn2_events = []
    for attempt in (1, 2):
        sock, buf = ws_connect(ws_url)
        try:
            events = conn2_events if attempt == 2 else None
            ver = cdp_call(sock, buf, attempt * 10 + 1, "Browser.getVersion", events=events)
            product = ver.get("product", "")
            if "Chrome" not in product:
                raise RuntimeError(f"unexpected Browser.getVersion product: {product!r}")
            products.append(product)
            targets = cdp_call(sock, buf, attempt * 10 + 2, "Target.getTargets", events=events)
            pages = [t for t in targets.get("targetInfos", []) if t.get("type") == "page"]
            if attempt == 1:
                if not pages:
                    raise RuntimeError(
                        f"Target.getTargets returned no page target: {targets!r}"
                    )
                att = cdp_call(
                    sock,
                    buf,
                    attempt * 10 + 3,
                    "Target.attachToTarget",
                    {"targetId": pages[0]["targetId"], "flatten": True},
                )
                conn1_sid = att.get("sessionId")
                if not conn1_sid:
                    raise RuntimeError(f"Target.attachToTarget returned no sessionId: {att!r}")
                cdp_call(sock, buf, attempt * 10 + 4, "Runtime.enable", session_id=conn1_sid)
                cdp_call(
                    sock,
                    buf,
                    attempt * 10 + 5,
                    "Runtime.evaluate",
                    {
                        "expression": 'for (let i = 1; i <= 12; i++) setTimeout(() => console.log("cdp-check-" + i), i * 80);'
                    },
                    session_id=conn1_sid,
                )
                time.sleep(0.2)
            elif attempt == 2:
                collect_events(sock, buf, 0.5, conn2_events)
            ws_send(sock, 0x8, b"")
        finally:
            sock.close()

    if products[0] != products[1]:
        raise RuntimeError(f"product mismatch across reconnects: {products!r}")
    leaked = [e for e in conn2_events if e.get("sessionId") == conn1_sid]
    if leaked:
        raise RuntimeError(
            f"received {len(leaked)} event(s) for connection 1 session {conn1_sid}: {leaked[0]}"
        )
    check_connect_over_cdp(base)
    print(f"cdp_check: 2 connections ok, product={products[0]}")


def main():
    if len(sys.argv) >= 2 and sys.argv[1] == "--client":
        run_client()
        return
    snap = sys.argv[1] if len(sys.argv) >= 2 else "target/qs-anon"
    cmd = [
        "target/release/linux",
        "cdp",
        snap,
        "jump",
        "--wait-cap",
        "60",
        "--",
        sys.executable,
        "-I",
        os.path.abspath(__file__),
        "--client",
    ]
    r = subprocess.run(cmd, capture_output=True, text=True)
    out = r.stdout + r.stderr
    if r.returncode != 0:
        sys.stderr.write(out)
        sys.exit(r.returncode)
    m = re.search(r"cdp clock=jump wall=[0-9.]+ s guest=([0-9.]+) s", out)
    if not m:
        sys.stderr.write(out)
        raise RuntimeError("missing cdp summary line")
    guest_s = float(m.group(1))
    if guest_s > 10.0:
        sys.stderr.write(out)
        raise RuntimeError(f"guest clock ran away during 200 ms idle pause: {guest_s:.2f} s")
    for line in out.splitlines():
        if line.startswith("cdp_check:") or line.startswith("cdp clock="):
            print(line)


if __name__ == "__main__":
    try:
        main()
    except RuntimeError as e:
        sys.stderr.write(f"FAIL: {e}\n")
        sys.exit(1)
