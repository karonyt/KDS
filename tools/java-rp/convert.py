#!/usr/bin/env python3
"""統合版のリソースパック → Java 版（26.3・resource pack format 97.1）のリソースパック。

使い方:
  python3 -I tools/java-rp/convert.py --rp <統合版の RP の親フォルダ> --order <world_resource_packs.json> \
      --vanilla-texts <BDS の resource_packs/vanilla/texts> --java-lang <Java の en_us.json> --out <出力フォルダ>

出来上がり（--out の中）:
- karo-java-rp.zip      … Java のリソースパック（karo-server が配る。中身の時刻は固定なので同じ入力なら同じ SHA-1）
- karo-java-rp.map.json … karo-server が読む割り当て表（独自アイテム・ブロック・音・パーティクル）

段階（--only で絞れる。既定は全部）:
- items: 独自アイテム（BP の items/ の minecraft:icon → item_texture.json の絵）→ karo:item/<名前>（平らな絵。道具は手持ちの形）。
  割り当て表 items: 統合版の名前 → 土台のバニラの物（食べ物はパン・防具は革・ほかは紙）・item_model・名前の翻訳キー・最大数・耐久。
- blocks: 独自ブロック（BP の blocks/ の状態ごと）→ 使っていない Java の状態（full: 音符ブロック・target、nocoll: 押されたボタン、
  partial: 調律されたスカルクセンサー・スカルクセンサー・葉）。見た目（geometry・material_instances）が同じ状態は 1 つにまとめる。
  geometry は Java の elements に直す（回転は 1 軸・22.5 度刻みに丸める）。置き場が尽きたら分類ごとの代わりの見た目（皿・草・石）。
  割り当て表 blocks: 統合版の状態の鍵（data.rs の state_key と同じ形）→ Java の状態の番号。
- sounds: sound_definitions.json → assets/karo/sounds.json（音の名前は小文字・使えない字を _ に。karo:<名前>）。.ogg だけ。
- particles: パーティクル → item model karo:particle/<名前空間>/<名前>（最初の 1 コマ）。fx.rs の担当がアイテムの見た目で出す。
- images: textures/ の絵（entity・models・food3d を除く）→ item model karo:img/<textures からの道>（フォームのボタンの絵）。
- gui: フォームの画面（チェストの題名に描く背景・ボタンの帯・行の字のフォント karo:gui・karo:gui_<行>・部品の絵 karo:gui/<名前>）。
  背景と色は Earth の RP の ui/forms（purpose_form_base・rpg_shop_base・chest_server_form）の印ごとの見た目。字は unifont（OFL）から使う字だけ。
- mapdeco: 地図のほかの人の印。Java の印の種類は増やせないので、地図で使わない旗の印（textures/map/decorations/*_banner.png）を
  バニラの白い矢印（player.png）・縁の丸（player_off_map.png）を統合版の色で塗った絵に差し替える（--client-jar から読む）。
  並びは karo-server の game/maps.rs の OTHER_COLOURS・java/maps.rs の DECO_OTHER と同じ。割り当て表に mapdeco: true。
- lang: 言語。アドオンの texts（上のパックほど優先）＋統合版のバニラの texts のうち Java に同じキーが無いもの。
  キーは統合版のまま（例 item.mc:xxx.name）。karo-server は統合版の translate をそのまま Java へ送り、クライアントが訳す。
  書式: %d・%.2f などは Java が読めないので %s に（位置つき %1$d → %1$s）。はぐれた % は %% に。
"""
import argparse
import hashlib
import io
import collections
import json
import shape_pools
import math
import os
import re
import sys
import zipfile

# 同じフォルダの shape_pools（python3 -I で動かしてもスクリプトのフォルダは読み込み先に入らないため）
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import shape_pools  # noqa: E402

PACK_FORMAT = (97, 1)  # 26.3 の version.json の resource_major / resource_minor
FIXED_TIME = (2026, 1, 1, 0, 0, 0)


def read_json(path):
    with open(path, encoding="utf-8-sig") as f:
        t = f.read()
    try:
        return json.loads(t)
    except json.JSONDecodeError:
        # 統合版の json はコメントや末尾のカンマを許す
        t = re.sub(r"(?m)^\s*//.*$", "", t)
        t = re.sub(r",(\s*[}\]])", r"\1", t)
        return json.loads(t)


def pack_dirs(rp_root, order_file):
    """world_resource_packs.json の順（上ほど優先）に、RP のフォルダを並べる"""
    by_uuid = {}
    for d in sorted(os.listdir(rp_root)):
        m = os.path.join(rp_root, d, "manifest.json")
        if os.path.isfile(m):
            try:
                by_uuid[read_json(m)["header"]["uuid"]] = os.path.join(rp_root, d)
            except Exception as e:
                print(f"manifest を読めない: {m}: {e}", file=sys.stderr)
    out = []
    if order_file:
        for e in read_json(order_file):
            p = by_uuid.get(e.get("pack_id"))
            if p:
                out.append(p)
            else:
                print(f"パックが見つからない: {e.get('pack_id')}", file=sys.stderr)
    else:
        out = list(by_uuid.values())
    return out


# ---------------- 言語 ----------------

FMT = re.compile(r"%(?:(\d+)\$)?[-#+ 0,(]*\d*(?:\.\d+)?([A-Za-z%])|%")


def fix_format(v):
    def rep(m):
        s = m.group(0)
        if s == "%%":
            return "%%"
        if m.group(2) is None:
            return "%%"  # はぐれた %
        pos = m.group(1)
        return f"%{pos}$s" if pos else "%s"

    return FMT.sub(rep, v)


def read_lang(path):
    out = {}
    with open(path, encoding="utf-8-sig", errors="replace") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if not line or line.startswith("##") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            k = k.strip()
            if not k:
                continue
            # 行の終わりのコメント（タブ + #）
            i = v.find("\t#")
            if i >= 0:
                v = v[:i]
            # 統合版の言語ファイルは「\\n」（バックスラッシュと n）も改行（12/9 ロビーの Java で文字のまま出た）
            v = v.rstrip("\t ").replace("~LINEBREAK~", "\n").replace("\\n", "\n")
            out[k] = fix_format(v)
    return out


def java_lang_name(bedrock_name):
    # ja_JP.lang → ja_jp
    return os.path.splitext(bedrock_name)[0].lower()


def build_lang(packs, vanilla_texts, java_keys):
    langs = {}  # java の名前 → {key: value}
    # 低い優先から順に重ねる: バニラ → 下のパック → 上のパック
    sources = []
    if vanilla_texts and os.path.isdir(vanilla_texts):
        sources.append(("vanilla", vanilla_texts))
    for p in reversed(packs):
        t = os.path.join(p, "texts")
        if os.path.isdir(t):
            sources.append((os.path.basename(p), t))
    counts = {}
    for name, d in sources:
        for f in sorted(os.listdir(d)):
            if not f.endswith(".lang"):
                continue
            jl = java_lang_name(f)
            m = langs.setdefault(jl, {})
            n = 0
            for k, v in read_lang(os.path.join(d, f)).items():
                if k in java_keys:
                    continue
                m[k] = v
                n += 1
            counts[(name, jl)] = n
    return langs, counts


# ---------------- 絵・名前の共通 ----------------

SAN = re.compile(r"[^a-z0-9/._-]")


def san(s):
    """Java の名前（ResourceLocation の path）に使える形: 小文字・使えない字は _"""
    return SAN.sub("_", s.lower().replace(":", "/")).strip("/")


class Res:
    """統合版のパックをまたいで（上ほど優先）ファイル・表を引く"""

    def __init__(self, packs):
        self.packs = packs
        self.item_tex = {}
        self.terrain_tex = {}
        for p in reversed(packs):
            for fn, dst in (("item_texture.json", self.item_tex), ("terrain_texture.json", self.terrain_tex)):
                f = os.path.join(p, "textures", fn)
                if os.path.isfile(f):
                    try:
                        dst.update(read_json(f).get("texture_data", {}))
                    except Exception as e:
                        print(f"{f} を読めない: {e}", file=sys.stderr)

    def file(self, rel, exts=(".png", ".tga", ".jpg", ".jpeg")):
        rel = rel.replace("\\", "/").lstrip("/")
        base, ext = os.path.splitext(rel)
        cands = [rel] if ext.lower() in exts else [base + e for e in exts]
        for p in self.packs:
            for c in cands:
                f = os.path.join(p, c)
                if os.path.isfile(f):
                    return f
        return None

    def tex_path(self, table, key):
        e = table.get(key)
        if e is None:
            # 1.20〜は icon に絵のパスを直接書くこともある
            return key if isinstance(key, str) and key.startswith("textures/") else None
        t = e.get("textures") if isinstance(e, dict) else e
        if isinstance(t, list):
            t = t[0] if t else None
        if isinstance(t, dict):
            t = t.get("path")
        return t


class Images:
    """統合版の絵 → Java の絵（karo:<path>）。PNG に直して入れる（.png でも中身が JPEG のものがある）"""

    def __init__(self, res, z):
        self.res, self.z, self.done, self.sizes = res, z, {}, {}

    def add(self, rel):
        """rel: textures/... （拡張子なし可）→ Java の絵の名前（karo:items/foo）。無ければ None"""
        if not rel:
            return None
        rel = rel.replace("\\", "/")
        key = os.path.splitext(rel)[0] if os.path.splitext(rel)[1].lower() in (".png", ".tga", ".jpg", ".jpeg") else rel
        if key in self.done:
            return self.done[key]
        f = self.res.file(key)
        if not f:
            self.done[key] = None
            return None
        # 置き場はまとめて b/ の下（atlas に足す置き場を 1 つにする。バニラの particle/・gui/ などを巻き込まない）
        name = "b/" + san(key[len("textures/"):] if key.startswith("textures/") else key)
        try:
            from PIL import Image

            raw = open(f, "rb").read()
            im = Image.open(io.BytesIO(raw))
            if raw[:8] == b"\x89PNG\r\n\x1a\n":
                # 本物の PNG はそのまま（作り直すと遅い）
                self.z.add(f"assets/karo/textures/{name}.png", raw)
                self.sizes[name] = im.size
                self.done[key] = f"karo:{name}"
                return self.done[key]
            im.load()
            if im.mode not in ("RGBA", "RGB", "LA", "L"):
                im = im.convert("RGBA")
            buf = io.BytesIO()
            im.save(buf, "PNG", optimize=False)
            self.z.add(f"assets/karo/textures/{name}.png", buf.getvalue())
            self.sizes[name] = im.size
        except Exception as e:
            print(f"絵を読めない {f}: {e}", file=sys.stderr)
            self.done[key] = None
            return None
        self.done[key] = f"karo:{name}"
        return self.done[key]


def item_model_def(z, model_id, model_ref):
    """items/<id>.json（1.21.4〜の item model 定義）"""
    ns, path = model_id.split(":", 1)
    z.add_json(f"assets/{ns}/items/{path}.json", {"model": {"type": "minecraft:model", "model": model_ref}})


def flat_model(z, model_path, tex, handheld=False):
    z.add_json(f"assets/karo/models/{model_path}.json", {"parent": "minecraft:item/handheld" if handheld else "minecraft:item/generated", "textures": {"layer0": tex}})


# ---------------- 独自アイテム ----------------


def bp_files(bp_root, sub):
    out = []
    for d in sorted(os.listdir(bp_root)):
        base = os.path.join(bp_root, d, sub)
        for root, _, fs in os.walk(base):
            for f in sorted(fs):
                if f.endswith(".json"):
                    out.append(os.path.join(root, f))
    return out


def build_items(bp_root, res, imgs, z, langs, java_zip=None):
    items = {}
    miss = 0
    miss_ex = []
    # textures/items の下の絵の名前 → パス（item_texture.json に無い icon の名前を絵の名前で引く）
    item_by_name = {}
    for pk in res.packs:
        for root, _, fs in os.walk(os.path.join(pk, "textures", "items")):
            for fn in sorted(fs):
                b, e = os.path.splitext(fn)
                if e.lower() in (".png", ".tga"):
                    item_by_name.setdefault(b, os.path.relpath(os.path.join(root, b), pk).replace("\\", "/"))
    for f in bp_files(bp_root, "items"):
        try:
            j = read_json(f)
        except Exception:
            continue
        it = j.get("minecraft:item")
        if not isinstance(it, dict):
            continue
        ident = it.get("description", {}).get("identifier")
        if not ident or ident.startswith("minecraft:"):
            continue
        c = it.get("components", {}) or {}
        icon = c.get("minecraft:icon")
        if icon is None:
            # components を description の中に書いてしまった物（mc:neather_armor_helmet）: そちらの icon も見る
            icon = (it.get("description", {}).get("components") or {}).get("minecraft:icon")
        key = None
        if isinstance(icon, str):
            key = icon
        elif isinstance(icon, dict):
            t = icon.get("texture") or icon.get("textures")
            key = t.get("default") if isinstance(t, dict) else t
        tex = imgs.add(res.tex_path(res.item_tex, key)) if key else None
        if tex is None:
            # 表に無い・icon が無い: 名前どおりの絵（textures/items/<名前>・textures/items/**/<名前>）
            tex = imgs.add(f"textures/items/{ident.split(':', 1)[1]}")
        if tex is None:
            for nm in [key, ident.split(":", 1)[1]]:
                rel = item_by_name.get(nm) if isinstance(nm, str) else None
                if rel and (tex := imgs.add(rel)):
                    break
        if tex is None:
            # 絵の無い物: 名前の後ろが同じ物の絵を借りる（kelp_shavedice → *_shavedice・nether_pizza → *_pizza）
            toks = ident.split(":", 1)[1].split("_")
            for i in range(1, len(toks)):
                suf = "_".join(toks[i:])
                hit = sorted(k for k in item_by_name if k == suf or k.endswith("_" + suf))
                if hit and (tex := imgs.add(item_by_name[hit[0]])):
                    break
        if tex is None and isinstance(key, str):
            vt = res.tex_path(res.item_tex, key) or f"textures/items/{key}"
            tex = vanilla_tex(vt, jar_names(java_zip)) or vanilla_tex(f"textures/items/{key}", jar_names(java_zip))
        if tex is None:
            miss += 1
            miss_ex.append(f"{ident}←{key}")
        dn = c.get("minecraft:display_name")
        name_key = dn.get("value") if isinstance(dn, dict) else None
        if not name_key:
            name_key = f"item.{ident}.name"
        if name_key not in langs.get("en_us", {}) and name_key not in langs.get("ja_jp", {}):
            # 統合版は item.<名前>（.name 無し）も使う
            alt = f"item.{ident}"
            if alt in langs.get("en_us", {}) or alt in langs.get("ja_jp", {}):
                name_key = alt
        stack = c.get("minecraft:max_stack_size")
        stack = stack.get("value") if isinstance(stack, dict) else stack
        dur = c.get("minecraft:durability")
        dur = dur.get("max_durability") if isinstance(dur, dict) else None
        wear = c.get("minecraft:wearable")
        slot = (wear.get("slot") if isinstance(wear, dict) else None) or ""
        food = "minecraft:food" in c
        tool = bool(dur) and not wear
        # 土台のバニラの物（クライアントの予測が合うもの: 食べ物は食べられる・防具は着られる）
        if food:
            base = "minecraft:bread"
        elif "head" in slot:
            base = "minecraft:leather_helmet"
        elif "chest" in slot:
            base = "minecraft:leather_chestplate"
        elif "legs" in slot:
            base = "minecraft:leather_leggings"
        elif "feet" in slot:
            base = "minecraft:leather_boots"
        else:
            base = "minecraft:paper"
        model = f"karo:item/{san(ident)}"
        if tex:
            flat_model(z, f"item/{san(ident)}", tex, handheld=tool)
            item_model_def(z, model, model)
        items[ident] = {
            "base": base,
            "model": model if tex else None,
            "name": name_key,
            "fallback": ident.split(":")[-1].replace("_", " "),
            "stack": int(stack) if isinstance(stack, (int, float)) else (1 if dur or wear else None),
            "durability": int(dur) if isinstance(dur, (int, float)) else None,
        }
    print(f"独自アイテム: {len(items)}（絵が見つからない {miss}）" + ("　例 " + ", ".join(miss_ex[:15]) if miss_ex else ""))
    return items


