#!/usr/bin/env python3
"""地形生成の表（data/vanilla/1.26.66/worldgen.json.gz）を Java 版サーバーの jar とデータ生成の報告から作る。

統合版は 1.18 から地上の地形（多重ノイズのバイオーム・密度関数・洞窟・帯水層）が Java 版と同じ計算になっている。
その計算に使う値（ノイズの振幅・密度関数の木・スプライン・地表の規則・バイオームの気候の範囲・地物の値）は、
Java 版の jar の data/minecraft/worldgen/ と、`--reports` の biome_parameters にしか無い（統合版はプログラムに埋め込み）。

使い方:
  tools/worldgen-data.py <1.21.11 を展開した data/minecraft/worldgen> <26.3 を展開した data/minecraft/worldgen> \
      <26.3 の reports/biome_parameters/minecraft> <出力 .json.gz> [1.21.11 の jar の data/minecraft/tags/block]

- 密度関数・ノイズ・地表の規則・地物は 1.21.11 の形（26.x は書き方が変わった）。
- バイオームの気候の範囲は 26.3（dappled_forest が入った版。統合版 1.26.66 にもある）。
- dappled_forest のバイオームと、1.21.11 に無い地物は 26.3 から足す。
"""
import gzip, json, os, sys

old, new, params, out = sys.argv[1:5]


def load_dir(root, sub):
    d = {}
    base = os.path.join(root, sub)
    for dp, _, fs in os.walk(base):
        for f in fs:
            if f.endswith('.json'):
                key = os.path.relpath(os.path.join(dp, f), base)[:-5].replace(os.sep, '/')
                d['minecraft:' + key] = json.load(open(os.path.join(dp, f)))
    return d


res = {}
res['noise'] = load_dir(old, 'noise')
res['density_function'] = load_dir(old, 'density_function')
res['noise_settings'] = {k: v for k, v in load_dir(old, 'noise_settings').items() if k in ('minecraft:overworld', 'minecraft:nether', 'minecraft:end')}
res['configured_feature'] = load_dir(old, 'configured_feature')
res['placed_feature'] = load_dir(old, 'placed_feature')
res['configured_carver'] = load_dir(old, 'configured_carver')
# 構造物（化石の型の加工・村などのジグソー・構造物の置き方）
# 26.3 の形（廃れたキャンプ abandoned_camp が入った版。統合版 1.26.66 にもある）。26.3 に無いものだけ 1.21.11 から
for sub in ('processor_list', 'template_pool', 'structure', 'structure_set'):
    res[sub] = load_dir(new, sub)
    for k, v in load_dir(old, sub).items():
        res[sub].setdefault(k, v)
# バイオームのタグ（構造物の置けるバイオーム・要塞の寄せ先など）。入れ子の #タグ はほどく
bt = load_dir(os.path.join(new, '..', 'tags', 'worldgen', 'biome'), '.')
bt = {k.replace('minecraft:./', 'minecraft:'): v for k, v in bt.items()}


def bexpand(k, seen=()):
    out = []
    for e in bt.get(k, {}).get('values', []):
        e = e['id'] if isinstance(e, dict) else e
        if e.startswith('#'):
            if e[1:] not in seen:
                out += bexpand(e[1:], seen + (k,))
        else:
            out.append(e)
    return sorted(set(out))


res['biome_tags'] = {k: bexpand(k) for k in bt}
biomes = load_dir(old, 'biome')
nb = load_dir(new, 'biome')
for k, v in nb.items():
    if k not in biomes:
        biomes[k] = v
keep = ('temperature', 'downfall', 'temperature_modifier', 'has_precipitation', 'features', 'carvers')
res['biome'] = {k: {kk: vv for kk, vv in v.items() if kk in keep} for k, v in biomes.items()}
# 26.3 にだけある地物（dappled_forest など）を足す
for sub in ('placed_feature', 'configured_feature'):
    alt = 'feature' if sub == 'configured_feature' else sub
    for k, v in load_dir(new, alt if os.path.isdir(os.path.join(new, alt)) else sub).items():
        res[sub].setdefault(k, v)
res['biome_parameters'] = {}
for f in ('overworld', 'nether'):
    res['biome_parameters']['minecraft:' + f] = json.load(open(os.path.join(params, f + '.json')))['biomes']
