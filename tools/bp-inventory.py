#!/usr/bin/env python3
"""行動パック・資源パックに出てくる部品・出来事の応答・filter・Molang の関数を数え、karo が読むか・効くかを並べる（12/8）。

使い方: python3 tools/bp-inventory.py [--vanilla-bp <dir>] [--vanilla-rp <dir>] [--earth-bp <dir>] [--earth-rp <dir>]
  - バニラの行動パックは data/vanilla/1.26.66/bp（版を重ねたもの）。BDS の behavior_packs は __brarchive に固めてあって読めない。
  - バニラの資源パックは bedrock-samples v1.26.60.5 の resource_pack（1.26.66 のタグは無い。JSON だけ sparse で取る:
    git clone --depth 1 --branch v1.26.60.5 --filter=blob:none --sparse https://github.com/Mojang/bedrock-samples.git
    → git sparse-checkout set --no-cone /resource_pack/entity/ /resource_pack/animations/ /resource_pack/animation_controllers/
      /resource_pack/render_controllers/ /resource_pack/attachables/ /resource_pack/particles/ /resource_pack/items/）
  - karo が読むかは src のマッチの腕（"名前" =>）から取る:
      モブの部品 = addon_entities.rs の parse_comps・bp/entity.rs の X::parse と READ_ONLY（読むだけ＝効かない）・goal_of（behavior.*。無ければ効かない）
      filter = bp/filter.rs の t_of、Molang = bp/molang.rs の q_of・math_of、出来事の応答 = addon_entities.rs の parse_event が読むキー
      ブロック・アイテムの部品 = addon_blocks.rs・bp/block.rs・addon_items.rs・bp/item.rs に "minecraft:名前" があるか
  - 資源パックの Molang はクライアントが計算するので、karo に要るのは行動パックの中のものだけ（RP は「クライアント」として別に数える）。

出力: 種類ごとに「名前 バニラの数 Earth の数 karo（効く/読むだけ/読まない）」。Earth で使うものを上に並べる。
"""
import argparse
import collections
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src", "game")


def read(p):
    with open(p, encoding="utf-8", errors="replace") as f:
        return f.read()


def fn_body(src, name):
    """fn name( から、行頭の } までの本文"""
    m = re.search(r"\bfn " + re.escape(name) + r"\b[^{]*\{", src)
    if not m:
        return ""
    i = m.end()
    end = src.find("\n}\n", i)
    end2 = src.find("\n    }\n", i)
    return src[i : end if end > 0 else len(src)]


def arms(body):
    """マッチの腕の文字列（"a" | "b" =>）"""
    out = set()
    for m in re.finditer(r'((?:"[^"\n]+"\s*\|\s*)*"[^"\n]+")\s*(?:if [^=]*)?=>', body):
        for s in re.findall(r'"([^"\n]+)"', m.group(1)):
            out.add(s)
    return out


