"""人の形（geometry.humanoid.custom など、統合版のバニラの人の形）の独自エンティティ → Java の mannequin の肌の絵。

統合版の RP に形（geometry）が無く、人の形を借りて絵だけ持つもの（Earth のディーラー・ゆうた・ダンジョンの NPC・タイタン）は、
build_entities では作れない（形が無い）。Java の mannequin は ResolvableProfile の肌（PlayerSkin.Patch の body = karo:b/...）に
リソースパックの絵をそのまま使えるので、絵だけ Java の RP に入れて表（entity-skins.tsv）を書く。ents.rs が mannequin の profile に付ける。

表: 統合版の名前 \t 肌の絵（, 区切り。query.variant の順 = textures の書いた順）\t slim（1 = 細い腕）
"""
import os

HUMANOID = ("geometry.humanoid.custom", "geometry.humanoid", "geometry.humanoid.customSlim", "geometry.npc")


def build(packs, imgs, read_json):
    ents = {}
    for p in reversed(packs):
        for root, _, fs in os.walk(os.path.join(p, "entity")):
            for f in sorted(fs):
                if not f.endswith(".json"):
                    continue
                try:
                    d = read_json(os.path.join(root, f))["minecraft:client_entity"]["description"]
                except Exception:
                    continue
                ident = d.get("identifier")
                if ident and not ident.startswith("minecraft:"):
                    ents[ident] = d
    out = {}
    for ident, d in sorted(ents.items()):
        geo = d.get("geometry") or {}
        gk = geo.get("default") or next(iter(geo.values()), None)
        if gk not in HUMANOID:
            continue
        texs = [t for t in (imgs.add(v) for k, v in (d.get("textures") or {}).items() if isinstance(v, str)) if t]
        if not texs:
            continue
        out[ident] = (texs, gk.endswith("Slim"))
    print(f"人の形の肌（mannequin）: {len(out)} 種（{', '.join(sorted(out))}）")
    return out


def write(path, skins):
    with open(path, "w", encoding="utf-8") as f:
        f.write("# 統合版の名前\t肌の絵（query.variant の順）\tslim\n")
        for k, (texs, slim) in sorted(skins.items()):
            f.write(f"{k}\t{','.join(texs)}\t{int(slim)}\n")
