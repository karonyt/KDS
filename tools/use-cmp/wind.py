#!/usr/bin/env python3
"""ウィンドチャージの破裂でモブが飛ぶ強さを測る。
flat: 平らな床でモブの手前の床に当てる（遮る物なし）。 pillar: 柱の上のモブの、柱の正面に当てる（陰になる割合）。"""
import re, sys
X = 6100
MOBS = ["camel", "cow", "husk", "pig", "chicken", "spider"]
DIRECT = {"camel": [0, 10, 16], "husk": [0, 10], "cow": [8, 13], "pig": [12], "chicken": [12], "spider": [12]}

def gen(kind, mode):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    pitches = [19, 21, 23, 25, 27, 29] if mode == "pillar" else [21, 23, 25, 28, 32, 38]
    c = ["gamemode creative", "kill @e[type=!player]"] + ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
         "gamerule mobgriefing false", "clear @s", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 113 -6 {X + 6} 119 16 stone", f"fill {X - 6} 120 -6 {X + 6} 126 16 air", f"tp @s {X}.5 120 1.5 0 0"]
    moat = [f"fill {X - 2} 114 4 {X + 2} 119 8 air", f"fill {X} 114 6 {X} 119 6 stone"] if mode == "pillar" else []
    if mode == "plat":
        # 柱の上のモブ（歩けない）の手前に、同じ高さの台を 1 つ。台の上で割ると、遮る物なしで距離だけを変えられる
        moat = [f"fill {X - 2} 114 2 {X + 2} 119 8 air", f"fill {X} 114 6 {X} 119 6 stone", f"fill {X} 114 4 {X} 119 4 stone"]
    c += floor + ["say w"] * 6 + floor + moat + [f"!at {X}.5 121.62 1.5", "!look 0 0", "say w", "replaceitem entity @s slot.hotbar 0 wind_charge 64"]
    for mob in MOBS:
        for p in (DIRECT[mob] + [24, 25, 26, 27, 28] if mode == "plat" else pitches):
            # 破裂で投げた人も押されるので、毎回もとの場所へ戻す。倒したモブが消えるのを待ってから次を出す
            c += ["kill @e[type=!player]", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * 8 + [f"summon {mob} {X}.5 120 6.5", f"!look 0 {p}", "say w", "say w", f"say CASE_{mob}_{p}", "!air 0 14", "say w", "say w", "say END"]
    c += ["kill @e[type=!player]", "gamerule domobspawning true", "say END"]
    print("|".join(c))

def res(path):
    """1 行 = 場面 破裂の場所(絶対) 押される直前のモブの場所(絶対) 押された 1 tick めの動き 2 tick めの動き"""
    cur, last = None, {}
    for l in open(path, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur, burst, mob, nb = m.group(1), None, m.group(1).rsplit("_", 1)[0], 0
            moves = list(last.get(mob, []))
            continue
        m = re.match(r"細かく動いた minecraft:(\S+) 位置=\[([^\]]+)\]", l)
        if m:
            q = [float(x) for x in m.group(2).split()]
            if cur is None:
                last[m.group(1)] = (last.get(m.group(1), []) + [q])[-2:]
            elif m.group(1) == mob:
                moves.append(q)
            continue
        if l.startswith("> summon"):
            last = {}
        if cur is None:
            continue
        if l.startswith("> say END"):
            if not burst:
                print("%-12s 破裂なし" % cur)
            else:
                d = [[moves[i + 1][j] - moves[i][j] for j in range(3)] for i in range(len(moves) - 1)]
                hit = None
                for i in range(1, min(nb + 3, len(d))):
                    if max(abs(d[i][j] - d[i - 1][j]) for j in range(3)) > 0.015:
                        hit = i
                        break
                if hit is None:
                    print("%-12s 破裂 %.3f %.3f %.3f 動かず" % ((cur,) + tuple(burst)))
                else:
                    nx = d[hit + 1] if hit + 1 < len(d) else [0, 0, 0]
                    print("%-12s 破裂 %.3f %.3f %.3f 相手 %.3f %.3f %.3f 前 %.3f %.3f 1 %.4f %.4f %.4f 2 %.4f %.4f %.4f" % ((cur,) + tuple(burst) + tuple(moves[hit]) + (d[hit - 1][0], d[hit - 1][2]) + tuple(d[hit]) + tuple(nx)))
            cur = None
            continue
        m = re.match(r"出来事\(場所\) 3614 data=\d+ \[([^\]]+)\]", l)
        if m and not burst:
            burst = [float(x) for x in m.group(1).split()]
            nb = len(moves)

if __name__ == "__main__":
    gen(sys.argv[2], sys.argv[3]) if sys.argv[1] == "gen" else res(sys.argv[2])
