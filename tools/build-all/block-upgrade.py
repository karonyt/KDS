#!/usr/bin/env python3
"""pmmp/BedrockBlockUpgradeSchema（CC0）から data/block_upgrade/ を作る（src/world/upgrade.rs が読む）。

    python3 -I tools/build-all/block-upgrade.py <BedrockBlockUpgradeSchema のフォルダ> <出力 data/block_upgrade>

- nbt_upgrade_schema.json: nbt_upgrade_schema/*.json を番号順に 1 つの配列にしたもの
- id_meta_1.12.0.bin: id_meta_to_nbt/1.12.0.bin のコピー
- legacy_id_map.json: block_legacy_id_map.json（名前 → 数字）を 数字 → 名前 に裏返したもの
- LICENSE: CC0 の本文のコピー
"""
import glob, json, os, shutil, sys

src, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)
files = sorted(glob.glob(os.path.join(src, "nbt_upgrade_schema", "*.json")))
with open(os.path.join(out, "nbt_upgrade_schema.json"), "w") as f:
    json.dump([json.load(open(p)) for p in files], f, separators=(",", ":"), ensure_ascii=False)
shutil.copyfile(os.path.join(src, "id_meta_to_nbt", "1.12.0.bin"), os.path.join(out, "id_meta_1.12.0.bin"))
shutil.copyfile(os.path.join(src, "LICENSE"), os.path.join(out, "LICENSE"))
m = json.load(open(os.path.join(src, "block_legacy_id_map.json")))
with open(os.path.join(out, "legacy_id_map.json"), "w") as f:
    json.dump({str(v): k for k, v in m.items()}, f, separators=(",", ":"))
print("スキーマ", len(files), "件・古い数字", len(m), "個")
