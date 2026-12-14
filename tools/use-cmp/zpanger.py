#!/usr/bin/env python3
"""ゾンビピグリンの仲間の怒りと、一撃で倒したときの反撃を BDS と比べる。

    python3 tools/use-cmp/zpanger.py gen box  bds|kds > cmds.txt   # 仲間の怒りが届く広さ
    python3 tools/use-cmp/zpanger.py gen kill bds|kds > cmds.txt   # 隣で一撃で倒す（トラップタワーの形）
      → KARO_CMDS_FILE=cmds.txt KARO_CMD_GAP=300 KARO_SHOW_DATA=1 KARO_SND_DATA=1 KARO_NO_PACKS=1 で流す
    python3 tools/use-cmp/zpanger.py gen events bds|kds > cmds.txt # 傷・死の出来事と狙う相手（SetActorData 6）
    python3 tools/use-cmp/zpanger.py res <ログ>

BDS 1.26.70.3 で測ったこと（12/14）:
- 殴られたゾンビピグリンのまわりの仲間は、同じ人を狙い（SetActorData 6 = 人の id）、全員が mob.warning を鳴らす。
- 届く広さは表の broadcast_range 20 ではない。殴られた者の当たりの箱を 12 広げた箱に掛かる仲間:
  横は中心の差 12 まで（13 から外）、斜め (12,12) も届く（球ではない）、上は足の差 13 まで（14 から外）。
  1 回だけ z の -12 が届かなかった（殴られた者が檻の中で少し動いたためと推測。確かめていない）。
- 一撃で倒すと、死んだ知らせ（出来事 3）のあと倒れた者が mob.warning を 1 回鳴らすが、殴り返さない。仲間にも知らせない
  （broadcast_anger_when_dying false）。オオカミ・アイアンゴーレム・ハチ・パンダ・ラマ・シロクマも殴り返さない。
- 倒れる傷（殴る・/damage・落ちる）では傷の出来事（2）を送らず、出来事 3 だけ。/damage の種類なしの 2 は data -1。
- 狙う相手は SetActorData の 6（Target）だけを送る: 狙うと人の id、やめる（人がクリエイティブになる）と 0。
  人に倒されたモブは、ブタでもパンダでも 6 = 倒した人と mob.warning（倒されて狙った形）。落ちる・/damage で倒れたときは無い。
  牛・羊は殴られただけでは狙わない（6 も warning も無い）。パンダ・クモ・ゾンビピグリンは殴られると 6 と warning。
"""
import re
import sys

X, Z = 800, 2


def W(n):
    return ["say w"] * n


def cage(x, y, z):
    return [f"fill {x-1} {y-1} {z-1} {x+1} {y+2} {z+1} glass", f"fill {x} {y} {z} {x} {y+1} {z} air"]


def head(kind):
    na, nw = (3, 10) if kind == "bds" else (3, 4)
    return ["say a"] * na + ["weather clear", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false", "difficulty normal",
                             "gamemode survival", "clear @s", f"tp @s {X}.5 121 {Z}.5"] + W(nw)


def gen_box(kind):
    c = head(kind)
    fl = [f"fill {X-30} 119 {Z-20} {X+30} 119 {Z+20} stone", f"fill {X-30} 120 {Z-20} {X+30} 136 {Z+20} air"]
    c += fl + W(8) + fl + ["kill @e[type=!player]", "effect @s clear", "effect @s resistance 3000 3 true"] + W(2)
    VX, VZ = X + 2, Z
    # (横 x, 横 z, 上)
    sets = [
        [(12, 0, 0), (13, 4, 0), (-12, 0, 0), (-13, -4, 0), (12, 12, 0), (-12, -12, 0), (0, 12, 0), (0, -13, 0), (-9, 6, 0)],
        [(-6, 0, 13), (6, 0, 14), (-3, 4, 12), (3, 4, 10), (9, 0, 6), (-9, 6, 9), (6, 8, 0), (-6, -11, 0), (9, -9, 0)],
    ]
    for rep, pts in enumerate(sets):
        c += ["kill @e[type=!player]", f"fill {X-30} 120 {Z-20} {X+30} 136 {Z+20} air"] + W(2)
        c += cage(VX, 120, VZ)
        for dx, dz, dy in pts:
            c += cage(VX + dx, 120 + dy, VZ + dz)
        for dx, dz, dy in pts:
            c += [f"summon zombie_pigman {VX+dx}.5 {120+dy} {VZ+dz}.5 0 0 minecraft:spawn_adult"]
        c += [f"tp @s {X}.5 120 {Z}.5 facing {VX}.5 121 {VZ}.5", f"!at {X}.5 121.62 {Z}.5"] + W(4)
        c += [f"summon zombie_pigman {VX}.5 120 {VZ}.5 0 0 minecraft:spawn_adult"] + W(4)
        c += [f"say CASE_BOX{rep}", "!hit 0 zombie_pigman"] + W(25) + ["say END"]
    return c


