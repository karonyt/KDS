#!/usr/bin/env python3
"""BDS の控えから、KDS のプレイヤーの記録の品へ動的プロパティ（karo_dp）を入れ直す（2026-12-13 Earth）。

背景: KDS は BDS の品の tag.DynamicProperties を読まず、アドオンには karo_dp しか見せていなかった
（src/game/item_dp.rs で直した）。KDS の .dat に DynamicProperties が残っている品は、直した版で読めば戻る。
この道具は、KDS で DynamicProperties も karo_dp も無くなった品（例: 鯖の移動で作り直された品）と、
空に見えた品へ新しく物を入れた品（DynamicProperties と karo_dp の両方がある・karo_dp_bds_old がある）を探して、
BDS の値を入れ直す。

  scan:     item-dp-restore.py scan <KDS の players/> <BDS の bds-players/>
            BDS で動的プロパティを持っていた品ごとに、KDS で同じ場所（入れ物・枠・中の入れ物の枠・品の種類）の品を見て分ける:
              ok      KDS に同じ値がある（DynamicProperties のまま＝直した版で読めば戻る、または karo_dp が同じ）
              changed KDS で karo_dp を書いた（値が違う。合わせ方を決める必要がある）
              lost    KDS の同じ場所の同じ品に、DynamicProperties も karo_dp も無い → restore で入れ直せる
              moved   同じ場所に同じ種類の品が無い（動かした・使った）→ 手で見る
  show:     item-dp-restore.py show <KDS の .dat> <BDS の .dat> <場所>
            両方の値を並べて出す（バックパックなら中身の一覧）。<場所> は scan が出す形（例 Inventory/6、EnderChestInventory/14/Items/3）
  restore:  item-dp-restore.py restore <KDS の .dat> <BDS の .dat> <場所> [--replace | --merge-backpack] [--apply]
            BDS の DynamicProperties を karo_dp にして入れる。既に karo_dp がある品は --replace が無ければ断る
            （--replace は KDS で入れた新しい中身を捨てる。元は .bak の控えにだけ残る）。
            --merge-backpack は MakeCountry のバックパック（bp:data・bp:meta）だけ: BDS の中身と KDS の今の中身を
            合わせる（同じ key の品は個数を足す・bp:meta.total は合計）。ほかのキーは KDS の値を使う。上限（品質×9 種類・
            品質×1 万個）は見ないので、出た数を見て決める。
            --apply が無ければ書かずに結果だけ出す。書くときは <KDS の .dat>.bak-item-dp-<時刻> に控えを取る。

**本人が KDS に入っていない間に書くこと**（入っている間は KDS が持ち物を持っていて、抜けるときに上書きする）。
抜けてすぐは KDS がまだ書いていない保存を持っていることがあるので、抜けてから 1 分以上あける。
BDS の .dat は bds-players/player_server_<uuid>.dat（index.json か UniqueID で引く。scan が組を出す）。
"""
import json
import os
import struct
import sys
import time

# ---- 型を保つ LittleEndian NBT（(tag, value) の組。compound は [(名前, (tag, value))] の list） ----


