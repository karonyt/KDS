#!/usr/bin/env python3
# 幸運の点検: /loot give @s mine で、幸運 III のツルハシ・なしのツルハシで同じブロックを N 回「掘った」落とし物を数える
# python3 fortune.py <say a の数> <N> > cmds.txt
# BDS は 50・KDS は 12、KARO_CMD_GAP=150 で流し、python3 fortune.py sum <記録> で件ごとの合計を出す。
# 12/13 BDS 1.26.70.3（25 回ずつ・幸運 III）: ダイヤ 1〜4 平均 2.32・レッドストーン 4〜8・ラピス 4〜36・グロウストーン 2〜4・
# スイカ 4〜9・石炭 1〜4・銅 2〜20（なし: ダイヤ/石炭 1・レッドストーン 4〜5・ラピス 4〜8・グロウストーン 2〜4・スイカ 3〜7・銅 2〜5）。
# 砂利・小麦・ニンジンはこの置き方では落ちてしまい測れていない。
import sys
if sys.argv[1] == "sum":
    import re, collections
    cur = None; res = collections.OrderedDict()
    for l in open(sys.argv[2], errors="replace"):
        m = re.search(r"\"\[Alice\] (CASE_\S+)\"", l)
        if m:
            cur = m.group(1); res[cur] = []; continue
        m = re.search(r"commands.loot.success \[(\d+)\]", l)
        if m and cur:
            res[cur].append(int(m.group(1)))
    for k, v in res.items():
        if v:
            print(f"{k:28s} n={len(v)} 合計={sum(v)} 最小={min(v)} 最大={max(v)}")
    sys.exit(0)
na, N = int(sys.argv[1]), int(sys.argv[2])
c = ['say a'] * na + ['weather clear', 'gamerule dodaylightcycle false', 'gamerule domobspawning false', 'time set 6000', 'clear @s', 'gamemode survival',
     'fill -4 119 -4 8 119 4 dirt', 'fill -4 120 -4 8 125 4 air', 'tp @s 0.5 120 0.5', '!at 0.5 121.62 0.5', 'say w', 'say w']
BL = [('diamond_ore', ''), ('redstone_ore', ''), ('lapis_ore', ''), ('glowstone', ''), ('gravel', ''), ('wheat', '["growth"=7]'), ('carrots', '["growth"=7]'), ('melon_block', ''), ('coal_ore', ''), ('copper_ore', '')]
for i, (b, st) in enumerate(BL):
    c.append(f'setblock {i - 3} 121 3 {b}{st}')
for f in (0, 3):
    c += ['clear @s', 'replaceitem entity @s slot.hotbar 0 netherite_pickaxe', 'say w']
    if f:
        c += ['enchant @s fortune 3', 'say w']
    for i, (b, st) in enumerate(BL):
        c.append(f'say CASE_{b}_f{f}')
        c += [f'loot give @s mine {i - 3} 121 3 mainhand'] * N
c.append('say END')
print('|'.join(c))
