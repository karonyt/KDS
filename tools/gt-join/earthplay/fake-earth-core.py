#!/usr/bin/env python3
"""偽の Earth Core（karo-server の通し試験・earthplay 用）。本番の Core には絶対につながない。
HTTP: どのパスにも {"ok":true,...} を返す（tools/gt-join/script-pack/fake-core.py と同じ）。
WebSocket（同じポート・Upgrade）:
  道が "/" か "/core" … Core の WS（MakeCountry core-client.ts）。hello → {t:hello,ok:true}、rq → rs。
      mirror.page → 空・mirror.count → 0・money.sync/money.add → 手元の財布・prop.batch → ok・ほかは ok と {}。
  ほかの道（cloudbank・account-link・virtual-storage・recovery）… つなぐだけ。来たものを記録する。
使い方: fake-earth-core.py <ポート>   記録は標準エラー（1 行 1 件）。"""
import base64, hashlib, json, socket, struct, sys, threading, http.server

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 39409
LOCK = threading.Lock()
WALLET = {}  # name(lower) -> [balance, revision]
KINDS = {}


def log(s):
    sys.stderr.write(s + "\n")
    sys.stderr.flush()


def recv_exact(sock, n):
    b = b""
    while len(b) < n:
        c = sock.recv(n - len(b))
        if not c:
            raise ConnectionError
        b += c
    return b


def ws_recv(sock):
    h = recv_exact(sock, 2)
    op = h[0] & 0x0F
    ln = h[1] & 0x7F
    masked = h[1] & 0x80
    if ln == 126:
        ln = struct.unpack(">H", recv_exact(sock, 2))[0]
    elif ln == 127:
        ln = struct.unpack(">Q", recv_exact(sock, 8))[0]
    mask = recv_exact(sock, 4) if masked else b"\0\0\0\0"
    data = bytearray(recv_exact(sock, ln))
    for i in range(len(data)):
        data[i] ^= mask[i % 4]
    return op, bytes(data)


def ws_send(sock, text, op=1):
    data = text.encode() if isinstance(text, str) else text
    h = bytes([0x80 | op])
    n = len(data)
    if n < 126:
        h += bytes([n])
    elif n < 65536:
        h += bytes([126]) + struct.pack(">H", n)
    else:
        h += bytes([127]) + struct.pack(">Q", n)
    sock.sendall(h + data)


def snapshot(name):
    k = name.strip().lower()
    b, r = WALLET.get(k, [0, 0])
    return {"key": "name:" + k, "world": "karoearth", "name": name, "balance": b, "revision": r}


HUNTERS = {}
# 試すゲート（FAKE_GATE=x,y,z で 1 つ置く。E 級・READY・Earth の上）
import os
GATE = None
GEN = {"given": False, "result": None}
if os.environ.get("FAKE_GATE"):
    gx, gy, gz = (float(v) for v in os.environ["FAKE_GATE"].split(","))
    GATE = {"id": "gate-earthplay-1", "rank": "E", "status": "OPEN", "generationState": "READY", "sourceWorld": "karoearth",
            "x": gx, "y": gy, "z": gz, "dimension": "minecraft:overworld", "theme": "goblin_den", "seed": 12345, "special": False,
            "dungeonServerId": "hunterdungeon", "openedAt": "2026-12-08T00:00:00.000Z", "breakAt": "2026-12-20T00:00:00.000Z",
            "closedAt": None, "monsterPlan": {"regular": 20, "boss": 1}}


def hunter(p):
    pid = str(p.get("pid") or p.get("playerId") or "?")
    name = p.get("name") or p.get("playerName") or "?"
    with LOCK:
        h = HUNTERS.get(pid)
        if h is None:
            h = {"playerId": pid, "playerName": name, "awakened": True, "rank": os.environ.get("FAKE_RANK", "E"), "hunterClass": "warrior", "abilityScore": int(os.environ.get("FAKE_ABILITY", "10")),
                 "skillSlots": 2, "awakenedAt": "2026-12-01T00:00:00.000Z", "reawakenedAt": None, "nextAwakeningRollAt": "2027-01-01T00:00:00.000Z",
                 "chosen": False, "level": 1, "dedicatedXp": 0, "nextLevelXp": 100, "deathLockUntil": None, "deathClearedThrough": None,
                 "pvpEnabled": False, "lootPickIndividual": True, "lootPickCommon": True, "rerolledAt": None, "nextRerollAt": None}
            HUNTERS[pid] = h
        if "enabled" in p and isinstance(p.get("enabled"), bool):
            h["pvpEnabled"] = p["enabled"]
        return dict(h)


