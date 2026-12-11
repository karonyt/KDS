#!/usr/bin/env python3
"""probecmp.py <BDS のログ> <KDS のログ>: IPROBE の行をつないで比べる"""
import json, re, sys
def load(p):
    parts = {}
    for l in open(p, errors="replace"):
        m = re.search(r"IPROBE (\w+) (\d+) (.*)$", l.rstrip("\n"))
        if m: parts.setdefault(m.group(1), {})[int(m.group(2))] = m.group(3)
    return {t: json.loads("".join(v[i] for i in sorted(v))) for t, v in parts.items()}
B, K = load(sys.argv[1]), load(sys.argv[2])
COLS = ["持てる数", "最大耐久", "エンチャント可", "入れ物の枠", "染められる", "ポーション", "食べ物", "クールダウン", "部品", "タグ"]
for tag in sorted(set(B) | set(K)):
    b, k = B.get(tag), K.get(tag)
    if tag == "items":
        n = 0; per = {}
        for id in sorted(set(b) | set(k)):
            x, y = b.get(id), k.get(id)
            if x == y: continue
            n += 1
            if x is None or y is None or not isinstance(x, list) or not isinstance(y, list):
                per.setdefault("有無/エラー", []).append(f"{id}: BDS {str(x)[:60]} / KDS {str(y)[:60]}"); continue
            for i, c in enumerate(COLS):
                if x[i] != y[i]: per.setdefault(c, []).append(f"{id}: BDS {x[i]} / KDS {y[i]}")
        print(f"== items: {len(b)} / {len(k)} 種・違う物 {n}")
        for c, v in per.items():
            print(f"  [{c}] {len(v)} 件"); [print("    " + s[:230]) for s in v[: int(sys.argv[3]) if len(sys.argv) > 3 else 12]]
    elif isinstance(b, dict) and isinstance(k, dict):
        d = [(key, b.get(key), k.get(key)) for key in sorted(set(b) | set(k)) if b.get(key) != k.get(key)]
        print(f"== {tag}: {len(b)} 件・違い {len(d)}")
        for key, x, y in d: print(f"  {key}:\n    BDS {json.dumps(x, ensure_ascii=False)[:400]}\n    KDS {json.dumps(y, ensure_ascii=False)[:400]}")
    else:
        if b == k: print(f"== {tag}: 同じ")
        else:
            print(f"== {tag}: 違う")
            if isinstance(b, list) and isinstance(k, list):
                sb, sk = {json.dumps(x) for x in b}, {json.dumps(x) for x in k}
                print("  BDS だけ:", sorted(sb - sk)[:40]); print("  KDS だけ:", sorted(sk - sb)[:40])
                if sb == sk: print("  （中身は同じで順番が違う）")
            else: print("  BDS", str(b)[:300], "\n  KDS", str(k)[:300])
