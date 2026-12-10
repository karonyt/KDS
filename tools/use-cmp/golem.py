#!/usr/bin/env python3
"""人が組み立てるモブ（アイアンゴーレム・スノーゴーレム・銅のゴーレム・ウィザー）: 形を setblock で作り、最後の 1 個を人が置く。
    golem.py gen bds|kds > cmds.txt    golem.py res <ログ>"""
import re, sys
X = 6300

def gen(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false",
         "difficulty normal", "clear @s", f"tp @s {X}.5 122 2.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 6 glass", f"fill {X - 6} 119 -6 {X + 6} 119 6 stone", f"fill {X - 6} 120 -6 {X + 6} 126 6 air", f"tp @s {X}.5 122 2.5 0 0"]
    floor += [f"fill {X} 120 2 {X} 121 2 stone", f"tp @s {X}.5 122 2.5 0 0"]
    c += floor + ["say w"] * 8 + floor + [f"!at {X}.5 123.62 2.5", "say w"]
    T = lambda b, ax: [f"setblock {X} 120 0 {b}", f"setblock {X} 121 0 {b}"] + ([f"setblock {X - 1} 121 0 {b}", f"setblock {X + 1} 121 0 {b}"] if ax == "x" else [f"setblock {X} 121 -1 {b}", f"setblock {X} 121 1 {b}"])
    # (名前, 形, 持つ物, クリックするブロックと面)
    cases = [
        ("iron_carved_x", T("iron_block", "x"), "carved_pumpkin", f"{X} 121 0 1"),
        ("iron_carved_z", T("iron_block", "z"), "carved_pumpkin", f"{X} 121 0 1"),
        ("iron_lit", T("iron_block", "x"), "lit_pumpkin", f"{X} 121 0 1"),
        ("iron_plain_pumpkin", T("iron_block", "x"), "pumpkin", f"{X} 121 0 1"),
        ("iron_blocked_side", T("iron_block", "x") + [f"setblock {X - 1} 120 0 stone"], "carved_pumpkin", f"{X} 121 0 1"),
        ("iron_grass_side", T("iron_block", "x") + [f"setblock {X - 1} 120 0 short_grass"], "carved_pumpkin", f"{X} 121 0 1"),
        # かぼちゃを先に置いて、最後に腕の鉄ブロックを置く
        ("iron_block_last", [f"setblock {X} 120 0 iron_block", f"setblock {X} 121 0 iron_block", f"setblock {X - 1} 121 0 iron_block", f"setblock {X} 122 0 carved_pumpkin"], "iron_block", f"{X} 121 0 5"),
        ("snow_carved", [f"setblock {X} 120 0 snow", f"setblock {X} 121 0 snow"], "carved_pumpkin", f"{X} 121 0 1"),
        ("snow_lit", [f"setblock {X} 120 0 snow", f"setblock {X} 121 0 snow"], "lit_pumpkin", f"{X} 121 0 1"),
        ("snow_plain_pumpkin", [f"setblock {X} 120 0 snow", f"setblock {X} 121 0 snow"], "pumpkin", f"{X} 121 0 1"),
        ("snow_one", [f"setblock {X} 120 0 snow"], "carved_pumpkin", f"{X} 120 0 1"),
        ("copper_carved", [f"setblock {X} 120 0 copper_block"], "carved_pumpkin", f"{X} 120 0 1"),
        ("copper_exposed", [f"setblock {X} 120 0 exposed_copper"], "carved_pumpkin", f"{X} 120 0 1"),
        ("copper_waxed", [f"setblock {X} 120 0 waxed_copper"], "carved_pumpkin", f"{X} 120 0 1"),
        ("copper_cut", [f"setblock {X} 120 0 cut_copper"], "carved_pumpkin", f"{X} 120 0 1"),
        ("iron_blocked_top", T("iron_block", "x") + [f"setblock {X - 1} 122 0 stone"], "carved_pumpkin", f"{X} 121 0 1"),
        ("iron_hit", T("iron_block", "x"), "carved_pumpkin", f"{X} 121 0 1"),
        ("wither", T("soul_sand", "x") + [f"setblock {X - 1} 122 0 wither_skeleton_skull", f"setblock {X + 1} 122 0 wither_skeleton_skull"], "wither_skeleton_skull", f"{X} 121 0 1"),
        ("wither_z", T("soul_sand", "z") + [f"setblock {X} 122 -1 wither_skeleton_skull", f"setblock {X} 122 1 wither_skeleton_skull"], "wither_skeleton_skull", f"{X} 121 0 1"),
        # 立つ所を変えて（出る所が人の場所で変わるか）。tp のあとは置けなくなることがあるので最後に
        ("iron_far_player", T("iron_block", "x"), "carved_pumpkin", f"{X} 121 0 1"),
    ]
    for name, build, item, click in cases:
        move = [f"tp @s {X + 2}.5 120 2.5 0 0", f"!at {X + 2}.5 121.62 2.5"] + ["say w"] * 10 if name == "iron_far_player" else []
        c += ["kill @e[type=!player]", f"fill {X - 2} 120 -2 {X + 2} 124 1 air", "clear @s"] + move + ["say w", "say w"] + build + [
              f"replaceitem entity @s slot.hotbar 2 {item} 1", "say w", "say w", f"say CASE_{name}", f"!use 2 {click}"] + ["say w"] * 6
        if name == "iron_hit":
            c += ["!hit 0 iron_golem"] + ["say w"] * 8
        if name == "copper_carved":
            c += ["say w"] * 70
        c += [f"testforblock {X} 120 0 air", f"testforblock {X} 122 0 air", "say END"]
    c += ["kill @e[type=!player]", f"fill {X - 2} 120 -2 {X + 2} 124 0 air", "gamerule domobspawning true", "say END"]
    print("|".join(c))

def res(path):
    cur = None
    poof = 0
    for l in open(path, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        l = re.sub(r" @\d+:[\d.]+$", "", l)
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur = m.group(1)
            print("##", cur)
            continue
        if cur is None:
            continue
        if l.startswith("> say END"):
            if poof:
                print("  出来事(場所) 2009 data=15 ×", poof)
            cur, poof = None, 0
            continue
        if l.startswith("出来事(場所) 2009 data=15"):
            poof += 1
            continue
        if re.match(r"(値 |文字\(|> say w|細かく動いた|モブが動いた|動いた |体力|> !use|ブロック: |時刻|ホットバー|持ち物|返事 ok=true)", l):
            continue
        m = re.match(r"(細かく|エンティティ) (minecraft:\S+)", l)
        l = re.sub(r"rid=\d+", "rid=N", l)
        l = re.sub(r"-?\d{9,}", "N", l)
        print("  " + l[:230])

if __name__ == "__main__":
    gen(sys.argv[2]) if sys.argv[1] == "gen" else res(sys.argv[2])