# ---------------- 独自ブロック ----------------

FACES = ("north", "south", "east", "west", "up", "down")


def eval_cond(cond, st):
    """permutations の condition（q.block_state('x') == v の && / ||）を、状態 st で評価する"""
    if not isinstance(cond, str):
        return bool(cond)
    e = cond
    e = re.sub(r"(?:q|query)\.block_state\(\s*'([^']+)'\s*\)", lambda m: repr(st.get(m.group(1))), e)
    e = e.replace("&&", " and ").replace("||", " or ")
    e = re.sub(r"!(?!=)", " not ", e)
    e = re.sub(r"\btrue\b", "True", e)
    e = re.sub(r"\bfalse\b", "False", e)
    try:
        return bool(eval(e, {"__builtins__": {}}, {}))
    except Exception:
        return False


FACES6 = ["down", "up", "north", "south", "west", "east"]


def block_states(d):
    """description の states に、特性（traits）が足す状態を加える（karo-server src/game/addon_blocks.rs と同じ値）。
    これが無いと、向きのあるブロックの状態が表に載らず、Java で石になる"""
    st = dict(d.get("states", {}) or {})
    t = d.get("traits", {}) or {}
    pd = t.get("minecraft:placement_direction")
    if isinstance(pd, dict):
        en = pd.get("enabled_states", []) or []
        if "minecraft:cardinal_direction" in en:
            st["minecraft:cardinal_direction"] = ["south", "west", "north", "east"]
        if "minecraft:facing_direction" in en:
            st["minecraft:facing_direction"] = list(FACES6)
        if "minecraft:corner_and_cardinal_direction" in en:
            st["minecraft:corner_and_cardinal_direction"] = ["south", "west", "north", "east", "south_east", "south_west", "north_west", "north_east"]
    pp = t.get("minecraft:placement_position")
    if isinstance(pp, dict):
        en = pp.get("enabled_states", []) or []
        if "minecraft:block_face" in en:
            st["minecraft:block_face"] = list(FACES6)
        if "minecraft:vertical_half" in en:
            st["minecraft:vertical_half"] = ["bottom", "top"]
    return st


def state_combos(states):
    keys = sorted(states)
    vals = []
    for k in keys:
        v = states[k]
        if isinstance(v, dict) and "values" in v:
            r = v["values"]
            v = list(range(r.get("min", 0), r.get("max", 0) + 1))
        if not isinstance(v, list) or not v:
            v = [0]
        vals.append(v)
    out = [{}]
    for k, vs in zip(keys, vals):
        out = [dict(o, **{k: x}) for o in out for x in vs]
    return out


def bedrock_state_key(name, st):
    """karo-server の data.rs state_key と同じ形（名前|k=v… 名前順・真偽は 1/0）"""
    s = name
    for k in sorted(st):
        v = st[k]
        if isinstance(v, bool):
            v = int(v)
        s += f"|{k}={v}"
    return s


def load_geos(packs):
    geos = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "models")):
            for f in fs:
                if not f.endswith(".json"):
                    continue
                try:
                    j = read_json(os.path.join(root, f))
                except Exception:
                    continue
                if not isinstance(j, dict):
                    continue
                for g in j.get("minecraft:geometry", []) or []:
                    ident = g.get("description", {}).get("identifier") if isinstance(g, dict) else None
                    if ident:
                        geos[ident] = g
                # 古い形（format 1.8: "geometry.名前[:親]": {bones, texturewidth, ...}）
                for k, g in j.items():
                    if k.startswith("geometry.") and isinstance(g, dict):
                        d = {"texture_width": g.get("texturewidth", 64), "texture_height": g.get("textureheight", 64)}
                        geos[k.split(":")[0]] = {"description": d, "bones": g.get("bones", [])}
    return geos


# 3x3 の回転と (R, t) の重ね（Java の座標・右手系・度）
def _rot(axis, deg):
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    if axis == 0:
        return [[1, 0, 0], [0, c, -s], [0, s, c]]
    if axis == 1:
        return [[c, 0, s], [0, 1, 0], [-s, 0, c]]
    return [[c, -s, 0], [s, c, 0], [0, 0, 1]]


def _mm(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


def _mv(a, v):
    return [sum(a[i][k] * v[k] for k in range(3)) for i in range(3)]


def _euler(x, y, z):
    """R = Rz·Ry·Rx（Java の element の x/y/z と同じ: Matrix4f.rotationZYX）"""
    return _mm(_rot(2, z), _mm(_rot(1, y), _rot(0, x)))


def _to_euler(r):
    """R = Rz·Ry·Rx → (x, y, z) 度"""
    sy = max(-1.0, min(1.0, -r[2][0]))
    y = math.asin(sy)
    if abs(math.cos(y)) > 1e-6:
        x = math.atan2(r[2][1], r[2][2])
        z = math.atan2(r[1][0], r[0][0])
    else:
        x = 0.0
        z = math.atan2(-r[0][1], r[1][1])
    return [math.degrees(a) for a in (x, y, z)]


def _aff(r, p):
    """p を中心に r で回す (R, t)"""
    rp = _mv(r, p)
    return (r, [p[i] - rp[i] for i in range(3)])


def _comp(a, b):
    """a∘b"""
    return (_mm(a[0], b[0]), [x + y for x, y in zip(_mv(a[0], b[1]), a[1])])


_I3 = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]


def _num3(v, d=0.0):
    if isinstance(v, list) and len(v) == 3 and all(isinstance(x, (int, float)) for x in v):
        return [float(x) for x in v]
    return [d, d, d]


def _bed_rot(r):
    """統合版の geometry の回転 → Java の座標の回転（Blockbench と同じ: x と y の符号を返す・x を鏡にしたため）"""
    r = _num3(r)
    return _euler(-r[0], -r[1], r[2])


def block_xform(t):
    """統合版の minecraft:transformation → 回転・拡大・移動（Java の座標）"""
    if not isinstance(t, dict):
        return None
    rot = _num3(t.get("rotation"))
    sc = _num3(t.get("scale"), 1.0)
    tr = _num3(t.get("translation"))
    rp = _num3(t.get("rotation_pivot"))
    sp = _num3(t.get("scale_pivot"))
    if not any(rot) and sc == [1.0, 1.0, 1.0] and not any(tr):
        return None
    c = [8.0, 8.0, 8.0]
    # transformation の回転はワールドの向き（geometry の x の鏡は無い）。y は右手系（y 90 で北向きの正面が西へ）＝ Java の blockstate の y 270。
    # Earth の cardinal の手本（south 0・east 90・north 180・west 270、y_rotation_offset なし）: 東を向いて置く（置いた人は西）→ 90 → 正面が西＝置いた人を向く。
    # 前は y の符号を返していて、東と西が逆を向いていた（12/8 運営「独自ブロックの向きが逆」）
    r = _euler(-rot[0], rot[1], rot[2])
    return {"r": r, "rot": rot, "s": sc, "t": [-tr[0] * 16, tr[1] * 16, tr[2] * 16], "rp": [c[0] - rp[0] * 16, c[1] + rp[1] * 16, c[2] + rp[2] * 16], "sp": [c[0] - sp[0] * 16, c[1] + sp[1] * 16, c[2] + sp[2] * 16]}


def _apply_xf(xf, p):
    if not xf:
        return p
    q = [xf["sp"][i] + (p[i] - xf["sp"][i]) * xf["s"][i] for i in range(3)]
    q = _mv(xf["r"], [q[i] - xf["rp"][i] for i in range(3)])
    return [q[i] + xf["rp"][i] + xf["t"][i] for i in range(3)]


def _box_uv(u, v, sx, sy, sz):
    # Blockbench の箱 UV（Java の座標の面へ。統合版の east/west は x を鏡にしたので入れ替え済み）
    return {
        "up": (u + sz, v, u + sz + sx, v + sz),
        "down": (u + sz + sx, v + sz, u + sz + 2 * sx, v),
        "east": (u, v + sz, u + sz, v + sz + sy),
        "north": (u + sz, v + sz, u + sz + sx, v + sz + sy),
        "west": (u + sz + sx, v + sz, u + 2 * sz + sx, v + sz + sy),
        "south": (u + 2 * sz + sx, v + sz, u + 2 * sz + 2 * sx, v + sz + sy),
    }


def geo_cubes(g):
    """geometry の箱を全部（骨の親をたどった (R,t)・Java の座標）。(箱, 骨, 合わせた (R,t))"""
    bones = {b.get("name"): b for b in g.get("bones", []) or [] if isinstance(b, dict)}
    memo = {}

    def bone_m(b, seen=()):
        n = b.get("name")
        if n in memo:
            return memo[n]
        piv = _num3(b.get("pivot"))
        m = _aff(_bed_rot(b.get("rotation")), [8 - piv[0], piv[1], piv[2] + 8])
        p = bones.get(b.get("parent"))
        if p is not None and p.get("name") not in seen and p is not b:
            m = _comp(bone_m(p, seen + (n,)), m)
        memo[n] = m
        return m

    out = []
    for b in g.get("bones", []) or []:
        if not isinstance(b, dict) or b.get("neverRender"):
            continue
        for c in b.get("cubes", []) or []:
            if isinstance(c, dict):
                out.append((c, b, bone_m(b)))
    return out


def geo_to_elements(g, face_tex, xf=None, stats=None, only_bone=None, ent_s=None):
    """統合版の geometry（ブロック）→ Java の elements。face_tex(material_instance 名, 面) → Java の texture 変数名。
    骨の入れ子・骨と箱の回転（何軸でも・角度は自由: 26.3 の element は x/y/z の回転が書ける）・inflate・mirror・面ごとの UV・
    ブロックの transformation（xf: 回転・拡大・移動）をモデルに焼き込む。箱の数は落とさない（stats に数える）"""
    d = g.get("description", {})
    tw, th = d.get("texture_width", 16) or 16, d.get("texture_height", 16) or 16
    els = []
    for cube, b, bm in geo_cubes(g):
        if only_bone is not None:
            # 骨ごとの形（rig）: その骨の箱だけ・骨の回転は入れない（KDS が毎 tick 回す）。箱の回転は焼き込む
            if b.get("name") != only_bone:
                continue
            bm = (_I3, [0.0, 0.0, 0.0])
        o, sz = _num3(cube.get("origin")), _num3(cube.get("size"))
        inf = cube.get("inflate", b.get("inflate", 0)) or 0
        inf = inf if isinstance(inf, (int, float)) else 0
        lo = [8 - (o[0] + sz[0]) - inf, o[1] - inf, o[2] + 8 - inf]
        hi = [8 - o[0] + inf, o[1] + sz[1] + inf, o[2] + sz[2] + 8 + inf]
        uv = cube.get("uv", [0, 0])
        mirror = cube.get("mirror", b.get("mirror", False))
        faces = {}
        if isinstance(uv, dict):
            swap = {"east": "west", "west": "east"}
            dims = {"north": (sz[0], sz[1]), "south": (sz[0], sz[1]), "east": (sz[2], sz[1]), "west": (sz[2], sz[1]), "up": (sz[0], sz[2]), "down": (sz[0], sz[2])}
            for f_, fv in uv.items():
                if not isinstance(fv, dict) or not isinstance(fv.get("uv"), list) or len(fv["uv"]) < 2:
                    continue
                a, bb = fv["uv"][0], fv["uv"][1]
                w, h = (fv.get("uv_size") or list(dims.get(f_, (sz[0], sz[1]))))[:2]
                if f_ in ("up", "down"):
                    # 統合版の上下の面は UV が逆向き（Blockbench の読み込みと同じ）
                    a, bb, w, h = a + w, bb + h, -w, -h
                faces[swap.get(f_, f_)] = ((a, bb, a + w, bb + h), fv.get("material_instance", "*"))
        else:
            if not (isinstance(uv, list) and len(uv) >= 2):
                uv = [0, 0]
            sx, sy, sz_ = (float(int(x)) if abs(x) >= 1 else float(x) for x in sz)
            box = _box_uv(uv[0], uv[1], sx, sy, sz_)
            if mirror:
                box = {k: (c2, b1, a1, d2) for k, (a1, b1, c2, d2) in box.items()}
                box["east"], box["west"] = box["west"], box["east"]
            faces = {k: (v, "*") for k, v in box.items()}
        jf = {}
        for f_, ((a, bb, c2, d2), mi) in faces.items():
            juv = [a * 16 / tw, bb * 16 / th, c2 * 16 / tw, d2 * 16 / th]
            jf[f_] = {"uv": [round(max(0, min(16, x)), 4) for x in juv], "texture": "#" + face_tex(mi, f_)}
        if not jf:
            if stats is not None:
                stats["no_face"] = stats.get("no_face", 0) + 1
            continue
        cpiv = _num3(cube.get("pivot"), None) if isinstance(cube.get("pivot"), list) else None
        crot = cube.get("rotation")
        m = bm
        if isinstance(crot, list) and any(isinstance(x, (int, float)) and x for x in crot):
            cp = cpiv or [o[0] + sz[0] / 2, o[1] + sz[1] / 2, o[2] + sz[2] / 2]
            m = _comp(bm, _aff(_bed_rot(crot), [8 - cp[0], cp[1], cp[2] + 8]))
        r = m[0]
        if xf:
            r = _mm(xf["r"], r)
        cen = [(lo[i] + hi[i]) / 2 for i in range(3)]
        half = [(hi[i] - lo[i]) / 2 for i in range(3)]
        oc = _apply_xf(xf, [x + y for x, y in zip(_mv(m[0], cen), m[1])])
        if xf:
            half = [half[i] * abs(xf["s"][i]) for i in range(3)]
        if ent_s is not None:
            # エンティティ: 足元を (8, 8, 8) に・s 倍（entity_elements と同じ置き方）
            oc = [8 + ent_s * (oc[0] - 8), 8 + ent_s * oc[1], 8 + ent_s * (oc[2] - 8)]
            half = [h * ent_s for h in half]
        fr = [oc[i] - half[i] for i in range(3)]
        to = [oc[i] + half[i] for i in range(3)]
        if any(v < -16 or v > 32 for v in fr + to) and stats is not None:
            stats["clipped"] = stats.get("clipped", 0) + 1
        fr = [max(-16, min(32, v)) for v in fr]
        to = [max(-16, min(32, v)) for v in to]
        el = {"from": [round(x, 4) for x in fr], "to": [round(x, 4) for x in to], "faces": jf}
        ex, ey, ez = (round(a, 3) for a in _to_euler(r))
        if abs(ex) > 1e-3 or abs(ey) > 1e-3 or abs(ez) > 1e-3:
            el["rotation"] = {"origin": [round(x, 4) for x in oc], "x": ex, "y": ey, "z": ez}
        els.append(el)
    return els


