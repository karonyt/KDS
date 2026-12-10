#!/usr/bin/env python3
"""アイテムをモブに使ったとき（えさ・毛刈り・乳しぼり・鞍・染料・バケツなど）の結果を BDS と比べる。

  python3 mobuse.py gen bds|kds [始め 数] > cmds.txt     # KARO_CMDS_FILE に渡す（| 区切り）
  KARO_SHOW_DATA=1 KARO_SND_DATA=1 で流す（モブの状態の変化と、だれの音かを書き出す）
  python3 mobuse.py res <記録> [items.txt]               # 場面ごとの結果（BDS と KDS で diff する）

場面 = モブを 1 体出す → サバイバルのプレイヤーがホットバー 0 の物で触る（!touch）→ 持ち物・音・状態・出来事・出た物を記録 → 片付ける。
モブは動くので、位置や向きは比べない。確率で決まる物（手なずけ）は成功と失敗の両方がありうる。
"""
import re, sys

X = 5500

# （モブ, 出すときの出来事, 物, 数）
CASES = [
    ('cow', '', 'wheat', 2), ('cow', '', 'bucket', 1), ('cow', '', 'shears', 1), ('cow', 'minecraft:entity_born', 'wheat', 2), ('cow', 'minecraft:entity_born', 'bucket', 1),
    ('mooshroom', '', 'bowl', 2), ('mooshroom', '', 'shears', 1), ('mooshroom', '', 'bucket', 1), ('mooshroom', '', 'wheat', 2),
    ('sheep', '', 'shears', 1), ('sheep', '', 'wheat', 2), ('sheep', '', 'red_dye', 2), ('sheep', '', 'bone_meal', 2), ('sheep', 'minecraft:entity_born', 'shears', 1), ('sheep', 'minecraft:entity_born', 'wheat', 2),
    ('pig', '', 'carrot', 2), ('pig', '', 'potato', 2), ('pig', '', 'beetroot', 2), ('pig', '', 'saddle', 1), ('pig', '', 'wheat', 2),
    ('chicken', '', 'wheat_seeds', 2), ('chicken', '', 'melon_seeds', 2), ('chicken', '', 'wheat', 2),
    ('rabbit', '', 'carrot', 2), ('rabbit', '', 'golden_carrot', 2), ('rabbit', '', 'dandelion', 2),
    ('wolf', '', 'bone', 8), ('wolf', 'minecraft:on_tame', 'bone', 2), ('wolf', 'minecraft:on_tame', 'red_dye', 2), ('wolf', 'minecraft:on_tame', 'beef', 2), ('wolf', 'minecraft:on_tame', 'wolf_armor', 1), ('wolf', '', 'beef', 2),
    ('cat', '', 'cod', 8), ('cat', 'minecraft:on_tame', 'cod', 2), ('cat', 'minecraft:on_tame', 'red_dye', 2), ('ocelot', '', 'cod', 8),
    ('parrot', '', 'wheat_seeds', 8), ('parrot', '', 'cookie', 2),
    ('horse', '', 'apple', 2), ('horse', '', 'golden_carrot', 2), ('horse', '', 'saddle', 1), ('horse', 'minecraft:on_tame', 'saddle', 1), ('horse', 'minecraft:on_tame', 'iron_horse_armor', 1), ('horse', 'minecraft:on_tame', 'golden_carrot', 2), ('horse', '', 'air', 0),
    ('donkey', 'minecraft:on_tame', 'chest', 2), ('donkey', '', 'chest', 2), ('mule', 'minecraft:on_tame', 'chest', 2),
    ('llama', '', 'wheat', 2), ('llama', '', 'hay_block', 2), ('llama', 'minecraft:on_tame', 'chest', 2), ('llama', 'minecraft:on_tame', 'red_carpet', 2),
    ('fox', '', 'sweet_berries', 2), ('fox', '', 'glow_berries', 2), ('turtle', '', 'seagrass', 2), ('panda', '', 'bamboo', 2), ('bee', '', 'poppy', 2),
    ('axolotl', '', 'tropical_fish_bucket', 1), ('axolotl', '', 'water_bucket', 1), ('cod', '', 'water_bucket', 1), ('salmon', '', 'water_bucket', 1), ('pufferfish', '', 'water_bucket', 1), ('tropicalfish', '', 'water_bucket', 1), ('tadpole', '', 'water_bucket', 1), ('tadpole', '', 'slime_ball', 2),
    ('frog', '', 'slime_ball', 2), ('goat', '', 'wheat', 2), ('goat', '', 'bucket', 1), ('camel', '', 'cactus', 2), ('camel', '', 'saddle', 1), ('sniffer', '', 'torchflower_seeds', 2),
    ('armadillo', '', 'spider_eye', 2), ('armadillo', '', 'brush', 1), ('strider', '', 'warped_fungus', 2), ('strider', '', 'saddle', 1), ('hoglin', '', 'crimson_fungus', 2),
    ('snow_golem', '', 'shears', 1), ('iron_golem', '', 'iron_ingot', 2), ('creeper', '', 'flint_and_steel', 1), ('bogged', '', 'shears', 1),
    ('villager', '', 'air', 0), ('villager', '', 'emerald', 2), ('zombie_villager', '', 'golden_apple', 2), ('piglin', '', 'gold_ingot', 2),
    ('allay', '', 'diamond', 2), ('copper_golem', '', 'honeycomb', 2), ('copper_golem', '', 'iron_axe', 1), ('copper_golem', '', 'shears', 1),
    ('dolphin', '', 'cod', 2), ('happy_ghast', '', 'white_harness', 1), ('happy_ghast', 'minecraft:entity_born', 'snowball', 2), ('nautilus', '', 'pufferfish', 4), ('nautilus', 'minecraft:on_tame', 'saddle', 1),
    ('skeleton_horse', '', 'saddle', 1), ('zombie_horse', '', 'saddle', 1), ('trader_llama', '', 'wheat', 2),
    ('cow', '', 'lead', 2), ('sheep', '', 'lead', 2), ('boat', '', 'lead', 2), ('iron_golem', '', 'lead', 2), ('villager', '', 'lead', 2), ('zombie', '', 'lead', 2),
    ('cow', '', 'name_tag', 2), ('armor_stand', '', 'iron_helmet', 1), ('armor_stand', '', 'air', 0), ('minecart', '', 'air', 0), ('boat', '', 'air', 0), ('chest_minecart', '', 'air', 0), ('hopper_minecart', '', 'air', 0),
    ('zombie', '', 'iron_sword', 1), ('enderman', '', 'air', 0), ('slime', '', 'bucket', 1), ('squid', '', 'bucket', 1), ('cow', '', 'glass_bottle', 2), ('bee', '', 'glass_bottle', 2),
]


