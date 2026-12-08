#!/usr/bin/env python3
"""bp/entities の minecraft:ambient_sound_interval から、鳴き声の表 ambient_sounds.json を作る（src/game/mobs/ambient.rs が読む）。

    python3 -I tools/build-all/ambient-sounds.py <bp フォルダ> <出力.json>

値: value（間隔）・range・event（event_name）。event_names の条件が query.is_baby なら baby、query.head_is_in_water なら water、
query.is_using_item なら using に、その event_name を入れる（そのほかの条件は読まない）。モブの本体の components だけを見る。
"""
import glob, json, os, sys

bp, out = sys.argv[1:3]
res = {}
for f in sorted(glob.glob(os.path.join(bp, "entities", "*.json"))):
    e = json.load(open(f)).get("minecraft:entity", {})
    a = e.get("components", {}).get("minecraft:ambient_sound_interval")
    if a is None:
        continue
    o = {"value": a.get("value", 8.0), "range": a.get("range", 16.0), "event": a.get("event_name", "ambient")}
    for n in a.get("event_names", []):
        c = n.get("condition", "").strip()
        k = {"query.is_baby": "baby", "query.head_is_in_water": "water", "query.is_using_item": "using"}.get(c)
        if k:
            o[k] = n["event_name"]
    res[e["description"]["identifier"]] = o
with open(out, "w") as f:
    json.dump(res, f, indent=0, sort_keys=True, ensure_ascii=False)
print("鳴き声", len(res), "種")