def geo_cube_count(g):
    return len(geo_cubes(g))


# ---------------- 手に持つ 3D の形（attachable） ----------------


def _geo_bbox(g):
    """geometry の箱を全部 Java の座標に置いたときの外枠（回した箱は回した半分の長さで）"""
    lo, hi = [1e9] * 3, [-1e9] * 3
    for cube, b, bm in geo_cubes(g):
        o, sz = _num3(cube.get("origin")), _num3(cube.get("size"))
        inf = cube.get("inflate", b.get("inflate", 0)) or 0
        inf = inf if isinstance(inf, (int, float)) else 0
        a = [8 - (o[0] + sz[0]) - inf, o[1] - inf, o[2] + 8 - inf]
        c = [8 - o[0] + inf, o[1] + sz[1] + inf, o[2] + sz[2] + 8 + inf]
        cen = [(a[i] + c[i]) / 2 for i in range(3)]
        half = [(c[i] - a[i]) / 2 for i in range(3)]
        m = bm
        crot = cube.get("rotation")
        if isinstance(crot, list) and any(isinstance(x, (int, float)) and x for x in crot):
            cp = _num3(cube.get("pivot"), None) if isinstance(cube.get("pivot"), list) else [o[0] + sz[0] / 2, o[1] + sz[1] / 2, o[2] + sz[2] / 2]
            m = _comp(bm, _aff(_bed_rot(crot), [8 - cp[0], cp[1], cp[2] + 8]))
        oc = [x + y for x, y in zip(_mv(m[0], cen), m[1])]
        h = [sum(abs(m[0][i][k]) * half[k] for k in range(3)) for i in range(3)]
        for i in range(3):
            lo[i] = min(lo[i], oc[i] - h[i])
            hi[i] = max(hi[i], oc[i] + h[i])
    return lo, hi


# 手に持つ形の見せ方（バニラの item/handheld と同じ向き。形は 16 の箱に収めてあるので、大きさはバニラの剣くらい）
HELD_DISPLAY = {
    "thirdperson_righthand": {"rotation": [0, -90, 55], "translation": [0, 4.0, 0.5], "scale": [0.85, 0.85, 0.85]},
    "thirdperson_lefthand": {"rotation": [0, 90, -55], "translation": [0, 4.0, 0.5], "scale": [0.85, 0.85, 0.85]},
    "firstperson_righthand": {"rotation": [0, -90, 25], "translation": [1.13, 3.2, 1.13], "scale": [0.68, 0.68, 0.68]},
    "firstperson_lefthand": {"rotation": [0, 90, -25], "translation": [1.13, 3.2, 1.13], "scale": [0.68, 0.68, 0.68]},
    "ground": {"translation": [0, 2, 0], "scale": [0.5, 0.5, 0.5]},
    "fixed": {"rotation": [0, 180, 0], "scale": [1, 1, 1]},
    "head": {"translation": [0, 13, 7], "scale": [1, 1, 1]},
}


def attachable_model(g, tex):
    """attachable の geometry（休みの姿勢・骨の入れ子と回転はそのまま）→ 16 の箱の真ん中に収めた item model（無ければ None）。
    26.3 の element は回転の角度と軸が自由なので、箱は丸めない。大きい形は縮める（見せ方の大きさは HELD_DISPLAY）"""
    if not geo_cubes(g):
        return None
    lo, hi = _geo_bbox(g)
    ext = max(hi[i] - lo[i] for i in range(3))
    if ext <= 0:
        return None
    c = [(lo[i] + hi[i]) / 2 for i in range(3)]
    ex, ey = hi[0] - lo[0], hi[1] - lo[1]
    if ey >= 2 * ex and ey >= ext - 1e-6:
        # 縦に長い物（剣・槍・杖。Earth の持つ物は xy の面に描いた形で、柄が下）: バニラの剣の絵と同じ斜め（柄が左下・先が右上）に倒し、
        # 対角いっぱい（22）の長さに。こうすると item/handheld と同じ見せ方で同じ向きに持つ
        k = 22.0 / ext
        r = _rot(2, -45)
    else:
        k = 16.0 / ext
        r = _I3
    xf = {"r": r, "s": [k, k, k], "sp": c, "rp": c, "t": [8 - c[i] for i in range(3)]}
    stats = {}
    els = geo_to_elements(g, lambda mi, f: "0", xf, stats)
    if not els:
        return None
    return {"textures": {"0": tex, "particle": tex}, "elements": els, "display": HELD_DISPLAY}


def head_model(g, tex):
    """頭に着る物の attachable の geometry → Java の頭の枠に描かせる item model（無ければ None）。
    Java は頭の枠の物の model を 16 = 10 画素（0.625 倍）で、(8, 8, 8) を頭の真ん中に描く（くりぬいたカボチャと同じ）。
    統合版の人の頭の真ん中は (0, 28, 0)（Java の座標で (8, 28, 8)）なので、1.6 倍してそこを (8, 8, 8) に置く。
    -16〜32 に収まらない大きい物は縮めて、その分 display.head の scale（4 まで）で戻す。正面は統合版と同じ北（-z）"""
    if not geo_cubes(g):
        return None
    lo, hi = _geo_bbox(g)
    c = [8.0, 28.0, 8.0]
    k = 1.6
    far = max(max(abs(lo[i] - c[i]), abs(hi[i] - c[i])) for i in range(3))
    if far * k > 23.9:
        k = max(23.9 / far, 1.6 / 4)
    xf = {"r": _I3, "s": [k, k, k], "sp": c, "rp": c, "t": [8 - c[i] for i in range(3)]}
    els = geo_to_elements(g, lambda mi, f: "0", xf, {})
    if not els:
        return None
    hs = round(1.6 / k, 4)
    disp = dict(HELD_DISPLAY)
    disp["head"] = {"scale": [hs, hs, hs]}
    return {"textures": {"0": tex, "particle": tex}, "elements": els, "display": disp}


def build_attachables(packs, res, imgs, z, geos, items, bp_root):
    """統合版の attachable（手に持つ・着る物の 3D の形）→ 手に持ったときの 3D の item model。
    持ち物欄（gui）は今までの平らな絵のまま（minecraft:select の display_context）。
    頭に着る物は頭の枠に描かせる形（head_model）。胴・脚・足は Java では体に 3D で着せられない（防具の絵の層だけ）ので作らない。盾（offhand）は作る"""
    wear = {}
    for f in bp_files(bp_root, "items") if bp_root else []:
        try:
            j = read_json(f)
            it = j["minecraft:item"]
        except Exception:
            continue
        c = it.get("components") or {}
        w = c.get("minecraft:wearable")
        slot = (w.get("slot") if isinstance(w, dict) else None) or ""
        wear[it.get("description", {}).get("identifier")] = slot
    atts = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "attachables")):
            for f in sorted(fs):
                if not f.endswith(".json"):
                    continue
                try:
                    d = read_json(os.path.join(root, f))["minecraft:attachable"]["description"]
                except Exception:
                    continue
                its = list((d.get("item") or {}).keys()) if isinstance(d.get("item"), dict) else []
                if not its and isinstance(d.get("identifier"), str):
                    its = [d["identifier"].removesuffix(".player")]
                for ident in its:
                    # 同じ物に 2 つ（人用の .player とほか）あるときは人用を先に
                    if ident not in atts or str(d.get("identifier", "")).endswith(".player"):
                        atts[ident] = d
    n = {"attachable": len(atts), "made": 0, "head": 0, "worn": 0, "no_item": 0, "no_geo": 0, "no_tex": 0, "empty": 0}
    for ident, d in sorted(atts.items()):
        cur = items.get(ident)
        if cur is None:
            n["no_item"] += 1
            continue
        slot = wear.get(ident, "")
        head = "head" in slot
        if not head and any(x in slot for x in ("chest", "legs", "feet")):
            n["worn"] += 1
            continue
        geo = d.get("geometry") or {}
        gk = geo.get("default") or next(iter(geo.values()), None)
        g = geos.get(gk) if isinstance(gk, str) else None
        if not g:
            n["no_geo"] += 1
            continue
        tx = d.get("textures") or {}
        tk = tx.get("default") or next((v for k, v in tx.items() if k != "enchanted"), None)
        t = imgs.add(tk) if isinstance(tk, str) else None
        if not t:
            n["no_tex"] += 1
            continue
        m = head_model(g, t) if head else attachable_model(g, t)
        if not m:
            n["empty"] += 1
            continue
        path = "held/" + san(ident)
        z.add_json(f"assets/karo/models/{path}.json", m)
        flat = cur.get("model")
        model_id = f"karo:{path}"
        held = {"type": "minecraft:model", "model": model_id}
        if flat:
            # 平らな絵の item model（items/<道>.json）の中身を持ち物欄に
            fns, fpath = flat.split(":", 1)
            flat_ref = json.loads(z.files[f"assets/{fns}/items/{fpath}.json"])["model"]["model"] if f"assets/{fns}/items/{fpath}.json" in z.files else flat
            z.add_json(f"assets/karo/items/{path}.json", {"model": {"type": "minecraft:select", "property": "minecraft:display_context", "cases": [{"when": ["gui"], "model": {"type": "minecraft:model", "model": flat_ref}}], "fallback": held}})
        else:
            z.add_json(f"assets/karo/items/{path}.json", {"model": held})
        cur["model"] = model_id
        if head:
            # karo（src/java/rpack.rs）は head_model の物に asset_id の無い equippable（頭）を付けて送り、Java はこの model を頭に描く
            cur["head_model"] = True
            n["head"] += 1
        else:
            n["made"] += 1
    print(f"手に持つ 3D の形（attachable）: {n['attachable']} 個の物・手に持つ物 {n['made']}・頭に着る物 {n['head']}・胴・脚・足で作らない {n['worn']}・"
          f"BP に無い {n['no_item']}・geometry が無い {n['no_geo']}・絵が無い {n['no_tex']}・箱が無い {n['empty']}")
    return n


# ---------------- 独自エンティティ（item_display で見せる形） ----------------


def entity_elements(g):
    """統合版のエンティティの geometry（休みの姿勢）→ Java の elements と縮め率 s。
    足元を model の (8, 8, 8) に置く（item_display の中心＝足元）。Java の範囲（-16〜32）に収まるよう s 倍に縮める。
    骨の回転は親をたどって足し、1 軸だけ・22.5 度刻み・±45 度まで（Java の elements の決まり）。正面は統合版と同じ北（-z）"""
    d = g.get("description", {})
    tw, th = d.get("texture_width", 64) or 64, d.get("texture_height", 64) or 64
    bones = {b.get("name"): b for b in g.get("bones", []) if isinstance(b, dict)}

    def bone_rot(b):
        r = [0.0, 0.0, 0.0]
        seen = set()
        while b is not None and b.get("name") not in seen:
            seen.add(b.get("name"))
            br = b.get("rotation") or [0, 0, 0]
            if isinstance(br, list) and len(br) == 3:
                r = [r[i] + (br[i] if isinstance(br[i], (int, float)) else 0) for i in range(3)]
            b = bones.get(b.get("parent"))
        return r

    cubes = []
    for b in g.get("bones", []):
        if not isinstance(b, dict) or b.get("neverRender"):
            continue
        for c in b.get("cubes", []) or []:
            o, sz = c.get("origin"), c.get("size")
            if not (isinstance(o, list) and isinstance(sz, list) and len(o) == 3 and len(sz) == 3):
                continue
            inf = c.get("inflate", b.get("inflate", 0)) or 0
            rot = c.get("rotation")
            piv = c.get("pivot", b.get("pivot", [0, 0, 0]))
            if not (isinstance(rot, list) and any(rot)):
                rot, piv = bone_rot(b), b.get("pivot", [0, 0, 0])
            cubes.append((o, sz, inf, rot, piv or [0, 0, 0], c, b.get("mirror", False)))
    if not cubes:
        return [], 1.0
    m = 1.0
    for o, sz, inf, *_ in cubes:
        for i in range(3):
            m = max(m, abs(o[i] - inf), abs(o[i] + sz[i] + inf))
    s = min(1.0, 23.9 / m)
    els = []
    for o, sz, inf, rot, piv, c, mirror in cubes:
        lo = [o[i] - inf for i in range(3)]
        hi = [o[i] + sz[i] + inf for i in range(3)]
        fr = [8 - s * hi[0], 8 + s * lo[1], 8 + s * lo[2]]
        to = [8 - s * lo[0], 8 + s * hi[1], 8 + s * hi[2]]
        uv = c.get("uv", [0, 0])
        faces = {}
        if isinstance(uv, list) and len(uv) >= 2:
            u, v = uv[0], uv[1]
            sx, sy, sz_ = (float(int(x)) if x >= 1 else float(x) for x in sz)
            box = {
                "up": (u + sz_, v, u + sz_ + sx, v + sz_),
                "down": (u + sz_ + sx, v + sz_, u + sz_ + 2 * sx, v),
                "east": (u, v + sz_, u + sz_, v + sz_ + sy),
                "north": (u + sz_, v + sz_, u + sz_ + sx, v + sz_ + sy),
                "west": (u + sz_ + sx, v + sz_, u + 2 * sz_ + sx, v + sz_ + sy),
                "south": (u + 2 * sz_ + sx, v + sz_, u + 2 * sz_ + 2 * sx, v + sz_ + sy),
            }
            if c.get("mirror", mirror):
                box = {k: (c2, b1, a1, d2) for k, (a1, b1, c2, d2) in box.items()}  # 左右を返す
                box["east"], box["west"] = box["west"], box["east"]
            for f_, uvv in box.items():
                faces[f_] = uvv
        elif isinstance(uv, dict):
            swap = {"east": "west", "west": "east"}
            for f_, fv in uv.items():
                if not isinstance(fv, dict) or "uv" not in fv:
                    continue
                a1, b1 = fv["uv"]
                w, h = fv.get("uv_size", [sz[0], sz[1]])
                faces[swap.get(f_, f_)] = (a1, b1, a1 + w, b1 + h)
        jf = {}
        for f_, (a1, b1, c2, d2) in faces.items():
            juv = [a1 * 16 / tw, b1 * 16 / th, c2 * 16 / tw, d2 * 16 / th]
            jf[f_] = {"uv": [round(max(0, min(16, x)), 4) for x in juv], "texture": "#0"}
        if not jf:
            continue
        el = {"from": [round(x, 4) for x in fr], "to": [round(x, 4) for x in to], "faces": jf}
        if isinstance(rot, list) and len(rot) == 3 and any(rot):
            i = max(range(3), key=lambda k: abs(rot[k]))
            r = rot[i] if i == 0 else -rot[i]
            r = max(-45, min(45, round(r / 22.5) * 22.5))
            if r:
                el["rotation"] = {"origin": [round(8 - s * piv[0], 4), round(8 + s * piv[1], 4), round(8 + s * piv[2], 4)], "axis": "xyz"[i], "angle": r}
        els.append(el)
    return els, s


