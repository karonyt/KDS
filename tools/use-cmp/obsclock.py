#!/usr/bin/env python3
"""向かい合わせのオブザーバー（クロック）をピストンで押す・引く: 押す前・押した後・引いた後に、2 つのオブザーバーが光っている（powered_bit）回数を読む。

    obsclock.py gen bds|kds > cmds.txt   （KARO_CMDS_FILE に。KARO_CMD_GAP=25 で流す）
    obsclock.py res <ログ>               （BDS と KDS で比べる）

場面:
  0 横: 粘着ピストン（東向き）→ obs1（東を見る）→ obs2（西を見る）。ピストンの西にレッドストーンブロックで押す・外して引く
  1 縦: 上向きの粘着ピストン 2 つの上に obs1（東を見る）・obs2（西を見る）。下にレッドストーンブロックで 2 つ一緒に押し上げる
  2 横（ふつうのピストン）: 0 と同じでふつうのピストン（引かない）
"""
import re, sys
X, Y = 7400, 121
N = int(__import__("os").environ.get("OBS_N", "24"))   # 1 回に読む組の数（1 組 2 命令）

def obs(f):
    return f'observer ["minecraft:facing_direction"="{f}"]'

def cases():
    # (置くもの, 押す命令, 引く命令, 読む位置 [押す前 2 つ, 押した後 2 つ])
    out = []
    z = 0
    out.append(([(X, Y, z, 'sticky_piston ["facing_direction"=4]'), (X + 1, Y, z, obs("east")), (X + 2, Y, z, obs("west"))],
                [f"setblock {X - 1} {Y} {z} redstone_block"], [f"setblock {X - 1} {Y} {z} air"],
                [(X + 1, Y, z), (X + 2, Y, z)], [(X + 2, Y, z), (X + 3, Y, z)]))
    z = 6
    out.append(([(X, Y, z, 'sticky_piston ["facing_direction"=1]'), (X + 1, Y, z, 'sticky_piston ["facing_direction"=1]'), (X, Y + 1, z, obs("east")), (X + 1, Y + 1, z, obs("west"))],
                [f"setblock {X} {Y - 1} {z} redstone_block", f"setblock {X + 1} {Y - 1} {z} redstone_block"], [f"setblock {X} {Y - 1} {z} stone", f"setblock {X + 1} {Y - 1} {z} stone"],
                [(X, Y + 1, z), (X + 1, Y + 1, z)], [(X, Y + 2, z), (X + 1, Y + 2, z)]))
    z = 12
    out.append(([(X, Y, z, 'piston ["facing_direction"=4]'), (X + 1, Y, z, obs("east")), (X + 2, Y, z, obs("west"))],
                [f"setblock {X - 1} {Y} {z} redstone_block"], [f"setblock {X - 1} {Y} {z} air"],
                [(X + 1, Y, z), (X + 2, Y, z)], [(X + 2, Y, z), (X + 3, Y, z)]))
    # 3 ひとつだけ: 上を見るオブザーバーを東へ押す・引く（動かされただけで光るか）
    z = 18
    out.append(([(X, Y, z, 'sticky_piston ["facing_direction"=4]'), (X + 1, Y, z, obs("up"))],
                [f"setblock {X - 1} {Y} {z} redstone_block"], [f"setblock {X - 1} {Y} {z} air"],
                [(X + 1, Y, z)], [(X + 2, Y, z)]))
    return out

def reads(ps, tag):
    c = [f"say {tag}"]
    for _ in range(N):
        for p in ps:
            c.append(f"testforblock {p[0]} {p[1]} {p[2]} observer [\"powered_bit\"=true]")
    return c

def gen(kind):
    c = ["say a"] * (500 if kind == "bds" else 100)
    c += ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
          "gamemode creative", f"tp @s {X + 2}.5 {Y + 5} 6.5"] + ["say w"] * (400 if kind == "bds" else 40)
    c += [f"fill {X - 4} 119 -3 {X + 8} 120 24 stone", f"fill {X - 4} 121 -3 {X + 8} 126 24 air"] + ["say w"] * 40
    for i, (put, push, pull, r0, r1) in enumerate(cases()):
        c += [f"say CASE_{i}"]
        c += [f"setblock {x} {y} {z} {b}" for x, y, z, b in put] + ["say w"] * 40
        c += reads(r0, "A")
        c += push + ["say w"] * (0 if i == 3 else 40)
        c += reads(r1, "B")
        c += pull + ["say w"] * (0 if i == 3 else 40)
        c += reads(r0 if "sticky" in put[0][3] else r1, "C")
        c += ["say END"]
    c += [f"fill {X - 4} 121 -3 {X + 8} 126 20 air", "gamerule domobspawning true", "say END"]
    print("|".join(c))

def res(log):
    cmds, reps, cur, ph = [], [], None, None
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur = int(m.group(1))
            continue
        m = re.match(r"> say ([ABC])$", l)
        if m:
            ph = m.group(1)
            continue
        if l.startswith("> testforblock"):
            m = re.match(r"> testforblock (-?\d+) (-?\d+) (-?\d+)", l)
            cmds.append((cur, ph, (int(m.group(1)), int(m.group(2)), int(m.group(3)))))
            continue
        if l.startswith("返事") and "testforblock" in l:
            reps.append(l)
    seq = {}
    for (c, ph, p), r in zip(cmds, reps):
        if c is None:
            continue
        seq.setdefault((c, ph), {}).setdefault(p, []).append("1" if "ok=true" in r else "0")
    for (c, ph), d in sorted(seq.items()):
        print(f"{c} {ph}\t" + "  ".join("".join(v) for _, v in sorted(d.items())))

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2])
    else:
        res(sys.argv[2])
