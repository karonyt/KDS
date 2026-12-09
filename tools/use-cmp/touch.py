#!/usr/bin/env python3
"""素手で使う（右クリック）の点検: 全ブロックを 1 つずつ同じ場所に置いて素手でクリックし、起きたことを BDS と KDS で比べる。

    python3 tools/use-cmp/touch.py defaults.txt 3100 30 36 > cmds-bds.txt    # BDS 用（say a・say w を多めに）
    python3 tools/use-cmp/touch.py defaults.txt 3100 3 6 > cmds-kds.txt      # KDS 用
    python3 tools/use-cmp/touch.py defaults.txt 3100 30 60 900 > cmds-bds-2.txt   # 900 件めから（続き）
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で gt-join-2670 の cmd モードに流す（1,300 ブロックで 25 分ほど。
        命令が長いので環境変数 KARO_CMDS には入らない。BDS は say w を 60 ほど = 9 秒待つ）
    python3 tools/use-cmp/norm.py bds.log > b.txt; python3 tools/use-cmp/norm.py kds.log > k.txt; python3 tools/use-cmp/cmp.py b.txt k.txt

- defaults.txt は `karo-worldgen defaults` の出力（名前 番号）。液体・火・ポータルなどは外す（drops.py と同じ決まり）。
- クリエイティブで、南の面（面 3）を目の高さより下でクリックする。開いた入れ物は `!close` で閉じてから次へ。
- 件の区切りは say CASE_<名前> 〜 say END。片付け（air に戻す）は件の外。
"""
import sys

path, x0, na, nw = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
SKIP = ("water", "lava", "fire", "ice", "portal", "end_gateway", "moving_block", "piston_arm_collision", "bubble_column", "air", "structure_void", "light_block", "tnt", "allow", "deny",
        "border_block", "barrier", "bedrock", "command_block", "structure_block", "jigsaw", "end_portal_frame", "respawn_anchor", "dragon_egg", "bed")
names = []
for l in open(path):
    s = l.split()[0].replace("minecraft:", "")
    if any(s == k or s.startswith(k + "_") or s.endswith("_" + k) or s == "flowing_" + k for k in SKIP) or s.startswith("element_") or s.startswith("hard_") or s.startswith("colored_torch"):
        continue
    names.append(s)
# 5 つめの引数: 何件めから（1 回で流し切れなかった続き。1 件 1.4 秒ほど）
names = names[int(sys.argv[5]) if len(sys.argv) > 5 else 0:]
x = x0
c = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule randomtickspeed 0", "gamerule domobspawning false", "clear @s", "gamemode creative", f"tp @s {x}.5 120 1.5"] + ["say w"] * nw
# 床は 2 回作る（1 回めはチャンクの読み込み前で outOfWorld になることがある。床が無いと落ちて、クリックが届かない）
floor = [f"fill {x - 4} 119 -4 {x + 4} 119 5 stone", f"fill {x - 4} 120 -4 {x + 4} 125 5 air", f"tp @s {x}.5 120 1.5"]
c += floor + ["say w"] * 10 + floor + [f"!at {x}.5 121.62 1.5", f"!use 3 {x} 119 2 1", "say w", "say w"]
for i, n in enumerate(names):
    c += [f"fill {x - 1} 120 -1 {x + 1} 122 0 air", f"setblock {x} 120 0 {n}", f"say CASE_{n}", f"!use 3 {x} 120 0 3", "say w", "!close", "say END"]
    if i % 100 == 99:
        c += ["kill @e[type=item]", f"tp @s {x}.5 120 1.5"]
print("|".join(c + ["say w"] * 5 + ["say END"]))
