#!/usr/bin/env python3
"""Java 版の入口（src/java）が使う表を、データから作る（記憶で書かない）。

    python3 -I tools/java-data.py <server.jar> <GeyserMC/mappings のフォルダ> <Geyser の VanillaEntities.java・BedrockEntityDefinitions.java のフォルダ> <minecraft-data の data/pc/<版>> <出力フォルダ>

入れるもの（どれもコードを動かさず、データとして読む）:
- 公式の server.jar（Mojang）: version.json（版・protocol）、data/minecraft/ の JSON（同期するレジストリの中身の名前・タグ）。
  パケットの番号は javap（JDK）で GameProtocols などの登録の順を読む（jar の中のクラスは難読化されていない）。
- GeyserMC/mappings（MIT）: blocks.nbt（Java の状態 → 統合版の名前と状態）・items.json・biomes.json。
- GeyserMC/Geyser（MIT）の VanillaEntities.java: Java のエンティティ → 統合版の名前（違うものだけ書いてある）。
- PrismarineJS/minecraft-data（MIT）: blocks.json（状態の番号・明るさ）・items.json・entities.json（番号・大きさ・メタデータの並び）。

出力（<出力フォルダ>）:
- version.txt: 版・protocol・world_version
- blocks.tsv.gz: Java の状態ごと 1 行（状態番号の順）: Java のブロック名 \t 性質 \t 統合版の名前 \t 統合版の状態（k=b1,k=i3,k=sx）
- block_info.tsv: Java のブロックごと: 番号 名前 最小状態 最大状態 既定の状態 光る 光を遮る 透明 当たり判定
- items.tsv: Java のアイテム番号 名前 統合版の名前 統合版の data 最大数
- entities.tsv: Java のエンティティ番号 名前 統合版の名前 幅 高さ メタデータの並び
- biomes.tsv: 送るバイオームの順（= 番号） 名前 統合版の番号
- registries.tsv: 同期するレジストリ（送る順） \t 中身の名前（, 区切り・名前の順）
- tags.tsv: レジストリ \t タグ \t 番号（, 区切り）
- packets.tsv: 段階 向き 番号 名前
"""
import glob
import gzip
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import zipfile

SYNC_ORDER_FIELD_TO_PATH = None  # javap から作る


def read_nbt(b, i, t):
    if t == 1:
        return struct.unpack(">b", b[i:i + 1])[0], i + 1
    if t == 2:
        return struct.unpack(">h", b[i:i + 2])[0], i + 2
    if t == 3:
        return struct.unpack(">i", b[i:i + 4])[0], i + 4
    if t == 4:
        return struct.unpack(">q", b[i:i + 8])[0], i + 8
    if t == 5:
        return struct.unpack(">f", b[i:i + 4])[0], i + 4
    if t == 6:
        return struct.unpack(">d", b[i:i + 8])[0], i + 8
    if t == 7:
        n = struct.unpack(">i", b[i:i + 4])[0]
        return b[i + 4:i + 4 + n], i + 4 + n
    if t == 8:
        n = struct.unpack(">H", b[i:i + 2])[0]
        return b[i + 2:i + 2 + n].decode(), i + 2 + n
    if t == 9:
        et = b[i]
        n = struct.unpack(">i", b[i + 1:i + 5])[0]
        i += 5
        out = []
        for _ in range(n):
            v, i = read_nbt(b, i, et)
            out.append(v)
        return out, i
    if t == 10:
        d = {}
        while True:
            tt = b[i]
            i += 1
            if tt == 0:
                return d, i
            n = struct.unpack(">H", b[i:i + 2])[0]
            k = b[i + 2:i + 2 + n].decode()
            i += 2 + n
            v, i = read_nbt(b, i, tt)
            d[k] = (tt, v)
    if t == 11:
        n = struct.unpack(">i", b[i:i + 4])[0]
        return list(struct.unpack(">%di" % n, b[i + 4:i + 4 + 4 * n])), i + 4 + 4 * n
    if t == 12:
        n = struct.unpack(">i", b[i:i + 4])[0]
        return list(struct.unpack(">%dq" % n, b[i + 4:i + 4 + 8 * n])), i + 4 + 8 * n
    raise ValueError(t)


def javap(classdir, cls):
    return subprocess.run(["javap", "-c", "-p", os.path.join(classdir, cls)], capture_output=True, text=True, check=True).stdout