def karo_oracle():
    ent = read(os.path.join(SRC, "bp", "entity.rs"))
    ae = read(os.path.join(SRC, "addon_entities.rs"))
    flt = read(os.path.join(SRC, "bp", "filter.rs"))
    mol = read(os.path.join(SRC, "bp", "molang.rs"))
    # X::parse の本文（impl X の fn parse）
    xi = ent.find("pub fn parse(&mut self")
    xbody = ent[xi : ent.find("\n    }\n", xi)]
    ro_m = re.search(r"pub const READ_ONLY: &\[&str\] = &\[(.*?)\];", ent, re.S)
    read_only = set(re.findall(r'"([^"]+)"', ro_m.group(1))) if ro_m else set()
    comps = (arms(xbody) | arms(fn_body(ae, "parse_comps")) | arms(fn_body(ent, "on_of"))) - read_only
    # k if k.starts_with("navigation.") のような前方一致の腕
    prefixes = set(re.findall(r'k if k\.starts_with\("([^"]+)"\)', xbody))
    # goal_of の腕 + 先に渡す mv::parse（entity_move.rs の MoveKind）・life::parse（entity/life.rs）の腕。
    # 戦い・狙い（fight.rs）は goal_of の腕で読む
    mv = read(os.path.join(SRC, "bp", "entity_move.rs"))
    lf = read(os.path.join(SRC, "bp", "entity", "life.rs"))
    goals = arms(fn_body(ent, "goal_of")) | arms(fn_body(mv, "parse")) | arms(fn_body(lf, "parse"))
    tests = arms(fn_body(flt, "t_of"))
    queries = arms(fn_body(mol, "q_of"))
    maths = arms(fn_body(mol, "math_of"))
    ev = fn_body(ae, "parse_event")
    ev_keys = set(re.findall(r'v(?:\.get\(|\[)"([a-z_]+)"', ev))
    blk = "".join(read(os.path.join(SRC, f)) for f in ["addon_blocks.rs", "bp/block.rs"])
    itm = "".join(read(os.path.join(SRC, f)) for f in ["addon_items.rs", "bp/item.rs"])
    return {
        "comp": comps,
        "prefix": prefixes,
        "read_only": read_only,
        "goal": goals,
        "test": tests,
        "q": queries,
        "math": maths,
        "event": ev_keys,
        "block": set(re.findall(r'"minecraft:([a-z_.]+)"', blk)),
        "item": set(re.findall(r'"minecraft:([a-z_.]+)"', itm)),
    }


def load_json(p):
    t = read(p).lstrip("\ufeff")
    try:
        return json.loads(t)
    except Exception:
        pass
    # コメントと末尾のカンマを取る
    t = re.sub(r'("(?:\\.|[^"\\])*")|//[^\n]*|/\*.*?\*/', lambda m: m.group(1) or "", t, flags=re.S)
    t = re.sub(r",(\s*[}\]])", r"\1", t)
    try:
        return json.loads(t)
    except Exception:
        return None


def walk(root):
    out = {}
    for dp, _, fs in os.walk(root):
        for f in fs:
            if f.endswith(".json"):
                full = os.path.join(dp, f)
                out[os.path.relpath(full, root)] = full
    return out


MOLANG = re.compile(r"\b(q|query|math)\.([a-z_0-9]+)", re.I)


class Count:
    def __init__(self):
        self.c = {k: collections.Counter() for k in ["comp", "goal", "event", "test", "q", "math", "block", "item", "rp_q"]}

    def strings(self, v, out):
        if isinstance(v, str):
            out.append(v)
        elif isinstance(v, dict):
            for k, x in v.items():
                self.strings(x, out)
        elif isinstance(v, list):
            for x in v:
                self.strings(x, out)

    def filters(self, v):
        if isinstance(v, dict):
            t = v.get("test")
            if isinstance(t, str):
                self.c["test"][t] += 1
            for x in v.values():
                self.filters(x)
        elif isinstance(v, list):
            for x in v:
                self.filters(x)

    def molang(self, v, rp):
        ss = []
        self.strings(v, ss)
        for s in ss:
            for m in MOLANG.finditer(s):
                kind = "math" if m.group(1).lower() == "math" else ("rp_q" if rp else "q")
                if kind == "math" and rp:
                    continue
                self.c[kind][m.group(2).lower()] += 1

    def entity(self, j):
        e = j.get("minecraft:entity") if isinstance(j, dict) else None
        if not isinstance(e, dict):
            return
        groups = [e.get("components") or {}] + list((e.get("component_groups") or {}).values())
        for g in groups:
            if not isinstance(g, dict):
                continue
            for k in g:
                n = k.split(":", 1)[1] if k.startswith("minecraft:") else k
                if n.startswith("behavior."):
                    self.c["goal"][n[len("behavior.") :]] += 1
                else:
                    self.c["comp"][n] += 1
        for ev in (e.get("events") or {}).values():
            self.event(ev)

    def event(self, ev):
        if not isinstance(ev, dict):
            return
        for k, v in ev.items():
            self.c["event"][k] += 1
            if k in ("sequence", "randomize", "first_valid") and isinstance(v, list):
                for x in v:
                    self.event(x)

    def comps(self, j, top, kind):
        d = j.get(top) if isinstance(j, dict) else None
        if not isinstance(d, dict):
            return
        groups = [d.get("components") or {}]
        for p in d.get("permutations") or []:
            if isinstance(p, dict):
                groups.append(p.get("components") or {})
        for g in groups:
            for k in g if isinstance(g, dict) else []:
                n = k.split(":", 1)[1] if k.startswith("minecraft:") else k
                if k.startswith("minecraft:"):
                    self.c[kind][n] += 1

    def file(self, rel, p, rp):
        j = load_json(p)
        if j is None:
            return
        self.molang(j, rp)
        if rp:
            return
        self.filters(j)
        top = rel.replace("\\", "/").split("/")[0]
        if top == "entities":
            self.entity(j)
        elif top == "blocks":
            self.comps(j, "minecraft:block", "block")
        elif top == "items":
            self.comps(j, "minecraft:item", "item")


