#!/usr/bin/env python3
"""撃つ・投げる点検: 5 ブロック先のモブへ弓・クロスボウ・トライデント・投げ物を当て、相手の体力・吹き飛び・効果・音を BDS と比べる。

    python3 tools/use-cmp/shoot.py gen bds > cmds-bds-shoot.txt
    python3 tools/use-cmp/shoot.py gen kds > cmds-kds-shoot.txt
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 KARO_SND_DATA=1 KARO_SHOW_DATA=1 KARO_SHOW_META=1 KARO_ENT_FINE=1 で流す（1 件 3〜4 秒）
    python3 tools/use-cmp/shoot.py res bds.log > b.txt; python3 tools/use-cmp/shoot.py res kds.log > k.txt
    python3 tools/use-cmp/hit.py cmp b.txt k.txt

- 人は (X.5, 120, 1.5) でまっすぐ前（+z）を向く。相手は (X.5, 120, 6.5) のラクダ（体力 32）。件ごとに出し直す。
- `gen bds dmg` は、同じ撃ち方を何十回もくり返して傷のばらつきを見る。
- 弓の矢の傷はでたらめが入る（いっぱいに引くとクリティカル）。同じ件を何回か流して幅を見る。
- エンチャントは enchant コマンド（手の物に掛かる）。BDS は持ち物を知らせないので、空振り（!air 0 → !release 0）で引き出してから撃つ。
"""
import re
import sys

X = 6100
TZ = 6.5


def cases():
    out = []  # (名前, 手の物, 支度のコマンド, エンチャント, 手順, 相手)
    arrows = ["replaceitem entity @s slot.hotbar 6 arrow 8"]
    full = ["!air 0 25", "!release 0 14"]
    for i in range(8):
        out.append((f"bow_full{i}", "bow", arrows, [], full, "camel"))
    for i in range(3):
        out.append((f"bow_half{i}", "bow", arrows, [], ["!air 0 8", "!release 0 20"], "camel"))
    for i in range(2):
        out.append((f"bow_weak{i}", "bow", arrows, [], ["!air 0 4", "!release 0 24"], "camel"))
    for e, lv in (("power", 1), ("power", 5), ("punch", 1), ("punch", 2), ("flame", 1)):
        for i in range(3):
            out.append((f"bow_{e}{lv}_{i}", "bow", arrows, [(e, lv)], full, "camel"))
    for meta, nm in ((6, "nightvision"), (26, "poison"), (24, "harming"), (25, "harming2"), (22, "healing"), (32, "weakness")):
        out.append((f"tipped_{nm}", "bow", [f"replaceitem entity @s slot.hotbar 6 arrow 8 {meta}"], [], full, "camel"))
    xbow = ["!air 0 30", "!release 0", "say w", "!air 0 14"]
    for i in range(8):
        out.append((f"xbow{i}", "crossbow", arrows, [], xbow, "camel"))
    out.append(("xbow_piercing2", "crossbow", arrows, [("piercing", 2)], xbow, "camel"))
    out.append(("xbow_multishot", "crossbow", arrows, [("multishot", 1)], xbow, "camel"))
    for i in range(2):
        out.append((f"trident{i}", "trident", [], [], ["!air 0 15", "!release 0 14"], "camel"))
    out.append(("trident_impaling5", "trident", [], [("impaling", 5)], ["!air 0 15", "!release 0 14"], "camel"))
    one = ["!air 0 14"]
    for it in ("snowball", "egg", "ender_pearl", "wind_charge", "experience_bottle"):
        out.append((it, it, [], [], one, "camel"))
    out.append(("snowball_blaze", "snowball", [], [], one, "blaze"))
    out.append(("snowball_iron_golem", "snowball", [], [], one, "iron_golem"))
    out.append(("wind_charge_far", "wind_charge", [], [], one, "camel@11.5"))
    for meta, nm in ((23, "harming"), (24, "harming2"), (21, "healing"), (25, "poison"), (0, "water")):
        out.append((f"splash_{nm}", f"splash_potion 1 {meta}", [], [], one, "camel"))
    out.append(("splash_healing_husk", "splash_potion 1 21", [], [], one, "husk"))
    out.append(("splash_healing2_husk", "splash_potion 1 22", [], [], one, "husk"))
    out.append(("splash_harming_husk", "splash_potion 1 23", [], [], one, "husk"))
    out.append(("lingering_poison", "lingering_potion 1 25", [], [], one + ["say w"] * 8, "camel"))
    out.append(("bow_on_boat", "bow", arrows, [], full, "boat"))
    out.append(("bow_on_minecart", "bow", arrows, [], full, "minecart"))
    out.append(("bow_on_armor_stand", "bow", arrows, [], full, "armor_stand"))
    out.append(("bow_on_iron_golem", "bow", arrows, [], full, "iron_golem"))
    out.append(("bow_on_enderman", "bow", arrows, [], full, "enderman"))
    return out


def dmg_cases():
    """傷のばらつきを見る（同じ撃ち方を何十回も）。"""
    arrows = ["replaceitem entity @s slot.hotbar 6 arrow 64"]
    full = ["!air 0 25", "!release 0 8"]
    out = []
    for nm, item, ench, steps, n in (("bow_full", "bow", [], full, 40), ("bow_power1_", "bow", [("power", 1)], full, 16), ("bow_power5_", "bow", [("power", 5)], full, 16),
                                     ("xbow", "crossbow", [], ["!air 0 30", "!release 0", "say w", "!air 0 8"], 16)):
        for i in range(n):
            out.append((f"{nm}{i}", item, arrows, ench, steps, "camel"))
    return out