def gen(kind, a=0, n=10**9):
    na, nw = (100, 60) if kind == 'bds' else (50, 6)
    c = ['say a'] * na + ['weather clear', 'time set 6000', 'gamerule mobgriefing false', 'clear @s', 'gamemode survival', 'effect @s resistance 100000 255 true', f'tp @s {X}.5 120 3.5'] + ['say w'] * nw
    c += [f'fill {X-6} 119 -6 {X+6} 119 6 stone', f'fill {X-6} 120 -6 {X+6} 125 6 air', 'kill @e[type=!player]', 'say w', 'kill @e[type=item]', f'tp @s {X}.5 120 3.5', 'say w', f'!at {X}.5 121.62 3.5', 'say w']
    for i, (mob, ev, item, cnt) in enumerate(CASES[a:a + n]):
        c += ['clear @s']
        if item != 'air':
            c += [f'replaceitem entity @s slot.hotbar 0 {item} {cnt}']
        c += [f'summon {mob} {X} 120 0' + (f' 0 0 {ev}' if ev else ''), 'say w', 'say w']
        tag = mob + ('+' + ev.split(':')[1] if ev else '') + '__' + item
        c += [f'say CASE_{tag}', f'!touch 0 {mob}'] + ['say w'] * 4 + ['!inv', '!close', 'say END', f'tp @s {X}.5 120 3.5', 'kill @e[type=!player]', 'say w', 'kill @e[type=item]', 'say w']
    c += ['gamerule mobgriefing true', 'effect @s clear', 'say w', 'say END']
    print('|'.join(c), end='')


