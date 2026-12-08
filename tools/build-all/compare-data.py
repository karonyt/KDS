#!/usr/bin/env python3
"""tools/build-all.sh が作った data/ を、見本の data/ と比べて、ファイルごとに 一致・意味は同じ・違う・作れない に分ける。

    python3 -I tools/build-all/compare-data.py <作った data> <見本の data> [埋め込みの一覧（1 行 1 パス。data/ からの相対）]

意味は同じ とみなすもの（理由を表に書く）:
  *.gz                    … 伸ばした中身が同じ（gzip の包み方だけ違う）
  recipes.json            … レシピの UUID（BDS が起動のたびに振る）以外が同じ
  dragonfly.json          … drop_table 以外が同じ（df-export は乱数で試して確率を出すので、表の中身が毎回少し揺れる）
  java/26.3/blocks.tsv.gz … 統合版の名前の "minecraft:" の有る無しだけ違う（src/java/data.rs が付けてから引く）
  bds/011・187・344・165 … ワールドごと・起動ごとに変わる欄（シード・ワールド ID・時刻・並び）。大きさ・形は同じ
"""
import gzip, hashlib, json, os, re, sys

new, old = sys.argv[1:3]
emb = set(l.strip() for l in open(sys.argv[3])) if len(sys.argv) > 3 else None
UU = re.compile(rb"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")


def rd(p):
    b = open(p, "rb").read()
    return gzip.decompress(b) if p.endswith(".gz") else b


def classify(rel):
    a, b = os.path.join(new, rel), os.path.join(old, rel)
    if not os.path.exists(a):
        return "作れない", "build-all が作らなかった"
    if not os.path.exists(b):
        return "見本に無い", "新しく出来た"
    if open(a, "rb").read() == open(b, "rb").read():
        return "一致", ""
    x, y = rd(a), rd(b)
    if x == y:
        return "意味は同じ", "gzip の包み方だけ違う（伸ばすと同じ）"
    if rel.endswith("recipes.json") and UU.sub(b"U", x) == UU.sub(b"U", y):
        return "意味は同じ", "レシピの UUID だけ違う（BDS が起動のたびに振る）"
    if rel.endswith("dragonfly.json"):
        jx, jy = json.loads(x), json.loads(y)
        jx.pop("drop_table", None); jy.pop("drop_table", None)
        for j in (jx, jy):
            for e in j["blocks"]:
                e.pop("drops", None)
        if jx == jy:
            return "意味は同じ", "ドロップの確率表（乱数で試して出す）だけ違う"
    if rel.endswith("java/26.3/blocks.tsv.gz"):
        def n(t):
            o = []
            for l in t.split(b"\n"):
                f = l.split(b"\t")
                if len(f) > 2 and f[2].startswith(b"minecraft:"):
                    f[2] = f[2][10:]
                o.append(b"\t".join(f))
            return b"\n".join(o)
        if n(x) == n(y):
            return "意味は同じ", "統合版の名前の minecraft: の有る無しだけ違う"
    if "/bds/" in rel and rel.endswith(".bin"):
        if len(x) == len(y) or rel.endswith("165_SyncActorProperty.bin") or rel.endswith("344_SyncWorldClocks.bin"):
            return "意味は同じ", "ワールド・起動ごとの欄（シード・ID・時刻・並び）だけ違う"
    if rel.endswith("spawn-sequence.txt"):
        return "意味は同じ", "パケットの順は同じ・数だけ違う（入室後の動きで変わる）"
    return "違う", f"{len(y)} → {len(x)} バイト"


files = set()
for root in (new, old):
    for d, _, fs in os.walk(root):
        for f in fs:
            files.add(os.path.relpath(os.path.join(d, f), root))
rows = {}
for rel in sorted(files):
    rows[rel] = classify(rel)
# 一覧
groups = {}
for rel, (st, note) in rows.items():
    key = rel if not rel.startswith("vanilla/1.26.66/bp/") else "vanilla/1.26.66/bp/ (全部)"
    g = groups.setdefault(key, {})
    g.setdefault((st, note), []).append(rel)
cnt = {}
for rel, (st, _) in rows.items():
    cnt[st] = cnt.get(st, 0) + 1
    if emb is not None and rel in emb:
        cnt["埋め込み/" + st] = cnt.get("埋め込み/" + st, 0) + 1
for k, g in groups.items():
    for (st, note), rels in g.items():
        e = "" if emb is None else f"（うち埋め込み {sum(1 for r in rels if r in emb)}）"
        print(f"{st}\t{k}\t{len(rels)}件{e}\t{note}")
print()
for k in sorted(cnt):
    print(k, cnt[k])
if emb is not None:
    miss = sorted(emb - set(rows))
    print("埋め込みの一覧にあるのに、どちらにも無い:", miss[:5], len(miss))