def redact(b):
    import re
    return re.sub(rb'("token"\s*:\s*")[^"]*', rb'\1***', b)


def answer(kind, p):
    if kind == "mirror.page":
        return {"items": [], "next": None}
    if kind == "mirror.count":
        return {"country": 0, "chunk": 0, "player": 0, "role": 0, "plotgroup": 0}
    if kind == "money.sync":
        name = p.get("name", "")
        k = name.strip().lower()
        with LOCK:
            if k not in WALLET:
                WALLET[k] = [float(p.get("initial") or 0), 1]
            return snapshot(name)
    if kind == "money.add":
        name = p.get("name", "")
        k = name.strip().lower()
        with LOCK:
            w = WALLET.setdefault(k, [0, 0])
            w[0] = round(w[0] + float(p.get("delta") or 0), 2)
            w[1] += 1
            return snapshot(name)
    if kind == "prop.batch":
        return {"applied": len(p.get("items") or []), "rejected": 0}
    if kind.startswith("hunter.") or kind == "hunter.get":
        prof = hunter(p)
        if kind in ("hunter.awakening.roll",):
            return {"rolled": False, "awakenedNow": False, "profile": prof}
        if kind in ("hunter.awakening.reset", "hunter.death.pardon"):
            return {"profile": prof}
        if kind == "hunter.reroll":
            return {"previous": {"rank": prof["rank"], "hunterClass": prof["hunterClass"], "abilityScore": prof["abilityScore"], "skillSlots": prof["skillSlots"]}, "profile": prof}
        if kind == "hunter.skills.list":
            # FAKE_SKILLS=1-12 なら skill_0001〜0012 を覚えて全部を枠に入れる（スキルを 1 つずつ撃つ試験）
            r = os.environ.get("FAKE_SKILLS")
            if r:
                ids = []
                for part in r.split(","):
                    a, _, b = part.partition("-")
                    ids += [f"skill_{i:04d}" for i in range(int(a), int(b or a) + 1)]
                return {"learned": ids, "slots": ids, "maximumSlots": len(ids)}
            return {"learned": [], "slots": [None, None], "maximumSlots": 2}
        if kind == "hunter.skill.learn":
            return {"learned": True}
        if kind == "hunter.top":
            return {"names": []}
        return prof
    # ダンジョン側（FAKE_DUNGEON=1）: 生成の仕事を 1 回だけ渡し、入っている人には PREPARED を返す
    if kind == "gate.generation.claim":
        if GATE and os.environ.get("FAKE_DUNGEON") and not GEN["given"]:
            GEN["given"] = True
            return {"gate": GATE, "token": "fake-gen-1"}
        return None
    if kind in ("gate.generation.ready", "gate.generation.failed"):
        GEN["result"] = kind
        return {}
    if kind == "gate.current":
        return {"gate": GATE, "state": "PREPARED"} if GATE and os.environ.get("FAKE_DUNGEON") else None
    if kind == "gate.list":
        return {"items": [GATE] if GATE else []}
    if kind in ("gate.prepareEntry", "gate.entered"):
        return {"gate": GATE}
    if kind in ("gate.entrance.placed", "gate.leave"):
        return {}
    if kind in ("gate.break.tick", "gate.monsters.pending"):
        return {"items": []}
    if kind == "gate.ops.claim":
        return {"job": None}
    if kind in ("gate.current", "gate.generation.claim"):
        return None
    if kind.endswith(".list") or kind in ("group.list", "dm.list", "forum.list", "job.records", "job.titles", "territory.cases", "sns.feed", "karotter.feed"):
        return []
    return {}


