#!/usr/bin/env python3
"""本と羽ペン（BookEdit）を BDS と比べる（12/14）。

  python3 book.py gen bds|kds > cmds.txt      # KARO_CMDS_FILE に渡す（| 区切り）
  python3 book.py res <記録> > x.res           # 場面ごとの本の中身
  python3 book.py cmp <BDS の res> <KDS の res>  # サーバーが持っている中身（書見台に載った本、無ければ最後に届いた手の本）を比べる

gt-join-2670 の `!book <枠> replace|add <ページ> <文字>` / `delete <ページ>` / `swap <a> <b>` / `sign <題> <書いた人>`
（tools/gt-join-2670/book.go。文字の {あ*300} は繰り返し・\\s は空白・\\n は改行）。
場面ごとに手（ホットバー 0）に本と羽ペンを持たせ、書き込みを送ってから !inv で持ち物の NBT を出す。
"""
import re, sys

A = 'a'
J = 'あ'
CASES = [
    ('replace0', 0, ['!book 0 replace 0 hello']),
    ('ascii256', 0, ['!book 0 replace 0 {a*256}']),
    ('ascii257', 0, ['!book 0 replace 0 {a*257}']),
    ('ascii300', 0, ['!book 0 replace 0 {a*300}']),
    ('ja85', 0, ['!book 0 replace 0 {あ*85}']),
    ('ja86', 0, ['!book 0 replace 0 {あ*86}']),
    ('ja100', 0, ['!book 0 replace 0 {あ*100}']),
    ('ja256', 0, ['!book 0 replace 0 {あ*256}']),
    ('ja300', 0, ['!book 0 replace 0 {あ*300}']),
    ('mixed', 0, ['!book 0 replace 0 {あ*80}{a*20}']),
    ('ja300keep', 0, ['!book 0 replace 0 keep', '!book 0 replace 0 {あ*300}']),
    ('newline', 0, [r'!book 0 replace 0 line1\nline2\s§cred']),
    ('add0empty', 0, ['!book 0 add 0 x']),
    ('addend', 0, ['!book 0 replace 0 p0', '!book 0 add 1 p1']),
    ('addmid', 0, ['!book 0 replace 0 p0', '!book 0 replace 1 p1', '!book 0 add 1 ins']),
    ('addgap', 0, ['!book 0 replace 0 p0', '!book 0 add 5 p5']),
    ('replgap', 0, ['!book 0 replace 3 p3']),
    ('replgap2', 0, ['!book 0 replace 0 p0', '!book 0 replace 2 p2']),
    ('delete', 0, ['!book 0 replace 0 p0', '!book 0 replace 1 p1', '!book 0 delete 0']),
    ('delete_out', 0, ['!book 0 replace 0 p0', '!book 0 delete 3']),
    ('swap', 0, ['!book 0 replace 0 p0', '!book 0 replace 1 p1', '!book 0 swap 0 1']),
    ('swap_out', 0, ['!book 0 replace 0 p0', '!book 0 swap 0 4']),
    ('replempty', 0, ['!book 0 replace 0 p0', '!book 0 replace 0']),
    ('page49', 0, ['!book 0 replace 49 last']),
    ('page50', 0, ['!book 0 replace 50 over']),
    ('page50b', 0, ['!book 0 replace 0 p0', '!book 0 replace 50 over']),
    ('many_add', 0, [f'!book 0 add {i} n{i}' for i in range(52)]),
    ('sign', 0, ['!book 0 replace 0 body', '!book 0 sign Title Someone']),
    ('sign_long', 0, ['!book 0 replace 0 body', '!book 0 sign {t*40} Someone']),
    ('sign_ja', 0, ['!book 0 replace 0 {あ*100}', '!book 0 sign {本*20} 誰か']),
    ('sign_empty', 0, ['!book 0 sign T A']),
    ('slot3_held0', 3, ['!book 3 replace 0 other']),
    ('slot0_wrong1', 0, ['!book 1 replace 0 wrong']),
    ('closed_edit', 0, ['!book 0 replace 0 open', 'setblock 2 -60 0 lectern', 'say w', '!use 0 2 -60 0 1', '!hold 4', 'say w', 'replaceitem entity @s slot.hotbar 0 writable_book 1', 'say w', '!book 0 replace 0 notopen', 'setblock 2 -60 0 air']),
    ('ja256_rep', 0, ['!book 0 replace 0 {あ*256}', '!book 0 replace 1 {い*200}{a*56}']),
    ('rapid', 0, ['!book 0 replace 0 a', '!book 0 replace 0 ab', '!book 0 replace 0 abc', '!book 0 replace 1 x', '!book 0 replace 0 abcd']),
]