def build_entities(packs, res, imgs, z, geos):
    """統合版の client_entity（entity/**/*.json）→ item model karo:entity/<名前空間>/<名前>。
    エンティティの担当（ents.rs）が item_display に付けて、独自モブ・NPC・機械の形を見せる。
    アニメーションのあるものは、骨ごとの形と動きの表も作る（entity_rig。KDS の java/rig.rs が動かす）"""
    anims = load_anims(packs)
    anims["__controllers__"] = load_controllers(packs)
    rigs = {}
    ents = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "entity")):
            for f in sorted(fs):
                if not f.endswith(".json"):
                    continue
                try:
                    j = read_json(os.path.join(root, f))
                    d = j["minecraft:client_entity"]["description"]
                except Exception:
                    continue
                ident = d.get("identifier")
                if ident and not ident.startswith("minecraft:"):
                    ents[ident] = d
    out, n_skip = {}, 0
    for ident, d in sorted(ents.items()):
        geo = d.get("geometry") or {}
        tex = d.get("textures") or {}
        gk = geo.get("default") or next(iter(geo.values()), None)
        tk = tex.get("default") or next(iter(tex.values()), None)
        g = geos.get(gk) if isinstance(gk, str) else None
        t = imgs.add(tk) if isinstance(tk, str) else None
        if not g or not t:
            n_skip += 1
            continue
        els, s = entity_elements(g)
        if not els:
            n_skip += 1
            continue
        k = min(4.0, 1.0 / s)
        path = "entity/" + san(ident.replace(":", "/"))
        z.add_json(f"assets/karo/models/{path}.json", {
            "textures": {"0": t, "particle": t},
            "elements": els,
            "display": {"fixed": {"scale": [round(k, 4)] * 3}, "head": {"scale": [round(k, 4)] * 3}},
        })
        item_model_def(z, f"karo:{path}", f"karo:{path}")
        out[ident] = {"model": f"karo:{path}", "scale": round(1.0 / (s * k), 4)}
        rig = entity_rig(d, g, t, s, k, path, z, anims)
        if rig:
            rigs[ident] = rig
    print(f"エンティティの形: {len(out)} 種（geometry・絵が無く作らない {n_skip}）・骨ごとに動かすもの {len(rigs)} 種")
    return out, rigs


def vanilla_npc_skins(vrp, imgs):
    """バニラの NPC（minecraft:npc）の肌 60 枚 → (絵の名前の並び（query.variant の順）, slim)。
    統合版の npc.render_controllers.json の Array.skins[query.variant] と同じ順。絵は bedrock-samples から（パックにだけ入れる。リポジトリには置かない）"""
    try:
        ent = read_json(os.path.join(vrp, "entity", "npc.entity.json"))["minecraft:client_entity"]["description"]
        rc = read_json(os.path.join(vrp, "render_controllers", "npc.render_controllers.json"))["render_controllers"]["controller.render.npc"]
    except Exception as e:
        print(f"バニラの NPC の肌: 読めない（{e}）")
        return None
    texs = ent.get("textures") or {}
    order = (rc.get("arrays", {}).get("textures", {}) or {}).get("Array.skins") or []
    old = list(imgs.res.packs)
    imgs.res.packs = old + [vrp]  # いちばん下に足す（アドオンの絵が勝つ）
    out = []
    for t in order:
        path = texs.get(t.split(".", 1)[-1])
        name = imgs.add(path) if path else None
        out.append(name or (out[0] if out else None))
    imgs.res.packs = old
    out = [x for x in out if x]
    print(f"バニラの NPC の肌: {len(out)} 枚")
    return (out, False) if out else None


def load_anims(packs):
    """リソースパックの animations/**/*.json（クライアントのアニメーション）→ 名前 → 中身。上のパックが勝つ"""
    out = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "animations")):
            for f in sorted(fs):
                if not f.endswith(".json"):
                    continue
                try:
                    j = read_json(os.path.join(root, f))
                except Exception:
                    continue
                for k, v in (j.get("animations") or {}).items():
                    if isinstance(v, dict):
                        out[k] = v
    return out


def load_controllers(packs):
    """リソースパックの animation_controllers/**/*.json と、entity の中に書かれたもの → 名前 → 中身。上のパックが勝つ"""
    out = {}
    for p in reversed(packs):
        for sub in ("animation_controllers", "entity"):
            for root, _, fs in os.walk(os.path.join(p, sub)):
                for f in sorted(fs):
                    if not f.endswith(".json"):
                        continue
                    try:
                        j = read_json(os.path.join(root, f))
                    except Exception:
                        continue
                    for k, v in (j.get("animation_controllers") or {}).items() if isinstance(j, dict) else []:
                        if isinstance(v, dict) and isinstance(v.get("states"), dict):
                            out[k] = v
    return out


def _ctrl_out(c, amap, anims, used):
    """コントローラー → KDS の形 {"i": 初めの状態の番号, "st": [{"a": [[名前, 条件]], "t": [[番号, 条件]], "en": [...], "ex": [...]}]}。
    状態の中のアニメーションは entity の animations の短い名前（コントローラーの入れ子は飛ばす）"""
    names = list(c["states"].keys())
    ix = {n: i for i, n in enumerate(names)}
    sts = []
    for n in names:
        st = c["states"][n] if isinstance(c["states"][n], dict) else {}
        al = []
        for e in st.get("animations") or []:
            if isinstance(e, str):
                nm, cond = e, None
            elif isinstance(e, dict) and len(e) == 1:
                nm, cond = next(iter(e.items()))
            else:
                continue
            a = anims.get(amap.get(nm)) if isinstance(amap.get(nm), str) else None
            if not a:
                continue
            used[nm] = a
            al.append([nm, cond if isinstance(cond, (str, int, float)) else None])
        tl = []
        for t in st.get("transitions") or []:
            if isinstance(t, dict) and len(t) == 1:
                to, cond = next(iter(t.items()))
                if to in ix and isinstance(cond, (str, int, float)):
                    tl.append([ix[to], cond])
        ents = lambda k: [x for x in (st.get(k) or []) if isinstance(x, str)]
        sts.append({"a": al, "t": tl, "en": ents("on_entry"), "ex": ents("on_exit")})
    init = c.get("initial_state")
    return {"i": ix.get(init, 0) if isinstance(init, str) else 0, "st": sts}


def entity_rig(d, g, tex, s, k, path, z, anims):
    """動きのある独自エンティティ → 骨ごとの item model と、KDS が毎 tick 動かすための骨・アニメーションの表（java/rig.rs）。
    座標は統合版の geometry の x を返したもの（F。Blockbench と同じ）。回転は統合版の度のまま（KDS が _bed_rot と同じ向きで回す）"""
    sc = d.get("scripts") or {}
    animate = sc.get("animate") or []
    amap = d.get("animations") or {}
    if not animate or not isinstance(amap, dict):
        return None
    used = {}
    order = []
    ctrls = []
    cdefs = anims.get("__controllers__") or {}
    for e in animate:
        if isinstance(e, str):
            name, cond = e, None
        elif isinstance(e, dict) and len(e) == 1:
            name, cond = next(iter(e.items()))
        else:
            continue
        aid = amap.get(name)
        if isinstance(aid, str) and aid in cdefs:
            co = _ctrl_out(cdefs[aid], amap, anims, used)
            if any(st["a"] for st in co["st"]):
                co["w"] = cond if isinstance(cond, (str, int, float)) else None
                ctrls.append(co)
            continue
        a = anims.get(aid) if isinstance(aid, str) else None
        if not a:
            continue
        used[name] = a
        order.append([name, cond if isinstance(cond, (str, int, float)) else None])
    if not order and not ctrls:
        return None
    bones = [b for b in g.get("bones", []) if isinstance(b, dict) and b.get("name")]
    idx = {b["name"]: i for i, b in enumerate(bones)}
    out_bones = []
    for i, b in enumerate(bones):
        piv = _num3(b.get("pivot"))
        model = None
        if not b.get("neverRender") and b.get("cubes"):
            els = geo_to_elements(g, lambda mi, f: "0", only_bone=b["name"], ent_s=s)
            if els:
                bp = f"{path}/bone_{i}"
                z.add_json(f"assets/karo/models/{bp}.json", {
                    "textures": {"0": tex, "particle": tex},
                    "elements": els,
                    "display": {"fixed": {"scale": [round(k, 4)] * 3}},
                })
                item_model_def(z, f"karo:{bp}", f"karo:{bp}")
                model = f"karo:{bp}"
        out_bones.append({
            "n": b["name"].lower(),
            "p": idx.get(b.get("parent"), -1),
            "pv": [-piv[0], piv[1], piv[2]],
            "r": _num3(b.get("rotation")),
            "m": model,
        })
    if not any(b["m"] for b in out_bones):
        return None
    an = {}
    for name, a in used.items():
        bs = {}
        for bn, bv in (a.get("bones") or {}).items():
            if isinstance(bv, dict):
                bs[bn.lower()] = {ch: bv[ch] for ch in ("rotation", "position", "scale") if ch in bv}
        an[name] = {"loop": a.get("loop", False), "len": a.get("animation_length"), "bones": bs}
    return {
        "s": s, "k": k, "bones": out_bones, "anims": an, "animate": order, "ctrl": ctrls,
        "pre": sc.get("pre_animation") or [], "init": sc.get("initialize") or [],
    }


def java_pools(blocks_tsv, block_info_tsv):
    """使っていない Java の状態の置き場（統合版のどの状態からも当たらない状態。data.rs の選び方と同じ）"""
    import gzip

    lines = [l.rstrip("\n").split("\t") for l in gzip.open(blocks_tsv, "rt", encoding="utf-8")]
    info = [l.split("\t") for l in open(block_info_tsv, encoding="utf-8").read().splitlines()]
    free = {}
    for f in info:
        mn, mx, df = int(f[2]), int(f[3]), int(f[4])
        used = {df}
        dprops = lines[df][1]
        best = {}
        for i in range(mn, mx + 1):
            props = lines[i][1]
            key = (lines[i][2], lines[i][3] if len(lines[i]) > 3 else "")
            diff = sum(1 for a, b in zip(props.split(","), dprops.split(",")) if a != b)
            if key not in best or diff < best[key][1]:
                best[key] = (i, diff)
        used |= {i for i, _ in best.values()}
        free[f[1]] = ([i for i in range(mn, mx + 1) if i not in used and "waterlogged=true" not in lines[i][1] and not (f[1] == "redstone_wire" and "power=0" not in lines[i][1].split(","))], mn, mx)
    return lines, free


LEAVES = ["oak", "spruce", "birch", "jungle", "acacia", "cherry", "dark_oak", "pale_oak", "mangrove", "azalea", "flowering_azalea"]
BUTTONS = ["oak", "spruce", "birch", "jungle", "acacia", "cherry", "dark_oak", "pale_oak", "mangrove", "bamboo", "crimson", "warped", "stone", "polished_blackstone"]
_INFO_NAMES = None


def _pool_names(pat):
    import glob as _g
    p = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "data", "java", "26.3", "block_info.tsv")
    names = [l.split("\t")[1] for l in open(p, encoding="utf-8").read().splitlines() if "\t" in l]
    return [n for n in names if re.search(pat, n)]


POOLS = {
    # 形が丸ごと 1 マス・当たり判定あり（隣の面を隠す）: 音符ブロック・的・キノコのブロック
    "full": ["note_block", "target"] + _pool_names(r"^(brown_mushroom_block|red_mushroom_block|mushroom_stem)$"),
    # 当たり判定なし（作物・草など）: 押されたボタン（クライアントは押せない）・つた・リピーター（板ガラス・柵・塀・糸・レッドストーンは
    # 統合版の connection の状態で全部使われていて空きが無い）
    "nocoll": [f"{b}_button" for b in BUTTONS] + ["vine", "repeater"],
    # 1 マスより小さい・当たり判定あり（隣の面を隠さない）: スカルクセンサー → 葉 → トラップドア → フェンスゲート → ドア（下半分だけでも描ける）。
    # クライアントが隣の変化で状態を変えるもの（ドア・ゲート・つた）は、サーバーが隣の独自ブロックを送り直す（play.rs・rpack::with_neighbours）
    "partial": ["calibrated_sculk_sensor", "sculk_sensor"] + _pool_names(r"_leaves$") + _pool_names(r"_trapdoor$") + _pool_names(r"_fence_gate$") + _pool_names(r"_door$"),
}


