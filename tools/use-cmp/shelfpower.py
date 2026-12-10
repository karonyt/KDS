#!/usr/bin/env python3
"""棚をレッドストーンでつなぐ動き（通電・つながり方・ホットバーごとの入れ替え・コンパレーター）を BDS と比べる。

  python3 shelfpower.py gen bds|kds p|q|r > cmds.txt   # KARO_CMDS_FILE に渡す（| 区切り）
  python3 shelfpower.py res <記録>                      # 場面ごとの結果（BDS と KDS で diff する）

  p = 3 つ並べて順に通電・切る・足す、つながった棚をクリック（ホットバーと入れ替え）
  q = つながり方の細かい場合（4 つ並び・端を切る・向きや木が違う・壊す・通電した所へ置く・北向き/東向き）
  r = 左右に別の組があるとき、コンパレーターの読み（replaceitem block で中身を変える）

res は karo-worldgen blocks で状態の番号を読み解く（リポジトリの根で動かす）。
棚の型 powered_shelf_type = 0 単独・1 右端・2 中・3 左端（左右は正面から見た向き）。
"""
import re, subprocess, sys

X, Y = 5100, 5120


def head(na, nw):
    c = ['say a'] * na + ['weather clear', 'clear @s', 'gamemode survival', f'tp @s {X}.5 120 2.5'] + ['say w'] * nw
    # 床は一度ガラスにしてから石へ（BDS は、クライアントがまだ見ていない番号のブロックへの最初のクリックを捨てる）
    floor = [f'fill {X-5} 119 -4 {X+25} 119 5 glass', f'fill {X-5} 119 -4 {X+25} 119 5 stone', f'fill {X-5} 120 -4 {X+25} 125 5 air', 'kill @e[type=item]', f'tp @s {X}.5 120 2.5']
    return c + floor + ['say w'] * 8 + floor + [f'!at {X}.5 121.62 2.5', f'!use 8 {X} 119 3 1', 'say w', 'say w']


def sh(dx, f='south', wood='oak'):
    return f'setblock {X+dx} 120 0 {wood}_shelf ["minecraft:cardinal_direction"="{f}"]'


def rb(dx):
    return f'setblock {X+dx} 121 0 redstone_block'


def off(dx):
    return f'setblock {X+dx} 121 0 air'


W = ['say w'] * 4
CLR = [f'fill {X-4} 120 0 {X+4} 121 0 air', 'say w']


def case(name, setup, act):
    return CLR + setup + ['say w', 'say w', f'say CASE_{name}'] + act + W + ['say END']


def part_p():
    c = []
    c += ['say CASE_place3', sh(-1), sh(0), sh(1)] + W + ['say END']
    c += ['say CASE_power_mid', rb(0)] + W + ['say END']
    c += ['say CASE_power_left', rb(-1)] + W + ['say END']
    c += ['say CASE_power_right', rb(1)] + W + ['say END']
    c += ['say CASE_unpower_mid', off(0)] + W + ['say END']
    c += ['say CASE_repower_mid', rb(0)] + W + ['say END']
    c += ['say CASE_add_4th', sh(2), 'say w', rb(2)] + W + ['say END']
    c += ['say CASE_add_5th', sh(-2), 'say w', rb(-2)] + W + ['say END']
    c += ['say CASE_remove_5th_4th', f'setblock {X-2} 120 0 air', f'setblock {X-2} 121 0 air', f'setblock {X+2} 120 0 air', f'setblock {X+2} 121 0 air'] + W + ['say END']
    for i, it in enumerate(['stone', 'dirt', 'oak_planks', 'cobblestone', 'sand', 'gravel', 'glass', 'brick_block', 'bookshelf']):
        c.append(f'replaceitem entity @s slot.hotbar {i} {it} {i+1}')
    click = lambda name, slot, dx, cx: [f'say CASE_{name}', f'!use {slot} {X+dx} 120 0 3 {cx} 0.5 1', 'say w', 'say w', '!inv', 'say END']
    c += ['say w'] + click('click_mid_centre', 4, 0, 0.5) + click('click_mid_again', 4, 0, 0.5) + click('click_left_leftcol', 0, -1, 0.1)
    c += [off(1), 'say w', 'say w'] + click('two_powered_click_left', 0, -1, 0.5) + click('two_powered_click_right_unpowered', 7, 1, 0.5)
    c += [off(-1), 'say w', 'say w'] + click('one_powered_click_mid', 3, 0, 0.5)
    return c


