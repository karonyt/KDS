#!/usr/bin/env python3
"""偽の Core（carry-real 試験だけ）。PlayerDB（/save /load）とログイン鯖（/getserver /update /serverready）を覚える。
ほかのパスは {"ok":true}。段階は <dir>/phase のファイル（GET /carryreal/phase で返す）。
/update のあとの最初の /save で <dir>/moved を書く（移動の保存が済んだ印）。使い方: fake-core.py <ポート> <dir>"""
import json, os, sys, threading, http.server

PORT, D = int(sys.argv[1]), sys.argv[2]
LOCK = threading.Lock()
SERVER, DATA = {}, {}
# PRELOAD=<save-N.json>: その保存を持ち、行き先を PRELOAD_SERVER（既定 hunterdungeon）にして始める（前の形の karo:carry を読む試験）
if os.environ.get("PRELOAD"):
    b = json.load(open(os.environ["PRELOAD"]))
    DATA[b["playerName"]] = b["data"]; SERVER[b["playerName"]] = os.environ.get("PRELOAD_SERVER", "hunterdungeon")
ST = {"pending": False, "n": 0}

def log(s):
    sys.stderr.write(s + "\n"); sys.stderr.flush()

class H(http.server.BaseHTTPRequestHandler):
    def reply(self, code, obj):
        out = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers(); self.wfile.write(out)

    def _do(self):
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n).decode("utf-8", "replace") if n else ""
        try: body = json.loads(raw) if raw else {}
        except Exception: body = {}
        p = self.path.split("?")[0]
        with LOCK:
            if p == "/carryreal/phase":
                ph = open(f"{D}/phase").read().strip() if os.path.exists(f"{D}/phase") else ""
                return self.reply(200, {"phase": ph})
            if p == "/getserver":
                sid = SERVER.get(body.get("player_name"), "karoearth")
                log(f"fake-core: getserver {body.get('player_name')} -> {sid}")
                return self.reply(200, {"server_id": sid})
            if p == "/update":
                SERVER[body.get("player_name")] = body.get("server_id"); ST["pending"] = True
                log(f"fake-core: update {body.get('player_name')} -> {body.get('server_id')}")
                return self.reply(200, {"ok": True})
            if p == "/serverready":
                return self.reply(200, {"server_id": body.get("server_id"), "ready": True})
            if p == "/save":
                name = body.get("playerName"); DATA[name] = body.get("data")
                ST["n"] += 1
                open(f"{D}/save-{ST['n']}.json", "w").write(json.dumps(body, ensure_ascii=False))
                inv = len([x for x in ((body.get("data") or {}).get("inventory") or {}).get("contents", []) if x])
                log(f"fake-core: save {ST['n']} {name} {len(raw)}B 持ち物 {inv} 品 lastServer={(body.get('data') or {}).get('lastServer')} {'(移動)' if ST['pending'] else ''}")
                if ST["pending"]:
                    ST["pending"] = False
                    open(f"{D}/moved", "a").write(f"{ST['n']}\n")
                return self.reply(200, {"ok": True})
            if p == "/load":
                d = DATA.get(body.get("playerName"))
                log(f"fake-core: load {body.get('playerName')} -> {'あり' if d else '無し'}")
                if d is None: return self.reply(404, {"error": "not found"})
                return self.reply(200, d)
        log(f"fake-core: {self.command} {p} {len(raw)}B")
        return self.reply(200, {"ok": True, "path": p})

    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = _do
    def log_message(self, *a): pass

http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
