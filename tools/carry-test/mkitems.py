#!/usr/bin/env python3
"""karo:carry の試験の品（tools/carry-test/run.sh）。
- bp/structures/carrytest/items.mcstructure: チェスト 1 つに、アドオンの保存（containerToData）で落ちる中身を持つ品を並べる
- <ワールド>/maps/map_7.dat・map_8.dat: 品の地図の中身（描いた所の分かる模様）
使い方: mkitems.py <bp の場所> <送り元ワールド>"""
import struct, sys, os

def s(x):
    b = x.encode()
    return struct.pack('<H', len(b)) + b

# (型, 値)
def enc(t, v):
    if t == 1: return struct.pack('<b', v)
    if t == 2: return struct.pack('<h', v)
    if t == 3: return struct.pack('<i', v)
    if t == 4: return struct.pack('<q', v)
    if t == 7: return struct.pack('<i', len(v)) + bytes(v)
    if t == 8: return s(v)
    if t == 9:
        et, items = v
        return struct.pack('<bi', et, len(items)) + b''.join(enc(et, i) for i in items)
    if t == 10:
        out = b''
        for k, (tt, vv) in v.items():
            out += struct.pack('<b', tt) + s(k) + enc(tt, vv)
        return out + b'\x00'
    raise ValueError(t)

def root(c): return b'\x0a' + s('') + enc(10, c)
B = lambda v: (1, v); SH = lambda v: (2, v); I = lambda v: (3, v); L = lambda v: (4, v); S = lambda v: (8, v)
C = lambda **kw: (10, kw)
def LC(*cs): return (9, (10, [c[1] for c in cs]))
def LS(*xs): return (9, (8, list(xs)))

def item(slot, name, count=1, dmg=0, tag=None):
    d = {'Slot': B(slot), 'Name': S('minecraft:' + name), 'Count': B(count), 'Damage': SH(dmg), 'WasPickedUp': B(0)}
    if tag: d['tag'] = (10, tag)
    return (10, d)

def inner(slot, name, count=1, dmg=0, tag=None):
    return item(slot, name, count, dmg, tag)

items = [
    item(0, 'arrow', 5, 19),                       # 効能付きの矢
    item(1, 'splash_potion', 1, 5),                # スプラッシュ
    item(2, 'lingering_potion', 1, 21),            # 残留
    item(3, 'goat_horn', 1, 3),                    # ヤギの角笛
    item(4, 'suspicious_stew', 1, 2),              # 怪しいシチュー
    item(5, 'leather_chestplate', 1, 0, {'customColor': I(-16776961), 'Damage': I(7)}),  # 染めた革
    item(6, 'banner', 1, 15, {'Base': I(15), 'Patterns': LC(C(Color=I(1), Pattern=S('bri')), C(Color=I(4), Pattern=S('cre'))), 'Type': I(0)}),  # 旗の模様
    item(7, 'firework_rocket', 3, 0, {'Fireworks': C(Explosions=LC(C(FireworkColor=(7, [4, 1]), FireworkFade=(7, [11]), FireworkFlicker=B(1), FireworkTrail=B(0), FireworkType=B(1))), Flight=B(2))}),  # 花火
    item(8, 'firework_star', 1, 0, {'FireworksItem': C(FireworkColor=(7, [4]), FireworkFade=(7, []), FireworkFlicker=B(0), FireworkTrail=B(1), FireworkType=B(2)), 'customColor': I(-14869215)}),  # 花火の星
    item(9, 'undyed_shulker_box', 1, 0, {'Items': LC(inner(0, 'diamond', 5), inner(1, 'arrow', 3, 7), inner(2, 'leather_boots', 1, 0, {'customColor': I(-65536)}))}),  # 中身入りのシュルカー
    item(10, 'filled_map', 1, 0, {'map_uuid': L(7), 'map_name_index': I(7), 'map_scale': I(0), 'map_display_players': B(1), 'map_is_init': B(1)}),  # 地図
    item(11, 'written_book', 1, 0, {'pages': LC(C(photoname=S(''), text=S('はじめのページ')), C(photoname=S(''), text=S('two'))), 'author': S('karo'), 'title': S('試験の本'), 'generation': I(1), 'xuid': S('0')}),  # 書いた本
    item(12, 'bundle', 1, 0, {'storage_item_component_content': LC(inner(0, 'diamond', 2), inner(1, 'goat_horn', 1, 5))}),  # バンドル
    item(13, 'decorated_pot', 1, 0, {'sherds': LS('minecraft:arms_up_pottery_sherd', 'minecraft:brick', 'minecraft:skull_pottery_sherd', 'minecraft:brick')}),  # 装飾の付いた壺
    item(14, 'diamond_sword', 1, 0, {'display': C(Name=S('§c赤い名前'), Lore=LS('説明')), 'ench': LC(C(id=SH(9), lvl=SH(3))), 'Damage': I(12), 'minecraft:item_lock': B(2), 'minecraft:keep_on_death': B(1), 'CanDestroy': LS('stone')}),  # 名前の色・ロック・死んでも残る
    item(15, 'red_shulker_box', 1, 0, {'Items': LC(inner(0, 'filled_map', 1, 0, {'map_uuid': L(8), 'map_name_index': I(8), 'map_scale': I(0), 'map_display_players': B(1), 'map_is_init': B(1)}))}),  # 地図入りのシュルカー
    item(16, 'writable_book', 1, 0, {'pages': LC(C(photoname=S(''), text=S('書きかけ')))}),  # 書ける本
    item(17, 'dirt', 10),                           # ふつうの品（karo:carry は付かない）
    item(18, 'potion', 1, 7),                       # 飲むポーション
    # 大きい本（karo:carry の 1 つの上限 4096 字を越える → 運ばない・今まで通り落ちる。compare.py が「上限」と見る）
    item(19, 'written_book', 1, 0, {'pages': LC(*[C(photoname=S(''), text=S(''.join(chr(0x3041 + (p * 7919 + k * 104729) % 83) for k in range(200)))) for p in range(50)]), 'author': S('karo'), 'title': S('大きい本'), 'generation': I(0), 'xuid': S('0')}),
]