def _rd(b, i, t):
    if t == 1:
        return struct.unpack_from('<b', b, i)[0], i + 1
    if t == 2:
        return struct.unpack_from('<h', b, i)[0], i + 2
    if t == 3:
        return struct.unpack_from('<i', b, i)[0], i + 4
    if t == 4:
        return struct.unpack_from('<q', b, i)[0], i + 8
    if t == 5:
        return struct.unpack_from('<f', b, i)[0], i + 4
    if t == 6:
        return struct.unpack_from('<d', b, i)[0], i + 8
    if t == 7:
        n = struct.unpack_from('<i', b, i)[0]
        return b[i + 4:i + 4 + n], i + 4 + n
    if t == 8:
        n = struct.unpack_from('<H', b, i)[0]
        return b[i + 2:i + 2 + n].decode('utf-8', 'surrogateescape'), i + 2 + n
    if t == 9:
        et = b[i]
        n = struct.unpack_from('<i', b, i + 1)[0]
        i += 5
        out = []
        for _ in range(n):
            v, i = _rd(b, i, et)
            out.append(v)
        return (et, out), i
    if t == 10:
        out = []
        while True:
            tt = b[i]
            i += 1
            if tt == 0:
                return out, i
            n = struct.unpack_from('<H', b, i)[0]
            k = b[i + 2:i + 2 + n].decode('utf-8', 'surrogateescape')
            i += 2 + n
            v, i = _rd(b, i, tt)
            out.append((k, (tt, v)))
    if t == 11:
        n = struct.unpack_from('<i', b, i)[0]
        return list(struct.unpack_from('<%di' % n, b, i + 4)), i + 4 + 4 * n
    if t == 12:
        n = struct.unpack_from('<i', b, i)[0]
        return list(struct.unpack_from('<%dq' % n, b, i + 4)), i + 4 + 8 * n
    raise ValueError('NBT の型 %d（%d バイト目）' % (t, i))


def _wr(out, t, v):
    if t == 1:
        out += struct.pack('<b', v)
    elif t == 2:
        out += struct.pack('<h', v)
    elif t == 3:
        out += struct.pack('<i', v)
    elif t == 4:
        out += struct.pack('<q', v)
    elif t == 5:
        out += struct.pack('<f', v)
    elif t == 6:
        out += struct.pack('<d', v)
    elif t == 7:
        out += struct.pack('<i', len(v)) + v
    elif t == 8:
        e = v.encode('utf-8', 'surrogateescape')
        out += struct.pack('<H', len(e)) + e
    elif t == 9:
        et, l = v
        out += struct.pack('<bi', et, len(l))
        for x in l:
            _wr(out, et, x)
    elif t == 10:
        for k, (tt, x) in v:
            e = k.encode('utf-8', 'surrogateescape')
            out += struct.pack('<bH', tt, len(e)) + e
            _wr(out, tt, x)
        out += b'\0'
    elif t == 11:
        out += struct.pack('<i', len(v)) + struct.pack('<%di' % len(v), *v)
    elif t == 12:
        out += struct.pack('<i', len(v)) + struct.pack('<%dq' % len(v), *v)
    else:
        raise ValueError(t)


def read_root(b):
    t = b[0]
    n = struct.unpack_from('<H', b, 1)[0]
    name = b[3:3 + n].decode('utf-8', 'surrogateescape')
    v, end = _rd(b, 3 + n, t)
    return name, (t, v), b[end:]


def write_root(name, tv, tail=b''):
    out = bytearray()
    t, v = tv
    e = name.encode('utf-8', 'surrogateescape')
    out += struct.pack('<bH', t, len(e)) + e
    _wr(out, t, v)
    return bytes(out) + tail


def cget(c, k):
    for n, tv in c:
        if n == k:
            return tv
    return None


def cset(c, k, tv):
    for i, (n, _) in enumerate(c):
        if n == k:
            c[i] = (k, tv)
            return
    c.append((k, tv))


def cdel(c, k):
    c[:] = [(n, tv) for n, tv in c if n != k]


# ---- 動的プロパティ（src/game/item_dp.rs と同じ変換） ----


def dp_value(tv):
    t, v = tv
    if t == 1:
        return v != 0
    if t in (2, 3, 4, 5, 6):
        return v
    if t == 8:
        return v
    if t == 9 and len(v[1]) == 3 and v[0] in (5, 6):
        return list(v[1])
    return None


def bds_to_map(dp):
    m = {}
    for _, (pt, kv) in dp:
        if pt != 10:
            continue
        for k, tv in kv:
            if k in m:
                continue
            x = dp_value(tv)
            if x is not None:
                m[k] = x
    return m


