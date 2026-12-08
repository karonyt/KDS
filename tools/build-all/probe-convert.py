#!/usr/bin/env python3
"""bds-session.sh が撮った BDS のログ（TAGS / AD / LK / BSV / ARCH の行）と capture-bds の写しを、data/ の形にする。

    python3 -I tools/build-all/probe-convert.py <bds.log> <capture フォルダ> <出力: data/vanilla/<版>> <出力: data/>

書くもの:
  <vanilla>/block_tags.txt         … TAGS 行（BlockPermutation.getTags()・既定の状態）。"名前 タグ,タグ" を名前順
  <vanilla>/item_lockeys.json      … LK 行。item.<名前>.name と同じものは載せない（JS が既定で補う）
  <vanilla>/sulfur_archetypes.json … ARCH 行。{アイテム: archetype}
  <data>/block_states_list.json    … BSV 行。[[状態の名前, 取りうる値], ...]（BlockStates.getAll の順）
  <data>/ad-lines.txt（一時）      … AD 行。tools/block-alias/make.py に渡す
  <vanilla>/bds/*.bin              … capture の 22 個（先頭の 1 つ）と、165 は CAPTURE_ALL で残した全部を [varuint 長さ][中身] で並べたもの・spawn-sequence.txt
"""
import glob, json, os, re, shutil, sys

log, cap, van, data = sys.argv[1:5]
lines = [re.sub(r"^\[[^\]]*\] \[Scripting\] ", "", l.rstrip("\n")) for l in open(log, errors="replace")]


def pick(prefix):
    return [l[len(prefix):] for l in lines if l.startswith(prefix)]


def dump(path, obj):
    with open(path, "w") as f:
        json.dump(obj, f, separators=(",", ":"), ensure_ascii=False)


os.makedirs(van, exist_ok=True)
# --- タグ
tags = {}
for l in pick("TAGS minecraft:"):
    p = l.split(" ", 1)
    if len(p) == 2 and p[1].strip():
        tags[p[0]] = p[1].strip()
with open(os.path.join(van, "block_tags.txt"), "w") as f:
    for k in sorted(tags):
        f.write(f"{k} {tags[k]}\n")
# --- localizationKey
lk = {}
for l in pick("LK "):
    p = l.split()
    if len(p) == 2 and p[0].startswith("minecraft:"):
        lk[p[0]] = p[1]
dump(os.path.join(van, "item_lockeys.json"), {n: v for n, v in sorted(lk.items()) if v != "item." + n.removeprefix("minecraft:") + ".name"})
# --- 硫黄キューブ
arch = {}
for l in lines:
    m = re.match(r"ARCH (minecraft:\S+) (\S+)$", l)
    if m:
        ks = sorted({x[len("minecraft:sulfur_cube_archetype_"):] for x in m.group(2).split(",")})
        assert len(ks) == 1, (m.group(1), ks)
        arch[m.group(1)] = ks[0]
with open(os.path.join(van, "sulfur_archetypes.json"), "w") as f:
    json.dump(arch, f, indent=0, sort_keys=True, ensure_ascii=False)
# --- BlockStates の値
bsv = []
for l in pick("BSV "):
    if l.startswith("END"):
        continue
    n, v = l.split(" ", 1)
    bsv.append([n, json.loads(v)])
dump(os.path.join(data, "block_states_list.json"), bsv)
# --- 消えた状態（block-alias/make.py の入力）
with open(os.path.join(data, "ad-lines.txt"), "w") as f:
    for l in lines:
        if l.startswith("AD "):
            f.write(l + "\n")
# --- 入室時のパケット
KEEP = [11, 29, 39, 52, 72, 76, 119, 122, 145, 160, 162, 187, 188, 198, 199, 302, 313, 320, 337, 338, 344]
bds = os.path.join(van, "bds")
os.makedirs(bds, exist_ok=True)
for n in KEEP:
    fs = glob.glob(os.path.join(cap, "%03d_*.bin" % n))
    fs = [x for x in fs if not re.search(r"_\d{4}\.bin$", x)]
    assert len(fs) == 1, (n, fs)
    shutil.copyfile(fs[0], os.path.join(bds, os.path.basename(fs[0])))


def varuint(n):
    o = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            o.append(b | 0x80)
        else:
            o.append(b)
            return bytes(o)


allp = sorted(glob.glob(os.path.join(cap, "165_SyncActorProperty_*.bin")))
with open(os.path.join(bds, "165_SyncActorProperty.bin"), "wb") as f:
    for p in allp:
        b = open(p, "rb").read()
        f.write(varuint(len(b)) + b)
shutil.copyfile(os.path.join(cap, "index.txt"), os.path.join(bds, "spawn-sequence.txt"))
print("タグ", len(tags), "・鍵", len(lk), "→", len(json.load(open(os.path.join(van, "item_lockeys.json")))), "・硫黄", len(arch), "・状態", len(bsv), "・165 は", len(allp), "個")