# ブロックのタグ（地物の置き場所の判定に使う）。入れ子の #タグ はほどいて名前の一覧にする
if len(sys.argv) > 5:
    tags = load_dir(sys.argv[5], '.')
    tags = {k.replace('minecraft:./', 'minecraft:'): v for k, v in tags.items()}

    # 26.3 にだけあるタグは 26.3 の定義でほどく（26.3 は #dirt から草・ポドゾル・菌糸を外したので、
    # cannot_replace_below_tree_trunk などを 1.21.11 の #dirt でほどくと草まで含んでしまう）
    t2 = {}
    if len(sys.argv) > 6:
        t2 = {k.replace('minecraft:./', 'minecraft:'): v for k, v in load_dir(sys.argv[6], '.').items()}
    only26 = [k for k in t2 if k not in tags]

    def expand(k, seen=(), new=False):
        new = new or k in only26
        out = []
        for e in (t2 if new else tags).get(k, {}).get('values', []):
            e = e['id'] if isinstance(e, dict) else e
            if e.startswith('#'):
                if e[1:] not in seen:
                    out += expand(e[1:], seen + (k,), new)
            else:
                out.append(e)
        # 並びは Java の HolderSet と同じ（書いた順・入れ子はその場でほどく・重なりは最初のもの）。random_block が使う
        seen2 = set()
        return [e for e in out if not (e in seen2 or seen2.add(e))]

    res['block_tags'] = {k: expand(k) for k in list(tags) + only26}
# ネザーの地物のうち、1.21.11 では専用のクラス（glowstone_blob・weeping_vines・basalt_pillar・basalt_columns・
# nether_forest_vegetation など）のものは、26.3 の一般の部品（random_neighbor_spread・overlay・single_block_pillar・
# stepped_column_cluster・simple_block など）で書き直したものを使う（計算は同じ。26.3 で書き方だけ変わった）。
NETHER_26 = ('glowstone_extra', 'glowstone', 'weeping_vines', 'twisting_vines', 'basalt_pillar', 'large_basalt_columns',
             'small_basalt_columns', 'crimson_forest_vegetation', 'warped_forest_vegetation', 'nether_sprouts')
nf = load_dir(new, 'feature')
npf = load_dir(new, 'placed_feature')
# スカルクの広がり: 1.21.11 は sculk_patch の中でカタリストと育ち物も置いたが、26.3 は sequence・overlay で
# sculk_patch → カタリスト（random_chance 0.5）→ シュリーカー（can_summon=true）に分けた。乱数の順も 26.3 に合わせる（12/7）
SCULK_26 = ('sculk_patch_ancient_city', 'sculk_patch_deep_dark')
for n in NETHER_26 + SCULK_26:
    k = 'minecraft:' + n
    res['placed_feature'][k] = npf[k]
    f = npf[k]['feature']
    if isinstance(f, str):
        res['configured_feature'][f] = nf[f]
# 1.21.11 で専用のクラスだった地物のうち、karo が 26.3 のクラスで作ったもの（12/8）。26.3 の書き方をそのまま使う。
# desert_well（型 template と randomly_selected・volume_match）・サンゴ（coral_tree/claw が中の地物を呼ぶ形・cuboid）は
# 26.3 で置き方も変わったので placed も 26.3 から。ほかは書き方だけの違い
FEAT_26 = ('forest_rock', 'ice_spike', 'iceberg_blue', 'iceberg_packed', 'blue_ice', 'underwater_magma', 'bamboo_some_podzol',
           'bamboo_no_podzol', 'huge_red_mushroom', 'huge_brown_mushroom', 'fallen_oak_tree', 'fallen_birch_tree',
           'fallen_super_birch_tree', 'fallen_spruce_tree', 'fallen_jungle_tree', 'fallen_poplar_tree', 'rooted_azalea_tree',
           'desert_well', 'warm_ocean_vegetation', 'void_start_platform', 'sea_pickle') + tuple(k[len('minecraft:'):] for k in nf if k.startswith('minecraft:coral/'))
for n in FEAT_26:
    res['configured_feature']['minecraft:' + n] = nf['minecraft:' + n]
for n in ('desert_well', 'warm_ocean_vegetation'):
    res['placed_feature']['minecraft:' + n] = npf['minecraft:' + n]
