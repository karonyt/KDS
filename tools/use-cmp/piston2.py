#!/usr/bin/env python3
"""ピストンの組み合わせの点検: 上向きのピストンの柱（z を 4 おきに 1 場面ずつ）を一度に動かし、伸ばした後・縮めた後のブロックの並びを比べる。

    piston2.py gen bds|kds > cmds.txt      piston2.py res <ログ> > 結果   （BDS と KDS で diff）

結果は 場面ごとに、変わった位置（dx,dy）→ 最後のブロックの番号（UpdateBlock で届いた物）。番号は BDS と KDS で同じ。
"""
import re, sys
X = 7100

def cases():
    S, H, ST = "slime", "honey_block", "stone"
    col = lambda *b: [(0, 1 + i, n) for i, n in enumerate(b)]
    return [
        ("push12", "piston", col(*[ST] * 12)), ("push13", "piston", col(*[ST] * 13)),
        ("slime_side", "piston", col(S) + [(1, 1, ST)]), ("slime_honey", "piston", col(S) + [(1, 1, H)]),
        ("slime_glazed", "piston", col(S) + [(1, 1, "white_glazed_terracotta")]), ("slime_obsidian", "piston", col(S) + [(1, 1, "obsidian")]),
        ("sticky_slime_pull", "sticky_piston", col(S, ST) + [(1, 1, ST), (-1, 1, ST)]), ("honey_side", "sticky_piston", col(H) + [(1, 1, ST)]),
        ("sand3", "sticky_piston", col("sand", "sand", "sand")), ("blocked", "piston", col(ST, "obsidian")), ("chest", "sticky_piston", col("chest")),
        ("slime_11", "piston", col(S, *[ST] * 5) + [(1, 1, ST), (-1, 1, ST)] + [(1, 2, ST), (1, 3, ST), (1, 4, ST)][:0] + [(0, 0, None)][:0] + [(1, 1 + i, S) for i in range(0)] ),
        ("slime_limit", "piston", col(S, S, S, S) + [(1, 1 + i, ST) for i in range(4)] + [(-1, 1 + i, ST) for i in range(4)] + [(0, 5, ST)]),
        ("plain_retract", "piston", col(ST)), ("side_torch", "sticky_piston", col(ST) + [(1, 1, "torch [\"torch_facing_direction\"=\"west\"]")]),
        ("redstone_block", "sticky_piston", col("redstone_block")), ("slime_top_only", "sticky_piston", col(ST, S) + [(1, 2, ST)]),
        ("honey_slime_stack", "sticky_piston", col(H, S) + [(1, 1, ST), (1, 2, ST)]), ("furnace_hopper", "sticky_piston", col("furnace", "hopper")),
        ("slime_sticky_piston_side", "piston", col(S) + [(1, 1, "sticky_piston [\"facing_direction\"=1]")]), ("gravel_on_slime", "sticky_piston", col(S, "gravel")),
        ("observer", "sticky_piston", col("observer")), ("slime_leaves", "piston", col(S) + [(1, 1, "oak_leaves")]), ("slime_door", "piston", col(S) + [(1, 1, "pumpkin")]),
        ("bedrock_above", "piston", col("bedrock")), ("side_torch_e", "sticky_piston", col(ST) + [(1, 1, "torch [\"torch_facing_direction\"=\"east\"]")]), ("side_lever", "sticky_piston", col(ST) + [(1, 1, "lever [\"lever_direction\"=\"east\"]")]),
        ("side_ladder", "sticky_piston", col(ST) + [(1, 1, "ladder [\"facing_direction\"=5]")]), ("top_torch", "sticky_piston", col(ST, "torch")), ("side_button", "sticky_piston", col(ST) + [(1, 1, "stone_button [\"facing_direction\"=5]")]), ("two_slime_wide", "sticky_piston", col(S) + [(1, 1, S), (2, 1, ST), (-1, 1, S), (-2, 1, ST)]),
    ]

def gen(kind):
    na, nw = (100, 50) if kind == "bds" else (50, 6)
    cs = cases()
    z1 = len(cs) * 4
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule tntexplodes false", "gamerule domobspawning false",
         "gamerule randomtickspeed 0", "gamemode creative", f"tp @s {X + 6}.5 124 {z1 // 2}.5 90 0"] + ["say w"] * nw
    area = [f"fill {X - 4} 119 -3 {X + 4} 119 {z1} stone", f"fill {X - 4} 120 -3 {X + 4} 140 {z1} air"]
    c += [f"fill {X - 4} 119 -3 {X + 7} 119 {z1} glass", f"setblock {X + 6} 123 {z1 // 2} glass"] + area + [f"tp @s {X + 6}.5 124 {z1 // 2}.5 90 0"] + ["say w"] * 8 + [f"!at {X + 6}.5 125.62 {z1 // 2}.5", "!hold 3", "say w", "say w"]
    c += ["say SETUP"]
    for i, (name, piston, blocks) in enumerate(cs):
        z = i * 4
        c.append(f"setblock {X} 120 {z} {piston} [\"facing_direction\"=1]")
        c += [f"setblock {X + dx} {120 + dy} {z} {n}" for dx, dy, n in blocks]
    c += ["say w"] * 6 + ["say CASE"] + [f"setblock {X} 119 {i * 4} redstone_block" for i in range(len(cs))] + ["say w"] * 14
    c += ["say MID"] + [f"setblock {X} 119 {i * 4} stone" for i in range(len(cs))] + ["say w"] * 14 + ["say END"]
    c += area + ["kill @e[type=!player]", "gamerule domobspawning true", "gamerule randomtickspeed 1", "gamemode survival", "say END"]
    print("|".join(c))

def res(log):
    cs = cases()
    cur = {}; phase = None; snap = {}
    for l in open(log, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say (SETUP|CASE|MID|END)", l)
        if m:
            if m.group(1) in ("MID", "END") and phase in ("CASE", "MID"):
                snap[phase] = dict(cur)
            phase = m.group(1)
            if phase == "END":
                break
            continue
        if phase is None:
            continue
        m = re.match(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m:
            x, y, z, h = (int(m.group(i)) for i in range(1, 5))
            if y >= 120 and z % 4 == 0 and abs(x - X) <= 3:
                cur[(z // 4, x - X, y - 120)] = h
    for i, (name, _, _) in enumerate(cs):
        for ph, key in (("伸ばした後", "CASE"), ("縮めた後", "MID")):
            s = snap.get(key, {})
            cells = sorted((dx, dy, h) for (zi, dx, dy), h in s.items() if zi == i)
            print(f"{name} {ph}: " + " ".join(f"{dx},{dy}={h}" for dx, dy, h in cells))

if __name__ == "__main__":
    gen(sys.argv[2]) if sys.argv[1] == "gen" else res(sys.argv[2])
