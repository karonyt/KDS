// karo-server の karo だけのイベント（担当 E: 作業台・取引・寝る・落とす）の試験（gt-join kevwork）。起きたことを「KT:kw …」で返す。
// 動き方はチャットの「!mode <名前>」で変える（none・craftRewrite・craftCancel・dropCancel・sleepCancel・tradeRewrite・furnaceCancel）。
import { world, system, ItemStack } from "@minecraft/server";

const say = (s) => world.sendMessage("KT:kw " + s);
const k = globalThis.karo;
let mode = "none";
if (!k) {
    system.run(() => say("nokaro"));
} else {
    const A = k.afterEvents, B = k.beforeEvents;
    const it = (i) => (i ? `${i.typeId}x${i.amount}` : "-");
    // ---- 作業台 ----
    B.playerCraft.subscribe((e) => {
        say(`craftB ${e.recipeId} ${it(e.result)} block=${e.block?.typeId ?? "-"}`);
        if (mode === "craftCancel") e.cancel = true;
        if (mode === "craftRewrite") e.result = new ItemStack("minecraft:diamond", e.result.amount);
    });
    world.afterEvents.playerCraftRecipe?.subscribe((e) => say(`crafted ${it(e.itemStack ?? e.item)}`));
    // ---- 金床（名前を付け直す）----
    B.anvilUse.subscribe((e) => {
        say(`anvilB ${it(e.left)} right=${it(e.right)} name=${e.name} cost=${e.levelCost}`);
        if (e.name) e.name = "Karo " + e.name;
    });
    A.anvilUse.subscribe((e) => say(`anvil ${it(e.result)} name=${e.result.nameTag} evname=${e.name}`));
    // ---- 砥石（経験値を書き換える）----
    B.grindstoneUse.subscribe((e) => { say(`grindB ${e.inputs.map(it).join(",")} -> ${it(e.result)} xp=${e.experience}`); e.experience = 7; });
    A.grindstoneUse.subscribe((e) => say(`grind xp=${e.experience}`));
    // ---- エンチャント ----
    B.itemEnchant.subscribe((e) => say(`enchB ${it(e.itemStack)} ${e.enchantments.map((x) => `${x.type.id}:${x.level}`).join(",")} cost=${e.levelCost}`));
    A.itemEnchant.subscribe((e) => say(`ench ${it(e.result)} block=${e.block?.typeId}`));
    // ---- 取引 ----
    B.villagerTrade.subscribe((e) => {
        say(`tradeB ${e.entity?.typeId} ${e.inputs.map(it).join(",")} -> ${it(e.result)}`);
        if (mode === "tradeRewrite") e.result = new ItemStack("minecraft:diamond", 1);
    });
    A.villagerTrade.subscribe((e) => say(`trade ${it(e.result)}`));
    // ---- かまど・醸造 ----
    B.furnaceTake.subscribe((e) => { say(`furnaceB ${it(e.itemStack)} block=${e.block?.typeId}`); if (mode === "furnaceCancel") e.cancel = true; });
    A.furnaceTake.subscribe((e) => say(`furnace ${it(e.itemStack)}`));
    A.brewComplete.subscribe((e) => say(`brew ${e.items.map(it).join(",")} block=${e.block?.typeId}`));
    // ---- ベッド ----
    B.playerSleep.subscribe((e) => { say(`sleepB ${e.block?.typeId}`); if (mode === "sleepCancel") e.cancel = true; });
    A.playerSleep.subscribe((e) => say(`sleep ${e.player.name}`));
    A.playerWake.subscribe((e) => say(`wake ${e.reason}`));
    // ---- 落とす ----
    B.playerItemDrop.subscribe((e) => { say(`dropB ${it(e.itemStack)} slot=${e.slot}`); if (mode === "dropCancel") e.cancel = true; });
    world.afterEvents.chatSend.subscribe((e) => {
        if (e.message.startsWith("!mode ")) { mode = e.message.slice(6); say(`mode ${mode}`); }
    });
    system.run(() => say(`ready ${k.isKaro}`));
}