# 12/8: 地物と置き方はすべて 26.3 の書き方を使う。1.21.11 の random_patch（u−v）と 26.3 の count＋offset（台形 −7＋u＋v）は
# 同じ乱数でも位置が違い、鉱石は 26.3 で height_specific_ore_replaceables の高さの条件が入った。木の below_trunk_provider も 26.3 から
res['configured_feature'].update(nf)
# 26.3 の名前の付いたブロックの選び方（soil_beneath_tree・flower_plain・cave_vines_body など。地物が名前で呼ぶ）
res['block_state_provider'] = load_dir(new, 'block_state_provider')
res['placed_feature'].update(npf)
# 骨粉が呼ぶ地物（12/8。ゲーム側の骨粉から features の名前で呼ぶ。Features が先に読んでおく）。
# flowers は草ブロックの骨粉でバイオームごとに選ぶ花（26.3 の can_spawn_from_bone_meal に入る地物を、バイオームの地物の並びの中から集めたもの）
BONE_TAG = json.load(open(os.path.join(sys.argv[6], 'can_spawn_from_bone_meal.json').replace('/block/', '/worldgen/feature/')))['values'] if len(sys.argv) > 6 else []
for n in ('nylium_bonemeal', 'moss_patch_bonemeal', 'pale_moss_patch_bonemeal', 'wildflower', 'bonus_chest'):
    if 'minecraft:' + n in nf:
        res['configured_feature'].setdefault('minecraft:' + n, nf['minecraft:' + n])


def bone_walk(v, out, seen, key=None):
    # 地物の中から入れ子の地物の名前を Java の getFeatures の順（自分→中身）で集める
    if isinstance(v, str):
        if key not in (None, 'feature', 'features', 'default', 'feature_true', 'feature_false', 'data'):
            return
        # placed と configured は同じ名前があるので分けて覚える（placed の中身は configured の名前）
        if key is None and v in npf and ('p', v) not in seen:
            seen.add(('p', v))
            bone_walk(npf[v]['feature'], out, seen, 'feature')
        elif v in nf and ('c', v) not in seen:
            seen.add(('c', v))
            out.append(v)
            bone_walk(nf[v], out, seen)
        elif v in npf and ('p', v) not in seen:
            seen.add(('p', v))
            bone_walk(npf[v]['feature'], out, seen, 'feature')
    elif isinstance(v, dict):
        for k, x in v.items():
            bone_walk(x, out, seen, k)
    elif isinstance(v, list):
        for x in v:
            bone_walk(x, out, seen, key)


flowers = {}
for bk, bv in load_dir(new, 'biome').items():
    found = []
    for step in bv['features']:
        for pf in step:
            bone_walk(pf, found, set())
    fl = [x for x in found if x in BONE_TAG]
    if fl:
        flowers[bk] = list(dict.fromkeys(fl))
res['bonemeal'] = {'features': ['minecraft:grass_bonemeal', 'minecraft:nylium_bonemeal', 'minecraft:moss_patch_bonemeal', 'minecraft:pale_moss_patch_bonemeal',
                                'minecraft:huge_red_mushroom', 'minecraft:huge_brown_mushroom', 'minecraft:crimson_fungus_planted', 'minecraft:warped_fungus_planted',
                                'minecraft:bonus_chest'] + sorted({f for v in flowers.values() for f in v}),
                   'flowers': flowers}
# 12/8: 以前は統合版（BDS）の量に合わせて ore_clay・trees_jungle・kelp_cold/warm を書き換えていたが、
# 世界の生成は Java 26.3 に合わせる（運営の決め）ので、書き換えはやめた
# 地表の規則（overworld）は 26.3 の material_rule を使う（26.3 で水の条件の offset・穴の所・硫黄の洞窟などが変わった）。
# 名前の参照（material_rule・material_condition）をほどいて 1.21.11 の書き方にする。鉱脈（ore_vein）は karo は岩を埋めるときに
# 作るので除く（26.3 でも岩盤の次・地表の前で、地表の規則は既定のブロックの所にしか当たらないので同じ結果）。
# ノイズは 26.3 にだけあるもの（硫黄の洞窟の縞 sulfur_cave_gradient など）を 1.21.11 の書き方にして足す