def part_q():
    c = []
    three = [sh(-1), sh(0), sh(1), rb(-1), 'say w', rb(0), 'say w', rb(1)]
    four = [sh(-1), sh(0), sh(1), sh(2), rb(-1), 'say w', rb(0), 'say w', rb(1), 'say w', rb(2)]
    c += case('four_join_mid', [sh(-2), sh(-1), sh(0), sh(1), rb(-2), 'say w', rb(-1), 'say w', rb(1)], [rb(0)])
    c += case('three_unpower_right', three, [off(1)])
    c += case('three_unpower_left', three, [off(-1)])
    c += case('pair_unpower', [sh(-1), sh(0), rb(-1), 'say w', rb(0)], [off(0)])
    c += case('four_unpower_left', four, [off(-1)])
    c += case('four_unpower_mid', four, [off(0)])
    c += case('diff_facing', [sh(-1), sh(0, 'north'), rb(-1)], [rb(0)])
    c += case('diff_wood', [sh(-1), sh(0, 'south', 'spruce'), rb(-1)], [rb(0)])
    c += case('break_mid', three, [f'setblock {X} 120 0 air'])
    c += case('place_powered', [sh(-1), rb(-1), rb(0)], [sh(0)])
    c += case('five_power_order', [sh(-2), sh(-1), sh(0), sh(1), sh(2), rb(-2), 'say w', rb(2), 'say w', rb(0)], [rb(-1), 'say w', 'say w', rb(1)])
    c += case('north_three', [sh(-1, 'north'), sh(0, 'north'), sh(1, 'north'), rb(-1), 'say w', rb(0)], [rb(1)])
    c += case('east_three', [f'setblock {X} 120 {dz} oak_shelf ["minecraft:cardinal_direction"="east"]' for dz in (-1, 0, 1)] + [f'setblock {X} 121 -1 redstone_block', 'say w', f'setblock {X} 121 0 redstone_block'], [f'setblock {X} 121 1 redstone_block'])
    c += [f'fill {X} 120 -1 {X} 121 1 air']
    return c


def part_r():
    c = []
    c += case('single_x_pair', [sh(-1), sh(0), sh(1), sh(2), rb(-1), 'say w', rb(1), 'say w', rb(2)], [rb(0)])
    c += case('pair_x_pair', [sh(-2), sh(-1), sh(0), sh(1), sh(2), rb(-2), 'say w', rb(-1), 'say w', rb(1), 'say w', rb(2)], [rb(0)])
    c += case('three_x_pair', [sh(-3), sh(-2), sh(-1), sh(0), sh(1), sh(2), rb(-3), 'say w', rb(-2), 'say w', rb(-1), 'say w', rb(1), 'say w', rb(2)], [rb(0)])
    c += CLR
    R = lambda i, it, n=1: f'replaceitem block {Y} 120 0 slot.container {i} {it} {n}'
    # コンパレーターは cardinal_direction=south で、南（z=0）の棚を読んで北のワイヤーへ出す
    c += [f'tp @s {Y}.5 120 2.5', f'setblock {Y} 120 0 oak_shelf ["minecraft:cardinal_direction"="south"]', f'setblock {Y} 120 -2 redstone_wire', f'setblock {Y} 120 -1 unpowered_comparator ["minecraft:cardinal_direction"="south"]', 'say w', 'say w']
    cmp = lambda name, cmds: [f'say CASE_cmp_{name}'] + cmds + W + ['say END']
    c += cmp('s0', [R(0, 'stone')]) + cmp('s0s1', [R(1, 'stone')]) + cmp('s0s1s2', [R(2, 'stone')])
    c += cmp('s1s2', [R(0, 'air')]) + cmp('s2', [R(1, 'air')]) + cmp('none', [R(2, 'air')])
    c += cmp('s1', [R(1, 'stone')]) + cmp('s1_64', [R(1, 'stone', 64)]) + cmp('s0_sword_s1_64', [R(0, 'diamond_sword')]) + cmp('s0s2', [R(1, 'air'), R(2, 'dirt', 3)])
    c += cmp('powered', [f'setblock {Y} 121 0 redstone_block'])
    return c


