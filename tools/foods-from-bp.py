#!/usr/bin/env python3
"""BDS の behavior_packs/items（data/vanilla/<版>/bp/items）から、食べ物の表 foods.json を作る。
使い方: python3 tools/foods-from-bp.py data/vanilla/1.26.66
BDS の古い識別子（fish・muttonRaw など）は、アイテムの名前（cod・mutton など）に直す。
"""
import json, os, sys

RENAME = {
    "minecraft:fish": "minecraft:cod",
    "minecraft:cooked_fish": "minecraft:cooked_cod",
    "minecraft:clownfish": "minecraft:tropical_fish",
    "minecraft:muttonRaw": "minecraft:mutton",
    "minecraft:muttonCooked": "minecraft:cooked_mutton",
    "minecraft:melon": "minecraft:melon_slice",
    "minecraft:appleEnchanted": "minecraft:enchanted_golden_apple",
}
# saturation_modifier の名前 → 倍率（Bedrock のアドオン文書の値）
MOD = {"poor": 0.1, "low": 0.3, "normal": 0.6, "good": 0.8, "max": 1.0, "supernatural": 1.2}

d = sys.argv[1]
out = []
for f in sorted(os.listdir(os.path.join(d, "bp", "items"))):
    try:
        j = json.load(open(os.path.join(d, "bp", "items", f), encoding="utf-8"))
    except (UnicodeDecodeError, ValueError):
        continue  # JSON でない物（暗号化など）は飛ばす
    it = j.get("minecraft:item", {})
    c = it.get("components", {})
    food = c.get("minecraft:food")
    if not food:
        continue
    ident = it["description"]["identifier"]
    m = food.get("saturation_modifier", "normal")
    m = MOD[m] if isinstance(m, str) else float(m)
    conv = food.get("using_converts_to")
    out.append({
        "name": RENAME.get(ident, ident),
        "use_ticks": c.get("minecraft:use_duration", 32),
        "nutrition": food.get("nutrition", 0),
        "saturation_modifier": m,
        "can_always_eat": food.get("can_always_eat", False),
        "converts_to": ("minecraft:" + conv) if conv and ":" not in conv else conv,
        "effects": [{"name": e["name"], "chance": e.get("chance", 1.0), "seconds": e.get("duration", 0), "amplifier": e.get("amplifier", 0)} for e in food.get("effects", [])],
        "remove_effects": food.get("remove_effects", []),
        "on_use": food.get("on_use_action"),
    })
json.dump(out, open(os.path.join(d, "foods.json"), "w"), ensure_ascii=False, indent=0)
print(len(out), "品")