be = {'id': S('Chest'), 'x': I(0), 'y': I(0), 'z': I(0), 'Findable': B(0), 'Items': (9, (10, [i[1] for i in items]))}
st = {
    'format_version': I(1),
    'size': (9, (3, [1, 1, 1])),
    'structure_world_origin': (9, (3, [0, 0, 0])),
    'structure': C(
        block_indices=(9, (9, [(3, [0]), (3, [-1])])),
        entities=(9, (10, [])),
        palette=C(default=C(
            block_palette=LC(C(name=S('minecraft:chest'), states=C(**{'minecraft:cardinal_direction': S('north')}), version=I(18100737))),
            block_position_data=C(**{'0': C(block_entity_data=(10, be))}),
        )),
    ),
}
# block_indices は List(List(Int)) なので enc を直に組む
def enc_bi():
    return struct.pack('<bi', 9, 2) + struct.pack('<bi', 3, 1) + struct.pack('<i', 0) + struct.pack('<bi', 3, 1) + struct.pack('<i', -1)

def enc_c(c):
    out = b''
    for k, (tt, vv) in c.items():
        if k == 'block_indices':
            out += struct.pack('<b', 9) + s(k) + enc_bi()
            continue
        out += struct.pack('<b', tt) + s(k) + (enc_c(vv) if tt == 10 else enc(tt, vv))
    return out + b'\x00'

bp, world = sys.argv[1], sys.argv[2]
os.makedirs(f'{bp}/structures/carrytest', exist_ok=True)
open(f'{bp}/structures/carrytest/items.mcstructure', 'wb').write(b'\x0a' + s('') + enc_c(st))

def mapfile(mid, seed):
    cols = bytearray()
    for z in range(128):
        for x in range(128):
            if (x + z * seed) % 5 == 0:
                cols += bytes([0, 0, 0, 0])  # 描いていない所
            else:
                cols += bytes([(x * 2 + seed) & 255, (z * 2) & 255, (x ^ z ^ seed) & 255, 255])
    c = {'colors': (7, list(cols)), 'decorations': (9, (10, [])), 'dimension': B(0), 'fullyExplored': B(0), 'height': SH(128),
         'mapId': L(mid), 'mapLocked': B(1 if mid == 8 else 0), 'parentMapId': L(-1), 'scale': B(0), 'unlimitedTracking': B(0),
         'width': SH(128), 'xCenter': I(64 * mid), 'zCenter': I(-64)}
    os.makedirs(f'{world}/maps', exist_ok=True)
    open(f'{world}/maps/map_{mid}.dat', 'wb').write(root(c))

mapfile(7, 3)
mapfile(8, 7)
print('ok')
