#!/usr/bin/env python3
"""version.json と、出どころを書いた SOURCE（data/ の中の説明）を書く。tools/build-all.sh の最後の段。

    python3 -I tools/build-all/write-meta.py <stage の data> <vanilla/1.26.66> <BDS の版> <dragonfly の commit> <pmmp の commit> <Geyser mappings の commit>
        <minecraft-data bedrock の commit> <minecraft-data pc の commit> <bedrock-samples の tag> <gophertunnel の tag> <gophertunnel のフォルダ>
protocol は gophertunnel の minecraft/protocol/info.go の CurrentProtocol（BDS $版 のプロトコル。capture-bds が同じものを使う）。
"""
import json, os, re, sys

stage, van, bds, df, schema, gmap, mdb, mdp, samples, gt, gtdir = sys.argv[1:12]
info = open(os.path.join(gtdir, "minecraft/protocol/info.go")).read()
protocol = int(re.search(r"CurrentProtocol\s*=\s*(\d+)", info).group(1))
game = ".".join(bds.split(".")[:3])
vdir = os.path.join(stage, van)
ver = {
    "game_version": game,
    "protocol": protocol,
    "bds": bds,
    "sources": {
        "bds/*.bin": f"公式 BDS {bds} が入室時に送ったパケットの中身（tools/capture-bds で写した）",
        "block_states.nbt": "dragonfly server/world/block_states.nbt（BDS は状態の一覧を送らないため）",
        "data_driven_blocks.nbt": "dragonfly server/world/data_driven_blocks.nbt",
        "protocol": f"gophertunnel minecraft/protocol/info.go ({gt})",
    },
    "dragonfly_commit": df,
}
with open(os.path.join(vdir, "version.json"), "w") as f:
    json.dump(ver, f, indent=2, ensure_ascii=False)
    f.write("\n")
with open(os.path.join(vdir, "SOURCE"), "w") as f:
    f.write(f"""このフォルダは tools/build-all.sh が作った（手で直さない）。入力は版・commit を固定してある。
dragonfly {df}（df-mc/dragonfly・MIT）: dragonfly.json（tools/df-export）・block_states.nbt・data_driven_blocks.nbt・LICENSE
minecraft-data (PrismarineJS, MIT) {mdb} data/bedrock/1.26.60: blocks.json・blockStates.json・blockCollisionShapes.json・items.json — tools/fix-block-props.py で dragonfly に無いブロックの性質を埋めた
BDS {bds}（公式 Linux 版。手元にあるか、EULA に同意して取る）: bp/（behavior_packs の展開）・bds/*.bin・commands.json・recipes.json・block_tags.txt・item_lockeys.json・sulfur_archetypes.json・en_US.lang.gz・features.json.gz・ambient_sounds.json・biomes・foods・furnace・mobs・spawn_groups
Java 版 server.jar 26.3 / 1.21.11（Mojang・データとして読むだけ）: worldgen.json.gz・structures.json.gz
Mojang/bedrock-samples {samples}（resource_pack の JSON だけ）: ../../java/26.3/fx_*.tsv の元
""")
with open(os.path.join(stage, "java/26.3/SOURCE.txt"), "w") as f:
    f.write(f"""Java 版 26.3（protocol 777）の表。tools/build-all.sh が tools/java-data.py・java-fx-data.py・java-lang.py で作る（手で直さない）。
元:
- Mojang の server.jar 26.3（パケットの番号・レジストリ・タグ・ブロックの状態の並び）。クラスと data/ をデータとして読んだだけ（動かしていない。--reports のデータ生成だけは別に動かす）。
- GeyserMC/mappings {gmap}（MIT）: blocks.nbt（Java の状態 → 統合版の状態）・items.json・biomes.json・sounds.json・particles.json。
- GeyserMC/Geyser（MIT）: VanillaEntities.java・BedrockEntityDefinitions.java（エンティティの統合版の名前）。
- PrismarineJS/minecraft-data（MIT）{mdp}: エンティティの metadata の並び・ブロックの光の値・アイテムの重なる数。
- Mojang/bedrock-samples {samples}: 統合版の音・ブロックの定義名。
../custom-entities.tsv・entity-models.tsv・entity-skins.tsv は Mojang 由来ではない（KaroEarth のアドオン向けの表。tools/build-all/static/java/）。
""")
with open(os.path.join(stage, "block_upgrade/SOURCE"), "w") as f:
    f.write(f"https://github.com/pmmp/BedrockBlockUpgradeSchema commit {schema} (CC0-1.0)\n"
            "nbt_upgrade_schema/*.json を番号順に 1 つの配列にまとめたもの（src/world/upgrade.rs が読む）。\n"
            "id_meta_1.12.0.bin: 同じ commit の id_meta_to_nbt/1.12.0.bin（1.12 の 名前+meta → 状態）。\n"
            "legacy_id_map.json: 同じ commit の block_legacy_id_map.json を 数字 → 名前 に裏返したもの（1.13 より前の数字の ID）。\n")
print("version.json・SOURCE を書いた（protocol", protocol, "）")
