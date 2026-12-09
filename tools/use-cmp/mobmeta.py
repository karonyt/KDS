#!/usr/bin/env python3
"""モブの見た目の値の点検: 全モブを summon して、AddActor の metadata（大きさ・幅・高さ・種類・フラグ…）を BDS と KDS で比べる。

    python3 tools/use-cmp/mobmeta.py gen data/vanilla/1.26.66/mobs.json 2700 30 36 > cmds-bds.txt   # BDS 用
    python3 tools/use-cmp/mobmeta.py gen data/vanilla/1.26.66/mobs.json 2700 3 6 > cmds-kds.txt     # KDS 用
      → KARO_SHOW_META=1 KARO_CMD_GAP=200 で gt-join-2670 の cmd モードに流す（2 分ほど）
    python3 tools/use-cmp/mobmeta.py check data/vanilla/1.26.66/mobs.json bds.log kds.log

- 1 種類につき 3 体。個体ごとに変わる値（種類・色・乱数の種）は「どれかが同じなら同じ」と数える。
- フラグ（0 番・92 番）は、立っているビットの番号で比べる。
- 見ない番号: 乱数や時刻で変わるもの（下の NOISE）。
"""
import json, re, sys
from collections import defaultdict

mode, path = sys.argv[1], sys.argv[2]
SKIP = {"ender_dragon", "wither", "ender_crystal", "tnt_minecart", "xp_orb", "tripod_camera", "villager_v2", "zombie_villager_v2"}
ids = sorted(k.replace("minecraft:", "") for k in json.load(open(path))["mobs"].keys())
ids = [i for i in ids if i not in SKIP]
# 7 air・42 max_air・58/59 の時刻・121 の乱数など、個体や時刻で変わる番号
NOISE = {7, 42, 5, 6, 37, 126}
N = 3

if mode == "gen":
    x0, na, nw = int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5])
    c = ["say a"] * na + ["weather clear", "gamemode creative", "gamerule domobspawning false", "gamerule mobgriefing false", "time set noon", "gamerule dodaylightcycle false", f"tp @s {x0}.5 181 0.5"] + ["say w"] * nw
    c += [f"fill {x0 - 4} 180 -4 {x0 + 4} 180 4 glass", f"tp @s {x0}.5 181 0.5", f"!at {x0}.5 182.62 0.5", f"!use 0 {x0} 180 0 1"] + ["say w"] * 6
    c += [f"fill {x0 - 34} 199 -36 {x0 + 34} 199 36 stone"] + ["say w"] * 4
    for i, n in enumerate(ids):
        x, z = x0 - 27 + 6 * (i % 10), -30 + 6 * (i // 10)
        c += [f"summon {n} {x} 200 {z}"] * N
    c += ["say w"] * 10 + ["kill @e[type=!player]"] + ["say w"] * 5 + ["say END"]
    print("|".join(c))
    sys.exit(0)


def bits(v):
    v = int(v)
    return frozenset(i for i in range(64) if v >> i & 1)


def read(f):
    out = defaultdict(lambda: defaultdict(set))
    for l in open(f, errors="replace"):
        m = re.search(r"メタ minecraft:(\S+) (-?\d+) (-?\d+) (-?\d+) :(.*)", l)
        if not m or m.group(3) not in ("200", "201"):
            continue
        for kv in re.findall(r" (\d+)=(\[[^\]]*\]|map\[[^\]]*\]|\S+)", m.group(5)):
            k = int(kv[0])
            out[m.group(1)][k].add(bits(kv[1]) if k in (0, 92) and re.fullmatch(r"-?\d+", kv[1]) else kv[1])
    return out


b, k = read(sys.argv[3]), read(sys.argv[4])
same = 0
for n in ids:
    if n not in b or n not in k:
        print(f"{n}: 記録なし BDS={n in b} KDS={n in k}")
        continue
    diff = []
    for key in sorted(set(b[n]) | set(k[n])):
        if key in NOISE:
            continue
        x, y = b[n].get(key), k[n].get(key)
        if key in (0, 92) and x and y:
            bx, ky = frozenset.intersection(*x), frozenset.intersection(*y)
            ux, uy = frozenset.union(*x), frozenset.union(*y)
            only_b, only_k = sorted(bx - uy), sorted(ky - ux)
            if only_b or only_k:
                diff.append(f"{key}: BDS だけ {only_b} KDS だけ {only_k}")
        elif x is None:
            diff.append(f"{key}: BDS なし KDS={sorted(y)[:3]}")
        elif y is None:
            diff.append(f"{key}: BDS={sorted(x)[:3]} KDS なし")
        elif not (x & y):
            diff.append(f"{key}: BDS={sorted(x)[:3]} KDS={sorted(y)[:3]}")
    if diff:
        print(f"{n}: " + " / ".join(diff))
    else:
        same += 1
print(f"== 同じ {same} / {len(ids)}")