def noise_1_21(v):
    """26.3 のノイズの書き方（base_amplitude・base_octave・octave_count・amplitude_modifiers）を 1.21.11 の書き方
    （firstOctave・amplitudes）にする。26.3 の値は NormalNoise.createParity で 1.21.11 と同じ値になるように作られているので、
    base_amplitude が computeParityBaseAmplitude と同じことを確かめてから写す"""
    import math
    n = v.get('octave_count', 1)
    mods = v.get('amplitude_modifiers') or [1.0] * n
    amp = math.pow(0.5, -(n - 1)) / (math.pow(0.5, -n) - 1.0)
    octs = []
    for m in mods:
        if m != 0.0:
            octs.append(amp * m)
        amp *= 0.5
    dev = math.sqrt(sum((0.2702247831245211 * abs(a)) ** 2 for a in octs)) * math.sqrt(2.0)
    new_nf = sum(abs(a) for a in octs) * 0.3333333333333333 / dev
    idx = [i for i, m in enumerate(mods) if m != 0.0]
    old_nf = 0.5 * 0.3333333333333333 / (0.1 * (1.0 + 1.0 / (max(idx) - min(idx) + 1)))
    assert abs(v.get('base_amplitude', 1.0) - old_nf / new_nf) < 1e-12 and v.get('normalize', True) is True, v
    return {'amplitudes': mods, 'firstOctave': v['base_octave']}


for k, v in load_dir(new, 'noise').items():
    if k not in res['noise']:
        res['noise'][k] = noise_1_21(v)
mrules, mconds = load_dir(new, 'material_rule'), load_dir(new, 'material_condition')
blocks_report = json.load(open(os.path.join(params, '..', '..', 'blocks.json')))


def state_obj(s):
    """26.3 の "minecraft:x[a=b]" の書き方を 1.21.11 の {Name, Properties}（書いていない性質は既定の状態）にする"""
    if isinstance(s, dict):
        return s
    name, props = s, {}
    if '[' in s:
        name, rest = s[:-1].split('[', 1)
        props = dict(kv.split('=') for kv in rest.split(','))
    default = next(st for st in blocks_report[name]['states'] if st.get('default'))
    full = dict(default.get('properties', {}))
    full.update(props)
    return {'Name': name, 'Properties': full} if full else {'Name': name}


RULE_TYPES = {'sequence', 'condition', 'block', 'bandlands'}
COND_TYPES = {'biome', 'noise_threshold', 'vertical_gradient', 'y_above', 'water', 'temperature', 'steep', 'not', 'hole', 'above_preliminary_surface', 'stone_depth'}


def mres(v, conds=False):
    """26.3 の material_rule・material_condition の名前の参照をほどく（biome_is は一覧に・ブロックは {Name, Properties} に）"""
    if isinstance(v, str):
        return mres((mconds if conds else mrules)[v], conds)
    v = dict(v)
    t = v['type']
    assert t.removeprefix('minecraft:') in (COND_TYPES if conds else RULE_TYPES), t
    if t == 'minecraft:sequence':
        v['sequence'] = [mres(x) for x in v['sequence'] if isinstance(x, str) or x['type'] != 'minecraft:ore_vein']
    elif t == 'minecraft:condition':
        v['if_true'] = mres(v['if_true'], True)
        v['then_run'] = mres(v['then_run'])
    elif t == 'minecraft:block':
        v['result_state'] = state_obj(v['result_state'])
    elif t == 'minecraft:not':
        v['invert'] = mres(v['invert'], True)
    elif t == 'minecraft:biome' and isinstance(v['biome_is'], str):
        v['biome_is'] = [v['biome_is']]
    return v


def drop_veins(v):
    # 参照の先の鉱脈（overworld/copper_ore_vein など）も除く
    if isinstance(v, str) and 'ore_vein' in v:
        return None
    return v


ow26 = dict(mrules['minecraft:overworld'])
ow26['sequence'] = [x for x in ow26['sequence'] if drop_veins(x) is not None]
res['noise_settings']['minecraft:overworld']['surface_rule'] = mres(ow26)
raw = json.dumps(res, separators=(',', ':')).encode()
with gzip.open(out, 'wb', 9) as g:
    g.write(raw)
print(out, len(raw), 'bytes', {k: len(v) for k, v in res.items()})
