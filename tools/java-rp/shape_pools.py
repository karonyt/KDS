"""独自ブロックが借りる Java の状態を、当たり判定の形で選ぶ（convert.py build_blocks から使う）。

Java のクライアントは、借りた状態（音符ブロック・葉・スカルクセンサーなど）の形で当たり・立つ高さを決める（サーバーからは変えられない）。
前は「丸ごと・当たり無し・それ以外」の 3 つだけで、それ以外（低い台・机・鍋など 4,400 状態）は、スカルクセンサー（高さ 8）・
葉（丸ごと）・トラップドア・フェンスゲート（高さ 1.5）・ドア（横の薄い板）に順に詰めていたので、統合版と当たりが合わなかった
（12/8 運営「Java 版でアドオンの独自ブロックの当たり判定が変」）。

借りる先の形（Java の当たり。画素 = 1/16）:
  occ   丸ごと・隣の面を隠す: 音符ブロック・的・キノコのブロック
  nfull 丸ごと・隣を隠さない: 葉・閉じた上付きトラップドア（13〜16 だが、立つと 16・歩くと頭で当たるので丸ごとと同じ）
  b8    高さ 8 の床いっぱい: スカルクセンサー・調律されたスカルクセンサー
  b3    高さ 3 の床いっぱい: 閉じた下付きトラップドア
  b2    高さ 2 の床いっぱい: リピーター
  none  当たり無し: ボタン・開いたフェンスゲート・つた・レバー
  loose 形の合わない残り: ドア（横の薄い板）・閉じたフェンスゲート（高さ 1.5）・開いたトラップドア（横の板）。
        形の合う置き場が尽きたときだけ使う（見た目は正しく、当たりはずれる。前はこれらにも順に詰めていた）
使わない: 頭（絵をブロックエンティティが描く）。
置き場の数（26.3・Earth の BP、12/8）: occ 1531・nfull 256・b8 225・b3 88・b2 32・none 296・loose 約 1100。
Earth の独自ブロックの形（5413 状態・モデル 2904）は 丸ごと 約 500・当たり無し 約 390・箱 約 4,500（高さ 3〜15 にばらける）で、
箱の置き場（b8・b3・b2）が大きく足りない。背の高い大きい箱（高さ 12 以上・幅 12 以上）は丸ごと（occ）へ回す。
"""
import re

HEIGHT = {"occ": 16, "nfull": 16, "b8": 8, "b3": 3, "b2": 2, "none": 0, "loose": 99}


def java_shape(block, props):
    """Java の状態（名前・"k=v,…"）→ 置き場の形（使わない物は None）"""
    pv = dict(x.split("=", 1) for x in props.split(",") if "=" in x)
    if block in ("note_block", "target") or re.match(r"^(brown_mushroom_block|red_mushroom_block|mushroom_stem)$", block):
        return "occ"
    if block.endswith("_leaves"):
        return "nfull"
    if block in ("calibrated_sculk_sensor", "sculk_sensor"):
        return "b8"
    if block.endswith("_door"):
        return "loose"
    if block.endswith("_trapdoor"):
        if pv.get("open") == "true":
            return "loose"
        return "b3" if pv.get("half") == "bottom" else "nfull"
    if block.endswith("_fence_gate"):
        return "none" if pv.get("open") == "true" else "loose"
    if block.endswith("_button") or block in ("vine", "lever"):
        return "none"
    if block == "repeater":
        return "b2"
    return None


def pools(lines, free, names):
    """置き場（形 → [(Java のブロック, 状態の番号)]）。names の順（convert.py POOLS の並び）に詰める"""
    out = {k: [] for k in HEIGHT}
    seen = set()
    for b in names + ["lever"]:
        if b in seen:
            continue
        seen.add(b)
        for i in free.get(b, ([], 0, 0))[0]:
            c = java_shape(b, lines[i][1])
            if c:
                out[c].append((b, i))
    remember(out)
    return out


def _box(v):
    """統合版の collision_box → (高さ, 細い方の幅)（画素）。None = 当たり無し"""
    if v is False:
        return None
    if not isinstance(v, dict):
        return (16.0, 16.0)
    o = v.get("origin", [-8, 0, -8])
    sz = v.get("size", [16, 16, 16])
    try:
        h = float(o[1]) + float(sz[1])
        w = min(float(sz[0]), float(sz[2]))
    except (TypeError, ValueError, IndexError):
        return (16.0, 16.0)
    if float(sz[0]) * float(sz[1]) * float(sz[2]) <= 0:
        return None
    return (h, w)


def want(coll, full_geo, _xf=None):
    """統合版の状態の形 → 分類（(種類, 高さ, 幅, 丸ごとの見た目か)）。convert.py の割り当ての鍵に入る"""
    b = _box(coll)
    if b is None:
        return ("none", 0.0, 0.0, full_geo)
    h, w = b
    if h >= 16 and w >= 16:
        return ("full", 16.0, 16.0, full_geo)
    return ("box", round(h, 1), round(w, 1), full_geo)


def order(cls):
    """分類 → 置き場を見る順（近い形から）"""
    kind, h, w, full_geo = cls
    if kind == "none":
        # 低い箱の置き場（b2・b3）は箱に残す
        return ["none"]
    if kind == "full":
        # 丸ごとの見た目は隣を隠してよい。形の小さい見た目は隠さない置き場を先に（隠すと隣の面が消えて透けて見える）
        return ["occ", "nfull"] if full_geo else ["nfull", "occ", "loose"]
    if h <= 1:
        return ["none", "b2", "b3", "loose"]
    cands = ["b2", "b3", "b8", "nfull"]
    # 背の高い大きい物（机・棚など）は丸ごと（隣を隠す）も使ってよい。小さい物は使わない（隣の面が消えて目立つ）
    if h >= 12 and w >= 12:
        cands.append("occ")
    # 近い高さ順。同じ近さなら低い方（立って上がれないより、少し沈む方がまし）
    return sorted(cands, key=lambda c: (abs(HEIGHT[c] - h), HEIGHT[c])) + ["loose"]


def cls_of(pools_, got):
    """割り当てた (ブロック, 番号) の置き場の形（表のため）"""
    for k, v in _taken.items():
        if got in v:
            return k
    return "?"


_taken = {}


def generic_of(cls):
    """置き場が尽きたときの代わりの見た目の種類（convert.py の generic の鍵）"""
    if cls[0] == "none":
        return "nocoll"
    if cls[0] == "full" and cls[3]:
        return "full"
    return "partial"


def remember(pools_):
    """割り当ての前に、置き場の中身を覚えておく（cls_of のため）"""
    _taken.clear()
    for k, v in pools_.items():
        _taken[k] = set(v)