# いつでも鳴る音・比べない音
NOISE = {'ambient', 'ambient.baby', 'ambient.in.water', 'ambient.in.air', 'step', 'step.baby', 'breathe', 'splash', 'swim', 'fall.small', 'fall.big', 'land', 'ambient.tame', 'flap', 'jump', 'ambient.worried', 'ambient.aggressive', 'sniff', 'ambient.pollinate', 'ambient.candidate'}


def res(path, items='items.txt'):
    ids = {}
    try:
        for l in open(items):
            p = l.split()
            if len(p) == 2:
                ids[p[0]] = p[1].replace('minecraft:', '')
    except OSError:
        pass
    cur = None
    order = []
    got = {}
    mob = None
    for l in open(path, errors='replace'):
        l = l.rstrip('\n')
        m = re.search(r'> say CASE_(\S+)', l)
        if m:
            cur = m.group(1)
            mob = 'minecraft:' + cur.split('__')[0].split('+')[0]
            got[cur] = []
            order.append(cur)
            continue
        if cur is None:
            continue
        if '> say END' in l:
            cur = None
            continue
        g = got[cur]
        m = re.search(r'ホットバー 0: id=(-?\d+) meta=\d+ 数=(\d+)', l)
        if m:
            g.append(f'手 {ids.get(m.group(1), m.group(1))}x{m.group(2)}')
            continue
        m = re.search(r'音 (\S+) \[.*?\] data=(-?\d+) ent="([^"]*)"', l)
        if m:
            if m.group(1) not in NOISE:
                g.append(f'音 {m.group(1)} {m.group(3).replace("minecraft:", "")}')
            continue
        m = re.search(r'物が出た: id=(-?\d+) 数=(\d+)', l)
        if m:
            g.append(f'物 {ids.get(m.group(1), m.group(1))}x{m.group(2)}')
            continue
        m = re.search(r'エンティティ (\S+) rid=', l)
        if m:
            g.append(f'出た {m.group(1).replace("minecraft:", "")}')
            continue
        m = re.search(r'出来事 rid=\d+ event=(\d+) data=(-?\d+)', l)
        if m:
            g.append(f'出来事 {m.group(1)}')
            continue
        m = re.search(r'出来事\(場所\) (\d+) data=(-?\d+)', l)
        if m:
            g.append(f'出来事(場所) {m.group(1)}')
            continue
        m = re.search(r'データ (\S+) rid=\d+ :(.*)', l)
        if m and m.group(1) == mob:
            # 旗（0 と 92）は立っている番号に直す。動きで変わる値（空気・的・向き）は見ない
            out = []
            for k, v in re.findall(r' (\d+)=(\S+)', m.group(2).split(' 性質=')[0]):
                k = int(k)
                if k in (0, 92):
                    bits = [str(i + (64 if k == 92 else 0)) for i in range(64) if int(v) >> i & 1]
                    out.append(('旗' if k == 0 else '旗2') + '[' + ' '.join(bits) + ']')
                elif k not in (1, 6, 7, 42, 43, 44, 58, 59, 60, 119):
                    out.append(f'{k}={v}')
            if ' 性質=' in m.group(2):
                out.append('性質=' + m.group(2).split(' 性質=')[1])
            if out:
                g.append('データ ' + ' '.join(out))
            continue
        m = re.search(r'持ち物 (\S+) rid=\d+ slot=(\d+) id=(-?\d+) 数=(\d+)', l)
        if m and m.group(1) == mob:
            g.append(f'持ち物 {ids.get(m.group(3), m.group(3))}x{m.group(4)}')
            continue
        for key in ('つながり', '入れ物を開いた', '消えた', '返事 ok=false'):
            if key in l:
                l2 = re.sub(r'^\[\S+\] ', '', l)
                l2 = re.sub(r'(乗り物|乗る人)=-?\d+', r'\1=N', l2)
                l2 = re.sub(r'消えた -?\d+', '消えた', l2)
                l2 = re.sub(r'window=\d+', 'window=N', l2)
                g.append(l2[:120])
    for k in order:
        print('##', k)
        for x in sorted(set(got[k])):
            print('  ' + x)


if __name__ == '__main__':
    if len(sys.argv) >= 3 and sys.argv[1] == 'gen':
        gen(sys.argv[2], *[int(v) for v in sys.argv[3:5]])
    elif len(sys.argv) >= 3 and sys.argv[1] == 'res':
        res(*sys.argv[2:4])
    else:
        print(__doc__)