def item_dp(item):
    """品（compound）→ (BDS の値 or None, karo_dp の値 or None, karo_dp_bds_old の値 or None)"""
    tag = cget(item, 'tag')
    if not tag or tag[0] != 10:
        return None, None, None
    tag = tag[1]
    b = cget(tag, 'DynamicProperties')
    k = cget(tag, 'karo_dp')
    s = cget(tag, 'karo_dp_bds_old')
    return (bds_to_map(b[1]) if b else None), (json.loads(k[1]) if k else None), (bds_to_map(s[1]) if s else None)


def items_with_dp(c, path=()):
    """プレイヤーの記録の中の、動的プロパティを持つ品を（場所, 品）で出す。シュルカーなどの中（tag.Items）も見る"""
    for cont in ('Inventory', 'Armor', 'Offhand', 'EnderChestInventory'):
        l = cget(c, cont)
        if not l or l[0] != 9:
            continue
        for idx, it in enumerate(l[1][1]):
            yield from _walk_item(it, (cont, str(_slot(it, cont, idx))))


def _slot(it, cont, idx):
    if cont in ('Inventory', 'EnderChestInventory'):
        s = cget(it, 'Slot')
        return s[1] if s else idx
    return idx


def _walk_item(it, path):
    if not cget(it, 'Name') or not cget(it, 'Name')[1]:
        return
    yield path, it
    tag = cget(it, 'tag')
    if tag and tag[0] == 10:
        inner = cget(tag[1], 'Items')
        if inner and inner[0] == 9:
            for idx, x in enumerate(inner[1][1]):
                s = cget(x, 'Slot')
                yield from _walk_item(x, path + ('Items', str(s[1] if s else idx)))


def find(c, where):
    for p, it in items_with_dp(c):
        if '/'.join(p) == where:
            return it
    return None


def load(path):
    b = open(path, 'rb').read()
    return read_root(b)


def name_of(it):
    n = cget(it, 'Name')
    return n[1] if n else ''


def split_groups(m):
    return sorted({k[:-4] for k in m if k.endswith(':len')})


def join_group(m, p):
    try:
        n = int(m.get(p + ':len') or 0)
    except (TypeError, ValueError):
        return None
    s = ''.join(str(m.get('%s_%d' % (p, i), '')) for i in range(n))
    try:
        return json.loads(s) if s else None
    except ValueError:
        return s


def describe(m):
    """値の中身を人が読める形に（分けて入れる組は 1 つの JSON に戻す・バックパックは品の一覧）"""
    if m is None:
        return ['    (なし)']
    out = []
    groups = split_groups(m)
    for p in groups:
        v = join_group(m, p)
        if isinstance(v, list) and v and isinstance(v[0], dict) and 'data' in v[0]:
            out.append('    %s: %d 種類・合計 %d 個' % (p, len(v), sum(int(e.get('count', 0)) for e in v)))
            for e in v:
                d = e.get('data') or {}
                extra = []
                if d.get('nameTag'):
                    extra.append('名前 %s' % d['nameTag'])
                if d.get('enchantments'):
                    extra.append('エンチャント %d' % len(d['enchantments']))
                if d.get('dyp'):
                    extra.append('値 %d' % len(d['dyp']))
                if d.get('lore'):
                    extra.append('説明 %d 行' % len(d['lore']))
                out.append('      %s ×%s%s' % (d.get('typeId'), e.get('count'), ('（' + '・'.join(extra) + '）') if extra else ''))
        else:
            s = json.dumps(v, ensure_ascii=False)
            out.append('    %s: %s' % (p, s if len(s) < 300 else s[:300] + '…（%d 字）' % len(s)))
    for k in sorted(m):
        if any(k == p + ':len' or (k.startswith(p + '_') and k[len(p) + 1:].isdigit()) for p in groups):
            continue
        s = json.dumps(m[k], ensure_ascii=False)
        out.append('    %s = %s' % (k, s if len(s) < 200 else s[:200] + '…（%d 字）' % len(s)))
    return out


