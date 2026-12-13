#!/usr/bin/env python3
# 氷渡り・束縛の呪い（KDS だけ。BDS は gt-join の !air で防具を着ない）: python3 frost.py <say a の数> > cmds.txt
import sys
na = int(sys.argv[1])
c = ['say a'] * na + ['weather clear', 'gamerule dodaylightcycle false', 'gamerule domobspawning false', 'time set 6000', 'clear @s', 'gamemode survival',
     'fill -6 119 -6 6 119 6 stone', 'fill -6 120 -6 6 125 6 air', 'fill 1 119 -3 5 119 3 water', 'tp @s 0.5 120 0.5', '!at 0.5 121.62 0.5', 'say w', 'say w']
c += ['replaceitem entity @s slot.hotbar 0 diamond_boots', 'say w', 'enchant @s frost_walker 2', 'enchant @s binding', 'say w', '!air 0', 'say w', 'say w',
      'testfor @s[hasitem={item=diamond_boots,location=slot.armor.feet}]', 'say CASE_frost_before']
c += [f'testforblock {x} 119 0 frosted_ice' for x in (1, 2, 3, 4)]
c += ['!stay 0.5 120 0.5 2', 'say CASE_frost_after']
c += [f'testforblock {x} 119 0 frosted_ice' for x in (1, 2, 3, 4)] + ['testforblock 1 119 2 frosted_ice', 'testforblock 1 119 3 frosted_ice']
# 束縛: 別の靴を持って着ようとする → 着替えない
c += ['replaceitem entity @s slot.hotbar 1 iron_boots', 'say w', '!air 1', 'say w', 'say w', 'say CASE_binding']
c += ['testfor @s[hasitem={item=diamond_boots,location=slot.armor.feet}]', 'testfor @s[hasitem={item=iron_boots,location=slot.hotbar}]']
# 靴を脱いで 12 秒待つ → とける
c += ['replaceitem entity @s slot.armor.feet 0 air', 'say w'] + ['say w'] * 40 + ['say CASE_melt']
c += [f'testforblock {x} 119 0 frosted_ice' for x in (1, 2, 3, 4)] + [f'testforblock {x} 119 0 water' for x in (1, 2, 3, 4)]
c.append('say END')
print('|'.join(c))
