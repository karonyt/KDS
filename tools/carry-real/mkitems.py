#!/usr/bin/env python3
"""本物の MakeCountry で鯖移動の品を試す（tools/carry-real/run.sh から）。
- <bp>/structures/carryreal/items.mcstructure: チェスト 1 つに試す品（0〜23 は持ち物へ・24 頭・25 胴・26 左手へ）
- <world>/maps/map_7.dat・map_8.dat: 描いた地図の中身
使い方: mkitems.py <bp> <送り元ワールド>"""
import struct, sys, os

def s(x):
    b = x.encode(); return struct.pack('<H', len(b)) + b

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

MAP7 = {'map_uuid': L(7), 'map_name_index': I(7), 'map_scale': I(0), 'map_display_players': B(1), 'map_is_init': B(1)}
MAP8 = {'map_uuid': L(8), 'map_name_index': I(8), 'map_scale': I(0), 'map_display_players': B(1), 'map_is_init': B(1)}
BANNER = {'Base': I(15), 'Patterns': LC(C(Color=I(1), Pattern=S('bri')), C(Color=I(4), Pattern=S('cre'))), 'Type': I(0)}
POT = {'sherds': LS('minecraft:arms_up_pottery_sherd', 'minecraft:brick', 'minecraft:skull_pottery_sherd', 'minecraft:brick'),
       'item': C(Name=S('minecraft:diamond'), Count=B(3), Damage=SH(0), WasPickedUp=B(0))}
WBOOK = {'pages': LC(C(photoname=S(''), text=S('はじめのページ')), C(photoname=S(''), text=S('two'))), 'author': S('karo'), 'title': S('試験の本'), 'generation': I(1), 'xuid': S('0')}
ROCKET = {'Fireworks': C(Explosions=LC(C(FireworkColor=(7, [4, 1]), FireworkFade=(7, [11]), FireworkFlicker=B(1), FireworkTrail=B(0), FireworkType=B(1))), Flight=B(2))}
BEE = {'Occupants': LC(C(ActorIdentifier=S('minecraft:bee<>'), SaveData=C(identifier=S('minecraft:bee'), definitions=LS('+minecraft:bee', '+bee_adult'), HasNectar=B(1)), TicksLeftToStay=I(0)))}

items = [
    item(0, 'banner', 1, 15, BANNER),                         # 旗（模様つき）
    item(1, 'decorated_pot', 1, 0, POT),                      # 飾り壺（模様と中身）
    item(2, 'suspicious_stew', 1, 2),                         # 怪しげなシチュー
    item(3, 'writable_book', 1, 0, {'pages': LC(C(photoname=S(''), text=S('書きかけ')))}),  # 本と羽ペン
    item(4, 'written_book', 1, 0, WBOOK),                     # 記入済みの本
    item(5, 'goat_horn', 1, 3),                               # ヤギの角笛
    item(6, 'filled_map', 1, 0, MAP7),                        # 描いた地図
    item(7, 'empty_map', 1, 0),                               # 白紙の地図
    item(8, 'empty_map', 1, 2),                               # 白紙の地図（位置つき）
    item(9, 'leather_chestplate', 1, 0, {'customColor': I(-16776961), 'Damage': I(7)}),  # 染めた革
    item(10, 'diamond_chestplate', 1, 0, {'Trim': C(Material=S('amethyst'), Pattern=S('coast'))}),  # 装飾付き
    item(11, 'shield', 1, 0, {'Base': I(11), 'Patterns': LC(C(Color=I(14), Pattern=S('cr')), C(Color=I(0), Pattern=S('bo')))}),  # 盾（模様）
    item(12, 'arrow', 5, 19),                                 # 効能付きの矢
    item(13, 'firework_rocket', 3, 0, ROCKET),                # 花火
    item(14, 'firework_star', 1, 0, {'FireworksItem': C(FireworkColor=(7, [4]), FireworkFade=(7, []), FireworkFlicker=B(0), FireworkTrail=B(1), FireworkType=B(2)), 'customColor': I(-14869215)}),  # 花火の星
    item(15, 'bed', 1, 14),                                   # ベッド（赤）
    item(16, 'bee_nest', 1, 0, BEE),                          # ミツバチの巣（ハチ入り）
    item(17, 'beehive', 1, 0),                                # 養蜂箱（空）
    item(18, 'red_shulker_box', 1, 0, {'Items': LC(          # シュルカーの中に上の品
        item(0, 'banner', 1, 15, BANNER), item(1, 'goat_horn', 1, 3), item(2, 'filled_map', 1, 0, MAP8),
        item(3, 'written_book', 1, 0, WBOOK), item(4, 'firework_rocket', 2, 0, ROCKET), item(5, 'arrow', 3, 7),
        item(6, 'decorated_pot', 1, 0, POT), item(7, 'filled_map', 1, 0, MAP7), item(8, 'leather_boots', 1, 0, {'customColor': I(-65536)}),
        item(9, 'bed', 1, 3), item(10, 'bee_nest', 1, 0, BEE), item(11, 'suspicious_stew', 1, 5))}),
    item(19, 'undyed_shulker_box', 1, 0, {'Items': LC(item(0, 'diamond', 5), item(1, 'shield', 1, 0, {'Base': I(0), 'Patterns': LC(C(Color=I(4), Pattern=S('mr')))}))}),
    item(20, 'diamond_sword', 1, 0, {'display': C(Name=S('§c赤い名前'), Lore=LS('説明')), 'ench': LC(C(id=SH(9), lvl=SH(3))), 'Damage': I(12)}),  # アドオンが自分で運ぶ欄だけ
    item(21, 'dirt', 10),                                     # ふつうの品
    item(22, 'potion', 1, 7),                                 # ポーション
    item(24, 'leather_helmet', 1, 0, {'customColor': I(-8355712)}),                                  # 頭へ
    item(25, 'netherite_chestplate', 1, 0, {'Trim': C(Material=S('gold'), Pattern=S('sentry'))}),   # 胴へ
    item(26, 'shield', 1, 0, {'Base': I(4), 'Patterns': LC(C(Color=I(15), Pattern=S('flo')))}),     # 左手へ
]