def packet_order(classdir, cls):
    """ProtocolInfoBuilder.addPacket の順（= 番号）を、ラムダごとに。"""
    out = javap(classdir, cls)
    res = {}
    cur = None
    for line in out.splitlines():
        m = re.match(r"\s+(?:private|public|static|final|\s)*.*\s(lambda\$\S+|<clinit>)\(", line)
        if m:
            cur = m.group(1)
            res[cur] = []
            continue
        if cur:
            m = re.search(r"Field \S+PacketTypes\.(\w+):", line)
            if m:
                res[cur].append(m.group(1))
    return {k: v for k, v in res.items() if v}


def main():
    jar, geyser, gsrc, mcd, out = sys.argv[1:6]
    os.makedirs(out, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix="java-data-")
    with zipfile.ZipFile(jar) as z:
        ver = json.loads(z.read("version.json"))
        inner_name = [n for n in z.namelist() if n.startswith("META-INF/versions/") and n.endswith(".jar")][0]
        inner_path = os.path.join(tmp, "inner.jar")
        open(inner_path, "wb").write(z.read(inner_name))
    inner = zipfile.ZipFile(inner_path)
    classdir = os.path.join(tmp, "cls")
    want = [n for n in inner.namelist() if n.startswith("net/minecraft/network/protocol/") or n in (
        "net/minecraft/resources/RegistryDataLoader.class", "net/minecraft/core/registries/Registries.class")]
    for n in want:
        if n.endswith(".class"):
            inner.extract(n, classdir)
    with open(os.path.join(out, "version.txt"), "w") as f:
        f.write(f"name\t{ver['name']}\nprotocol\t{ver['protocol_version']}\nworld_version\t{ver['world_version']}\n")

    # --- パケットの番号（登録の順）
    pk = []
    pairs = [
        ("net/minecraft/network/protocol/handshake/HandshakeProtocols.class", [("handshake", "serverbound")]),
        ("net/minecraft/network/protocol/status/StatusProtocols.class", [("status", "serverbound"), ("status", "clientbound")]),
        ("net/minecraft/network/protocol/login/LoginProtocols.class", [("login", "serverbound"), ("login", "clientbound")]),
        ("net/minecraft/network/protocol/configuration/ConfigurationProtocols.class", [("configuration", "serverbound"), ("configuration", "clientbound")]),
        ("net/minecraft/network/protocol/game/GameProtocols.class", [("play", "serverbound"), ("play", "clientbound")]),
    ]
    for cls, dirs in pairs:
        lam = packet_order(classdir, cls)
        for names in lam.values():
            d = "clientbound" if names[0].startswith("CLIENTBOUND") else "serverbound"
            st = [s for s, dd in dirs if dd == d][0]
            for i, n in enumerate(names):
                pk.append((st, d, i, n))
    with open(os.path.join(out, "packets.tsv"), "w") as f:
        for st, d, i, n in pk:
            f.write(f"{st}\t{d}\t{i}\t{n}\n")

    # --- 同期するレジストリ（RegistryDataLoader.SYNCHRONIZED_REGISTRIES の順）
    reg_paths = {}
    rout = javap(classdir, "net/minecraft/core/registries/Registries.class")
    last = None
    for line in rout.splitlines():
        m = re.search(r"// String (\S+)", line)
        if m:
            last = m.group(1)
        m = re.search(r"putstatic .*Field (\w+):Lnet/minecraft/resources/ResourceKey;", line)
        if m and last:
            reg_paths[m.group(1)] = last
            last = None
    lout = javap(classdir, "net/minecraft/resources/RegistryDataLoader.class")
    i0 = lout.index("static {};")
    seg = lout[i0:]
    sync_end = seg.index("Field SYNCHRONIZED_REGISTRIES:")
    sync_part = seg[seg.index("Field DIMENSION_REGISTRIES:"):sync_end]
    # DIMENSION の次からの、LOOT_TABLE などの静的でない（RELOADABLE）ものを除き、SYNCHRONIZED の組み立ての中にある getstatic Registries.X
    sync_fields = re.findall(r"getstatic .*Field net/minecraft/core/registries/Registries\.(\w+):", sync_part)
    # SYNCHRONIZED の組み立ては、最後の putstatic DIMENSION_REGISTRIES のあと、LOOT_TABLE などの別の表のあと
    # → SYNCHRONIZED_REGISTRIES の直前の List.of の中身だけを取る（BIOME から始まる並び）
    k = max(i for i, f in enumerate(sync_fields) if f == "BIOME")
    sync_fields = sync_fields[k:]
    data_names = [n for n in inner.namelist() if n.startswith("data/minecraft/") and n.endswith(".json")]
    regs = []
    for f in sync_fields:
        path = reg_paths[f]
        pre = f"data/minecraft/{path}/"
        entries = sorted(n[len(pre):-5] for n in data_names if n.startswith(pre) and "/" not in n[len(pre):])
        regs.append((path, entries))
    with open(os.path.join(out, "registries.tsv"), "w") as fo:
        for path, entries in regs:
            fo.write(f"minecraft:{path}\t{','.join('minecraft:' + e for e in entries)}\n")
    reg_ids = {f"minecraft:{p}": {f"minecraft:{e}": i for i, e in enumerate(es)} for p, es in regs}

    # --- minecraft-data（番号・大きさ）
    blocks = json.load(open(os.path.join(mcd, "blocks.json")))
    items = json.load(open(os.path.join(mcd, "items.json")))
    ents = json.load(open(os.path.join(mcd, "entities.json")))
    shapes = json.load(open(os.path.join(mcd, "blockCollisionShapes.json")))
    blocks.sort(key=lambda b: b["id"])
    items.sort(key=lambda b: b["id"])
    ents.sort(key=lambda b: b["id"])

    # --- ブロック: Java の状態 → 統合版
    gb = gzip.decompress(open(os.path.join(geyser, "blocks.nbt"), "rb").read())
    n = struct.unpack(">H", gb[1:3])[0]
    root, _ = read_nbt(gb, 3 + n, 10)
    mappings = root["bedrock_mappings"][1]
    state_names = []
    for b in blocks:
        props = b.get("states", [])
        vals = []
        for p in props:
            if p["type"] == "bool":
                vals.append(["true", "false"])
            elif p["type"] == "int":
                vals.append(p["values"])
            else:
                vals.append(p["values"])
        # 状態の番号は、性質の値の組を「最後の性質がいちばん速く回る」順に並べたもの
        combos = [[]]
        for v in vals:
            combos = [c + [x] for c in combos for x in v]
        assert len(combos) == b["maxStateId"] - b["minStateId"] + 1, b["name"]
        for c in combos:
            state_names.append((b["name"], ",".join(f"{p['name']}={x}" for p, x in zip(props, c))))
    assert len(state_names) == len(mappings), (len(state_names), len(mappings))
    tch = {1: "b", 2: "s", 3: "i", 8: "t"}
    with gzip.open(os.path.join(out, "blocks.tsv.gz"), "wt") as fo:
        for (name, props), m in zip(state_names, mappings):
            bname = m.get("bedrock_identifier", (8, "minecraft:" + name))[1]
            if ":" not in bname:
                bname = "minecraft:" + bname  # Geyser の表は "minecraft:" を省いていることがある
            st = m.get("state", (10, {}))[1]
            bst = ",".join(f"{k}={tch[t]}{v}" for k, (t, v) in st.items())
            fo.write(f"{name}\t{props}\t{bname}\t{bst}\n")
    with open(os.path.join(out, "block_info.tsv"), "w") as fo:
        for b in blocks:
            sh = shapes["blocks"].get(b["name"])
            if isinstance(sh, list):
                sh = sh[0]
            full = 1 if sh is not None and shapes["shapes"].get(str(sh)) == [[0, 0, 0, 1, 1, 1]] else 0
            fo.write(f"{b['id']}\t{b['name']}\t{b['minStateId']}\t{b['maxStateId']}\t{b['defaultState']}\t{b.get('emitLight', 0)}\t{b.get('filterLight', 15)}\t{1 if b.get('transparent') else 0}\t{full}\n")

    # --- アイテム
    gi = json.load(open(os.path.join(geyser, "items.json")))
    with open(os.path.join(out, "items.tsv"), "w") as fo:
        for it in items:
            g = gi.get("minecraft:" + it["name"], {})
            fo.write(f"{it['id']}\t{it['name']}\t{g.get('bedrock_identifier', 'minecraft:' + it['name'])}\t{g.get('bedrock_data', 0)}\t{it.get('stackSize', 64)}\n")

    # --- エンティティ（Geyser の VanillaEntities.java で .type(EntityType.X) の後の bedrockIdentifier / bedrockDefinition）
    src = open(os.path.join(gsrc, "VanillaEntities.java")).read()
    bdefs = {}
    bsrc = open(os.path.join(gsrc, "BedrockEntityDefinitions.java")).read()
    for m in re.finditer(r"(\w+) = BedrockEntityDefinition\.ofVanilla\(Identifier\.of\(\"(\w+)\"\)\)", bsrc):
        bdefs[m.group(1)] = "minecraft:" + m.group(2)
    over = {}
    for m in re.finditer(r"\.type\(EntityType\.(\w+)\)(.*?)\.build\(\)", src, re.S):
        body = m.group(2)
        mm = re.search(r"\.bedrockIdentifier\(\"([^\"]+)\"\)", body)
        if mm:
            over[m.group(1).lower()] = mm.group(1)
            continue
        mm = re.search(r"\.bedrockDefinition\(BedrockEntityDefinitions\.(\w+)\)", body)
        if mm:
            over[m.group(1).lower()] = bdefs[mm.group(1)]
    # ボートは buildBoat / buildChestBoat（中で BedrockEntityDefinitions.BOAT / CHEST_BOAT）
    for m in re.finditer(r"buildBoat\(\w+, EntityType\.(\w+),", src):
        over[m.group(1).lower()] = bdefs["BOAT"]
    for m in re.finditer(r"buildChestBoat\(\w+, EntityType\.(\w+),", src):
        over[m.group(1).lower()] = bdefs["CHEST_BOAT"]
    with open(os.path.join(out, "entities.tsv"), "w") as fo:
        for e in ents:
            b = over.get(e["name"], "minecraft:" + e["name"])
            fo.write(f"{e['id']}\t{e['name']}\t{b}\t{e.get('width', 0)}\t{e.get('height', 0)}\t{','.join(e.get('metadataKeys', []))}\n")

    # --- バイオーム（送る順 = registries の worldgen/biome の順）
    gbio = json.load(open(os.path.join(geyser, "biomes.json")))
    with open(os.path.join(out, "biomes.tsv"), "w") as fo:
        for i, name in enumerate(dict(regs)["worldgen/biome"]):
            fo.write(f"{i}\tminecraft:{name}\t{gbio.get('minecraft:' + name, {}).get('bedrock_id', -1)}\n")

    # --- タグ（jar の data/minecraft/tags/<レジストリ>/）。中のタグ（#）は展開する
    static_ids = {
        "minecraft:block": {"minecraft:" + b["name"]: b["id"] for b in blocks},
        "minecraft:item": {"minecraft:" + b["name"]: b["id"] for b in items},
        "minecraft:entity_type": {"minecraft:" + b["name"]: b["id"] for b in ents},
        # Fluids の登録の順（net/minecraft/world/level/material/Fluids の static の順。javap で確かめた）
        "minecraft:fluid": {"minecraft:empty": 0, "minecraft:flowing_water": 1, "minecraft:water": 2, "minecraft:flowing_lava": 3, "minecraft:lava": 4},
    }
    ids_of = dict(static_ids)
    ids_of.update(reg_ids)
    tag_dirs = {"minecraft:block": "block", "minecraft:item": "item", "minecraft:entity_type": "entity_type", "minecraft:fluid": "fluid"}
    for p, _ in regs:
        tag_dirs["minecraft:" + p] = p
    with open(os.path.join(out, "tags.tsv"), "w") as fo:
        for reg, d in tag_dirs.items():
            pre = f"data/minecraft/tags/{d}/"
            raw = {}
            for nme in data_names:
                if nme.startswith(pre):
                    raw["minecraft:" + nme[len(pre):-5]] = json.loads(inner.read(nme))["values"]
            if not raw:
                continue
            memo = {}

            def resolve(t, depth=0):
                if t in memo:
                    return memo[t]
                res = []
                for v in raw.get(t, []):
                    req = True
                    if isinstance(v, dict):
                        req = v.get("required", True)
                        v = v["id"]
                    if v.startswith("#"):
                        res += resolve(v[1:], depth + 1)
                    else:
                        if ":" not in v:
                            v = "minecraft:" + v
                        if v in ids_of[reg]:
                            res.append(ids_of[reg][v])
                        elif req:
                            print(f"tags: {reg} {t} の {v} が無い", file=sys.stderr)
                memo[t] = sorted(set(res))
                return memo[t]

            for t in sorted(raw):
                fo.write(f"{reg}\t{t}\t{','.join(map(str, resolve(t)))}\n")
    print(f"版 {ver['name']}（protocol {ver['protocol_version']}）: 状態 {len(mappings)}・アイテム {len(items)}・エンティティ {len(ents)}・レジストリ {len(regs)}・パケット {len(pk)}")


if __name__ == "__main__":
    main()