def gen(kind, part):
    na, nw = (100, 60) if kind == 'bds' else (50, 6)
    print('|'.join(head(na, nw) + {'p': part_p, 'q': part_q, 'r': part_r}[part]() + ['say w', 'say END']), end='')


def res(path):
    lines = [l.rstrip('\n') for l in open(path, errors='replace')]
    hs = sorted(set(re.findall(r'ブロック: \[\d+ 120 -?\d+\] -> (\d+)', '\n'.join(lines))))
    names = {}
    if hs:
        out = subprocess.run(['./target/release/karo-worldgen', 'blocks'] + hs, capture_output=True, text=True).stdout
        for l in out.splitlines():
            m = re.match(r'(\d+) minecraft:(\S+) (.*)', l)
            if not m:
                continue
            st = m.group(3)
            d = re.search(r'cardinal_direction", String\("(\w+)"', st)
            pb = re.search(r'powered_bit", Byte\((\d)', st)
            pt = re.search(r'powered_shelf_type", Int\((\d)', st)
            sg = re.search(r'redstone_signal", Int\((\d+)', st)
            names[m.group(1)] = m.group(2) + (f'[{d.group(1)[0]} 通電{pb.group(1)} 型{pt.group(1)}]' if pt else '') + (f'[信号{sg.group(1)}]' if sg and m.group(2) == 'redstone_wire' else '')
    cur = None
    got = {}
    order = []
    for l in lines:
        m = re.search(r'> say CASE_(\S+)', l)
        if m:
            cur = m.group(1)
            got[cur] = []
            order.append(cur)
            continue
        if cur is None:
            continue
        if '> say END' in l:
            cur = None
            continue
        m = re.search(r'ブロック: \[(\d+) 120 (-?\d+)\] -> (\d+)', l)
        if m:
            n = names.get(m.group(3), m.group(3))
            if 'shelf' in n or 'wire' in n or n == 'air':
                got[cur].append(f'{int(m.group(1))-X:+d},{m.group(2)}: {n}')
            continue
        if 'ブロックエンティティ' in l or 'ホットバー' in l or '音 ' in l or '返事 ok=false' in l:
            l = re.sub(r'^\[\S+\] ', '', l)
            l = re.sub(r' @[\d:.]+', '', l)
            l = re.sub(r' data=-?\d+ ent="[^"]*"', '', l)
            l = l.replace('BlockEntityVersion:0 ', '')
            l = re.sub(r'map\[(?:Block:map\[name:\S+ states:map\[\] version:\d+\] )?Count:(\d+) Damage:0 Name:minecraft:(\w+) WasPickedUp:0(?: tag:map\[Damage:0\])?\]', r'\2x\1', l)
            l = re.sub(r'map\[Count:0 Damage:0 Name: WasPickedUp:0\]', '-', l)
            l = re.sub(r'ホットバー (\d): id=(-?\d+) meta=0 数=(\d+).*', r'H\1=\2x\3', l)
            l = re.sub(r'ブロックエンティティ \[(\d+) 120 (-?\d+)\] map\[(?:Items:(\[.*\]) )?id:Shelf.*', lambda m: f'BE {int(m.group(1))-X:+d},{m.group(2)} {m.group(3) or "空"}', l)
            got[cur].append(l)
    for k in order:
        print('##', k)
        # 順番と、BDS が同じ物を 2 回送る分は見ない
        for x in sorted(set(got[k])):
            print('  ' + x[:200])


if __name__ == '__main__':
    if len(sys.argv) >= 4 and sys.argv[1] == 'gen':
        gen(sys.argv[2], sys.argv[3])
    elif len(sys.argv) >= 3 and sys.argv[1] == 'res':
        res(sys.argv[2])
    else:
        print(__doc__)
