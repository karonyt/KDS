#!/usr/bin/env python3
# 修繕の点検（直った耐久を hasitem の data で調べる）: python3 mend.py <say a の数> > cmds.txt
# BDS は 50・KDS は 12。KARO_CMDS_FILE=cmds.txt KARO_CMD_GAP=300 KARO_HIT_SLOT=1 で gt-join-2670 cmd に流す。
# 12/13 BDS 1.26.70.3: B 100→96・C 0 で経験値 1 入る・C3 1・G 100（直らない）。D の !air 0 は BDS では兜を着なかった（防具の修繕は未確認）
import sys
na = int(sys.argv[1])
W = ['say w'] * 8
c = ['say a'] * na + ['weather clear', 'gamerule dodaylightcycle false', 'gamerule domobspawning false', 'time set 6000', 'clear @s', 'gamemode survival',
     'fill -4 119 -4 4 119 4 stone', 'fill -4 120 -4 4 125 4 air', 'tp @s 0.5 120 0.5', '!at 0.5 121.62 0.5', 'say w', 'say w']
def reset():
    return ['clear @s', 'xp -100L @s', 'replaceitem entity @s slot.armor.head 0 air', 'say w']
def orb(n=1):
    out = []
    for _ in range(n):
        out += ['summon xp_orb 0.5 121 0.5'] + W
    return out
def probe(item, vals, loc=None):
    l = f',location={loc}' if loc else ''
    return [f'testfor @s[hasitem={{item={item},data={v}{l}}}]' for v in vals]
def sword(d):
    return [f'replaceitem entity @s slot.hotbar 0 diamond_sword 1 {d}', 'say w', 'enchant @s mending', 'say w']
# B: 手に Damage 100 → 2 つ
c += reset() + sword(100) + ['say CASE_B_hand100'] + orb(2) + probe('diamond_sword', [100, 99, 98, 97, 96, 95, 94])
# C: Damage 1 → 1 つ（余りは経験値になるか）
c += reset() + sword(1) + ['say CASE_C_hand1'] + orb(1) + probe('diamond_sword', [0, 1])
# C3: Damage 3 → 1 つ
c += reset() + sword(3) + ['say CASE_C3_hand3'] + orb(1) + probe('diamond_sword', [0, 1, 2, 3])
# G: 修繕なしの剣 Damage 100（直らない）
c += reset() + ['replaceitem entity @s slot.hotbar 0 diamond_sword 1 100', 'say w', 'say CASE_G_nomend'] + orb(1) + probe('diamond_sword', [100, 98])
# D: 兜（Damage 50・修繕）を着て、手は無傷の修繕の剣 → 4 つ
c += reset() + ['replaceitem entity @s slot.hotbar 0 diamond_helmet 1 50', 'say w', 'enchant @s mending', 'say w', '!air 0', 'say w', 'say w']
c += ['say CASE_D_worn'] + probe('diamond_helmet', [50], 'slot.armor.head') + probe('diamond_helmet', [50], 'slot.hotbar')
c += sword(0) + ['say CASE_D_head50_hand0'] + orb(4) + probe('diamond_helmet', [50, 48, 46, 44, 42], 'slot.armor.head') + probe('diamond_sword', [0])
c.append('say END')
print('|'.join(c))