def build_blocks(bp_root, res, imgs, z, java_zip, blocks_tsv, block_info_tsv, packs, report_dir=None):
    geos = load_geos(packs)
    lines, free = java_pools(blocks_tsv, block_info_tsv)
    # 当たり判定の形ごとの置き場（shape_pools.py）。Java のクライアントは借りた状態の形で当たる・立つ
    pools = shape_pools.pools(lines, free, [b for v in POOLS.values() for b in v])
    print("使える Java の状態（形ごと）: " + "・".join(f"{k} {len(v)}" for k, v in pools.items()))
    models = {}  # 見た目の鍵 → モデルの名前
    wants = []  # (分類, 優先, 統合版の鍵, モデル, y 回転)
    nmodel = [0]

    tex_miss = {}
    cube_rows = []  # (ブロック, geometry, 統合版の箱, Java の elements)
    gstats = {}

    def java_rot(r):
        """統合版の回転（右手系）に一致する Java の blockstate の (x, y)。Java は R = Ry(-y)·Rx(-x)"""
        for jx in (0, 90, 180, 270):
            for jy in (0, 90, 180, 270):
                q = _mm(_rot(1, -jy), _rot(0, -jx))
                if all(abs(q[i][j] - r[i][j]) < 1e-4 for i in range(3) for j in range(3)):
                    return jx, jy
        return None

    def model_for(ident, comps):
        """→ (モデル, blockstate の x, y)"""
        geo = comps.get("minecraft:geometry")
        gid = geo if isinstance(geo, str) else (geo or {}).get("identifier")
        mi = comps.get("minecraft:material_instances") or {}
        xf = block_xform(comps.get("minecraft:transformation"))
        texs = {}
        for k, v in mi.items():
            t = v.get("texture") if isinstance(v, dict) else None
            if t:
                tp = res.tex_path(res.terrain_tex, t)
                p = imgs.add(tp)
                if p is None and tp:
                    p = vanilla_tex(tp, jar_names(java_zip))  # 統合版のバニラの絵（textures/blocks/calcite）→ Java の絵
                if p is None:
                    tex_miss.setdefault(t, ident)
                    p = "minecraft:block/stone"
                texs[k] = p
        full = gid in (None, "minecraft:geometry.full_block")
        jr = (0, 0)
        if full and xf:
            simple = xf["s"] == [1.0, 1.0, 1.0] and not any(xf["t"])
            jr = java_rot(xf["r"]) if simple else None
            if jr is not None:
                xf = None
        key = json.dumps([gid, texs, xf and [xf["rot"], xf["s"], xf["t"], xf["rp"], xf["sp"]]], sort_keys=True)
        if key in models:
            return models[key] + tuple(jr or (0, 0))
        nm = f"block/{san(ident)}_{nmodel[0]}"
        nmodel[0] += 1
        default = texs.get("*") or next(iter(texs.values()), "minecraft:block/stone")
        g = geos.get(gid)
        if full and xf:
            # 90 度刻みでない回し方の丸ごとのブロック: 16 の箱を 1 つ作って焼き込む
            g = {"description": {"texture_width": 16, "texture_height": 16}, "bones": [{"name": "b", "pivot": [0, 0, 0], "cubes": [{"origin": [-8, 0, -8], "size": [16, 16, 16], "uv": {f: {"uv": [0, 0], "uv_size": [16, 16], "material_instance": f} for f in FACES}}]}]}
        if full and not xf:
            t = {f: texs.get(f, texs.get({"up": "up", "down": "down"}.get(f, "side"), default)) for f in FACES}
            t["particle"] = texs.get("*", t["north"])
            m = {"parent": "minecraft:block/cube", "textures": t}
        elif g is not None:
            vars_ = {}

            def ft(mname, face):
                tk = texs.get(mname) or texs.get(face) or texs.get({"up": "up", "down": "down"}.get(face, "side")) or default
                if tk not in vars_.values():
                    vars_[f"t{len(vars_)}"] = tk
                return [k for k, v in vars_.items() if v == tk][0]

            els = geo_to_elements(g, ft, xf, gstats)
            if gid in geos:
                cube_rows.append((ident, gid, geo_cube_count(geos[gid]), len(els)))
            vars_["particle"] = default
            # parent block/block: 手に持ったとき・持ち物の欄の見え方（display）
            m = {"parent": "minecraft:block/block", "textures": vars_, "elements": els} if els else {"parent": "minecraft:block/cube_all", "textures": {"all": default}}
            m["ambientocclusion"] = False
        else:
            tex_miss.setdefault("geometry:" + str(gid), ident)
            m = {"parent": "minecraft:block/cube_all", "textures": {"all": default}}
        z.add_json(f"assets/karo/models/{nm}.json", m)
        models[key] = (f"karo:{nm}",)
        return models[key] + tuple(jr or (0, 0))

    nblock = 0
    for f in bp_files(bp_root, "blocks"):
        try:
            j = read_json(f)
        except Exception:
            continue
        b = j.get("minecraft:block")
        if not isinstance(b, dict):
            continue
        d = b.get("description", {})
        ident = d.get("identifier")
        if not ident:
            continue
        nblock += 1
        base = b.get("components", {}) or {}
        for st in state_combos(block_states(d)):
            comps = dict(base)
            for perm in b.get("permutations", []) or []:
                if eval_cond(perm.get("condition"), st):
                    comps.update(perm.get("components", {}) or {})
            geo = comps.get("minecraft:geometry")
            gid = geo if isinstance(geo, str) else (geo or {}).get("identifier")
            cls = shape_pools.want(comps.get("minecraft:collision_box", True), gid in (None, "minecraft:geometry.full_block"), comps.get("minecraft:transformation"))
            prio = 1 if ident.startswith("mc:placed") else 0
            wants.append((cls, prio, ident, st, comps))
    # 割り当て（作物・道具の物が先・置いた料理は残りへ）。同じ見た目は同じ状態を使い回す
    wants.sort(key=lambda w: (w[1], w[2]))
    assign = {}  # (分類, モデル, y) → java の状態
    out = {}
    fallback = {}
    short = {}
    shape_tab = collections.Counter()  # (統合版の形, 借りた先の形) → 数
    # 置き場が尽きたときの代わりの見た目は、形の合う置き場から先に 1 つずつ取っておく（当たり無しは当たり無し・箱は高さ 8・丸ごとは丸ごと）
    for g, c in (("nocoll", "none"), ("partial", "b8"), ("full", "occ")):
        if pools[c]:
            fallback[g] = pools[c].pop()
    first_model = {}
    for cls, prio, ident, st, comps in wants:
        model, jx, jy = model_for(ident, comps)
        first_model.setdefault(ident, model)
        k = (cls, model, jx, jy)
        if k not in assign:
            # 形の近い順に置き場を見る（shape_pools.order）
            pool = next((pools[c] for c in shape_pools.order(cls) if pools[c]), None)
            if pool:
                got = pool.pop(0)
                assign[k] = got
                shape_tab[(cls[0], shape_pools.cls_of(pools, got))] += 1
            else:
                short[cls[0]] = short.get(cls[0], 0) + 1
                # 置き場が尽きた: 形ごとに 1 つの「代わりの見た目」（皿・草・石）。当たりの形はいちばん近い置き場の物
                g = shape_pools.generic_of(cls)
                if g not in fallback:
                    fb = next((pools[c] for c in shape_pools.order(cls) + ["occ", "nfull", "b8", "none"] if pools[c]), None)
                    fallback[g] = fb.pop(0) if fb else None
                assign[k] = fallback[g]
        if assign[k] is None:
            continue
        jb, js = assign[k]
        out[bedrock_state_key(ident, st)] = js
    # 代わりの見た目のモデル
    generic = {
        "partial": {"parent": "minecraft:block/block", "textures": {"t": "minecraft:block/white_concrete", "f": "minecraft:block/orange_terracotta", "particle": "minecraft:block/white_concrete"}, "elements": [
            {"from": [2, 0, 2], "to": [14, 1, 14], "faces": {f: {"texture": "#t"} for f in FACES}},
            {"from": [4, 1, 4], "to": [12, 4, 12], "faces": {f: {"texture": "#f"} for f in FACES}}]},
        "nocoll": {"parent": "minecraft:block/cross", "textures": {"cross": "minecraft:block/short_grass"}},
        "full": {"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/stone"}},
    }
    used_models = {}
    for (cls, model, jx, jy), v in assign.items():
        if v is None:
            continue
        g = shape_pools.generic_of(cls)
        if v in fallback.values() and fallback.get(g) == v:
            z.add_json(f"assets/karo/models/block/generic_{g}.json", generic[g])
            used_models[v] = ("karo:block/generic_" + g, 0, 0)
        else:
            used_models[v] = (model, jx, jy)
    # blockstates: 置き場にしたブロックは全部の状態を書く（バニラの見た目もそのまま残す）
    jz = zipfile.ZipFile(java_zip)
    touched = sorted({b for b, _ in used_models})
    for jb in touched:
        van = json.loads(jz.read(f"assets/minecraft/blockstates/{jb}.json"))
        _, mn, mx = free[jb]
        variants = {}
        for i in range(mn, mx + 1):
            props = lines[i][1]
            if (jb, i) in used_models:
                m, jx, jy = used_models[(jb, i)]
                v = {"model": m}
                if jx:
                    v["x"] = jx
                if jy:
                    v["y"] = jy
            else:
                pv = dict(x.split("=", 1) for x in props.split(",") if "=" in x)
                v = None
                for vk, vv in van.get("variants", {}).items():
                    cond = dict(x.split("=", 1) for x in vk.split(",") if "=" in x)
                    if all(pv.get(a) == b for a, b in cond.items()):
                        v = vv
                        break
                if v is None:
                    continue
            variants[props] = v
        z.add_json(f"assets/minecraft/blockstates/{jb}.json", {"variants": variants})
    print("形の表（統合版の当たり → 借りた Java の形: 数）: " + "・".join(f"{a}→{b} {n}" for (a, b), n in sorted(shape_tab.items(), key=lambda x: -x[1])))
    if report_dir:
        with open(os.path.join(report_dir, "block-shapes.tsv"), "w", encoding="utf-8") as f:
            f.write("bedrock_shape\tjava_shape\tmodels\n")
            for (a, b), n in sorted(shape_tab.items(), key=lambda x: -x[1]):
                f.write(f"{a}\t{b}\t{n}\n")
    print(f"独自ブロック: {nblock} 種・状態 {len(wants)}・モデル {len(models)}・Java の状態 {len(used_models)} を使用・置き場が足りず代わりの見た目 {sum(short.values())}（{short}）")
    # 箱の数の表（統合版の geometry の箱 → Java の elements）
    bad = [r for r in cube_rows if r[2] != r[3]]
    print(f"geometry の箱: {len(cube_rows)} モデル・統合版 {sum(r[2] for r in cube_rows)} 箱 → Java {sum(r[3] for r in cube_rows)} elements・合わない {len(bad)}・範囲外で切った {gstats.get('clipped', 0)}・面なし {gstats.get('no_face', 0)}")
    for r in bad[:10]:
        print("  合わない:", r)
    if report_dir:
        with open(os.path.join(report_dir, "block-cubes.tsv"), "w", encoding="utf-8") as f:
            f.write("block\tgeometry\tbedrock_cubes\tjava_elements\n")
            for r in cube_rows:
                f.write("\t".join(map(str, r)) + "\n")
    print(f"ブロックの絵が引けない: {len(tex_miss)}" + ("（例 " + ", ".join(f"{k}←{v}" for k, v in list(tex_miss.items())[:5]) + "）" if tex_miss else ""))
    # ブロックのアイテム（持ち物・落ちた物）: 既定の状態のモデルを item model に
    bitems = {}
    for ident, model in first_model.items():
        im = f"karo:item/block/{san(ident)}"
        item_model_def(z, im, model)
        key = f"tile.{ident}.name"
        bitems[ident] = {"base": "minecraft:paper", "model": im, "name": key, "fallback": ident.split(":")[-1], "stack": 64, "durability": None}
    return out, bitems


# ---------------- 音 ----------------


def build_sounds(packs, z):
    defs = {}
    for p in reversed(packs):
        f = os.path.join(p, "sounds", "sound_definitions.json")
        if os.path.isfile(f):
            try:
                j = read_json(f)
            except Exception as e:
                print(f"{f}: {e}", file=sys.stderr)
                continue
            defs.update(j.get("sound_definitions", j) if isinstance(j, dict) else {})
    res = Res(packs)
    out, js, files = {}, {}, set()
    for name, d in sorted(defs.items()):
        if not isinstance(d, dict):
            continue
        ev = san(name)
        lst = []
        for snd in d.get("sounds", []) or []:
            if isinstance(snd, str):
                snd = {"name": snd}
            if not isinstance(snd, dict) or "name" not in snd:
                continue
            f = res.file(snd["name"], exts=(".ogg",))
            if not f:
                continue
            path = san(os.path.splitext(snd["name"])[0][len("sounds/"):] if snd["name"].startswith("sounds/") else os.path.splitext(snd["name"])[0])
            if path not in files:
                with open(f, "rb") as fh:
                    z.add(f"assets/karo/sounds/{path}.ogg", fh.read())
                files.add(path)
            e = {"name": f"karo:{path}"}
            for k in ("volume", "pitch", "stream", "weight"):
                if k in snd and isinstance(snd[k], (int, float, bool)):
                    e[k] = snd[k]
            lst.append(e)
        if lst:
            js[ev] = {"sounds": lst}
            out[name] = f"karo:{ev}"
    z.add_json("assets/karo/sounds.json", js)
    print(f"音: {len(out)} 種・ファイル {len(files)}")
    return out


# ---------------- パーティクルの絵 ----------------


def build_particles(packs, res, imgs, z):
    """統合版のパーティクル → item model karo:particle/<名前空間>/<名前>（最初の 1 コマを平らな絵に）"""
    from PIL import Image

    out = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "particles")):
            for fn in sorted(fs):
                if not fn.endswith(".json"):
                    continue
                try:
                    j = read_json(os.path.join(root, fn))
                except Exception:
                    continue
                pe = j.get("particle_effect", {}) if isinstance(j, dict) else {}
                ident = pe.get("description", {}).get("identifier")
                tex = pe.get("description", {}).get("basic_render_parameters", {}).get("texture")
                if not ident or not tex:
                    continue
                f = res.file(tex)
                if not f:
                    continue
                try:
                    im = Image.open(f).convert("RGBA")
                except Exception:
                    continue
                comps = pe.get("components", {}) or {}
                bb = comps.get("minecraft:particle_appearance_billboard", {}) or {}
                uv = bb.get("uv", {}) if isinstance(bb, dict) else {}
                tw, th = uv.get("texture_width", im.width) or im.width, uv.get("texture_height", im.height) or im.height
                fb = uv.get("flipbook")
                u0, s0 = (fb.get("base_UV"), fb.get("size_UV")) if isinstance(fb, dict) else (uv.get("uv"), uv.get("uv_size"))
                crop = im
                if isinstance(u0, list) and isinstance(s0, list) and all(isinstance(x, (int, float)) for x in u0 + s0) and s0[0] and s0[1]:
                    kx, ky = im.width / tw, im.height / th
                    box = (int(u0[0] * kx), int(u0[1] * ky), int((u0[0] + s0[0]) * kx), int((u0[1] + s0[1]) * ky))
                    if box[2] > box[0] and box[3] > box[1]:
                        crop = im.crop(box)
                name = san(ident)
                buf = io.BytesIO()
                crop.save(buf, "PNG")
                z.add(f"assets/karo/textures/kparticle/{name}.png", buf.getvalue())
                flat_model(z, f"particle/{name}", f"karo:kparticle/{name}")
                item_model_def(z, f"karo:particle/{name}", f"karo:particle/{name}")
                out[ident] = f"karo:particle/{name}"
    print(f"パーティクルの絵: {len(out)}")
    return out


# ---------------- フォームのボタンの絵 ----------------


def build_images(packs, imgs, z):
    """フォームのボタンの image（textures/...）→ item model karo:img/<path>。textures/ の下の絵ほぼ全部（entity・models は除く）"""
    out = {}
    seen = set()
    for p in packs:
        t = os.path.join(p, "textures")
        for root, _, fs in os.walk(t):
            rel_root = os.path.relpath(root, p).replace("\\", "/")
            top = rel_root.split("/")[1] if "/" in rel_root else ""
            if top in ("entity", "models", "armor", "food3d"):
                continue
            for fn in sorted(fs):
                b, e = os.path.splitext(fn)
                if e.lower() not in (".png", ".tga", ".jpg", ".jpeg"):
                    continue
                rel = f"{rel_root}/{b}"
                if rel in seen:
                    continue
                seen.add(rel)
                tex = imgs.add(rel)
                if not tex:
                    continue
                path = "img/" + tex.split(":", 1)[1][2:]
                flat_model(z, path, tex)
                item_model_def(z, f"karo:{path}", f"karo:{path}")
                out[rel] = f"karo:{path}"
    print(f"ボタンの絵: {len(out)}")
    return out


# ---------------- フォームのボタンの絵（Earth のスクリプトが送る 3 通り） ----------------

# 統合版のバニラの絵の名前 → Java の絵（名前が違うもの。jar に同じ名前があればそちらが先）
VANILLA_TEX_RENAME = {
    "items/bucket_water": "item/water_bucket", "items/bucket_lava": "item/lava_bucket", "items/bucket_milk": "item/milk_bucket",
    "items/bucket_empty": "item/bucket", "items/door_wood": "item/oak_door", "items/apple_golden": "item/golden_apple",
    "items/potion_bottle_drinkable": "item/potion", "items/potion_bottle_splash": "item/splash_potion",
    "items/potion_bottle_lingering": "item/lingering_potion", "items/potion_bottle_empty": "item/glass_bottle",
    "entity/shield": "item/shield", "ui/icon_trash": "item/barrier", "items/book_normal": "item/book",
}


_JAR_NAMES = {}


def jar_names(java_zip):
    if java_zip not in _JAR_NAMES:
        _JAR_NAMES[java_zip] = set(zipfile.ZipFile(java_zip).namelist()) if java_zip else set()
    return _JAR_NAMES[java_zip]


