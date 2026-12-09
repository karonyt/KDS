#!/usr/bin/env python3
"""dragonfly.json に無い新しいブロック（add-bds-blocks.py が block_states.nbt に足したもの）の性質を、
同じ形の既存ブロックを型にして足す。硬さ・爆発への強さ・効く道具は bp/blocks/*.json（BDS の定義）から。

    python3 -I tools/build-all/add-bds-block-props.py <dragonfly.json> <block_states.nbt> <bp/blocks>

型: _stairs → normal_stone_stairs・_double_slab → white_concrete_double_slab・_slab → white_concrete_slab・
    _wall → cobblestone_wall・_pillar → quartz_pillar・もろい氷 → ice（何も落とさない）・ほかは calcite（立方体）。
当たり判定・光の通し方は型のまま、ドロップは自分自身（二重ハーフはハーフ 2 個）。爆発への強さは dragonfly の単位（BDS の値 ÷ 5）。
"""
import glob, json, os, re, sys

df_path, nbt_path, bp = sys.argv[1:4]
df = json.load(open(df_path))
have = {b["name"] for b in df["blocks"]}
by = {}
for b in df["blocks"]:
    by.setdefault(b["name"], []).append(b)


def read_states(b):
    i = 0
    out = []

    def vu():
        nonlocal i
        r = s = 0
        while True:
            x = b[i]; i += 1; r |= (x & 0x7F) << s; s += 7
            if x < 0x80:
                return r

    def st():
        nonlocal i
        n = vu(); v = b[i:i + n].decode(); i += n
        return v

    def tag(t):
        nonlocal i
        if t == 1:
            v = b[i]; i += 1; return ("byte", v)
        if t == 3:
            u = vu(); return ("int", (u >> 1) ^ -(u & 1))
        if t == 8:
            return ("string", st())
        if t == 10:
            d = {}
            while True:
                tt = b[i]; i += 1
                if tt == 0:
                    return ("compound", d)
                k = st(); d[k] = tag(tt)
        raise ValueError(t)

    while i < len(b):
        t = b[i]; i += 1; st(); c = tag(t)[1]
        out.append((c["name"][1], c.get("states", ("compound", {}))[1]))
    return out


def template(name):
    n = name.removeprefix("minecraft:")
    if n.endswith("_stairs"):
        return "minecraft:normal_stone_stairs"
    if n.endswith("_double_slab"):
        return "minecraft:white_concrete_double_slab"
    if n.endswith("_slab"):
        return "minecraft:white_concrete_slab"
    if n.endswith("_wall"):
        return "minecraft:cobblestone_wall"
    if n.endswith("_pillar"):
        return "minecraft:quartz_pillar"
    if n == "brittle_ice":
        return "minecraft:ice"
    return "minecraft:calcite"


def key(states):
    return frozenset((s["k"], s["v"]) for s in (states or []))


def bp_def(name):
    n = name.removeprefix("minecraft:")
    for p in glob.glob(os.path.join(bp, n + "*.json")):
        try:
            d = json.load(open(p))["minecraft:block"]
        except Exception:
            continue
        if d["description"]["identifier"] == name:
            return d
    return None


drops = {}


def drop_index(item, count):
    k = (item, count)
    if k not in drops:
        df["drop_table"].append([{"items": [{"name": item, "count": count}], "p": 1}])
        drops[k] = len(df["drop_table"]) - 1
    return drops[k]


added = {}
missing_tpl = set()
for name, st in read_states(open(nbt_path, "rb").read()):
    if name in have:
        continue
    states = [{"k": k, "t": t, "v": v} for k, (t, v) in sorted(st.items())] or None
    tname = template(name)
    tpl = next((x for x in by.get(tname, []) if key(x["states"]) == key(states)), None)
    if tpl is None:
        missing_tpl.add((name, tname))
        tpl = by[tname][0]
    e = json.loads(json.dumps(tpl))
    e["name"] = name
    e["states"] = states
    d = bp_def(name)
    if d:
        c = d["components"]
        iv = d["description"].get("internal_vanilla_data", {})
        if "minecraft:destructible_by_mining" in c:
            e["hardness"] = c["minecraft:destructible_by_mining"].get("base_time_to_destroy", e["hardness"])
        if "minecraft:destructible_by_explosion" in c:
            e["blast"] = c["minecraft:destructible_by_explosion"].get("explosion_resistance", e["blast"] * 5) / 5
        tools = [m.group(1) for t in c.get("minecraft:tags", []) if (m := re.match(r"minecraft:is_(\w+)_item_destructible", t))]
        if tools:
            e["effective"] = tools
            if iv.get("requires_correct_tool_for_drops"):
                e["harvest"] = {t: 1 for t in tools}
            else:
                e["harvest"] = {"axe": 1, "hand": 0, "hoe": 1, "pickaxe": 1, "shears": 0, "shovel": 1, "sword": 1}
    if name == "minecraft:brittle_ice":
        e.pop("drops", None)
    else:
        n = name.removeprefix("minecraft:")
        item, count = (name.replace("_double_slab", "_slab"), 2) if n.endswith("_double_slab") else (name, 1)
        i = drop_index(item, count)
        e["drops"] = {"hand": i, "shears": i, "silk": i}
    df["blocks"].append(e)
    added[name] = added.get(name, 0) + 1
# アイテムの重なる数: dragonfly・minecraft-data（1.26.60）に無い 1.26.70 のアイテム（bp/items/ice_ball.json の max_stack_size 16・レコードは 1）
NEW_ITEMS = {"minecraft:ice_ball": 16, "minecraft:music_disc_flurry": 1}
items = {x["name"] for x in df["items"]}
n_items = 0
for name, ms in NEW_ITEMS.items():
    if name not in items:
        df["items"].append({"name": name, "max_count": ms, "durability": -1})
        n_items += 1
json.dump(df, open(df_path, "w"), separators=(",", ":"), ensure_ascii=False)
print(f"dragonfly.json: 性質を足したブロック {len(added)} 個（状態 {sum(added.values())}）・重なる数を足したアイテム {n_items} 個" + (f"・型に同じ状態が無かったもの {sorted(missing_tpl)[:6]}" if missing_tpl else ""))
