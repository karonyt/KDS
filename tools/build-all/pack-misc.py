#!/usr/bin/env python3
"""BDS から機械的に切り出す小さな表 2 つ。

    python3 -I tools/build-all/pack-misc.py features <bp フォルダ> <出力 features.json.gz>
        bp/features と bp/feature_rules の JSON を、ファイル名順に {"features":[...],"feature_rules":[...]} にまとめる（src/script/host/feature1.rs）。
    python3 -I tools/build-all/pack-misc.py lang <BDS の resource_packs/vanilla/texts/en_US.lang> <出力 en_US.lang.gz>
        en_US.lang のうち、最初の区切り（. の前）が下の名前の行（と chat.type. の行）だけを、元の順のまま残す（コンソールの返事を BDS と同じ英文にする。src/console.rs）。
"""
import glob, gzip, json, os, sys

KEEP = {"item", "tile", "options", "commands", "createWorldScreen", "entity", "disconnectionScreen", "potion", "death",
        "enchantment", "container", "effect", "gameMode", "record"}


def gz(path, data):
    with open(path, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", compresslevel=9, mtime=0) as g:
        g.write(data)


if sys.argv[1] == "features":
    bp, out = sys.argv[2:4]
    res = {}
    for k in ("features", "feature_rules"):
        res[k] = [json.load(open(f)) for f in sorted(glob.glob(os.path.join(bp, k, "**", "*.json"), recursive=True))]
    gz(out, json.dumps(res, separators=(",", ":"), ensure_ascii=False).encode())
    print("features", len(res["features"]), "feature_rules", len(res["feature_rules"]))
elif sys.argv[1] == "lang":
    src, out = sys.argv[2:4]
    lines = [l for l in open(src, encoding="utf-8").read().splitlines() if "=" in l and (l.split("=", 1)[0].split(".")[0] in KEEP or l.startswith("chat.type."))]
    gz(out, ("\n".join(lines) + "\n").encode())
    print("lang", len(lines), "行")
