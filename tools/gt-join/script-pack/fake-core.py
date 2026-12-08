#!/usr/bin/env python3
"""偽の Core（gt-join script・earth の試験用）。どのパスにも {"ok":true,...} を返し、来たものを標準エラーに記録する。
使い方: fake-core.py <ポート>   サーバーは KARO_SCRIPT_HTTP_TO=http://127.0.0.1:<ポート> で全部ここへ向ける。"""
import json, sys, http.server

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 39329


class H(http.server.BaseHTTPRequestHandler):
    def _do(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n).decode("utf-8", "replace") if n else ""
        out = json.dumps({"ok": True, "path": self.path, "method": self.command, "body": body}, ensure_ascii=False, separators=(",", ":")).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)
        sys.stderr.write(f"fake-core: {self.command} {self.path} {len(body)}B\n")
        sys.stderr.flush()

    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = _do

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