def gen(kind, which="all"):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    # 前の回に残った敵（瞬間移動で逃げたエンダーマンなど）に、待っている間に倒されないよう、先にクリエイティブにして片づける
    c = ["gamemode creative", "kill @e[type=!player]"] + ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false", "clear @s", "gamemode survival",
                          "effect @s clear", f"tp @s {X}.5 120 1.5 0 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 16 stone", f"fill {X - 6} 120 -6 {X + 6} 126 16 air", f"tp @s {X}.5 120 1.5 0 0"]
    # 相手は 1 ブロックの柱の上（まわりは深さ 6 の堀。歩いて外れないように。鈍化 7 では BDS のラクダは止まらない）。
    # 堀は前後左右とも 2 ブロック（1 ブロックだと BDS のラクダは幅 1.7 の体でまたいで歩く）。
    # KDS はモブの箱の幅を 1 までで数えるので、吹き飛んだあと堀に落ちる（BDS は床のふちに乗る）。落ちたあとのことは res で比べない
    moat = [f"fill {X - 2} 113 4 {X + 2} 113 8 stone", f"fill {X - 2} 114 4 {X + 2} 119 8 air", f"setblock {X} 119 6 stone"]
    c += floor + ["say w"] * 6 + floor + moat + [f"!at {X}.5 121.62 1.5", "!look 0 0", "say w"]
    for nm, item, prep, ench, steps, target in (dmg_cases() if which == "dmg" else cases()):
        c += ["effect @s clear", "kill @e[type=!player]", "clear @s", f"tp @s {X}.5 120 1.5 0 0", f"replaceitem entity @s slot.hotbar 0 {item}"] + prep
        c += [f"enchant @s {e} {lv}" for e, lv in ench]
        if ench:
            c += ["!air 0", "!release 0", "say w"]
        wait = 1 if target in ("husk", "blaze", "enderman", "iron_golem") else 3
        target, _, tz = target.partition("@")
        c += [f"summon {target} {X}.5 120 {tz or TZ}"] + ["say w"] * wait + [f"say CASE_{nm}"] + steps + ["say w", "say w", "say w", "say END"]
    c += ["kill @e[type=!player]", "gamerule domobspawning true", "say END"]
    print("|".join(c))


def res(path):
    cur = None
    me = None  # 自分の rid（名前のない「データ  rid=N」の行から）
    for l in open(path, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        m = re.match(r"データ  rid=(\d+) ", l)
        if m and me is None:
            me = m.group(1)
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur, moves, seen, hurt, last, fell = m.group(1), 0, set(), False, None, False
            print("##", cur)
            continue
        if cur is None:
            continue
        if l.startswith("> say END"):
            cur = None
            continue
        l = re.sub(r" @[\d:.]+$", "", l)
        raw = l
        l = re.sub(r"rid=\d+", "rid=N", l)
        if l.startswith("出来事 rid=N event=2") and not hurt:
            hurt = True
            # 当たる前に相手が歩いていたら、その場面は比べられない
            if last and (abs(last[0] - X - 0.5) > 0.05 or abs(last[2] - TZ) > 0.05) and "far" not in cur:
                print("  ※相手が動いていた [%.2f %.2f %.2f]" % (last[0] - X - 0.5, last[1] - 120, last[2] - TZ))
        if "細かく動いた" in l:
            ty = l.split()[1]
            if ty.startswith("位置=") or re.search(r"item|xp_orb|arrow|trident|snowball|egg|pearl|potion|wind_charge|bottle|player", ty):
                continue
            p = [float(x) for x in re.search(r"位置=\[([^\]]+)\]", l).group(1).split()]
            if not hurt:
                last = p
                continue  # 当たる前の歩きは見ない
            if last and max(abs(p[i] - last[i]) for i in range(3)) < 0.005:
                continue  # 向きだけ変わった
            if p[1] < 119.5:
                fell = True  # 堀に落ちた。このあとの傷（落下）は比べない
            last = p
            moves += 1
            if moves <= 4:
                print("  動いた %s %d [%.2f %.2f %.2f]" % (ty, moves, p[0] - X - 0.5, p[1] - 120, p[2] - TZ))
            continue
        if re.match(r"音 (ambient|step|mob\.camel\.(stand|sit)|disappeared|reappeared|throw)", l) or "xp_orb" in l:
            continue
        m = re.match(r"効果 \S+ (op=\d+ id=\d+ 強さ=\d+ 時間=\d+) rid=(\d+)", raw)
        if m:
            # モブに付いた効果の知らせは比べない（BDS は、矢・ポーションでモブに付いた効果を MobEffect で知らせない）
            if m.group(2) != me:
                continue
            l = "効果 " + m.group(1)
        if l.startswith("出来事(場所) 1051"):
            continue
        if fell and (l.startswith("体力(") or re.match(r"出来事 rid=N event=2 data=5", l)):
            continue
        if re.match(r"体力\(|体力 |音 |出来事|効果|物が出た|ノックバック", l) and l not in seen:
            seen.add(l)
            # 小数 1 けたに丸める（5.65 が 5.6 と 5.7 に分かれないよう、ほんの少し足してから）
            print("  " + re.sub(r"-?\d+\.\d+", lambda m: "%.1f" % (float(m.group(0)) + 2e-4), l)[:170])


if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "all")
    else:
        res(sys.argv[2])
