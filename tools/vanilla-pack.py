#!/usr/bin/env python3
"""BDS の behavior_packs から、バニラのデータ（ドロップ表・レシピ・モブ・湧き方など）を 1 つのフォルダへまとめる。

    python3 -I tools/vanilla-pack.py <BDS のフォルダ> <出力フォルダ>

- behavior_packs/vanilla を土台に、vanilla_<版> を版の古い順に重ねる（新しいワールドと同じ）。
- 各パックの __brarchive/*.brarchive（BDS のまとめ形式）を展開する。
  形式: 8 バイトの印・u32 件数・u32 版・件ごとに 256 バイト（u8 名前の長さ・名前 247 バイト・u32 位置・u32 長さ）・中身。
- experimental_* と chemistry・editor などは入れない。
"""
import json
import os
import re
import struct
import sys

KEEP = {"loot_tables", "recipes", "entities", "spawn_rules", "items", "blocks", "trading", "biomes", "item_catalog", "feature_rules", "features"}


def read_brarchive(path):
    d = open(path, "rb").read()
    n, _ver = struct.unpack_from("<II", d, 8)
    head = 16
    base = head + 256 * n
    for i in range(n):
        e = head + 256 * i
        ln = d[e]
        name = d[e + 1:e + 1 + ln].decode()
        off, size = struct.unpack_from("<II", d, e + 248)
        yield name, d[base + off:base + off + size]


def version_key(name):
    m = re.fullmatch(r"vanilla_(\d+(?:\.\d+)*)", name)
    return tuple(int(x) for x in m.group(1).split(".")) if m else None


def main():
    bds, out = sys.argv[1], sys.argv[2]
    bp = os.path.join(bds, "behavior_packs")
    packs = ["vanilla"] + sorted((p for p in os.listdir(bp) if version_key(p)), key=version_key)
    files = {}
    for p in packs:
        root = os.path.join(bp, p)
        for dirpath, _, names in os.walk(root):
            rel = os.path.relpath(dirpath, root)
            top = rel.split(os.sep)[0]
            for n in names:
                full = os.path.join(dirpath, n)
                if top == "__brarchive" and n.endswith(".brarchive"):
                    # __brarchive/loot_tables/entities.brarchive → loot_tables/entities（入れ子のまま。
                    # 名前だけで分けると entities/ のモブの定義をドロップ表で上書きしてしまう）
                    sub = os.path.relpath(full, os.path.join(root, "__brarchive"))
                    cat = sub[: -len(".brarchive")].replace(os.sep, "/")
                    if cat.split("/")[0] not in KEEP:
                        continue
                    for name, data in read_brarchive(full):
                        files[f"{cat}/{name}"] = data
                elif top in KEEP and n.endswith(".json"):
                    files[os.path.relpath(full, root)] = open(full, "rb").read()
    total = 0
    for rel, data in sorted(files.items()):
        dst = os.path.join(out, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        with open(dst, "wb") as f:
            f.write(data)
        total += len(data)
    counts = {}
    for rel in files:
        counts[rel.split("/")[0]] = counts.get(rel.split("/")[0], 0) + 1
    with open(os.path.join(out, "packs.json"), "w") as f:
        json.dump({"packs": packs, "counts": counts}, f, ensure_ascii=False, indent=1)
    print(f"{len(files)} ファイル {total / 1e6:.1f} MB: {counts}")


if __name__ == "__main__":
    main()
