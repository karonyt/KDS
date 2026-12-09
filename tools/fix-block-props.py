#!/usr/bin/env python3
"""dragonfly.json の、dragonfly に無いブロック（硬さ -1・中身の詰まった立方体になっているもの）を
PrismarineJS/minecraft-data（MIT。bedrock/1.26.60 の blocks.json・blockStates.json・blockCollisionShapes.json・items.json）で埋める。

使い方: fix-block-props.py <dragonfly.json> <minecraft-data のフォルダ>
- 硬さ・爆発への強さ・光・光を通すか・当たり判定（状態ごと）・効く道具・掘るのに要る道具・ドロップ（自分の表に足す）を入れる。
- minecraft-data でも -1 のもの（岩盤・バリアなど）と、液体・火・空気・ポータルはそのまま。
"""
import json
import sys

df_path, md = sys.argv[1], sys.argv[2]
df = json.load(open(df_path))
blocks = {b["name"]: b for b in json.load(open(f"{md}/blocks.json"))}
states = json.load(open(f"{md}/blockStates.json"))
shapes = json.load(open(f"{md}/blockCollisionShapes.json"))
items = {x["id"]: x["name"] for x in json.load(open(f"{md}/items.json"))}

KEEP = {"air", "water", "flowing_water", "lava", "flowing_lava", "fire", "soul_fire", "portal", "end_portal", "end_gateway", "moving_block", "bubble_column"}
ALL_TOOLS = {"axe": 1, "hand": 0, "hoe": 1, "pickaxe": 1, "shears": 0, "shovel": 1, "sword": 1}


def norm(v):
    if isinstance(v, bool):
        return int(v)
    return v


def key_df(st):
    return frozenset((s["k"], norm(s["v"])) for s in (st or []))


def key_md(st):
    return frozenset((k, norm(v["value"])) for k, v in (st or {}).items())


# 名前 → (状態 → その状態の番号 - minStateId)
by_name = {}
for i, s in enumerate(states):
    by_name.setdefault(s["name"], {})[key_md(s["states"])] = i

drop_index = {}


def drop_for(name):
    if name in drop_index:
        return drop_index[name]
    idx = len(df["drop_table"])
    df["drop_table"].append([{"items": [{"name": "minecraft:" + name, "count": 1}], "p": 1}])
    drop_index[name] = idx
    return idx


fixed = set()
nostate = 0
for e in df["blocks"]:
    if e.get("hardness", -1) != -1:
        continue
    n = e["name"].removeprefix("minecraft:")
    b = blocks.get(n)
    if n in KEEP or b is None or b.get("hardness") in (None, -1):
        continue
    e["hardness"] = b["hardness"]
    e["blast"] = b.get("resistance", b["hardness"])
    if b.get("emitLight"):
        e["light"] = b["emitLight"]
    if b.get("transparent"):
        e["diffuse"] = b.get("filterLight", 0)
    mats = (b.get("material") or "").split(";")
    eff = [m.split("/")[1] for m in mats if m.startswith("mineable/")]
    if eff:
        e["effective"] = eff
    if b.get("harvestTools"):
        e["harvest"] = {t: 1 for t in (eff or ["pickaxe"])}
    else:
        e["harvest"] = dict(ALL_TOOLS)
    # 当たり判定（状態ごと）
    sh = shapes["blocks"].get(n)
    if isinstance(sh, list):
        i = by_name.get(n, {}).get(key_df(e.get("states")))
        if i is None:
            nostate += 1
            sh = sh[0]
        else:
            sh = sh[i - b["minStateId"]] if 0 <= i - b["minStateId"] < len(sh) else sh[0]
    boxes = shapes["shapes"].get(str(sh), []) if sh is not None else []
    e["boxes"] = boxes
    full = boxes == [[0, 0, 0, 1, 1, 1]]
    e["solid"] = [full] * 6
    # ドロップ
    d = [items.get(x) for x in b.get("drops", [])]
    d = [x for x in d if x]
    if d:
        idx = drop_for(d[0])
        e["drops"] = {"hand": idx, "silk": drop_for(n) if n in items.values() else idx, "shears": idx}
    else:
        e.pop("drops", None)
    fixed.add(n)

# dragonfly に無いアイテムの重なる数（盾・メイス・トライデント・ボート・トロッコ・鞍・魚入りバケツ = 1、吊り看板・卵 = 16 など）。
# 無いと karo は 64 個重ねてしまう（12/9: 鞍が 1 枠に 2 個）
have = {x["name"] for x in df["items"]}
stack_added = 0
for x in json.load(open(f"{md}/items.json")):
    n = "minecraft:" + x["name"]
    if n not in have and x.get("stackSize", 64) != 64:
        df["items"].append({"name": n, "max_count": x["stackSize"], "durability": -1})
        stack_added += 1
print(f"重なる数を足したアイテム: {stack_added} 種")

json.dump(df, open(df_path, "w"), separators=(",", ":"))
print(f"埋めた: {len(fixed)} 種（状態が合わず最初の形を使ったもの {nostate} 件）")
left = sorted({e["name"] for e in df["blocks"] if e.get("hardness", -1) == -1})
print(f"-1 のまま: {len(left)} 種: {left}")