def status(kind, name, o):
    if kind == "comp":
        if name in o["read_only"]:
            return "読むだけ"
        return "効く" if name in o["comp"] or any(name.startswith(p) for p in o["prefix"]) else "読まない"
    if kind == "goal":
        return "効く" if name in o["goal"] else "読むだけ"
    if kind == "event":
        return "効く" if name in o["event"] or name in ("weight", "filters") else "読まない"
    if kind == "test":
        return "効く" if name in o["test"] else "読まない"
    if kind == "q":
        return "効く" if name in o["q"] else "読まない"
    if kind == "math":
        return "効く" if name in o["math"] else "読まない"
    if kind in ("block", "item"):
        return "読む" if name in o[kind] else "読まない"
    if kind == "rp_q":
        return "クライアント"
    return "?"


TITLE = {
    "comp": "モブの部品（behavior 以外）",
    "goal": "モブの振る舞い（behavior.*）",
    "event": "出来事の応答",
    "test": "filter の test",
    "q": "Molang の query（行動パック）",
    "math": "Molang の math（行動パック）",
    "block": "ブロックの部品",
    "item": "アイテムの部品",
    "rp_q": "Molang の query（資源パック。クライアントが計算）",
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--vanilla-bp", default=os.path.join(ROOT, "data", "vanilla", "1.26.66", "bp"))
    ap.add_argument("--vanilla-rp", default="/srv/bulk/work/bedrock-samples-1.26.60/resource_pack")
    ap.add_argument("--earth-bp", default="/srv/bulk/work/earth-bp")
    ap.add_argument("--earth-rp", default="/srv/bulk/work/earth-rp")
    ap.add_argument("--all", action="store_true", help="効くものも出す")
    a = ap.parse_args()
    o = karo_oracle()
    van, earth = Count(), Count()
    for rel, p in walk(a.vanilla_bp).items():
        van.file(rel, p, False)
    if os.path.isdir(a.vanilla_rp):
        for rel, p in walk(a.vanilla_rp).items():
            van.file(rel, p, True)
    for d in sorted(os.listdir(a.earth_bp)):
        base = os.path.join(a.earth_bp, d)
        if os.path.isdir(base):
            for rel, p in walk(base).items():
                earth.file(rel, p, False)
    if os.path.isdir(a.earth_rp):
        for rel, p in walk(a.earth_rp).items():
            earth.file(rel, p, True)
    total = collections.Counter()
    for kind in TITLE:
        names = set(van.c[kind]) | set(earth.c[kind])
        rows = []
        for n in names:
            st = status(kind, n, o)
            total[(kind, st)] += 1
            if st in ("効く", "読む") and not a.all:
                continue
            rows.append((-(earth.c[kind][n] > 0), -earth.c[kind][n], -van.c[kind][n], n, st))
        rows.sort()
        ok = sum(1 for n in names if status(kind, n, o) in ("効く", "読む"))
        print(f"## {TITLE[kind]}: {len(names)} 種（karo が効く/読む {ok}）")
        for _, e, v, n, st in rows:
            print(f"{n}\tバニラ {-v}\tEarth {-e}\t{st}")
        print()


if __name__ == "__main__":
    main()