def cmd_scan(kds_dir, bds_dir):
    bds = {}
    for f in os.listdir(bds_dir):
        if f.startswith('player_server_') and f.endswith('.dat'):
            try:
                _, (_, c), _ = load(os.path.join(bds_dir, f))
            except Exception as e:  # noqa: BLE001
                print('読めない: %s %s' % (f, e), file=sys.stderr)
                continue
            u = cget(c, 'UniqueID')
            if u:
                bds[u[1]] = (f, c)
    counts = {}
    for f in sorted(os.listdir(kds_dir)):
        if not f.endswith('.dat'):
            continue
        try:
            _, (_, kc), _ = load(os.path.join(kds_dir, f))
        except Exception as e:  # noqa: BLE001
            print('読めない: %s %s' % (f, e), file=sys.stderr)
            continue
        u = cget(kc, 'UniqueID')
        b = bds.get(u[1]) if u else None
        if not b:
            continue
        kitems = {'/'.join(p): it for p, it in items_with_dp(kc)}
        for p, bit in items_with_dp(b[1]):
            bv, _, _ = item_dp(bit)
            if not bv:
                continue
            where = '/'.join(p)
            kit = kitems.get(where)
            if kit is None or name_of(kit) != name_of(bit):
                # ほかの場所に、同じ種類で同じ値の品があれば動かしただけ
                same = [q for q, x in kitems.items() if name_of(x) == name_of(bit) and bv in (item_dp(x)[0], item_dp(x)[1])]
                st = 'ok' if same else 'moved'
            else:
                kb, kk, ks = item_dp(kit)
                if kk is None and kb is None:
                    st = 'lost'
                elif kk is None:
                    st = 'ok' if kb == bv else 'changed'
                elif kk == bv:
                    st = 'ok'
                else:
                    # 直した版で合わせたあと（karo_dp_bds_old）か、合わせる前（両方ある）か、KDS で書き直しただけか
                    st = 'changed'
            counts[st] = counts.get(st, 0) + 1
            if st != 'ok':
                print('%-7s %s %s %s %s' % (st, os.path.join(kds_dir, f), os.path.join(bds_dir, b[0]), where, name_of(bit)))
    print('まとめ: ' + ' '.join('%s=%d' % kv for kv in sorted(counts.items())), file=sys.stderr)


def cmd_show(kds_dat, bds_dat, where):
    _, (_, kc), _ = load(kds_dat)
    _, (_, bc), _ = load(bds_dat)
    bit, kit = find(bc, where), find(kc, where)
    print('BDS の控え（%s）: %s' % (where, name_of(bit) if bit else 'なし'))
    if bit:
        print('\n'.join(describe(item_dp(bit)[0])))
    print('KDS の今（%s）: %s' % (where, name_of(kit) if kit else 'なし'))
    if kit:
        kb, kk, ks = item_dp(kit)
        print('  karo_dp（KDS で書いた値）:')
        print('\n'.join(describe(kk)))
        if kb is not None:
            print('  DynamicProperties（BDS から来たまま・直した版で読むと karo_dp と合わせる）:')
            print('\n'.join(describe(kb)))
        if ks is not None:
            print('  karo_dp_bds_old（直した版で合わせたとき隠れた BDS の値）:')
            print('\n'.join(describe(ks)))