MANY = len(sys.argv) > 3 and sys.argv[3] == 'many'
def mapitem(slot, mid):
    return item(slot, 'filled_map', 1, 0, {'map_uuid': L(mid), 'map_name_index': I(mid), 'map_scale': I(0), 'map_display_players': B(1), 'map_is_init': B(1)})
if MANY:  # 地図だけを多く: 持ち物に 23 枚（10〜32）・シュルカーに 27 枚（40〜66）
    items = [mapitem(i, 10 + i) for i in range(23)] + [item(23, 'red_shulker_box', 1, 0, {'Items': LC(*[mapitem(i, 40 + i) for i in range(27)])})]
be = {'id': S('Chest'), 'x': I(0), 'y': I(0), 'z': I(0), 'Findable': B(0), 'Items': (9, (10, [i[1] for i in items]))}
st = {
    'format_version': I(1),
    'size': (9, (3, [1, 1, 1])),
    'structure_world_origin': (9, (3, [0, 0, 0])),
    'structure': C(
        block_indices=None,
        entities=(9, (10, [])),
        palette=C(default=C(
            block_palette=LC(C(name=S('minecraft:chest'), states=C(**{'minecraft:cardinal_direction': S('north')}), version=I(18100737))),
            block_position_data=C(**{'0': C(block_entity_data=(10, be))}),
        )),
    ),
}
def enc_bi():
    return struct.pack('<bi', 9, 2) + struct.pack('<bi', 3, 1) + struct.pack('<i', 0) + struct.pack('<bi', 3, 1) + struct.pack('<i', -1)
def enc_c(c):
    out = b''
    for k, (tt, vv) in c.items():
        if k == 'block_indices':
            out += struct.pack('<b', 9) + s(k) + enc_bi(); continue
        out += struct.pack('<b', tt) + s(k) + (enc_c(vv) if tt == 10 else enc(tt, vv))
    return out + b'\x00'
st['structure'][1]['block_indices'] = (9, None)

bp, world = sys.argv[1], sys.argv[2]
os.makedirs(f'{bp}/structures/carryreal', exist_ok=True)
open(f'{bp}/structures/carryreal/items.mcstructure', 'wb').write(b'\x0a' + s('') + enc_c(st))

def mapfile(mid, seed):
    # 地形らしい絵（なめらかな高さ・高さで地面の色・北どなりとの差で影 3 段・ところどころ木）。描いていない所も少し残す
    import math, random
    rnd = random.Random(seed)
    waves = [(rnd.uniform(0.02, 0.09), rnd.uniform(0.02, 0.09), rnd.uniform(0, 6.3), rnd.uniform(3, 9)) for _ in range(5)]
    h = [[int(64 + sum(a * math.sin(fx * x + fz * z + ph) for fx, fz, ph, a in waves)) for x in range(128)] for z in range(128)]
    base = {'water': (64, 64, 255), 'sand': (247, 233, 163), 'grass': (127, 178, 56), 'stone': (112, 112, 112), 'snow': (255, 255, 255), 'tree': (0, 124, 0)}
    cols = bytearray()
    for z in range(128):
        for x in range(128):
            if x < 4 and z < 4: cols += bytes([0, 0, 0, 0]); continue
            y = h[z][x]
            k = 'water' if y < 58 else 'sand' if y < 61 else 'grass' if y < 72 else 'stone' if y < 78 else 'snow'
            if k == 'grass' and rnd.random() < 0.1: k = 'tree'
            if k == 'water': sh = 220 if (x * 7 + z * 3) % 5 else 180
            else:
                dz = y - (h[z - 1][x] if z else y)
                sh = 255 if dz > 0 else 180 if dz < 0 else 220
            r, g, b = base[k]
            cols += bytes([r * sh // 255, g * sh // 255, b * sh // 255, 255])
    c = {'colors': (7, list(cols)), 'decorations': (9, (10, [])), 'dimension': B(0), 'fullyExplored': B(0), 'height': SH(128),
         'mapId': L(mid), 'mapLocked': B(1 if mid == 8 else 0), 'parentMapId': L(-1), 'scale': B(0), 'unlimitedTracking': B(0),
         'width': SH(128), 'xCenter': I(64 * mid), 'zCenter': I(-64)}
    os.makedirs(f'{world}/maps', exist_ok=True)
    open(f'{world}/maps/map_{mid}.dat', 'wb').write(root(c))
if MANY:
    for mid in list(range(10, 33)) + list(range(40, 67)): mapfile(mid, mid)
else:
    mapfile(7, 3); mapfile(8, 7)
print('ok')
