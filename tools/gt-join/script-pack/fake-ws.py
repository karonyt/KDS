#!/usr/bin/env python3
"""偽の WebSocket の相手（gt-join scriptef の試験用。標準のライブラリだけ）と、来てはいけない宛先の見張り。
使い方: fake-ws.py <WS のポート> [見張りのポート]
  WS: 受けた文字をそのまま "echo:<文字>" で返す。"close" を受けたらサーバーから閉じる。"push" を受けたら 3 つ続けて送る。
  見張り: つながってきたら「見張り: 来た」を標準エラーに書く（止めたはずの宛先に何も来ていないことの確かめ）。
すべて 127.0.0.1 だけで待つ。"""
import base64, hashlib, socket, struct, sys, threading

WS_PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 39388
GUARD_PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 0
DEBUG = bool(__import__("os").environ.get("FAKE_WS_DEBUG"))
GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def log(s):
    sys.stderr.write(s + "\n")
    sys.stderr.flush()


def recv_exact(c, n):
    b = b""
    while len(b) < n:
        x = c.recv(n - len(b))
        if not x:
            raise EOFError
        b += x
    return b


def send_frame(c, op, data=b""):
    h = bytes([0x80 | op])
    n = len(data)
    if n < 126:
        h += bytes([n])
    elif n < 65536:
        h += bytes([126]) + struct.pack(">H", n)
    else:
        h += bytes([127]) + struct.pack(">Q", n)
    c.sendall(h + data)


def ws_conn(c, addr):
    try:
        req = b""
        while b"\r\n\r\n" not in req:
            x = c.recv(4096)
            if not x:
                return
            req += x
        head = req.split(b"\r\n\r\n", 1)[0].decode("latin1")
        lines = head.split("\r\n")
        hs = {k.strip().lower(): v.strip() for k, v in (l.split(":", 1) for l in lines[1:] if ":" in l)}
        if hs.get("upgrade", "").lower() != "websocket":
            # ふつうの HTTP: 受けた見出しを JSON で返す（secrets が見出しで届くかの確かめ）
            import json
            body = json.dumps(hs).encode()
            c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body)
            log(f"fake-ws: HTTP {lines[0]}")
            return
        key = hs.get("sec-websocket-key", "")
        acc = base64.b64encode(hashlib.sha1(key.encode() + GUID).digest()).decode()
        c.sendall(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: " + acc + "\r\n\r\n").encode())
        log(f"fake-ws: つながった {lines[0]}")
        if DEBUG:
            log("fake-ws: 見出し " + repr(head))
        while True:
            b0, b1 = recv_exact(c, 2)
            op = b0 & 0x0F
            n = b1 & 0x7F
            if n == 126:
                n = struct.unpack(">H", recv_exact(c, 2))[0]
            elif n == 127:
                n = struct.unpack(">Q", recv_exact(c, 8))[0]
            mask = recv_exact(c, 4) if b1 & 0x80 else b"\0\0\0\0"
            data = bytes(x ^ mask[i % 4] for i, x in enumerate(recv_exact(c, n)))
            if op == 8:
                log("fake-ws: 相手が閉じた")
                send_frame(c, 8, data[:2])
                return
            if op == 9:
                send_frame(c, 10, data)
                continue
            if op != 1:
                continue
            msg = data.decode("utf-8", "replace")
            log(f"fake-ws: 受けた {msg[:200]}")
            if msg == "close":
                send_frame(c, 8, struct.pack(">H", 1000))
                return
            if msg == "push":
                for i in range(3):
                    send_frame(c, 1, f"push{i}".encode())
                continue
            send_frame(c, 1, ("echo:" + msg).encode())
    except (EOFError, ConnectionError, OSError):
        log("fake-ws: 切れた")
    finally:
        c.close()


def serve(port, fn):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", port))
    s.listen(16)
    while True:
        c, a = s.accept()
        threading.Thread(target=fn, args=(c, a), daemon=True).start()


def guard(c, addr):
    log(f"見張り: 来た {addr}（止めたはずの宛先に通信が来た）")
    c.close()


if GUARD_PORT:
    threading.Thread(target=serve, args=(GUARD_PORT, guard), daemon=True).start()
serve(WS_PORT, ws_conn)