def vanilla_tex(p, jnames):
    """統合版のバニラの絵のパス（textures/items/apple・textures/blocks/planks_oak）→ Java の絵（minecraft:item/apple）。無ければ None"""
    p = p.removesuffix(".png").removesuffix(".tga")
    if not p.startswith("textures/"):
        return None
    rest = p[len("textures/"):]
    cand = []
    if rest in VANILLA_TEX_RENAME:
        cand.append(VANILLA_TEX_RENAME[rest])
    top, _, name = rest.partition("/")
    if top == "items":
        cand.append("item/" + name)
        cand.append("block/" + name)
    elif top == "blocks":
        cand.append("block/" + name)
        for suf in ("_normal", "_side", "_front"):
            if name.endswith(suf):
                cand.append("block/" + name[: -len(suf)])
        parts = name.split("_")
        if len(parts) >= 2:
            cand.append("block/" + "_".join(parts[1:] + parts[:1]))  # planks_oak → oak_planks, log_oak → oak_log
            if parts[-1] == "top" and len(parts) >= 3:
                cand.append("block/" + "_".join(parts[1:-1] + parts[:1]) + "_top")  # log_oak_top → oak_log_top
        cand.append("item/" + name)
    for c in cand:
        if f"assets/minecraft/textures/{c}.png" in jnames:
            return "minecraft:" + c
    return None


# Java に物の無い統合版の物（教育版・中身の無いブロック）
NO_JAVA_ITEM = {"minecraft:air", "minecraft:client_request_placeholder_block", "minecraft:info_update", "minecraft:info_update2", "minecraft:reserved6",
                "minecraft:chemical_heat", "minecraft:chemistry_table", "minecraft:camera", "minecraft:compound", "minecraft:ice_bomb", "minecraft:bleach",
                "minecraft:rapid_fertilizer", "minecraft:balloon", "minecraft:medicine", "minecraft:sparkler", "minecraft:glow_stick"}

# 統合版の絵のパス・物の名前 → Java の物（item model。名前が違うもの・ブロックだけのもの・古い名前）
ICON_ALIAS = {
    "textures/blocks/flower_dandelion": "dandelion", "textures/blocks/flower_houstonia": "azure_bluet", "textures/blocks/flower_tulip_red": "red_tulip",
    "textures/blocks/glass_white": "white_stained_glass", "textures/blocks/concrete_powder_white": "white_concrete_powder",
    "textures/blocks/hardened_clay_stained_black": "black_terracotta", "textures/blocks/coral_blue_dead": "dead_tube_coral_block",
    "textures/blocks/coral_fan_blue": "tube_coral_fan", "textures/blocks/coral_fan_blue_dead": "dead_tube_coral_fan",
    "textures/blocks/double_plant_sunflower_bottom": "sunflower", "textures/blocks/bamboo_sapling": "bamboo",
    "textures/blocks/border": "barrier", "textures/blocks/build_allow": "barrier", "textures/blocks/build_deny": "barrier",
    "textures/blocks/grass_side_carried": "grass_block", "textures/blocks/shulker_top_undyed": "shulker_box",
    "textures/blocks/stonebrick": "stone_bricks", "textures/blocks/tallgrass": "short_grass",
    "textures/items/banner_pattern": "flower_banner_pattern", "textures/items/chain": "iron_chain", "textures/items/egg_zombie": "zombie_spawn_egg",
    "textures/items/lodestonecompass_item": "compass", "textures/items/wood_sword": "wooden_sword",
    "textures/ui/FriendsIcon": "player_head", "textures/ui/book_edit_default": "writable_book", "textures/ui/download_backup": "chest",
    "textures/ui/icon_recipe_item": "crafting_table", "textures/ui/inventory_icon": "chest", "textures/ui/trash": "barrier",
    "minecraft:wool": "white_wool", "minecraft:carpet": "white_carpet", "minecraft:log": "oak_log", "minecraft:log2": "acacia_log",
    "minecraft:fence": "oak_fence", "minecraft:coral": "tube_coral", "minecraft:coral_block": "tube_coral_block", "minecraft:coral_fan": "tube_coral_fan",
    "minecraft:coral_fan_dead": "dead_tube_coral_fan", "minecraft:coral_fan_hang": "tube_coral_fan", "minecraft:coral_fan_hang2": "tube_coral_fan",
    "minecraft:coral_fan_hang3": "tube_coral_fan", "minecraft:boat": "oak_boat", "minecraft:chest_boat": "oak_chest_boat", "minecraft:dye": "ink_sac",
    "minecraft:banner_pattern": "flower_banner_pattern", "minecraft:spawn_egg": "pig_spawn_egg", "minecraft:stained_hardened_clay": "white_terracotta",
    "minecraft:stained_glass_pane": "white_stained_glass_pane", "minecraft:stained_glass": "white_stained_glass", "minecraft:concrete_powder": "white_concrete_powder",
    "minecraft:skull": "skeleton_skull", "minecraft:monster_egg": "infested_stone", "minecraft:stonebrick": "stone_bricks", "minecraft:double_plant": "sunflower",
    "minecraft:yellow_flower": "dandelion", "minecraft:red_flower": "poppy", "minecraft:tallgrass": "short_grass", "minecraft:grass": "grass_block",
    "minecraft:water": "water_bucket", "minecraft:flowing_water": "water_bucket", "minecraft:lava": "lava_bucket", "minecraft:flowing_lava": "lava_bucket",
    "minecraft:bubble_column": "water_bucket", "minecraft:powder_snow": "powder_snow_bucket", "minecraft:fire": "flint_and_steel", "minecraft:soul_fire": "flint_and_steel",
    "minecraft:portal": "obsidian", "minecraft:end_portal": "end_portal_frame", "minecraft:end_gateway": "end_portal_frame", "minecraft:redstone_wire": "redstone",
    "minecraft:trip_wire": "string", "minecraft:piston_arm_collision": "piston", "minecraft:sticky_piston_arm_collision": "sticky_piston",
    "minecraft:hard_glass": "glass", "minecraft:hard_glass_pane": "glass_pane", "minecraft:hard_stained_glass": "white_stained_glass",
    "minecraft:hard_stained_glass_pane": "white_stained_glass_pane", "minecraft:glowingobsidian": "crying_obsidian", "minecraft:lodestone_compass": "compass",
    "minecraft:chain": "iron_chain", "minecraft:reeds": "sugar_cane", "minecraft:carrots": "carrot", "minecraft:potatoes": "potato", "minecraft:cocoa": "cocoa_beans",
    "minecraft:pumpkin_stem": "pumpkin_seeds", "minecraft:melon_stem": "melon_seeds", "minecraft:sweet_berry_bush": "sweet_berries",
    "minecraft:cave_vines": "glow_berries", "minecraft:cave_vines_head_with_berries": "glow_berries", "minecraft:cave_vines_body_with_berries": "glow_berries",
    "minecraft:pitcher_crop": "pitcher_pod", "minecraft:torchflower_crop": "torchflower_seeds", "minecraft:bamboo_sapling": "bamboo",
    "minecraft:standing_sign": "oak_sign", "minecraft:wall_sign": "oak_sign", "minecraft:standing_banner": "white_banner", "minecraft:wall_banner": "white_banner",
    "minecraft:wooden_slab": "oak_slab", "minecraft:double_wooden_slab": "oak_slab", "minecraft:stone_block_slab": "smooth_stone_slab",
    "minecraft:stone_block_slab2": "red_sandstone_slab", "minecraft:stone_block_slab3": "end_stone_brick_slab", "minecraft:stone_block_slab4": "mossy_stone_brick_slab",
    "minecraft:double_stone_block_slab": "smooth_stone_slab", "minecraft:double_stone_block_slab2": "red_sandstone_slab",
    "minecraft:double_stone_block_slab3": "end_stone_brick_slab", "minecraft:double_stone_block_slab4": "mossy_stone_brick_slab",
    "minecraft:unlit_redstone_torch": "redstone_torch", "minecraft:daylight_detector_inverted": "daylight_detector", "minecraft:invisible_bedrock": "barrier",
    "minecraft:border_block": "barrier", "minecraft:allow": "barrier", "minecraft:deny": "barrier", "minecraft:underwater_torch": "torch",
    "minecraft:colored_torch_rg": "torch", "minecraft:colored_torch_bp": "torch", "minecraft:moving_block": "piston", "minecraft:netherreactor": "iron_block",
    "minecraft:shulker_box": "shulker_box", "minecraft:npc_spawn_egg": "villager_spawn_egg", "minecraft:agent_spawn_egg": "armor_stand",
}


def icon_java_item(name, jnames):
    """統合版の物・ブロックの名前 → Java の物の item model（minecraft:xxx）。名前の決まりで直す"""
    def ok(n):
        return f"minecraft:{n}" if f"assets/minecraft/items/{n}.json" in jnames else None

    if name in ICON_ALIAS:
        return ok(ICON_ALIAS[name])
    if not name.startswith("minecraft:"):
        return None
    n = name.split(":", 1)[1].replace("darkoak", "dark_oak")
    cands = [n]
    for pre in ("lit_", "unlit_", "powered_", "unpowered_"):
        if n.startswith(pre):
            cands.append(n[len(pre):])
    if n.endswith("_candle_cake") or n == "candle_cake":
        cands.append("cake")
    for a, b in (("_wall_sign", "_sign"), ("_standing_sign", "_sign"), ("_wall_hanging_sign", "_hanging_sign"), ("_wall_banner", "_banner"), ("_wall_torch", "_torch"), ("_wall_fan", "_fan"), ("_wall_head", "_head"), ("_wall_skull", "_skull")):
        if n.endswith(a):
            cands.append(n[: -len(a)] + b)
    if "double_" in n:
        cands.append(n.replace("double_", ""))
        cands.append(n.replace("_double_slab", "_slab"))
    for c in cands:
        if ok(c):
            return ok(c)
    return None


def build_icons(addon_src, java_zip, items_tsv, z, mapping):
    """Earth のフォームのボタンの絵 → item model。chest-form は絵を 3 通りで送る:
    ① 数値（typeIdToID の番号 × 65536 ＋ 光り 32768） ② 統合版の絵のパス（textures/items/apple など） ③ typeId（mc:xxx）。
    ① → icon_ids、② → icon_paths（images に無いもの）。③ はサーバーが items とバニラの表で引く。
    パス → 統合版の物は Earth の config/textures.ts（itemIdToPath）の逆引き、統合版の物 → Java の物は data/java/26.3/items.tsv"""
    jz = zipfile.ZipFile(java_zip)
    jnames = set(jz.namelist())
    bed2java = {}
    for line in open(items_tsv, encoding="utf-8"):
        f = line.rstrip("\n").split("\t")
        if len(f) >= 4 and f[3] == "0":
            bed2java.setdefault(f[2], "minecraft:" + f[1])
    for line in open(items_tsv, encoding="utf-8"):
        f = line.rstrip("\n").split("\t")
        if len(f) >= 3:
            bed2java.setdefault(f[2], "minecraft:" + f[1])
    items = mapping.get("items", {})
    images = mapping.get("images", {})
    gui_icons = (mapping.get("gui") or {}).get("icons", {})

    def of_type(tid):
        it = items.get(tid)
        if it and it.get("model"):
            return it["model"]
        if tid in bed2java and tid != "minecraft:air":
            return bed2java[tid]
        return icon_java_item(tid, jnames)

    src_files = []
    for root, dirs, fs in os.walk(addon_src):
        dirs[:] = [d for d in dirs if d != "node_modules"]
        for f in fs:
            if f.endswith((".ts", ".js")):
                src_files.append(os.path.join(root, f))
    path2id, id_nums, literals = {}, {}, set()
    for fp in src_files:
        t = open(fp, encoding="utf-8", errors="ignore").read()
        if fp.endswith("textures.ts"):
            for k, v in re.findall(r"""['"]([a-z0-9_]+:[A-Za-z0-9_.\-]+)['"]\s*:\s*['"](textures/[^'"]+)['"]""", t):
                path2id.setdefault(v.removesuffix(".png").lstrip("/"), k)
        if fp.endswith("type-ids.ts"):
            for k, v in re.findall(r"""\[\s*['"]([a-z0-9_]+:[A-Za-z0-9_.\-]+)['"]\s*,\s*(-?\d+)\s*\]""", t):
                id_nums[v] = k
        for p in re.findall(r"""['"`/](textures/[A-Za-z0-9_/\-.]+[A-Za-z0-9_])['"`]""", t):
            literals.add(p.removesuffix(".png"))

    icon_paths = {}
    miss = []
    made = 0
    all_paths = set(path2id) | literals
    for p in sorted(all_paths):
        if p in images:
            continue
        m = None
        tid = path2id.get(p)
        if tid:
            m = of_type(tid)
        if m is None and p in ICON_ALIAS:
            m = icon_java_item(p, jnames)
        if m is None and p.startswith("textures/items/light_block_"):
            m = icon_java_item("minecraft:light", jnames) or ("minecraft:light" if "assets/minecraft/items/light.json" in jnames else None)
        if m is None and p == "textures/ui/color_plus":
            m = gui_icons.get("plus")
        if m is None and p == "textures/ui/minus":
            m = gui_icons.get("minus")
        if m is None and p.startswith("textures/items/") and "textures/items/xmas_" + p.split("/")[-1] in images:
            m = images["textures/items/xmas_" + p.split("/")[-1]]  # 名前を変えた独自アイテムの絵（santa_doll_item → xmas_santa_doll_item）
        if m is None and p == "textures/ui/arrow_right":
            m = gui_icons.get("next")
        if m is None and p == "textures/ui/arrow_left":
            m = gui_icons.get("prev")
        if m is None:
            vt = vanilla_tex(p, jnames)
            if vt:
                mp = "icon/" + san(p[len("textures/"):])
                if vt.startswith("minecraft:item/"):
                    m = vt.replace("item/", "", 1) if f"assets/minecraft/items/{vt.split('/', 1)[1]}.json" in jnames else None
                if m is None:
                    flat_model(z, mp, vt)
                    item_model_def(z, f"karo:{mp}", f"karo:{mp}")
                    m = f"karo:{mp}"
                    made += 1
        if m is None:
            if p.endswith("/"):
                continue  # 後ろに名前を足して使う前置き（cards/ など）
            miss.append(p)
            continue
        icon_paths[p] = m
    icon_ids = {}
    nmiss = []
    nobj = []
    for num, tid in id_nums.items():
        m = of_type(tid)
        if m is None:
            vt = path2id and next((images.get(pp) or icon_paths.get(pp) for pp, ii in path2id.items() if ii == tid and (images.get(pp) or icon_paths.get(pp))), None)
            m = vt
        if m is None and (tid.startswith("minecraft:element_") or tid in NO_JAVA_ITEM):
            # Java に物の無いもの（教育版の元素・中身の無いブロック）: バリア（代わりと分けて数える）
            m = "minecraft:barrier"
            nobj.append(tid)
        if m is None:
            nmiss.append(tid)
            continue
        icon_ids[num] = m
    print(f"フォームの絵: パス {len(all_paths)}（RP の絵 {sum(1 for p in all_paths if p in images)}・バニラ/物へ {len(icon_paths)}・絵を足した {made}・引けない {len(miss)}）・番号 {len(id_nums)}（Java に物が無くバリア {len(nobj)}・引けない {len(nmiss)}）")
    if miss:
        print("  引けないパス:", ", ".join(miss))
    if nmiss:
        print("  引けない番号:", ", ".join(nmiss))
    return icon_paths, icon_ids


