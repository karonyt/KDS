#!/usr/bin/env python3
"""gen.py <BDS の IPROBE を集めた JSON（probecmp.py と同じ読み方で作った probe-bds.json）>
BDS で測った「スクリプトから見えるアイテムの性質」を data/vanilla/1.26.66/bds_item_script.json に書く。
1 件 = 名前 → [最大耐久(-1 なし), エンチャント可, 染められる, 食べ物の部品, クールダウン [組, tick] か 0, タグ, 重さ, 堆肥の確率(-1 なし), 付くエンチャント]
測ったのは BDS 1.26.70.3（ItemProbe パック）。"""
import json, sys, os
B = json.load(open(sys.argv[1]))
out = {}
for id, r in sorted(B["items"].items()):
    if not id.startswith("minecraft:"):
        continue
    m = B["more"][id]
    out[id] = [r[1], r[2], r[4], r[6], m.get("cd", 0), [t for t in r[9].split(",") if t], m.get("w", 0), m.get("comp", -1), B["mat"].get(id, "")]
p = os.path.join(os.path.dirname(__file__), "../../../data/vanilla/1.26.66/bds_item_script.json")
json.dump({"potions": B["potions"], "items": out}, open(p, "w"), separators=(",", ":"), ensure_ascii=False)
print(len(out), os.path.getsize(p))
