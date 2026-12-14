#!/usr/bin/env python3
# 村人の取引（12/14）: 農民を出す → 払う物を持つ → 触る → !trade auto 0 を 2 回 → 持ち物
import sys
na=int(sys.argv[1])
c=['say a']*na+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','clear @s','gamemode survival','tp @s 0.5 -60 0.5','say w']
c+=['fill -6 -61 -6 6 -61 6 stone','fill -6 -60 -6 6 -57 6 air','kill @e[type=!player]',
    'fill 1 -60 -1 3 -58 1 glass','fill 2 -60 0 2 -59 0 air',
    'summon villager 2.5 -60 0.5 0 0 minecraft:become_farmer',
    'replaceitem entity @s slot.hotbar 1 wheat 64','replaceitem entity @s slot.hotbar 2 potato 64','replaceitem entity @s slot.hotbar 3 carrot 64','replaceitem entity @s slot.hotbar 4 beetroot 64','replaceitem entity @s slot.hotbar 5 emerald 64']
c+=['say w']*40+['!at 0.5 -58.38 0.5','say w','!touch 0 villager']+['say w']*6+['!close','say w','say TOUCH','!touch 0 villager']+['say w']*8
c+=['say TRADE1','!trade auto 0 to 8']+['say w']*6+['!inv','say TRADE2','!trade auto 0 to 8']+['say w']*6+['!inv','!close','say w','say w','say TOUCH2','!touch 0 villager']+['say w']*6+['say END']
print('|'.join(c))