# ---------------- フォームの画面（チェスト＋フォントの絵） ----------------
# Java のチェスト（generic_9x6）の上に、題名の文字として背景・ボタンの帯・各行の文字を描く（gui.rs が題名を組み立てる）。
# 位置はチェストの左上（leftPos, topPos）からの GUI の画素。題名の原点は (8, 6)。
# ビットマップの字の上端 = 6 + 7 - ascent → ascent = 13 - 上端。
# 画面は generic_9x5（ふつうの入れ物が使わない大きさ。シェーダで「インベントリ」の見出しを消せるように）: 画像 176×204
GUI_ROWS = [18, 36, 54, 72, 90, 121, 139, 157, 179]  # 行（スロットの上端・ChestMenu の 5 段）。5〜8 行目は持ち物の所（空の物で隠す）
GUI_IMAGE_H = 204
GUI_INV_LABEL_Y = GUI_IMAGE_H - 94  # 持ち物の見出し（AbstractContainerScreen.inventoryLabelY）
GUI_BG = (-6, -4, 188, GUI_IMAGE_H + 8)  # 背景の x・y・幅・高さ
GUI_BAR = (7, 164, 18)  # 帯の x・幅・高さ（行の上端 -1 から）
GUI_TEXT_DY = 4  # 行の文字の上端（行の上端から）

# かろEarth の RP の画面（ui/forms/purpose_form_base・rpg_shop_base・chest_server_form）: 印 → 絵と色
def _c(r, g, b):
    return "#%02x%02x%02x" % (round(r * 255), round(g * 255), round(b * 255))


