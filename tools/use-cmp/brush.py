#!/usr/bin/env python3
"""ブラシと怪しげな砂・砂利の点検の命令を作る（測ったことは src/game/blocks/brush.rs の頭）。

    python3 tools/use-cmp/brush.py 100 60 > cmds-bds.txt   # BDS 用（say a 100・say w 60。間隔 150ms）
    python3 tools/use-cmp/brush.py 50 6 > cmds-kds.txt     # KDS 用
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で流し、CASE ごとに ブロック・ブロックエンティティ・音・出来事・ホットバー を見比べる

1 回の `!use` が 1 回はく（押し続けている間、本物のクライアントはクリックを繰り返し送る）。`!use` 1 回は 0.55 秒ほどかかる。
`!look <yaw> <pitch>` と `!hold <回数>`（入力だけを 50ms おきに送る）もあるが、BDS は視線も押し続けも見ていなかった。
"""
import sys

na, nw = int(sys.argv[1]), int(sys.argv[2])
x = 4100
P = "replaceitem entity @s slot.hotbar 2"
c = ["say a"] * na + ["weather clear", "clear @s", "gamemode survival", f"tp @s {x}.5 120 1.5"] + ["say w"] * nw
floor = [f"fill {x - 4} 119 -4 {x + 4} 119 5 glass", f"fill {x - 4} 119 -4 {x + 4} 119 5 stone", f"fill {x - 4} 120 -4 {x + 4} 125 5 air", "kill @e[type=item]", f"tp @s {x}.5 120 1.5"]
c += floor + ["say w"] * 10 + floor + [f"!at {x}.5 121.62 1.5", f"!use 2 {x} 119 2 1", "say w", "say w"]
side = f"!use 2 {x} 120 0 3 0.5 0.5 1"
top = f"!use 2 {x} 120 0 1 0.5 1 0.5"
c += [f"setblock {x} 120 0 suspicious_sand", f"{P} brush", "say w"]
c += ["say CASE_1_sand_14_clicks"] + [side] * 14 + ["say w", "say w", "!inv", "say END"]
c += [f"setblock {x} 120 0 air", f"setblock {x} 120 0 suspicious_gravel", "say w"]
c += ["say CASE_2_gravel_top_face_14_clicks"] + [top] * 14 + ["say w", "say w", "!inv", "say END"]
# 途中でやめる → 戻り方
c += [f"setblock {x} 120 0 air", f"setblock {x} 120 0 suspicious_sand", "say w"]
c += ["say CASE_3_sand_6_clicks_then_wait"] + [side] * 6 + ["say w"] * 40 + ["say END"]
c += [f"setblock {x} 120 0 air", f"setblock {x} 120 0 suspicious_sand", "say w"]
c += ["say CASE_4_sand_1_click_then_wait", side] + ["say w"] * 30 + ["say END"]
c += ["gamemode creative", "say w", f"setblock {x} 120 0 air", f"setblock {x} 120 0 suspicious_sand", "say w"]
c += ["say CASE_5_creative_12_clicks"] + [side] * 12 + ["say w", "say w", "!inv", "say END"]
c += ["say CASE_6_plain_stone", f"!use 2 {x + 1} 119 0 1", "say w", "say END"]
print("|".join(c + ["say w", "say END"]))