def cmd_restore(kds_dat, bds_dat, where, replace, apply, merge_bp=False):
    name, (rt, kc), tail = load(kds_dat)
    _, (_, bc), _ = load(bds_dat)
    bit, kit = find(bc, where), find(kc, where)
    if not bit:
        sys.exit('BDS の控えの %s に品が無い' % where)
    if not kit:
        sys.exit('KDS の %s に品が無い（動かした・使った）。scan / show で場所を探す' % where)
    if name_of(bit) != name_of(kit):
        sys.exit('品の種類が違う: BDS %s / KDS %s' % (name_of(bit), name_of(kit)))
    bv, _, _ = item_dp(bit)
    if not bv:
        sys.exit('BDS の品に動的プロパティが無い')
    tagtv = cget(kit, 'tag')
    if not tagtv:
        tagtv = (10, [])
        cset(kit, 'tag', tagtv)
    tag = tagtv[1]
    old = cget(tag, 'karo_dp')
    if merge_bp:
        if not old:
            sys.exit('KDS の品に karo_dp が無い。--merge-backpack は要らない（そのまま restore）')
        cur = json.loads(old[1])
        a, b = join_group(bv, 'bp:data') or [], join_group(cur, 'bp:data') or []
        if not isinstance(a, list) or not isinstance(b, list):
            sys.exit('bp:data が品の一覧でない')
        merged = []
        index = {}
        for e in a + b:
            k = e.get('key')
            if k in index:
                index[k]['count'] = int(index[k].get('count', 0)) + int(e.get('count', 0))
            else:
                e = dict(e)
                index[k] = e
                merged.append(e)
        meta = dict(join_group(cur, 'bp:meta') or {})
        meta['total'] = sum(int(e.get('count', 0)) for e in merged)
        nv = {k: v for k, v in cur.items() if not any(k == p + ':len' or (k.startswith(p + '_') and k[len(p) + 1:].isdigit()) for p in ('bp:data', 'bp:meta'))}
        for p, val in (('bp:data', merged), ('bp:meta', meta)):
            js = json.dumps(val, ensure_ascii=False, separators=(',', ':'))
            parts = [js[i:i + 20000] for i in range(0, len(js), 20000)] or ['']
            nv[p + ':len'] = len(parts)
            for i, c in enumerate(parts):
                nv['%s_%d' % (p, i)] = c
        bv = nv
        replace = True
    if old and not replace:
        print('\n'.join(describe(json.loads(old[1]))))
        sys.exit('KDS の品に karo_dp がある（上が今の中身）。捨てて BDS の値にするなら --replace')
    if cget(tag, 'DynamicProperties') and not replace:
        sys.exit('KDS の品に DynamicProperties が残っている＝直した版で読めば戻る。入れ直さなくてよい（それでも入れるなら --replace）')
    cdel(tag, 'DynamicProperties')
    cset(tag, 'karo_dp', (8, json.dumps(bv, ensure_ascii=False, separators=(',', ':'))))
    print('入れる値（%s）:' % ('BDS の控えと KDS の今を合わせた物' if merge_bp else 'BDS の控え'))
    print('\n'.join(describe(bv)))
    if not apply:
        print('（--apply が無いので書いていない）')
        return
    out = write_root(name, (rt, kc), tail)
    bak = '%s.bak-item-dp-%s' % (kds_dat, time.strftime('%Y%m%d-%H%M%S'))
    with open(kds_dat, 'rb') as src, open(bak, 'wb') as dst:
        dst.write(src.read())
    tmp = kds_dat + '.tmp-item-dp'
    with open(tmp, 'wb') as f:
        f.write(out)
        f.flush()
        os.fsync(f.fileno())
    st = os.stat(kds_dat)
    try:
        os.chown(tmp, st.st_uid, st.st_gid)
    except PermissionError:
        pass
    os.chmod(tmp, st.st_mode & 0o7777)
    os.replace(tmp, kds_dat)
    print('書いた: %s（控え %s）' % (kds_dat, bak))


def main(a):
    if len(a) >= 3 and a[0] == 'scan':
        return cmd_scan(a[1], a[2])
    if len(a) >= 4 and a[0] == 'show':
        return cmd_show(a[1], a[2], a[3])
    if len(a) >= 4 and a[0] == 'restore':
        return cmd_restore(a[1], a[2], a[3], '--replace' in a, '--apply' in a, '--merge-backpack' in a)
    sys.exit(__doc__)


if __name__ == '__main__':
    main(sys.argv[1:])