THEMES = {
    # 名前: (題名の印, 背景の絵, 題名の色, 文字の色, 縁の色, ボタンの色)
    "classic": (None, None, "#404041", "#404041", "#373737", "#c6c6c6"),
    "jobs": ("§u§i§j§o§b§s", "textures/ui/forms/jobs/notice_board", _c(.18, .09, .02), _c(.23, .13, .035), _c(.38, .20, .055), _c(.69, .47, .19)),
    "country": ("§u§i§c§o§u§n§t§r§y", "textures/ui/forms/country/charter", _c(.18, .09, .02), _c(.23, .13, .035), _c(.18, .30, .15), _c(.36, .48, .24)),
    "plot": ("§u§i§p§l§o§t", "textures/ui/forms/plot/survey_map", _c(.18, .09, .02), _c(.23, .13, .035), _c(.37, .24, .10), _c(.62, .48, .27)),
    "commerce": ("§u§i§c§o§m§m§e§r§c§e", "textures/ui/forms/commerce/merchant_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.10, .34, .18), _c(.28, .58, .28)),
    "social": ("§u§i§s§o§c§i§a§l", "textures/ui/forms/social/correspondence", _c(.18, .09, .02), _c(.23, .13, .035), _c(.45, .15, .13), _c(.71, .40, .31)),
    "crafting": ("§u§i§c§r§a§f§t§i§n§g", "textures/ui/forms/crafting/workshop_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.30, .29, .25), _c(.60, .47, .28)),
    "music": ("§u§i§m§u§s§i§c", "textures/ui/forms/music/jukebox_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.39, .12, .42), _c(.57, .28, .55)),
    "storage": ("§u§i§s§t§o§r§a§g§e", "textures/ui/forms/storage/storage_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.12, .34, .39), _c(.30, .55, .57)),
    "security": ("§u§i§s§e§c§u§r§i§t§y", "textures/ui/forms/security/redstone_ledger", _c(.24, .05, .04), _c(.23, .13, .035), _c(.47, .08, .06), _c(.62, .22, .14)),
    "network": ("§u§i§n§e§t§w§o§r§k", "textures/ui/forms/network/ender_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.30, .12, .43), _c(.18, .56, .60)),
    "vote": ("§u§i§v§o§t§e", "textures/ui/forms/vote/ballot_board", _c(.18, .09, .02), _c(.23, .13, .035), _c(.10, .34, .16), _c(.36, .58, .31)),
    "enterprise": ("§e§n§t§e§r§p§r§i§s§e§r", "textures/ui/forms/enterprise/industrial_ledger", _c(.18, .09, .02), _c(.23, .13, .035), _c(.18, .38, .34), _c(.72, .38, .12)),
    "adminshop": ("§u§i§a§d§m§i§n§s§h§o§p", "textures/ui/forms/admin_shop/shop_counter_with_merchant", _c(.18, .09, .02), _c(.23, .13, .035), _c(.47, .08, .07), _c(.67, .39, .12)),
    "playermarket": ("§u§i§p§l§a§y§e§r§m§a§r§k§e§t", "textures/ui/forms/player_market/market_stall", _c(.18, .09, .02), _c(.23, .13, .035), _c(.12, .34, .13), _c(.38, .61, .24)),
    "fishbook": ("§f§i§s§h§b§o§o§k", "textures/ui/forms/fish_encyclopedia/book_panel", _c(.18, .09, .02), _c(.23, .13, .035), _c(.38, .20, .055), _c(.69, .47, .19)),
    # チェストの形（§c§h§e§s§t）: 背景はチェストそのもの（ボタンはスロットの物）
    "chest": ("§c§h§e§s§t", "textures/ui/generic_54", "#404041", "#404041", "#373737", "#c6c6c6"),
    "chest_admin": ("§a§d§m§i§n§g§r§i§d", "textures/ui/forms/admin_shop/rpg_chest_54_thin", _c(.22, .11, .04), _c(.22, .11, .04), _c(.47, .08, .07), _c(.67, .39, .12)),
    "chest_market": ("§m§a§r§k§e§t§g§r§i§d", "textures/ui/forms/player_market/market_stall", _c(.10, .26, .12), _c(.10, .26, .12), _c(.12, .34, .13), _c(.38, .61, .24)),
    "chest_backpack": ("§b§a§c§k§p§a§c§k§g§r§i§d", "textures/ui/forms/storage/storage_ledger", _c(.16, .16, .18), _c(.16, .16, .18), _c(.12, .34, .39), _c(.30, .55, .57)),
}


def _rgb(h):
    return tuple(int(h[i:i + 2], 16) for i in (1, 3, 5))


def glyph_adv(im, x0, y0, w, h, scale):
    """Java の BitmapProvider と同じ字の幅: 右から見て最初の見える列まで → (int)(0.5 + 幅 × 拡大) + 1"""
    aw = 0
    px = im.load()
    for x in range(w - 1, -1, -1):
        if any(px[x0 + x, y0 + y][3] != 0 for y in range(h)):
            aw = x + 1
            break
    return int(0.5 + aw * scale) + 1


def build_gui(res, z, client_jar, unifont_zip, langs):
    from PIL import Image, ImageDraw

    jz = zipfile.ZipFile(client_jar)
    out = {"rows": GUI_ROWS, "bg": list(GUI_BG), "bar": list(GUI_BAR), "text_dy": GUI_TEXT_DY, "themes": {}, "widths": {}, "icons": {}}
    gui_providers = []
    # 位置合わせの空白（負と正の 2 の冪）
    adv = {}
    for i in range(10):
        adv[chr(0xF800 + i)] = -(1 << i)
        adv[chr(0xF810 + i)] = 1 << i
    gui_providers.append({"type": "space", "advances": adv})
    out["space_neg"] = 0xF800
    out["space_pos"] = 0xF810
    # 背景・帯・線の絵（テーマごと）
    bx, by, bw, bh = GUI_BG
    code = 0xE000
    for name, (marker, bgp, tcol, xcol, acol, bcol) in THEMES.items():
        th = {"marker": marker, "title": tcol, "text": xcol}
        # 背景
        if bgp:
            f = res.file(bgp)
            if not f:
                print(f"画面の絵が無い: {bgp}", file=sys.stderr)
                continue
            src = Image.open(f).convert("RGBA")
            if name.startswith("chest"):
                bg = Image.new("RGBA", (bw, bh), (0, 0, 0, 0))
                # チェストの絵（176×222 の 6 段）から 5 段の形を作る（ContainerScreen と同じ: 上 5 段＋下の持ち物 96px）
                full = src.resize((176, 222))
                top_h = 5 * 18 + 17
                bg.paste(full.crop((0, 0, 176, top_h)), (-bx, -by))
                bg.paste(full.crop((0, 126, 176, 222)), (-bx, -by + top_h))
            else:
                bg = src.resize((bw, bh))
        else:
            # 統合版のバニラのフォームに似せた灰色の板（縁は明るい/暗い）
            bg = Image.new("RGBA", (bw, bh), (198, 198, 198, 255))
            d = ImageDraw.Draw(bg)
            d.rectangle([0, 0, bw - 1, bh - 1], outline=(0, 0, 0, 255))
            d.line([(1, 1), (bw - 3, 1)], fill=(255, 255, 255, 255))
            d.line([(1, 1), (1, bh - 3)], fill=(255, 255, 255, 255))
            d.line([(2, bh - 2), (bw - 2, bh - 2)], fill=(85, 85, 85, 255))
            d.line([(bw - 2, 2), (bw - 2, bh - 2)], fill=(85, 85, 85, 255))
        buf = io.BytesIO()
        bg.save(buf, "PNG")
        z.add(f"assets/karo/textures/font/gui/bg_{name}.png", buf.getvalue())
        th["bg"] = chr(code)
        gui_providers.append({"type": "bitmap", "file": f"karo:font/gui/bg_{name}.png", "height": bh, "ascent": 13 - by, "chars": [chr(code)]})
        out["widths"][chr(code)] = bw + 1
        code += 1
        # ボタンの帯（Earth: ボタンの色を薄く塗り・縁の色の 1px 線）と線（divider）
        x, w, h = GUI_BAR
        bar = Image.new("RGBA", (w, h), (0, 0, 0, 0))
        d = ImageDraw.Draw(bar)
        if name == "classic" or name == "chest":
            d.rectangle([0, 1, w - 1, h - 2], fill=(160, 160, 160, 255), outline=(0, 0, 0, 255))
            d.line([(1, 2), (w - 2, 2)], fill=(220, 220, 220, 255))
            d.line([(1, h - 3), (w - 2, h - 3)], fill=(90, 90, 90, 255))
        else:
            d.rectangle([0, 1, w - 1, h - 2], fill=_rgb(bcol) + (round(0.23 * 255),), outline=_rgb(acol) + (round(0.75 * 255),))
        buf = io.BytesIO()
        bar.save(buf, "PNG")
        z.add(f"assets/karo/textures/font/gui/bar_{name}.png", buf.getvalue())
        line = Image.new("RGBA", (w - 8, 1), _rgb(acol) + (round(0.62 * 255),))
        buf2 = io.BytesIO()
        line.save(buf2, "PNG")
        z.add(f"assets/karo/textures/font/gui/line_{name}.png", buf2.getvalue())
        th["bar"], th["line"] = [], []
        for r, top in enumerate(GUI_ROWS):
            gui_providers.append({"type": "bitmap", "file": f"karo:font/gui/bar_{name}.png", "height": h, "ascent": 13 - (top - 1), "chars": [chr(code)]})
            th["bar"].append(chr(code))
            out["widths"][chr(code)] = w + 1
            code += 1
            gui_providers.append({"type": "bitmap", "file": f"karo:font/gui/line_{name}.png", "height": 1, "ascent": 13 - (top + 8), "chars": [chr(code)]})
            th["line"].append(chr(code))
            out["widths"][chr(code)] = w - 8 + 1
            code += 1
        out["themes"][name] = th
    z.add_json("assets/karo/font/gui.json", {"providers": gui_providers})
    # 持ち物の見出し（「インベントリ」）をフォームの画面（generic_9x5）のときだけ消す: バニラの text.vsh に足す。
    # 見出しは色 0x404040・影なし・(leftPos+8, topPos+inventoryLabelY)。9x5 はふつうの入れ物が使わないので、ほかの画面の見出しは残る。
    # 画面の大きさは GUI の正射影（ProjMat）から出す。フォームの字は 0x404041 にしてあるので巻き込まない
    vsh = jz.read("assets/minecraft/shaders/core/text.vsh").decode()
    hook = "    texCoord0 = UV0;\n"
    if hook in vsh:
        add = (
            "#ifdef IS_GUI\n"
            "    // karo: フォームの画面（generic_9x5）の「インベントリ」の見出しを消す\n"
            "    if (all(lessThan(abs(Color.rgb * 255.0 - vec3(64.0)), vec3(0.5))) && ProjMat[3][3] == 1.0 && ProjMat[1][1] < 0.0) {\n"
            "        float gw = floor(2.0 / ProjMat[0][0] + 0.5);\n"
            "        float gh = floor(-2.0 / ProjMat[1][1] + 0.5);\n"
            "        vec4 gp = ModelViewMat * vec4(Position, 1.0);\n"
            "        float left = floor((gw - 176.0) / 2.0);\n"
            f"        float top = floor((gh - {GUI_IMAGE_H}.0) / 2.0);\n"
            f"        float ly = top + {GUI_INV_LABEL_Y}.0;\n"
            "        if (gp.x >= left + 6.0 && gp.x <= left + 150.0 && gp.y >= ly - 2.0 && gp.y <= ly + 10.0) {\n"
            "            gl_Position = vec4(2.0, 2.0, 2.0, 1.0);\n"
            "        }\n"
            "    }\n"
            "#endif\n"
        )
        z.add("assets/minecraft/shaders/core/text.vsh", vsh.replace(hook, hook + add).encode())
    else:
        print("text.vsh の形が違う（見出しを消すシェーダを入れない）", file=sys.stderr)
    # 各行の文字: バニラの ascii.png ＋ unifont から作った字の絵（使う字だけ）
    ascii_def = None
    for p in json.loads(jz.read("assets/minecraft/font/include/default.json"))["providers"]:
        if p.get("file") == "minecraft:font/ascii.png":
            ascii_def = p
    aim = Image.open(io.BytesIO(jz.read("assets/minecraft/textures/font/ascii.png"))).convert("RGBA")
    cw, ch = aim.width // 16, aim.height // len(ascii_def["chars"])
    for ry, row in enumerate(ascii_def["chars"]):
        for rx, c in enumerate(row):
            if c not in ("\u0000", " "):
                out["widths"][c] = glyph_adv(aim, rx * cw, ry * ch, cw, ch, 8 / ch)
    out["widths"][" "] = 4
    # 字の集まり: 言語ファイル（日本語・英語）の字＋かな・記号＋第一水準の漢字
    want = set()
    for jl in ("ja_jp", "en_us"):
        for v in langs.get(jl, {}).values():
            want.update(v)
    for cp in list(range(0x3000, 0x3100)) + list(range(0xFF00, 0xFFF0)) + list(range(0x2000, 0x2700)) + list(range(0xA0, 0x250)):
        want.add(chr(cp))
    for hi in range(0x88, 0x99):
        for lo in range(0x40, 0xFD):
            try:
                want.add(bytes([hi, lo]).decode("shift_jis"))
            except Exception:
                pass
    hexes = {}
    with zipfile.ZipFile(unifont_zip) as uz:
        for n in uz.namelist():
            if n.endswith(".hex"):
                for line in uz.read(n).decode().splitlines():
                    if ":" in line:
                        k, v = line.split(":", 1)
                        hexes[int(k, 16)] = v.strip()
    glyphs = sorted(c for c in want if ord(c) in hexes and c not in out["widths"] and ord(c) > 0x20 and not (0xD800 <= ord(c) <= 0xDFFF) and ord(c) <= 0xFFFF)
    per = 64
    rows_n = (len(glyphs) + per - 1) // per
    atlas = Image.new("RGBA", (per * 16, rows_n * 16), (0, 0, 0, 0))
    px = atlas.load()
    chars_rows = []
    for i, c in enumerate(glyphs):
        hx = hexes[ord(c)]
        w = len(hx) * 4 // 16  # 8 か 16
        ox, oy = (i % per) * 16, (i // per) * 16
        for y in range(16):
            bits = int(hx[y * w // 4:(y + 1) * w // 4], 16)
            for x in range(w):
                if bits & (1 << (w - 1 - x)):
                    px[ox + x, oy + y] = (255, 255, 255, 255)
        out["widths"][c] = glyph_adv(atlas, ox, oy, 16, 16, 0.5)
    for r in range(rows_n):
        row = glyphs[r * per:(r + 1) * per]
        chars_rows.append("".join(row) + "\u0000" * (per - len(row)))
    buf = io.BytesIO()
    atlas.save(buf, "PNG", optimize=True)
    z.add("assets/karo/textures/font/gui/uni.png", buf.getvalue())
    # 行ごとの字（ascent だけ違う）。題名（t）と 10 行
    tops = {"t": 6}
    for r, top in enumerate(GUI_ROWS):
        tops[str(r)] = top + GUI_TEXT_DY
    for k, top in tops.items():
        a = 13 - top
        z.add_json(
            f"assets/karo/font/gui_{k}.json",
            {
                "providers": [
                    {"type": "space", "advances": {" ": 4}},
                    {"type": "bitmap", "file": "minecraft:font/ascii.png", "ascent": a, "chars": ascii_def["chars"]},
                    {"type": "bitmap", "file": "karo:font/gui/uni.png", "height": 8, "ascent": a, "chars": chars_rows},
                ]
            },
        )
    # 部品の絵（スロットの物）: 空・オン/オフ・増やす/減らす・左右・書く・前/次・閉じる・送る
    icons = {}

    def icon(name, draw):
        im = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
        draw(ImageDraw.Draw(im))
        buf = io.BytesIO()
        im.save(buf, "PNG")
        z.add(f"assets/karo/textures/kgui/{name}.png", buf.getvalue())
        flat_model(z, f"gui/{name}", f"karo:kgui/{name}")
        item_model_def(z, f"karo:gui/{name}", f"karo:gui/{name}")
        icons[name] = f"karo:gui/{name}"

    G, R_, W_, K = (80, 200, 80, 255), (200, 70, 70, 255), (240, 240, 240, 255), (40, 40, 40, 255)
    icon("blank", lambda d: None)
    icon("toggle_on", lambda d: (d.rounded_rectangle([1, 4, 14, 11], 3, fill=G, outline=K), d.ellipse([8, 4, 14, 11], fill=W_, outline=K)))
    icon("toggle_off", lambda d: (d.rounded_rectangle([1, 4, 14, 11], 3, fill=(110, 100, 90, 255), outline=K), d.ellipse([1, 4, 7, 11], fill=W_, outline=K)))
    icon("check_on", lambda d: (d.rectangle([2, 2, 13, 13], fill=W_, outline=K), d.line([(4, 8), (7, 11), (12, 4)], fill=G, width=2)))
    icon("check_off", lambda d: d.rectangle([2, 2, 13, 13], fill=W_, outline=K))
    icon("minus", lambda d: (d.rectangle([1, 1, 14, 14], fill=(180, 180, 180, 255), outline=K), d.rectangle([4, 7, 11, 8], fill=K)))
    icon("plus", lambda d: (d.rectangle([1, 1, 14, 14], fill=(180, 180, 180, 255), outline=K), d.rectangle([4, 7, 11, 8], fill=K), d.rectangle([7, 4, 8, 11], fill=K)))
    icon("left", lambda d: d.polygon([(11, 2), (4, 8), (11, 14)], fill=W_, outline=K))
    icon("right", lambda d: d.polygon([(4, 2), (11, 8), (4, 14)], fill=W_, outline=K))
    icon("edit", lambda d: (d.rectangle([1, 3, 14, 12], fill=W_, outline=K), d.line([(4, 8), (11, 8)], fill=K)))
    icon("prev", lambda d: d.polygon([(12, 2), (3, 8), (12, 14)], fill=(250, 220, 120, 255), outline=K))
    icon("next", lambda d: d.polygon([(3, 2), (12, 8), (3, 14)], fill=(250, 220, 120, 255), outline=K))
    icon("close", lambda d: (d.line([(3, 3), (12, 12)], fill=R_, width=3), d.line([(12, 3), (3, 12)], fill=R_, width=3)))
    icon("ok", lambda d: (d.rounded_rectangle([1, 2, 14, 13], 3, fill=G, outline=K), d.line([(4, 8), (7, 11), (12, 4)], fill=W_, width=2)))
    out["icons"] = icons
    print(f"画面: テーマ {len(out['themes'])}・字 {len(glyphs)}（unifont）＋ascii・フォント {len(tops)} 行分")
    return out


# ---------------- 地図の印 ----------------

# ほかの人の印の色（game/maps.rs の OTHER_COLOURS と同じ並び: 水色・薄い灰・緑・赤・黄・赤紫）と、差し替える絵
# （矢印・縁の丸。java/maps.rs の DECO_OTHER・DECO_OTHER_OFF_MAP の種類の assetId）
MAP_DECO = [
    ((0x54, 0xFF, 0xFF), "cyan_banner", "light_blue_banner"),
    ((0xED, 0xED, 0xED), "light_gray_banner", "white_banner"),
    ((0x54, 0xFF, 0x54), "lime_banner", "green_banner"),
    ((0xFF, 0x54, 0x54), "red_banner", "pink_banner"),
    ((0xFF, 0xFF, 0x54), "yellow_banner", "orange_banner"),
    ((0xFF, 0x54, 0xFF), "magenta_banner", "purple_banner"),
]


def build_mapdeco(z, client_jar):
    """バニラの白い矢印・縁の丸に色を掛けた絵で、旗の印の絵を差し替える（統合版は印の絵に色を掛けて描く）。"""
    from PIL import Image

    jz = zipfile.ZipFile(client_jar)
    base = "assets/minecraft/textures/map/decorations/"
    src = {n: Image.open(io.BytesIO(jz.read(base + n + ".png"))).convert("RGBA") for n in ("player", "player_off_map")}
    n = 0
    for rgb, arrow, dot in MAP_DECO:
        for name, im in ((arrow, src["player"]), (dot, src["player_off_map"])):
            out = Image.new("RGBA", im.size)
            for y in range(im.size[1]):
                for x in range(im.size[0]):
                    r, g, b, a = im.getpixel((x, y))
                    out.putpixel((x, y), (r * rgb[0] // 255, g * rgb[1] // 255, b * rgb[2] // 255, a))
            buf = io.BytesIO()
            out.save(buf, "PNG", optimize=True)
            z.add(base + name + ".png", buf.getvalue())
            n += 1
    print(f"地図の印: 色付きの絵 {n} 枚（旗の印へ）")
    return True


# ---------------- 書き出し ----------------


class Zip:
    def __init__(self):
        self.files = {}

    def add(self, name, data):
        if isinstance(data, str):
            data = data.encode("utf-8")
        self.files[name] = data

    def add_json(self, name, obj):
        self.add(name, json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=True))

    def write(self, path):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for name in sorted(self.files):
                zi = zipfile.ZipInfo(name, FIXED_TIME)
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.external_attr = 0o644 << 16
                z.writestr(zi, self.files[name])
        b = buf.getvalue()
        tmp = path + ".tmp"
        with open(tmp, "wb") as f:
            f.write(b)
        os.replace(tmp, path)
        return hashlib.sha1(b).hexdigest(), len(b)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rp", required=True, help="統合版の RP の親フォルダ（development_resource_packs の写し）")
    ap.add_argument("--order", help="world_resource_packs.json（無ければフォルダの全部）")
    ap.add_argument("--vanilla-texts", help="BDS の resource_packs/vanilla/texts")
    ap.add_argument("--java-lang", required=True, help="Java の en_us.json（同じキーは入れない）")
    ap.add_argument("--vanilla-rp", help="統合版のバニラのリソースパック（Mojang/bedrock-samples の resource_pack）。あればバニラの NPC の肌を入れる")
    ap.add_argument("--out", required=True)
    ap.add_argument("--bp", help="統合版の行動パックの親フォルダ（items/・blocks/ を読む）")
    ap.add_argument("--client-jar", help="Java 版 26.3 の client.jar（バニラの blockstates を読む）")
    ap.add_argument("--java-data", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "data", "java", "26.3"), help="karo-server の data/java/26.3")
    ap.add_argument("--addon-src", help="Earth のアドオンのスクリプトのソース（development_behavior_packs の写し。フォームのボタンの絵の表を作る）")
    ap.add_argument("--unifont", help="Java のアセットの minecraft/font/unifont.zip（画面の字を作る）")
    ap.add_argument("--only", default="lang,items,attachables,blocks,sounds,particles,images,entities,gui,mapdeco,icons", help="作る段階（, 区切り）")
    a = ap.parse_args()
    steps = set(a.only.split(","))
    os.makedirs(a.out, exist_ok=True)
    packs = pack_dirs(a.rp, a.order)
    print("パック（上ほど優先）:", ", ".join(os.path.basename(p) for p in packs))
    z = Zip()
    mapping = {"version": 1, "items": {}, "blocks": {}, "sounds": {}, "particles": {}, "langs": []}
    if "lang" in steps:
        java_keys = set(read_json(a.java_lang).keys())
        langs, counts = build_lang(packs, a.vanilla_texts, java_keys)
        for jl, m in sorted(langs.items()):
            # Java は全部の名前空間の lang を 1 つにまとめる。karo の名前空間に置く（minecraft の訳を上書きしない）
            z.add_json(f"assets/karo/lang/{jl}.json", m)
        mapping["langs"] = sorted(langs)
        for (name, jl), n in sorted(counts.items()):
            if jl in ("ja_jp", "en_us"):
                print(f"  言語 {name} {jl}: {n} 件")
        print(f"言語: {len(langs)} 言語・ja_jp {len(langs.get('ja_jp', {}))} 件・en_us {len(langs.get('en_us', {}))} 件")
    else:
        langs = {}
    res = Res(packs)
    imgs = Images(res, z)
    if "items" in steps:
        mapping["items"] = build_items(a.bp, res, imgs, z, langs, a.client_jar)
    if "blocks" in steps:
        mapping["blocks"], bitems = build_blocks(a.bp, res, imgs, z, a.client_jar, os.path.join(a.java_data, "blocks.tsv.gz"), os.path.join(a.java_data, "block_info.tsv"), packs, a.out)
        # ブロックのアイテム（同じ名前の独自アイテムがあればそちらが先）
        n_fix = 0
        for k, v in bitems.items():
            cur = mapping["items"].get(k)
            if cur is None:
                mapping["items"][k] = v
            elif not cur.get("model"):
                cur["model"] = v["model"]  # 絵の無い独自アイテム（ブロックを置く物）はブロックの形で
                n_fix += 1
        bp_place = 0
        # ブロックを置くアイテム（minecraft:block_placer）で絵の無いもの → 置くブロックの形
        for f in bp_files(a.bp, "items"):
            try:
                j = read_json(f)
            except Exception:
                continue
            it = j.get("minecraft:item") if isinstance(j, dict) else None
            if not isinstance(it, dict):
                continue
            ident = it.get("description", {}).get("identifier")
            cur = mapping["items"].get(ident)
            bpl = (it.get("components") or {}).get("minecraft:block_placer")
            blk = bpl.get("block") if isinstance(bpl, dict) else None
            blk = blk.get("name") if isinstance(blk, dict) else blk
            if cur is not None and not cur.get("model") and blk in bitems:
                cur["model"] = bitems[blk]["model"]
                bp_place += 1
        left = [k for k, v in mapping["items"].items() if not v.get("model")]
        print(f"絵の無い独自アイテムをブロックの形に: {n_fix + bp_place}・まだ絵が無い {len(left)}" + ("（" + ", ".join(left[:15]) + "）" if left else ""))
    if "items" in steps and "attachables" in steps:
        build_attachables(packs, res, imgs, z, load_geos(packs), mapping["items"], a.bp)
    if "sounds" in steps:
        mapping["sounds"] = build_sounds(packs, z)
    if "particles" in steps:
        mapping["particles"] = build_particles(packs, res, imgs, z)
    if "images" in steps:
        mapping["images"] = build_images(packs, imgs, z)
    if "entities" in steps:
        mapping["entities"], rigs = build_entities(packs, res, imgs, z, load_geos(packs))
        # 骨ごとに動かす表（KDS の java/rig.rs がパックの横から読む）
        with open(os.path.join(a.out, "entity-rigs.json"), "w", encoding="utf-8") as f:
            json.dump(rigs, f, ensure_ascii=False, separators=(",", ":"))
        with open(os.path.join(a.out, "entity-models.tsv"), "w", encoding="utf-8") as f:
            f.write("# 統合版の名前\titem_model\t足りない倍率（item_display の fixed で表示。足元＝中心。正面は北）\n")
            for k, v in sorted(mapping["entities"].items()):
                f.write(f"{k}\t{v['model']}\t{v['scale']}\n")
        import humanoid  # noqa: E402  人の形の独自エンティティ → mannequin の肌
        skins = humanoid.build(packs, imgs, read_json)
        if a.vanilla_rp:
            npc = vanilla_npc_skins(a.vanilla_rp, imgs)
            if npc:
                skins["minecraft:npc"] = npc
        humanoid.write(os.path.join(a.out, "entity-skins.tsv"), skins)
    if "gui" in steps:
        mapping["gui"] = build_gui(res, z, a.client_jar, a.unifont, langs)
    if "icons" in steps and a.addon_src and a.client_jar:
        mapping["icon_paths"], mapping["icon_ids"] = build_icons(a.addon_src, a.client_jar, os.path.join(a.java_data, "items.tsv"), z, mapping)
    if "mapdeco" in steps and a.client_jar:
        mapping["mapdeco"] = build_mapdeco(z, a.client_jar)
    # 絵を集める所（atlas）: Java は block/・item/ の下しか拾わないので、karo の絵の置き場を足す（ほかのパックの atlas と足し合わされる）
    tops = sorted({n.split("/")[3] for n in z.files if n.startswith("assets/karo/textures/") and n.count("/") > 3 and n.split("/")[3] != "font"})
    if tops:
        src = [{"type": "minecraft:directory", "source": t, "prefix": t + "/"} for t in tops]
        # blocks のアトラスだけに入れる。items にも入れると、モデルの絵は items から先に引かれ、ブロックのモデルが
        # 「items のアトラスの絵を使っている」と捨てられて黒紫になる（26.3 の ModelBakery: Rejecting block model …）。
        # 物（item model）は blocks のアトラスの絵も使える（バニラのブロックの物と同じ）
        z.add_json("assets/minecraft/atlases/blocks.json", {"sources": src})
        print("atlas に足した置き場:", ", ".join(tops))
    z.add_json(
        "pack.mcmeta",
        {
            "pack": {
                "description": "かろEarth（karo-server が統合版の RP から作った Java 版のパック）",
                "min_format": list(PACK_FORMAT),
                "max_format": [PACK_FORMAT[0], 999],
            }
        },
    )
    sha, size = z.write(os.path.join(a.out, "karo-java-rp.zip"))
    mapping["sha1"] = sha
    with open(os.path.join(a.out, "karo-java-rp.map.json"), "w", encoding="utf-8") as f:
        json.dump(mapping, f, ensure_ascii=False, indent=1, sort_keys=True)
    print(f"出来上がり: {a.out}/karo-java-rp.zip {size} バイト sha1 {sha}")


if __name__ == "__main__":
    main()
