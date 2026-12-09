#!/usr/bin/env python3
"""棚（oak_shelf など）の点検の命令を作る: 置く・素手で空を触る・取る・入れ替える・上の面・帯の外・壊す。

    python3 tools/use-cmp/shelf.py 100 60 > cmds-bds.txt    # BDS 用（say a 100・say w 60。間隔 150ms）
    python3 tools/use-cmp/shelf.py 50 6 > cmds-kds.txt      # KDS 用
    python3 tools/use-cmp/shelf.py 100 60 area > cmds.txt   # 当たりの範囲（高さ・列の境目）を 1 点ずつ
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で流し、norm.py / cmp.py で比べる

`!use <ホットバー> x y z <面> <cx> <cy> <cz>` の後ろ 3 つが、面の中の当てる位置。
BDS 1.26.70.3 で測ったこと（12/10）: 正面の高さ 4/16〜11/16 の帯だけが効く・列の境目は 5/16 と 11/16・手の物を丸ごと入れ替える・
音は置く/取るとも place_item、入れ替えは single_swap・全部空になると BE は {id: Shelf} だけ・壊すと中身が落ちる。
"""
import sys

na, nw = int(sys.argv[1]), int(sys.argv[2])
x = 3500
P = "replaceitem entity @s slot.hotbar"
c = ["say a"] * na + ["weather clear", "clear @s", "gamemode survival", f"tp @s {x}.5 120 1.5"] + ["say w"] * nw
floor = [f"fill {x - 4} 119 -4 {x + 4} 119 5 stone", f"fill {x - 4} 120 -4 {x + 4} 125 5 air", f"tp @s {x}.5 120 1.5"]
c += floor + ["say w"] * 10 + floor + [f"!at {x}.5 121.62 1.5", f"!use 3 {x} 119 2 1", "say w", "say w"]
if len(sys.argv) > 3:
    pts = [(0.5, y) for y in (0.05, 0.2, 0.24, 0.26, 0.4, 0.6, 0.68, 0.7, 0.8, 0.95)] + [(u, 0.5) for u in (0.02, 0.3, 0.32, 0.5, 0.68, 0.7, 0.98)]
    for u, y in pts:
        c += [f"setblock {x} 120 0 air", f"setblock {x} 120 0 oak_shelf", f"{P} 2 stone 5", f"say CASE_u{u}_y{y}", f"!use 2 {x} 120 0 3 {u} {y} 1", "say w", "say END"]
else:
    c += [f"setblock {x} 120 0 oak_shelf", f"{P} 2 stone 5", f"{P} 4 dirt 7", "say w"]
    for name, use in [
        ("1_place_left", f"!use 2 {x} 120 0 3 0.1 0.5 1"),
        ("2_empty_on_empty_mid", f"!use 3 {x} 120 0 3 0.5 0.5 1"),
        ("3_take_left", f"!use 3 {x} 120 0 3 0.1 0.5 1"),
        ("4_place_right", f"!use 3 {x} 120 0 3 0.9 0.5 1"),
        ("5_swap_right", f"!use 4 {x} 120 0 3 0.9 0.5 1"),
        ("6_top_face", f"!use 4 {x} 120 0 1 0.5 1 0.5"),
        ("7_place_mid_low", f"!use 4 {x} 120 0 3 0.5 0.1 1"),
        ("8_break", f"setblock {x} 120 0 air destroy"),
    ]:
        c += [f"say CASE_{name}", use, "say w", "say w", "!inv", "say END"]
print("|".join(c + ["say w", "say END"]))
