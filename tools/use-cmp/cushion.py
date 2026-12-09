#!/usr/bin/env python3
"""クッション（1.26.70 の新しいアイテム。置くとエンティティ minecraft:cushion になり、座れる）の点検の命令を作る。

    python3 tools/use-cmp/cushion.py 100 60 > cmds-bds.txt   # BDS 用（say a 100・say w 60。間隔 150ms）
    python3 tools/use-cmp/cushion.py 50 6 > cmds-kds.txt     # KDS 用
      → KARO_SHOW_YAW=1 KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で流し、CASE ごとに 音・出来事・物が出た・つながり・消えた を見比べる

BDS 1.26.70.3 で測ったこと（12/10。実験的な機能なしの世界で動く）:
- 置けるのはブロックの上の面だけ。場所はブロックの上（x+0.5, y+1, z+0.5。下のブロックの形は見ない）。向きは置いた人の向き +180。音 spawn。
  同じ所にもうあれば置けない。Variant = 色（黒 0・赤 1 … 白 15）。/summon は白。
- 支え: 置いた瞬間と、その後ときどき（下を消すと 2 秒ほど）。石・ガラス・葉・上付きハーフ・階段・柵・ソウルサンド・泥・ハチミツ・農地は残る。
  下付きハーフ・雪・カーペット・ランタン・エンドポータルの枠・空気は壊れる。
- 壊れる: LevelEvent 2021（その色の羊毛）・音 death（高さの真ん中）・アイテム 1 個（y+0.125・上へ 0.2）。/damage 1 でも殴っても 1 回で壊れる。
  クリエイティブで殴ると物は出ない。/kill は何も出さずに消える。
- 座る: 触る → 音 mount・SetActorLink type=1。座っている間にもう一度触っても何も起きない。壊れると真上（+0.274）に降りる。

道具の落とし穴: `!use` は同じホットバーの場所（2）を使い回し、床は毎回 glass → stone と作り直す
（クライアントが番号を知らないブロックをクリックすると、BDS は 1 回めを捨てて番号を送り直すだけ）。
"""
import sys

na, nw = int(sys.argv[1]), int(sys.argv[2])
x = 3900
P = "replaceitem entity @s slot.hotbar 2"
c = ["say a"] * na + ["weather clear", "clear @s", "gamemode survival", f"tp @s {x}.5 120 1.5"] + ["say w"] * nw
floor = [f"fill {x - 4} 119 -4 {x + 4} 119 5 glass", f"fill {x - 4} 119 -4 {x + 4} 119 5 stone", f"fill {x - 4} 120 -4 {x + 4} 125 5 air",
         "kill @e[type=cushion]", "kill @e[type=item]", f"tp @s {x}.5 120 1.5"]
c += floor + ["say w"] * 10 + floor + [f"!at {x}.5 121.62 1.5", f"!use 2 {x} 119 2 1", "say w", "say w"]


def case(name, *use):
    return [f"say CASE_{name}", *use, "say w", "say w", "say w", "say END"]


# いろいろなブロックの上（入れ物を開くブロックは入れない: 開いたままだと次のクリックが効かない）
tops = ["glass", 'stone_slab ["minecraft:vertical_half"="top"]', 'stone_slab ["minecraft:vertical_half"="bottom"]', "oak_fence", "soul_sand", "farmland",
        "oak_leaves", "snow_layer", "oak_stairs"]
tops2 = ["honey_block", "white_carpet", "end_portal_frame", "lantern", "mud", "grass_path"]
for row, z in ((tops, -2), (tops2, -3)):
    for i, b in enumerate(row):
        c.append(f"setblock {x - 4 + i} 120 {z} {b}")
c += [f"{P} red_cushion 32", "say w"]
for row, z in ((tops, -2), (tops2, -3)):
    for i, b in enumerate(row):
        c += case("on_" + b.split()[0] + ("_top" if '"top"' in b else ""), f"!use 2 {x - 4 + i} 120 {z} 1")
c += ["kill @e[type=cushion]", "kill @e[type=item]", f"fill {x - 4} 120 -3 {x + 4} 121 -2 air", f"setblock {x + 2} 120 0 stone", "say w"]
c += case("01_place_top", f"!use 2 {x} 119 0 1")
c += case("02_same_spot_again", f"!use 2 {x} 119 0 1")
c += case("03_side_face", f"!use 2 {x + 2} 120 0 4")
c += case("04_bottom_face", f"!use 2 {x + 2} 120 0 0")
c += case("05_damage_1", f"damage @e[type=cushion,x={x},y=120,z=0,r=1,c=1] 1")
c += [f"{P} white_cushion 4", "say w"]
c += case("06_place_white", f"!use 2 {x + 1} 119 0 1")
c += case("07_kill", "kill @e[type=cushion]")
c += case("08_place_white", f"!use 2 {x + 1} 119 0 1")
c += [f"{P} air", "say w"]
c += case("09_hit_survival", "!hit 2 cushion")
c += [f"{P} black_cushion 4", "say w"]
c += case("10_place_black", f"!use 2 {x - 1} 119 0 1")
c += ["gamemode creative", f"{P} air", "say w"]
c += case("11_hit_creative", "!hit 2 cushion")
c += ["gamemode survival", f"{P} red_cushion 4", "say w"]
c += case("12_place_red", f"!use 2 {x} 119 0 1")
c += [f"{P} air", "say w"]
c += case("13_touch_sit", "!touch 2 cushion")
c += case("14_touch_again", "!touch 2 cushion")
c += case("15_hit_while_sitting", "!hit 2 cushion")
c += case("16_summon_in_air", f"summon cushion {x} 121 -2")
c += case("17_summon_on_floor", f"summon cushion {x} 120 -2")
c += case("18_floor_removed", f"setblock {x} 119 -2 air", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w", "say w")
c += case("19_testfor", "testfor @e[type=cushion]")
print("|".join(c + ["say w", "say END"]))
