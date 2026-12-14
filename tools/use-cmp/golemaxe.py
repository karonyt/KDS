#!/usr/bin/env python3
"""銅のゴーレムに斧（錆を落とす・蝋を取る）とハニカムを使ったときを BDS と比べる（12/14）。

  python3 golemaxe.py gen bds|kds > cmds.txt     # KARO_CMDS_FILE に渡す。KARO_SHOW_DATA=1 KARO_SND_DATA=1 で流す
  python3 golemaxe.py res <記録> [items.txt]      # 場面ごとの結果（mobuse.py の res と同じ形。BDS と KDS で diff する）

場面 = 錆の段（summon の出来事 from_player_exposed など）を決めて銅のゴーレムを 1 体出す →
ホットバー 0 の物で触る（!touch。手順を続けるときは物を持ち替えて触る）→ 持ち物・音・状態（性質）・出来事を記録。
"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import mobuse

X = 5500
# （名前, 出すときの出来事, ゲームモード, [(物, 数), ...] を順に使う）
CASES = [
    ('plain_axe', '', 'survival', [('iron_axe', 1)]),
    ('exposed_axe', 'minecraft:from_player_exposed', 'survival', [('iron_axe', 1)]),
    ('weathered_axe', 'minecraft:from_player_weathered', 'survival', [('iron_axe', 1)]),
    ('oxidized_axe', 'minecraft:from_player_oxidized', 'survival', [('iron_axe', 1)]),
    ('oxidized_axe3', 'minecraft:from_player_oxidized', 'survival', [('stone_axe', 1), ('stone_axe', 1), ('stone_axe', 1), ('stone_axe', 1)]),
    ('oxidized_gold', 'minecraft:from_player_oxidized', 'survival', [('golden_axe', 1)]),
    ('oxidized_creative', 'minecraft:from_player_oxidized', 'creative', [('iron_axe', 1)]),
    ('oxidized_wax_axe', 'minecraft:from_player_oxidized', 'survival', [('honeycomb', 2), ('iron_axe', 1), ('iron_axe', 1)]),
    ('plain_wax_axe', '', 'survival', [('honeycomb', 2), ('diamond_axe', 1), ('diamond_axe', 1)]),
    ('exposed_wax_twice', 'minecraft:from_player_exposed', 'survival', [('honeycomb', 2), ('honeycomb', 2)]),
    ('weathered_shears', 'minecraft:from_player_weathered', 'survival', [('shears', 1)]),
    ('weathered_pickaxe', 'minecraft:from_player_weathered', 'survival', [('iron_pickaxe', 1)]),
]


def gen(kind):
    na, nw = (100, 60) if kind == 'bds' else (50, 6)
    c = ['say a'] * na + ['weather clear', 'time set 6000', 'gamerule mobgriefing false', 'gamerule domobspawning false', 'clear @s', 'gamemode survival',
                          'effect @s resistance 100000 255 true', f'tp @s {X}.5 120 3.5'] + ['say w'] * nw
    c += [f'fill {X-6} 119 -6 {X+6} 119 6 stone', f'fill {X-6} 120 -6 {X+6} 125 6 air', 'kill @e[type=!player]', 'say w', 'kill @e[type=item]',
          f'tp @s {X}.5 120 3.5', 'say w', f'!at {X}.5 121.62 3.5', 'say w']
    for tag, ev, gm, steps in CASES:
        c += ['clear @s', f'gamemode {gm}', f'summon copper_golem {X} 120 0' + (f' 0 0 {ev}' if ev else ''), 'say w', 'say w']
        c += [f'say CASE_{tag}']
        for i, (item, cnt) in enumerate(steps):
            c += ['clear @s', f'replaceitem entity @s slot.hotbar 0 {item} {cnt}', 'say w', f'say STEP_{i}_{item}', '!touch 0 copper_golem'] + ['say w'] * 3 + ['!inv']
        c += ['say w', 'say END', 'gamemode survival', f'tp @s {X}.5 120 3.5', 'kill @e[type=!player]', 'say w', 'kill @e[type=item]', 'say w']
    c += ['gamerule mobgriefing true', 'effect @s clear', 'say w', 'say END']
    print('|'.join(c), end='')


def res(path, items='items.txt'):
    """mobuse.res と同じ見方で、手順（STEP）ごとに分けて出す。手の物は耐久（Damage）も"""
    import re, tempfile
    lines = open(path, errors='replace').read().splitlines()
    out = []
    for l in lines:
        m = re.search(r'> say CASE_(\S+)', l)
        if m:
            case = m.group(1)
            out.append(l.replace('CASE_' + case, 'CASE_copper_golem+' + case + '__0'))
            continue
        m = re.search(r'> say STEP_(\d+)_(\S+)', l)
        if m:
            out.append('[Alice] > say END')
            out.append(f'[Alice] > say CASE_copper_golem+{case}__{m.group(1)}_{m.group(2)}')
            continue
        m = re.search(r'ホットバー 0: .*nbt=map\[.*Damage:(\d+)', l)
        if m:
            out.append(l)
            out.append(f'音 耐久{m.group(1)} [] data=0 ent=""')
            continue
        out.append(l)
    with tempfile.NamedTemporaryFile('w', delete=False, suffix='.log') as f:
        f.write('\n'.join(out))
    mobuse.res(f.name, items)


if __name__ == '__main__':
    if len(sys.argv) >= 3 and sys.argv[1] == 'gen':
        gen(sys.argv[2])
    elif len(sys.argv) >= 3 and sys.argv[1] == 'res':
        res(sys.argv[2], *(sys.argv[3:4] or ['items.txt']))
    else:
        print(__doc__)
