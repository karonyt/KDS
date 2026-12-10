#!/usr/bin/env python3
"""ピストンで全ブロックを押す・引く点検: 上向きの粘着ピストンの上にブロックを置き、伸ばして・縮めて、どうなったかを BDS と KDS で比べる。

    piston.py gen blocknames.txt bds|kds <何件めから> <何件> > cmds.txt
    piston.py res blocknames.txt <何件めから> <何件> <ログ> > 結果      （BDS と KDS で diff）

10 個ずつ z を 4 おきに並べて一度に動かす（1 回 15 秒）。結果は 1 ブロック 1 行:
  名前  伸ばした後の (上 1 段, 上 2 段) の名前 / 縮めた後の (上 1 段, 上 2 段) の名前 / 落ちた物
"""
import re, sys
X = 7000
SKIP = ("water", "lava", "fire", "portal", "end_gateway", "moving_block", "piston_arm_collision", "bubble_column", "air", "structure_void", "light_block", "allow", "deny",
        "border_block", "command_block", "structure_block", "jigsaw", "tnt")

def names(path, start, count):
    out = []
    for l in open(path):
        s = l.split()[0].replace("minecraft:", "")
        if any(s == k or s.startswith(k + "_") or s.endswith("_" + k) or s == "flowing_" + k for k in SKIP) or s.startswith("element_") or s.startswith("hard_") or s.startswith("colored_torch") or s.startswith("light_block"):
            continue
        out.append(s)
    return out[start:start + count]

def gen(path, kind, start, count):
    na, nw = (100, 50) if kind == "bds" else (50, 6)
    ns = names(path, start, count)
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule tntexplodes false", "gamerule domobspawning false",
         "gamerule randomtickspeed 0", "gamerule dotiledrops true", "gamemode creative", f"tp @s {X}.5 124 20.5 90 0"] + ["say w"] * nw
    area = [f"fill {X - 3} 119 -3 {X + 3} 119 42 stone", f"fill {X - 3} 120 -3 {X + 3} 126 42 air"]
    c += [f"fill {X - 3} 119 -3 {X + 5} 119 42 glass", f"setblock {X + 4} 123 20 glass"] + area + [f"tp @s {X + 4}.5 124 20.5 90 0"] + ["say w"] * 8 + [f"!at {X + 4}.5 125.62 20.5", "!hold 3", "say w", "say w"]
    for b in range(0, len(ns), 10):
        row = ns[b:b + 10]
        c += area + ["kill @e[type=!player]", "say w"]
        for i, n in enumerate(row):
            z = i * 4
            c += [f"setblock {X} 120 {z} sticky_piston [\"facing_direction\"=1]", f"setblock {X} 121 {z} {n}"]
        c += ["say w"] * 3 + [f"say CASE_{start + b}"]
        c += [f"setblock {X} 119 {i * 4} redstone_block" for i in range(len(row))] + ["say w"] * 8
        for i in range(len(row)):
            c += [f"testforblock {X} 121 {i * 4} air", f"testforblock {X} 122 {i * 4} air"]
        c += ["say MID"] + [f"setblock {X} 119 {i * 4} stone" for i in range(len(row))] + ["say w"] * 8
        for i in range(len(row)):
            c += [f"testforblock {X} 121 {i * 4} air", f"testforblock {X} 122 {i * 4} air"]
        c += ["say END"]
    c += area + ["kill @e[type=!player]", "gamerule domobspawning true", "gamerule randomtickspeed 1", "gamemode survival", "say END"]
    print("|".join(c))

def res(path, start, count, log):
    ns = names(path, start, count)
    cur = None
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\d+)", l)
        if m:
            cur, phase, want = int(m.group(1)), 0, None
            st = [dict() for _ in range(10)]   # (phase, y) -> 名前
            drops = [[] for _ in range(10)]
            continue
        if cur is None:
            continue
        if l.startswith("> say MID"):
            phase = 1
            continue
        if l.startswith("> say END"):
            for i, n in enumerate(ns[cur - start:cur - start + 10]):
                g = lambda ph, y: st[i].get((ph, y), "air")
                d = ",".join(sorted(drops[i]))
                print(f"{n}\t{g(0, 121)},{g(0, 122)}\t{g(1, 121)},{g(1, 122)}\t{d}")
            cur = None
            continue
        m = re.match(r"> testforblock (\d+) (\d+) (\d+) air", l)
        if m:
            want = (int(m.group(3)) // 4, int(m.group(2)))
            continue
        m = re.match(r"返事 ok=false commands.testforblock.failed.tile \[(\d+) (\d+) (-?\d+) %tile\.(\S+)\.name", l)
        if m:
            st[int(m.group(3)) // 4][(phase, int(m.group(2)))] = m.group(4)
            continue
        m = re.match(r"返事 ok=false (\S+) \[(\d+) (\d+) (-?\d+) (\S+)", l)
        if m and "testforblock" in m.group(1):
            st[int(m.group(4)) // 4][(phase, int(m.group(3)))] = m.group(5)
            continue
        m = re.match(r"物が出た: id=(-?\d+) 数=(\d+) \[([-\d.]+) ([-\d.]+) ([-\d.]+)\]", l)
        if m:
            i = int((float(m.group(5)) + 1.5) // 4)
            if 0 <= i < 10:
                drops[i].append(f"{m.group(1)}x{m.group(2)}")

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]))
    else:
        res(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5])
