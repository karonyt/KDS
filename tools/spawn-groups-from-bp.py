#!/usr/bin/env python3
"""BDS の behavior_packs（data/vanilla/<版>/bp/entities）から、湧いたとき（minecraft:entity_spawned）に足される
component_groups を、大人と子供の 2 通りで書き出す（spawn_groups.json）。groups はそのモブの全部のグループの名前。
karo-world export が、karo-server の保存したモブ（definitions が自分の名前だけ）を BDS へ戻すときに、
BDS が書くのと同じ形の definitions（"+minecraft:cow", "+minecraft:cow_adult" など）にするために使う。

使い方: python3 -I tools/spawn-groups-from-bp.py data/vanilla/1.26.66

選び方（tools/mobs-from-bp.py と同じ考え）:
- randomize: 子供かどうか（グループ名に baby/child が入るか）が合う枝のうち、重みのいちばん大きいもの
- first_valid: 条件（filters）が通る最初のもの
- sequence: 条件が通るものを全部（条件はバイオームによるものだけ通らないとみなす）
- trigger: その名前の event をたどる
"""
import json
import os
import sys


def is_baby(groups):
    return any("baby" in g or "child" in g for g in groups)


def passes(item):
    """条件は、湧いた場所（バイオーム）によるもの以外は通るとみなす（湧いたばかりのモブ）。"""
    return "has_biome_tag" not in json.dumps(item.get("filters", {}))


def resolve(node, events, baby, depth=0):
    """node を通って足されるグループ（順番つき）。"""
    out = []
    if depth > 12 or not isinstance(node, dict):
        return out
    add = node.get("add", {}).get("component_groups", [])
    out += [g for g in add if g not in out]
    trig = node.get("trigger")
    if isinstance(trig, dict):
        trig = trig.get("event")
    if isinstance(trig, str) and trig in events:
        for g in resolve(events[trig], events, baby, depth + 1):
            if g not in out:
                out.append(g)
    for item in node.get("sequence", []):
        if not passes(item):
            continue
        for g in resolve(item, events, baby, depth + 1):
            if g not in out:
                out.append(g)
    fv = node.get("first_valid")
    if fv:
        for item in fv:
            if passes(item):
                for g in resolve(item, events, baby, depth + 1):
                    if g not in out:
                        out.append(g)
                break
    rnd = node.get("randomize")
    if rnd:
        cands = [(item.get("weight", 1), resolve(item, events, baby, depth + 1)) for item in rnd]
        good = [c for c in cands if is_baby(c[1]) == baby] or cands
        best = max(good, key=lambda c: c[0])
        for g in best[1]:
            if g not in out:
                out.append(g)
    return out


def main():
    d = sys.argv[1]
    out = {}
    ents = os.path.join(d, "bp", "entities")
    for f in sorted(os.listdir(ents)):
        if not f.endswith(".json"):
            continue
        try:
            j = json.load(open(os.path.join(ents, f), encoding="utf-8"))
        except Exception as e:
            print(f"読めない {f}: {e}", file=sys.stderr)
            continue
        e = j.get("minecraft:entity", {})
        ident = e.get("description", {}).get("identifier")
        if not ident:
            continue
        events = e.get("events") or {}
        sp = events.get("minecraft:entity_spawned")
        groups = set((e.get("component_groups") or {}).keys())
        if not sp:
            out[ident] = {"adult": [], "baby": [], "groups": sorted(groups)}
            continue
        adult = [g for g in resolve(sp, events, False) if g in groups]
        baby = [g for g in resolve(sp, events, True) if g in groups]
        out[ident] = {"adult": adult, "baby": baby, "groups": sorted(groups)}
    path = os.path.join(d, "spawn_groups.json")
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(out, fh, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    print(f"{path}: {len(out)} 種")


if __name__ == "__main__":
    main()
