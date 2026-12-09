#!/usr/bin/env python3
"""置く・使うの点検: 全アイテムを 1 つずつ持って石の床の上の面をクリックし、起きたこと（置かれたブロックの状態・音・出た物）を比べる。

    python3 tools/use-cmp/place.py items.txt 3700 100 60 0 700 > cmds-bds-0.txt     # BDS 用: 0 件めから 700 件
    python3 tools/use-cmp/place.py items.txt 3700 50 6 0 700 > cmds-kds-0.txt       # KDS 用
      → KARO_CMDS_FILE=<ファイル> KARO_CMD_GAP=150 で流す（1 件 1.5 秒ほど。700 件で 18 分）
    python3 tools/use-cmp/norm.py bds.log > b.txt; python3 tools/use-cmp/norm.py kds.log > k.txt; python3 tools/use-cmp/cmp.py b.txt k.txt

- items.txt は `karo-worldgen items` の出力（番号 名前）。スポーンエッグ・液体や魚のバケツ・火打石などは外す（場が荒れる）。
- サバイバルで、件ごとに clear → replaceitem → 片付け（fill air・kill）→ クリック。立ち位置は床の南（z=1.5）、置かれる所は (x,120,0)。
"""
import sys

path, x, na, nw, start, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), int(sys.argv[6])
SKIP_END = ("_spawn_egg", "_bucket", "command_block", "_boat", "_raft", "minecart")
SKIP = {"flint_and_steel", "fire_charge", "tnt", "end_crystal", "bucket", "structure_block", "jigsaw", "barrier", "allow", "deny", "border_block", "light_block", "structure_void",
        "water", "lava", "flowing_water", "flowing_lava", "fire", "soul_fire", "portal", "end_portal", "end_gateway", "bedrock", "dragon_egg", "respawn_anchor", "bed", "armor_stand",
        "firework_rocket", "ender_pearl", "wind_charge", "snowball", "egg", "experience_bottle", "splash_potion", "lingering_potion", "trident", "ender_eye", "lead", "painting", "frame", "glow_frame"}
names = []
for l in open(path):
    s = l.split()[1].replace("minecraft:", "") if len(l.split()) > 1 else ""
    if not s or ":" in s or s in SKIP or any(s.endswith(e) for e in SKIP_END) or s.startswith("element_") or s.startswith("hard_") or s.startswith("light_block"):
        continue
    names.append(s)
names = sorted(set(names))[start:start + count]
c = ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule randomtickspeed 0", "gamerule domobspawning false", "clear @s", "gamemode survival", f"tp @s {x}.5 120 1.5"] + ["say w"] * nw
# 床はいったん別のブロックにしてから石にする: クライアントが番号を知らないブロックをクリックすると、BDS は 1 回めを捨てて番号を送り直すだけ
floor = [f"fill {x - 4} 119 -4 {x + 4} 119 5 glass", f"fill {x - 4} 119 -4 {x + 4} 119 5 stone", f"fill {x - 4} 120 -4 {x + 4} 125 5 air", f"tp @s {x}.5 120 1.5"]
c += floor + ["say w"] * 10 + floor + [f"!at {x}.5 121.62 1.5", f"!use 3 {x} 119 2 1", "say w", "say w"]
for i, n in enumerate(names):
    c += [f"fill {x - 1} 120 -1 {x + 1} 122 0 air", f"setblock {x} 119 0 stone", "clear @s", f"replaceitem entity @s slot.hotbar 2 {n} 1", f"say CASE_{n}", f"!use 2 {x} 119 0 1", "say w", "say END"]
    if i % 20 == 19:
        c += ["kill @e[type=!player]", f"tp @s {x}.5 120 1.5"]
print("|".join(c + ["say w"] * 5 + ["say END"]))