def gen_kill(kind):
    c = head(kind)
    fl = [f"fill {X-6} 119 {Z-6} {X+10} 119 {Z+6} stone", f"fill {X-6} 120 {Z-6} {X+10} 124 {Z+6} air"]
    c += fl + W(6) + fl + ["kill @e[type=!player]", "replaceitem entity @s slot.hotbar 1 netherite_sword", "effect @s clear", "effect @s resistance 3000 3 true",
                           "effect @s strength 3000 60 true"] + W(2)
    for i, mob in enumerate(["zombie_pigman"] * 6 + ["wolf"] * 2 + ["iron_golem"] * 2 + ["bee", "panda", "llama", "polar_bear"]):
        c += ["kill @e[type=!player]", "effect @s instant_health 1 5", f"tp @s {X}.5 120 {Z}.5 facing {X+2}.5 121 {Z}.5", f"!at {X}.5 121.62 {Z}.5"] + W(2)
        sp = " 0 0 minecraft:spawn_adult" if mob == "zombie_pigman" else ""
        c += [f"summon {mob} {X+1}.5 120 {Z}.5{sp}"] + W(3 + i % 3)
        c += [f"say CASE_KILL{i}_{mob}", "say KILL", f"!hit 1 {mob}"] + W(5) + ["say END"]
    return c


def gen_events(kind):
    c = head(kind)
    fl = [f"fill {X-10} 119 {Z-10} {X+10} 119 {Z+10} stone", f"fill {X-10} 120 {Z-10} {X+10} 150 {Z+10} air"]
    c += fl + W(6) + fl + ["kill @e[type=!player]", "effect @s clear", "effect @s resistance 3000 3 true", f"tp @s {X}.5 120 {Z}.5 facing {X+2}.5 121 {Z}.5",
                           f"!at {X}.5 121.62 {Z}.5"] + W(2)

    def case(n, body, w=12):
        return [f"say CASE_{n}"] + body + W(w) + ["say END", "kill @e[type=!player]"] + W(2)
    c += [f"summon pig {X+3}.5 120 {Z}.5"] + W(3) + case("E0_damage_kill", ["damage @e[type=pig] 100"])
    c += [f"summon pig {X+3}.5 120 {Z}.5"] + W(3) + case("E1_damage_hurt", ["damage @e[type=pig] 2"])
    c += [f"summon pig {X+3}.5 145 {Z}.5"] + W(1) + case("E2_fall_kill", [], 30)
    c += case("E3_zombie_acquire", [f"summon zombie {X+6}.5 120 {Z}.5"], 12)
    c += [f"summon zombie {X+6}.5 120 {Z}.5"] + W(15) + case("E4_target_clear", ["gamemode creative"], 10) + ["gamemode survival"]
    for i, m in enumerate(["cow", "panda", "sheep", "zombie_pigman", "spider"]):
        c += [f"summon {m} {X+1}.5 120 {Z}.5"] + W(3) + case(f"F{i}_fist_{m}", ["!hit 0 " + m], 8)
    c += ["replaceitem entity @s slot.hotbar 1 netherite_sword", "effect @s strength 3000 60 true"]
    for i, m in enumerate(["panda", "panda", "pig", "cow"]):
        c += [f"summon {m} {X+1}.5 120 {Z}.5"] + W(3) + case(f"K{i}_kill_{m}", ["!hit 1 " + m], 6)
    return c


def res(path):
    cur, out = None, {}
    for l in open(path, errors="replace"):
        m = re.search(r'"\[Alice\] (CASE_[^"]+)"', l)
        if m:
            cur = m.group(1)
            out[cur] = []
            continue
        if '"[Alice] KILL"' in l and cur:
            out[cur].append("|KILL|")
            continue
        if '"[Alice] END"' in l:
            cur = None
        if not cur:
            continue
        m = re.search(r"出来事 rid=(\d+) event=([23]) data=(-?\d+)", l)
        if m:
            out[cur].append(f"ev{m.group(2)}" + (f"/{m.group(3)}" if m.group(2) == "2" else "") + f"@{m.group(1)[-3:]}")
        elif re.search(r"データ minecraft:\w+ rid=\d+ : 6=-?\d+$", l.strip()):
            out[cur].append("T6=" + ("0" if l.strip().endswith("6=0") else "人"))
        elif "mob.warning" in l:
            m = re.search(r"\[([\d.\-]+) ([\d.\-]+) ([\d.\-]+)\]", l)
            out[cur].append("warn@" + ",".join(str(round(float(v))) for v in m.groups()))
        elif re.search(r"音 attack ", l):
            out[cur].append("ATTACK")
        else:
            m = re.search(r"^\[Alice\] 体力 ([\d.]+)", l)
            if m:
                out[cur].append("hp" + m.group(1)[:4])
    for k, v in out.items():
        print(k, " ".join(v))


if __name__ == "__main__":
    if sys.argv[1] == "gen":
        g = {"box": gen_box, "kill": gen_kill, "events": gen_events}[sys.argv[2]]
        print("|".join(g(sys.argv[3]) + W(3) + ["say END"]))
    else:
        res(sys.argv[2])
