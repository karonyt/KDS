#!/usr/bin/env python3
"""略奪（looting）の点検: 剣に略奪 0 / 3 を付けてモブを倒し、落ちた数の平均を BDS と KDS で比べる。

    python3 tools/use-cmp/loot.py gen bds|kds dmg|hit [N] > cmds.txt
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 KARO_SND_DATA=1 KARO_SHOW_DATA=1 で gt-join-2670 の cmd モードに流す
    python3 tools/use-cmp/loot.py res 記録 [記録...]    # id 別の平均（1 体あたり）

- dmg: N 体（既定 20）を並べて出し、`damage … entity_attack entity @s` で倒す（持った剣の略奪が効くか）。
- hit: 1 体ずつ出して !hit で殴って倒す（ストレングス 30 で 1 回で倒れる）。
- 件の名前は CASE_<モブ>_L<レベル>。出た物は「物が出た: id= 数=」の行を数える。クリエイティブで流す（拾わない）。
"""
import os, re, sys
from collections import defaultdict

X = 6300
MOBS = os.environ.get("LOOT_MOBS", "zombie,cow,pig,skeleton,blaze,creeper").split(",")
LEVELS = [int(x) for x in os.environ.get("LOOT_LEVELS", "0,3").split(",")]


def gen(kind, mode, n):
    na, nw = (100, 60) if kind == "bds" else (50, 40)
    c = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 18000", "gamerule domobspawning false", "gamerule mobgriefing false", "clear @s", "gamemode creative", "effect @s clear", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 20} 119 -20 {X + 20} 119 30 stone", f"fill {X - 20} 120 -20 {X + 20} 126 30 air", f"tp @s {X}.5 120 1.5 0 0"]
    c += floor + ["say w"] * 6 + floor + [f"!at {X}.5 121.62 1.5", "say w"]
    for mob in MOBS:
        for lv in LEVELS:
            c += ["kill @e[type=!player]", "clear @s", "replaceitem entity @s slot.hotbar 0 diamond_sword"]
            if lv:
                c += [f"enchant @s looting {lv}", "!air 0", "say w"]
            c += ["effect @s strength 30 30 true", "say w"]
            if mode == "dmg":
                for i in range(n):
                    c += [f"summon {mob} {X + 8 + (i % 5) * 3}.5 120 {4 + (i // 5) * 3}.5"]
                c += ["say w"] * 4 + [f"say CASE_{mob}_L{lv}", f"damage @e[type={mob}] 10000 entity_attack entity @s"] + ["say w"] * 4 + ["say END"]
            else:
                c += [f"say CASE_{mob}_L{lv}"]
                for i in range(n):
                    c += [f"summon {mob} {X}.5 120 5.5"] + ["say w"] * 3 + [f"!hit 0 {mob}", "say w", "say w", "kill @e[type=item]"]
                c += ["say w", "say END"]
    c += ["kill @e[type=!player]", "say END"]
    print("|".join(c))


def res(paths):
    tot = defaultdict(lambda: defaultdict(int))
    for p in paths:
        cur = None
        for l in open(p, errors="replace"):
            m = re.search(r"> say CASE_(\S+)", l)
            if m:
                cur = m.group(1)
                continue
            if "> say END" in l:
                cur = None
            m = re.search(r"物が出た: id=(-?\d+) 数=(\d+)", l)
            if cur and m:
                tot[cur][int(m.group(1))] += int(m.group(2))
    return tot


if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2], sys.argv[3], int(sys.argv[4]) if len(sys.argv) > 4 else 20)
    else:
        n = int(sys.argv[2])
        t = res(sys.argv[3:])
        for mob in MOBS:
            for lv in LEVELS:
                d = t.get(f"{mob}_L{lv}", {})
                print(f"{mob} L{lv}: " + " ".join(f"{i}:{v / n:.2f}" for i, v in sorted(d.items())))
