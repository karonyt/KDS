#!/usr/bin/env python3
"""BDS の behavior_packs の recipe_furnace を、かまどの表（furnace.json）にする。

使い方: python3 tools/furnace-recipes.py data/vanilla/1.26.66
  入力: <dir>/bp/recipes/*.json（tools/vanilla-pack.py で展開したもの）・<dir>/dragonfly.json（アイテム名）
  出力: <dir>/furnace.json  [{"id": identifier, "in": 名前, "in_meta": -1 か数, "out": 名前, "out_meta": 数, "count": 数, "tags": [...]}]
タグの入力（minecraft:logs_that_burn）は、燃える木の原木・木・皮をはいだものに広げる。
"""
import json, os, sys, glob

d = sys.argv[1]
items = {i["name"] for i in json.load(open(os.path.join(d, "dragonfly.json")))["items"]}
WOODS = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak", "poplar"]
TAGS = {
    "minecraft:logs_that_burn": [f"minecraft:{p}{w}_{k}" for w in WOODS for k in ("log", "wood") for p in ("", "stripped_")],
}


# 昔の名前（BDS のレシピに残っている。アイテム表は今の名前だけなので、そのままだと焼けない: 羊肉・タラ・馬鎧・染料 3 つ）
OLD = {
    "minecraft:muttonRaw": "minecraft:mutton",
    "minecraft:muttonCooked": "minecraft:cooked_mutton",
    "minecraft:fish": "minecraft:cod",
    "minecraft:cooked_fish": "minecraft:cooked_cod",
    "minecraft:horsearmorgold": "minecraft:golden_horse_armor",
    "minecraft:horsearmoriron": "minecraft:iron_horse_armor",
    "minecraft:chorus_fruit_popped": "minecraft:popped_chorus_fruit",
}
OLD_DYE = {2: "minecraft:green_dye", 4: "minecraft:lapis_lazuli", 10: "minecraft:lime_dye"}


def split(s):
    # "minecraft:coal:1" → ("minecraft:coal", 1)
    parts = s.split(":")
    if len(parts) == 3 and parts[2].isdigit():
        return parts[0] + ":" + parts[1], int(parts[2])
    return s, 0


out = []
for f in sorted(glob.glob(os.path.join(d, "bp", "recipes", "*.json"))):
    try:
        r = json.load(open(f)).get("minecraft:recipe_furnace")
    except Exception:
        continue
    if not r:
        continue
    tags = [t for t in r.get("tags", []) if t != "deprecated"]
    if not tags:
        continue
    inp, outp = r["input"], r["output"]
    if isinstance(outp, dict):
        oname, ometa, count = outp["item"], outp.get("data", 0), outp.get("count", 1)
    else:
        oname, ometa = split(outp)
        count = 1
    # 炭は 1.26 では別のアイテム
    if oname == "minecraft:coal" and ometa == 1 and "minecraft:charcoal" in items:
        oname, ometa = "minecraft:charcoal", 0
    ins = []
    if isinstance(inp, dict) and "tag" in inp:
        ins = [(n, -1) for n in TAGS.get(inp["tag"], []) if n in items]
    elif isinstance(inp, dict):
        ins = [(inp["item"], inp.get("data", -1))]
    else:
        n, m = split(inp)
        ins = [(n, m if ":" in inp.split("minecraft:", 1)[-1] else -1)]
    if oname == "minecraft:dye" and ometa in OLD_DYE:
        oname, ometa = OLD_DYE[ometa], 0
    oname = OLD.get(oname, oname)
    ins = [(OLD.get(n, n), m) for n, m in ins]
    for n, m in ins:
        out.append({"id": r["description"]["identifier"], "in": n, "in_meta": m, "out": oname, "out_meta": ometa, "count": count, "tags": tags})
for n in sorted({r[k] for r in out for k in ("in", "out")} - items):
    if any(c.isupper() for c in n) or n in ("minecraft:dye", "minecraft:fish", "minecraft:cooked_fish"):
        print("  昔の名前が残っている:", n)
json.dump(out, open(os.path.join(d, "furnace.json"), "w"), ensure_ascii=False, indent=0)
print(f"furnace.json: {len(out)} 件")
