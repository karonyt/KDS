#!/usr/bin/env python3
"""たいまつの支え: ブロック B の 4 つの横にたいまつ 4 種（ふつう・ソウル・銅・レッドストーン）を付け、B の写し 4 つの上にも 4 種を置き、残るかを読む。

    torchsup.py gen <名前の表> bds|kds <何件めから> <何件> > cmds.txt   （KARO_CMDS_FILE。BDS は KARO_CMD_GAP=50、KDS は 100）
    torchsup.py res <名前の表> <何件めから> <何件> <ログ>               （1 ブロック 1 行: 名前  横 4 種  上 4 種。1 = 残った・0 = 落ちた）

並び（z = 列 × 4、x = X + 8 × 行）: B (x,121,z)。横: 東 torch・西 soul_torch・北 copper_torch・南 redstone_torch（どれも B に付く向き）。
上: B の写しを (x+3,z-1) (x+3,z+1) (x+5,z-1) (x+5,z+1) に置き、その上に torch・soul_torch・copper_torch・redstone_torch。
"""
import re, sys
sys.path.insert(0, __import__("os").path.dirname(__file__))
from conduct import names as cnames, head, X, Y

KINDS = ["torch", "soul_torch", "copper_torch", "redstone_torch"]
# 横の位置（B からのずれ）と、付く向き（支えの側）
SIDES = [((1, 0), "west"), ((-1, 0), "east"), ((0, -1), "south"), ((0, 1), "north")]
TOPS = [(3, -1), (3, 1), (5, -1), (5, 1)]
PER = 20

def names(path, start, count):
    return cnames(path, start, count)

def spot(i):
    return (X + 8 * (i // 10), (i % 10) * 4)

def area():
    return [f"fill {X - 4} 119 -3 {X + 20} 120 40 stone", f"fill {X - 4} 121 -3 {X + 20} 125 40 air"]

def gen(path, kind, start, count):
    ns = names(path, start, count)
    c = head(kind) + ["say w"] * (200 if kind == "bds" else 20) + area() + ["say w"] * 10
    w = 10 if kind == "bds" else 6
    for b in range(0, len(ns), PER):
        row = ns[b:b + PER]
        c += area() + ["kill @e[type=!player]"]
        for i, n in enumerate(row):
            x, z = spot(i)
            c.append(f"setblock {x} {Y} {z} {n}")
            for dx, dz in TOPS:
                c.append(f"setblock {x + dx} {Y} {z + dz} {n}")
        c += ["say w"] * 4
        for i, n in enumerate(row):
            x, z = spot(i)
            for k, ((dx, dz), f) in enumerate(SIDES):
                c.append(f"setblock {x + dx} {Y} {z + dz} {KINDS[k]} [\"torch_facing_direction\"=\"{f}\"]")
            for k, (dx, dz) in enumerate(TOPS):
                c.append(f"setblock {x + dx} {Y + 1} {z + dz} {KINDS[k]} [\"torch_facing_direction\"=\"top\"]")
        # BDS の setblock は支えを見ない（次に隣が変わったときに落ちる）。たいまつの上に石を置いて消し、見直させる
        c += ["say w"] * 4
        for i, n in enumerate(row):
            x, z = spot(i)
            ps = [(x + dx, Y + 1, z + dz) for (dx, dz), _ in SIDES] + [(x + dx, Y + 2, z + dz) for dx, dz in TOPS]
            c += [f"setblock {a} {b2} {c2} stone" for a, b2, c2 in ps] + [f"setblock {a} {b2} {c2} air" for a, b2, c2 in ps]
        c += ["say w"] * w + [f"say CASE_{start + b}"]
        for i, n in enumerate(row):
            x, z = spot(i)
            for (dx, dz), _ in SIDES:
                c.append(f"testforblock {x + dx} {Y} {z + dz} air")
            for dx, dz in TOPS:
                c.append(f"testforblock {x + dx} {Y + 1} {z + dz} air")
        c += ["say END"]
    c += area() + ["kill @e[type=!player]", "gamerule domobspawning true", "gamerule randomtickspeed 1", "gamerule dotiledrops true", "say END"]
    print("|".join(c))

def res(path, start, count, log):
    # testforblock の命令と返事を順に組にする（BDS の返事は遅れて届く）。座標でも確かめる
    ns = names(path, start, count)
    cmds, reps, cur = [], [], None
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur = int(m.group(1))
            continue
        m = re.match(r"> testforblock (-?\d+) (-?\d+) (-?\d+) air", l)
        if m:
            cmds.append((cur, (int(m.group(1)), int(m.group(2)), int(m.group(3)))))
            continue
        if l.startswith("返事") and "testforblock" in l:
            reps.append(l)
    got = {}
    for (c, p), r in zip(cmds, reps):
        if c is None:
            continue
        m = re.search(r"\[(-?\d+) (-?\d+) (-?\d+)", r)
        if m and (int(m.group(1)), int(m.group(2)), int(m.group(3))) != p:
            got[(c, p)] = "?"
            continue
        if "ok=true" in r:
            got[(c, p)] = "0"
        elif "torch" in r:
            got[(c, p)] = "1"
        else:
            got[(c, p)] = "?"
    for b in range(0, len(ns), PER):
        c = start + b
        for i, n in enumerate(ns[b:b + PER]):
            x, z = spot(i)
            side = "".join(got.get((c, (x + dx, Y, z + dz)), "?") for (dx, dz), _ in SIDES)
            top = "".join(got.get((c, (x + dx, Y + 1, z + dz)), "?") for dx, dz in TOPS)
            print(f"{n}\t{side}\t{top}")

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]))
    else:
        res(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5])
