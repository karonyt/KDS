// BDS のバニラのブロックのタグを書き出す（data/vanilla/<版>/block_tags.txt を作る）。
// このパックを BDS の development_behavior_packs に入れ、ワールドの world_behavior_packs.json に書いて起こす。
// content-log-console-output-enabled=true にして、ログの "TAGS minecraft:名前 タグ,タグ" の行を集める:
//   grep -o "TAGS minecraft:.*" bds.log | sed 's/^TAGS minecraft://' | awk 'NF>=2' | sort > block_tags.txt
// タグは既定の状態（permutation）のもの。
import { world, system, BlockTypes, BlockPermutation } from "@minecraft/server";
world.afterEvents.worldLoad.subscribe(() => {
  system.run(() => {
    let n = 0;
    for (const t of BlockTypes.getAll()) {
      let tags = [];
      try { tags = BlockPermutation.resolve(t.id).getTags(); } catch (e) { tags = ["!err"]; }
      console.warn(`TAGS ${t.id} ${tags.join(",")}`);
      n++;
    }
    console.warn(`TAGS-END ${n}`);
  });
});