def core_loop(sock, path):
    authed = False
    while True:
        op, data = ws_recv(sock)
        if op == 8:
            ws_send(sock, b"", 8)
            return
        if op == 9:
            ws_send(sock, data, 10)
            continue
        if op != 1:
            continue
        try:
            m = json.loads(data)
        except Exception:
            log(f"ws {path}: 読めない {redact(data[:80])!r}")
            continue
        t = m.get("t")
        if t == "hello":
            authed = True
            log(f"ws-core hello world={m.get('world')}")
            ws_send(sock, json.dumps({"t": "hello", "ok": True}))
        elif t == "rq":
            k = m.get("k")
            with LOCK:
                KINDS[k] = KINDS.get(k, 0) + 1
                first = KINDS[k] <= 3
            p = m.get("p") if isinstance(m.get("p"), dict) else {}
            res = answer(k, p)
            if first or k.startswith("money"):
                log(f"ws-core rq {k} {json.dumps(m.get('p'), ensure_ascii=False)[:200]} -> {json.dumps(res, ensure_ascii=False)[:160]}")
            ws_send(sock, json.dumps({"t": "rs", "id": m.get("id"), "ok": True, "p": res}, ensure_ascii=False))
        elif t == "ev":
            k = m.get("k")
            with LOCK:
                KINDS["ev:" + str(k)] = KINDS.get("ev:" + str(k), 0) + 1
                first = KINDS["ev:" + str(k)] <= 3
            if first:
                log(f"ws-core ev {k} {json.dumps(m.get('p'), ensure_ascii=False)[:200]}")
        else:
            log(f"ws-core ? {redact(data[:200])!r} authed={authed}")


def other_loop(sock, path):
    n = 0
    while True:
        op, data = ws_recv(sock)
        if op == 8:
            ws_send(sock, b"", 8)
            return
        if op == 9:
            ws_send(sock, data, 10)
            continue
        n += 1
        if n <= 5:
            log(f"ws {path}: {redact(data[:200])!r}")


LAST_SERVER = {}  # 名前(小文字) -> 最後にいたサーバー（ログインの見張り・転送）
SAVED = {}


def http_answer(path, body):
    """(状態, 返す JSON)。JSON が None なら既定の {"ok":true,...}"""
    try:
        b = json.loads(body) if body else {}
    except Exception:
        b = {}
    if path.endswith("/getserver"):
        n = str(b.get("player_name", "")).lower()
        return 200, {"server_id": LAST_SERVER.get(n, "karoearth")}
    if path.endswith("/serverready"):
        return 200, {"server_id": b.get("server_id"), "ready": True}
    if path.endswith("/update"):
        n = str(b.get("player_name", "")).lower()
        LAST_SERVER[n] = b.get("server_id")
        log(f"http 転送の行き先 {n} -> {b.get('server_id')}")
        return 200, {"ok": True}
    if path.endswith("/save"):
        n = str(b.get("playerName", b.get("player_name", ""))).lower()
        SAVED[n] = b
        return 200, {"ok": True}
    if path.endswith("/load"):
        n = str(b.get("playerName", "")).lower()
        if n in SAVED:
            return 200, SAVED[n]
        return 404, {"error": "not_found"}
    if path.endswith("/api/internal/lobby/cosmetics"):
        return 200, {"owned": ["pet-cat", "pet-dog", "trail-heart", "entry-sakura"], "shopOpen": False, "catalog": [], "storeUrl": "", "petNames": {}}
    return 200, None


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _ws(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        acc = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", acc)
        self.end_headers()
        self.wfile.flush()
        path = self.path.split("?")[0]
        log(f"ws つないだ {path}")
        try:
            if path in ("/", "/core", ""):
                core_loop(self.connection, path)
            else:
                other_loop(self.connection, path)
        except (ConnectionError, OSError):
            pass
        log(f"ws 切れた {path}")
        self.close_connection = True

    def _do(self):
        if self.headers.get("Upgrade", "").lower() == "websocket":
            return self._ws()
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n).decode("utf-8", "replace") if n else ""
        code, res = http_answer(self.path.split("?")[0], body)
        out = json.dumps(res if res is not None else {"ok": True, "path": self.path, "method": self.command, "body": body}, ensure_ascii=False, separators=(",", ":")).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)
        path = self.path.split('?')[0]
        if "webhook" in path:
            path = "/…webhooks/…"  # 道にトークンがある（記録に出さない）
        log(f"http {self.command} {path} {len(body)}B")

    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = _do

    def log_message(self, *a):
        pass


def dump_kinds():
    import time
    while True:
        time.sleep(60)
        with LOCK:
            log("ws-core 数: " + json.dumps(KINDS, ensure_ascii=False))


threading.Thread(target=dump_kinds, daemon=True).start()
http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
