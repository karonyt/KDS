#!/usr/bin/env python3
"""モブのドロップの点検: 全モブを石の床の上に何体か summon して倒し、出たアイテムを BDS と KDS で比べる。

    python3 tools/use-cmp/mobdrops.py gen data/vanilla/1.26.66/mobs.json 2300 30 36 > cmds-bds.txt   # BDS 用
    python3 tools/use-cmp/mobdrops.py gen data/vanilla/1.26.66/mobs.json 2300 3 6 > cmds-kds.txt     # KDS 用
      → KARO_CMDS に入れて gt-join-2670 の cmd モードで流す（KARO_CMD_GAP=200。5 分ほど）
    python3 tools/use-cmp/mobdrops.py check data/vanilla/1.26.66/mobs.json 2300 items.txt bds.log kds.log

- 1 段め（y=200）: N 体出して /kill（だれにも倒されていない死に方。プレイヤーが倒したときだけ落ちる物は出ない）。
- 2 段め（y=215）: N 体出して /damage … entity_attack entity @s（プレイヤーが倒した扱い）。
- マスは 6 ブロックおき。出たアイテムの位置から、どのモブの物かを決める（歩いてずれるぶんは 3 ブロックまで）。
- 数・確率は乱数なので、「出たアイテムの種類」を比べる。まれな物（2.5% など）は出ないことが多い。装備の付き方も乱数。
- ボス（エンダードラゴン・ウィザー）・エンドクリスタル・TNT トロッコ・経験値・カメラは外す。
"""
import json, re, sys
from collections import defaultdict

mode, path, x0 = sys.argv[1], sys.argv[2], int(sys.argv[3])
# villager_v2・zombie_villager_v2 は summon できない名前（BDS は syntax error）。villager・zombie_villager で出す
SKIP = {"ender_dragon", "wither", "ender_crystal", "tnt_minecart", "xp_orb", "tripod_camera", "villager_v2", "zombie_villager_v2"}
ids = sorted(k.replace("minecraft:", "") for k in json.load(open(path))["mobs"].keys())
ids = [i for i in ids if i not in SKIP]
COLS, STEP, N = 10, 6, 6
LAYERS = [200, 215]


def cell(i, layer):
    return x0 - 27 + STEP * (i % COLS), LAYERS[layer], -30 + STEP * (i // COLS)


if mode in ("gen", "genxp"):
    na, nw = int(sys.argv[4]), int(sys.argv[5])
    c = ["say a"] * na + ["weather clear", "gamemode creative", "gamerule domobspawning false", "gamerule domobloot true", "gamerule mobgriefing false", "time set noon", "gamerule dodaylightcycle false", f"tp @s {x0}.5 181 0.5"] + ["say w"] * nw
    c += [f"fill {x0 - 4} 180 -4 {x0 + 4} 180 4 glass", f"tp @s {x0}.5 181 0.5", f"!at {x0}.5 182.62 0.5", f"!use 0 {x0} 180 0 1"] + ["say w"] * 6
    for y in LAYERS:
        c += [f"fill {x0 - 34} {y - 1} -36 {x0 + 34} {y - 1} 36 stone"]
    c += ["say w"] * 4
    for layer in ([1] if mode == "genxp" else range(2)):
        c.append(f"say LAYER{layer}")
        for i, n in enumerate(ids):
            x, y, z = cell(i, layer)
            c += [f"summon {n} {x} {y} {z}"] * N
            sel = f"@e[type={n},x={x},y={y},z={z},r=5]"
            c.append(f"kill {sel}" if layer == 0 else f"damage {sel} 10000 entity_attack entity @s")
            c.append("say w")
    print("|".join(c + ["say w"] * 15 + ["say END"]))
    sys.exit(0)

if mode == "xp":
    # 経験値: KARO_SHOW_META=1 で撮った記録の xp_orb（metadata 15 = 値）を、マスごとに足して比べる（genxp で作った命令）
    def xp(f):
        got = defaultdict(int)
        for l in open(f, errors="replace"):
            m = re.search(r"メタ minecraft:xp_orb (-?\d+) (-?\d+) (-?\d+) :.* 15=(\d+)", l)
            if not m or int(m.group(2)) < LAYERS[1] - 2:
                continue
            x, z = float(m.group(1)), float(m.group(3))
            best = None
            for i, n in enumerate(ids):
                cx, _, cz = cell(i, 1)
                d = max(abs(x - cx), abs(z - cz))
                if d <= 3 and (best is None or d < best[0]):
                    best = (d, n)
            if best:
                got[best[1]] += int(m.group(4))
        return got
    b, k = xp(sys.argv[4]), xp(sys.argv[5])
    for n in ids:
        if b.get(n, 0) != k.get(n, 0):
            print(f"  {n}: BDS {b.get(n, 0) / N:.1f} KDS {k.get(n, 0) / N:.1f}（1 体あたり）")
    print(f"== 経験値が同じ {sum(1 for n in ids if b.get(n, 0) == k.get(n, 0))} / {len(ids)}")
    sys.exit(0)

items = {}
for l in open(sys.argv[4]):
    a = l.split()
    items[int(a[0])] = a[1].replace("minecraft:", "")


def read(f):
    got = [defaultdict(lambda: defaultdict(int)) for _ in LAYERS]
    fail = set()
    last = None
    for l in open(f, errors="replace"):
        m = re.search(r"> summon (\S+) ", l)
        if m:
            last = m.group(1)
            continue
        if last and "返事 ok=false" in l:
            fail.add(last)
        if "> " in l:
            last = None
        m = re.search(r"物が出た: id=(-?\d+) 数=(\d+) \[(-?[\d.]+) (-?[\d.]+) (-?[\d.]+)\]", l)
        if not m:
            continue
        x, y, z = float(m.group(3)), float(m.group(4)), float(m.group(5))
        layer = 0 if y < LAYERS[1] - 2 else 1
        best = None
        for i, n in enumerate(ids):
            cx, _, cz = cell(i, layer)
            d = max(abs(x - cx - 0.5), abs(z - cz - 0.5))
            if d <= 3 and (best is None or d < best[0]):
                best = (d, n)
        if best:
            got[layer][best[1]][items.get(int(m.group(1)), m.group(1))] += int(m.group(2))
    return got, fail


(b, bf), (k, kf) = read(sys.argv[5]), read(sys.argv[6])
for n in sorted(bf ^ kf):
    print(f"出せたかが違う: {n} BDS={'×' if n in bf else '○'} KDS={'×' if n in kf else '○'}")
for layer, title in enumerate(["/kill（だれにも倒されていない）", "/damage … entity @s（プレイヤーが倒した）"]):
    same = diff = 0
    lines = []
    for n in ids:
        if n in bf or n in kf:
            continue
        x, y = dict(b[layer].get(n, {})), dict(k[layer].get(n, {}))
        if set(x) == set(y):
            same += 1
        else:
            diff += 1
            lines.append(f"  {n}: BDS={x} KDS={y}")
    print(f"== {title}: 種類が同じ {same}・違う {diff}")
    print("\n".join(lines))