def gen(kind, fast=False):
    na, nw = (100, 30) if kind == 'bds' else (50, 4)
    c = ['say a'] * na + ['clear @s', 'gamemode survival', 'time set 6000', 'gamerule domobspawning false', 'kill @e[type=!player]',
                          'fill -3 -61 -3 3 -61 3 stone', 'fill -3 -60 -3 3 -55 3 air', 'tp @s 0.5 -60 0.5', 'say w', '!at 0.5 -58.38 0.5'] + ['say w'] * nw
    for tag, slot, ops in CASES:
        c += ['clear @s', f'replaceitem entity @s slot.hotbar {slot} writable_book 1', 'setblock 2 -60 0 air', 'say w', 'say w', f'say CASE_{tag}']
        # BDS は本を開いて（何もない所へ使って）からでないと BookEdit を受け付けない（開くと pages:[] を付けて送り直す）
        c += [f'!air {slot} 4', f'!release {slot}', 'say w']
        for o in ops:
            # BDS は入力（PlayerAuthInput）の tick で処理するので、送るたびに入力を少し送る
            c += [o, '!hold 2'] if tag == 'rapid' else [o, '!hold 4', 'say w']
        # BDS は書き込みのあと本を送り直さない。書見台に置かせて、サーバーが持っていた中身（BlockActorData）を見る
        c += ['say w', '!inv', 'setblock 2 -60 0 lectern', 'say w', f'!use {slot} 2 -60 0 1', '!hold 4', 'say w', 'say w', 'clear @s written_book 0 0', 'say END']
    # 長すぎる文字（BDS は 768 を超えると読めずに切る）は最後
    c += ['clear @s', 'replaceitem entity @s slot.hotbar 0 writable_book 1', 'say w', 'say CASE_ascii1000', '!air 0 4', '!release 0', 'say w', '!book 0 replace 0 {a*1000}', '!hold 4', 'say w', 'say END']
    c += ['say w', 'say END']
    print('|'.join(c), end='')


def res(path):
    cur = None
    got = {}
    order = []
    for l in open(path, errors='replace'):
        l = l.rstrip('\n')
        m = re.search(r'> say CASE_(\S+)', l)
        if m:
            cur = m.group(1)
            order.append(cur)
            got[cur] = []
            continue
        if cur is None:
            continue
        if '> say END' in l:
            cur = None
            continue
        m = re.search(r'ホットバー (\d+): id=(-?\d+) meta=(\d+) 数=(\d+) nbt=(.*)', l)
        if m:
            nbt = m.group(5)
            nbt = re.sub(r'(.)\1{9,}', lambda x: f'{x.group(1)}*{len(x.group(0))}', nbt)
            nbt = re.sub(r'(あ)\1{9,}', lambda x: f'あ*{len(x.group(0))}', nbt)
            got[cur].append(f'枠{m.group(1)} id={m.group(2)} 数={m.group(4)} {nbt}')
            continue
        m = re.search(r'ブロックエンティティ \S+ \S+ \S+ (map\[.*)', l)
        if m and 'Lectern' in l:
            nbt = re.sub(r'(.)\1{9,}', lambda x: f'{x.group(1)}*{len(x.group(0))}', m.group(1))
            got[cur].append('書見台 ' + nbt)
            continue
        m = re.search(r'返事 ok=(\S+) (commands.clear\S*) (\S*)', l)
        if m:
            got[cur].append(f'clear {m.group(1)} {m.group(2)} {m.group(3)}')
            continue
        m = re.search(r'持ち物 (\d+)/(\d+): id=(-?\d+)', l)
        if m:
            got[cur].append(f'送り直し 窓{m.group(1)} 枠{m.group(2)}')
    for k in order:
        print('##', k)
        for x in got[k]:
            print('  ' + x)


def cmp(bpath, kpath):
    def content(path):
        d = {}
        cur = None
        for l in open(path):
            l = l.rstrip()
            if l.startswith('## '):
                cur = l[3:]
                d[cur] = [None, None]
                continue
            s = l.strip()
            if s.startswith('枠'):
                m = re.search(r'id=(\d+) 数=1 (map.*)', s)
                if m:
                    d[cur][0] = (m.group(1), m.group(2))
            if s.startswith('書見台') and 'book:' in s:
                m = re.search(r'Name:minecraft:(\w+) WasPickedUp:0(?: tag:(map\[.*\]))?\] hasBook', s)
                if m:
                    d[cur][1] = ({'writable_book': '521', 'written_book': '522'}.get(m.group(1), m.group(1)), m.group(2) or 'map[]')
        return d
    b, k = content(bpath), content(kpath)
    same = 0
    for c in b:
        bv = b[c][1] or b[c][0]
        kv = k.get(c, [None, None])
        kv = kv[1] or kv[0]
        if bv == kv:
            same += 1
        else:
            print('##', c, '\n B', str(bv)[:250], '\n K', str(kv)[:250])
    print('同じ', same, '/', len(b))


if __name__ == '__main__':
    if len(sys.argv) >= 3 and sys.argv[1] == 'gen':
        gen(sys.argv[2])
    elif len(sys.argv) >= 3 and sys.argv[1] == 'res':
        res(sys.argv[2])
    elif len(sys.argv) >= 4 and sys.argv[1] == 'cmp':
        cmp(sys.argv[2], sys.argv[3])
    else:
        print(__doc__)
