// karo-server の ScriptAPI の試験（gt-join scriptab）: イベント（A）とエンティティ（B）。結果は「KT:ab」で始まる文字でプレイヤーへ返す。
import { world, system, EffectTypes } from "@minecraft/server";

const say = (p, s) => p.sendMessage("KT:" + s);
const all = (s) => { for (const p of world.getPlayers()) say(p, s); };
let pig;
let hpBefore = -1;

// ---- B: エンティティ ----
function ab1(p) {
    const hp = p.getComponent("health");
    p.addEffect("speed", 200, { amplifier: 1, showParticles: false });
    const g = p.getEffect("minecraft:speed");
    const n = p.getEffects().length;
    const rm = p.removeEffect("speed");
    const gone = p.getEffect("speed") === undefined;
    hp.setCurrentValue(15);
    const hp15 = hp.currentValue;
    hp.resetToMaxValue();
    p.addLevels(3);
    const v = p.getViewDirection();
    const ok = Math.abs(Math.hypot(v.x, v.y, v.z) - 1) < 1e-6;
    const mv = p.inputInfo.getMovementVector();
    say(p, `ab1 water=${p.isInWater} sneak=${p.isSneaking} sprint=${p.isSprinting} swim=${p.isSwimming} glide=${p.isGliding} climb=${p.isClimbing} fly=${p.isFlying}` +
        ` slot=${p.selectedSlotIndex} eff=${g?.typeId}:${g?.amplifier}:${n} rm=${rm}:${gone} hp=${hp15}/${hp.effectiveMax}->${hp.currentValue} lvl=${p.level} next=${p.totalXpNeededForNextLevel}` +
        ` view=${ok} move=${mv.x},${mv.y} cam=${p.inputPermissions.isPermissionCategoryEnabled(1)} ground=${p.isOnGround}`);
}

function ab2(p) {
    const l = p.location;
    pig = p.dimension.spawnEntity("minecraft:pig", { x: l.x + 2, y: l.y, z: l.z });
    if (!pig) return say(p, "ab2 nopig");
    pig.addTag("abpig");
    pig.nameTag = "ぶた";
    const hp = pig.getComponent("minecraft:health");
    const h0 = hp.currentValue;
    const fam = pig.getComponent("type_family")?.hasTypeFamily("pig");
    const dmg = pig.applyDamage(2);
    const h1 = hp.currentValue;
    pig.applyImpulse({ x: 0, y: 0.5, z: 0 });
    const vy = pig.getVelocity().y;
    const eff = pig.addEffect("slowness", 100) !== undefined && pig.getEffects().length === 1;
    const comps = pig.getComponents().map((c) => c.typeId.replace("minecraft:", "")).sort().join(",");
    say(p, `ab2 pig hp=${h0}->${h1} max=${hp.effectiveMax} dmg=${dmg} tag=${pig.nameTag} fam=${fam} vy=${vy > 0} eff=${eff} valid=${pig.isValid} rideable=${pig.getComponent("rideable") !== undefined} comps=${comps}`);
}

function ab3(p) {
    pig.addTag("abshield");
    hpBefore = pig.getComponent("health").currentValue;
    say(p, `ab3 shield hp=${hpBefore}`);
}

function ab4(p) {
    const hp = pig.getComponent("health").currentValue;
    say(p, `ab4 same=${hp === hpBefore} hp=${hp}`);
    pig.removeTag("abshield");
}

function ab5(p) {
    const k = pig.kill();
    const l = p.location;
    const pig2 = p.dimension.spawnEntity("minecraft:pig", { x: l.x - 2, y: l.y, z: l.z });
    pig2.addTag("abremove");
    pig2.remove();
    say(p, `ab5 kill=${k} removed=${pig2.isValid === false}`);
}

// 毎 tick 何度も読むもの（速さを測る。KARO_SCRIPT_STATS と一緒に）
function abperf(p, n) {
    const t0 = Date.now();
    let c = 0;
    for (let i = 0; i < n; i++) {
        if (p.isOnGround) c++;
        if (p.isSneaking) c++;
        if (p.isInWater) c++;
        c += p.selectedSlotIndex;
    }
    say(p, `abperf n=${n} ms=${Date.now() - t0} c=${c >= 0}`);
}

world.beforeEvents.chatSend.subscribe((ev) => {
    const m = ev.message;
    if (!m.startsWith("!ab")) return;
    ev.cancel = true;
    const p = ev.sender;
    system.run(() => {
        try {
            const [c, a] = m.split(" ");
            ({ "!ab1": ab1, "!ab2": ab2, "!ab3": ab3, "!ab4": ab4, "!ab5": ab5 })[c]?.(p);
            if (c === "!abperf") abperf(p, +a || 10000);
        } catch (e) {
            say(p, `aberr ${m} ${e}`);
        }
    });
});

// ---- A: イベント ----
world.afterEvents.entitySpawn.subscribe((ev) => { if (ev.entity.typeId === "minecraft:pig") all(`ab spawn ${ev.entity.typeId} ${ev.cause}`); });
world.afterEvents.effectAdd.subscribe((ev) => { all(`ab effectAdd ${ev.entity.typeId} ${ev.effect.typeId} ${ev.effect.amplifier}`); });
world.afterEvents.entityHurt.subscribe((ev) => {
    all(`ab hurt ${ev.hurtEntity.typeId} ${ev.damage} ${ev.damageSource.cause} by=${ev.damageSource.damagingEntity?.typeId ?? "-"}`);
});
world.beforeEvents.entityHurt.subscribe((ev) => {
    if (ev.hurtEntity.hasTag("abshield")) {
        ev.cancel = true;
        all(`ab hurtB cancel ${ev.hurtEntity.typeId}`);
    }
});
world.afterEvents.entityHitEntity.subscribe((ev) => { all(`ab hit ${ev.damagingEntity.typeId} -> ${ev.hitEntity.typeId}`); });
world.beforeEvents.playerItemAttackEntity.subscribe((ev) => { all(`ab atkB ${ev.player.name} -> ${ev.target.typeId}`); });
world.afterEvents.entityDie.subscribe((ev) => { all(`ab die ${ev.deadEntity.typeId} ${ev.damageSource.cause} loc=${ev.deadEntity.location !== undefined}`); });
world.beforeEvents.entityRemove.subscribe((ev) => { if (ev.removedEntity.hasTag("abremove")) all(`ab removeB ${ev.removedEntity.typeId}`); });
world.afterEvents.entityRemove.subscribe((ev) => { if (ev.typeId === "minecraft:pig") all(`ab removed ${ev.typeId}`); });
world.beforeEvents.playerBreakBlock.subscribe((ev) => {
    if (ev.block.typeId === "minecraft:gold_block") {
        ev.cancel = true;
        all(`ab breakB cancel ${ev.block.typeId}`);
    }
});
world.afterEvents.playerBreakBlock.subscribe((ev) => { all(`ab broke ${ev.brokenBlockPermutation?.type.id} by=${ev.player.name}`); });
world.beforeEvents.playerPlaceBlock.subscribe((ev) => {
    if (ev.permutationToPlace?.type.id === "minecraft:glass") {
        ev.cancel = true;
        all(`ab placeB cancel ${ev.permutationToPlace.type.id}`);
    }
});
world.afterEvents.playerPlaceBlock.subscribe((ev) => { all(`ab placed ${ev.block.typeId}`); });
world.beforeEvents.playerInteractWithBlock.subscribe((ev) => { if (ev.block.typeId === "minecraft:gold_block") all(`ab iwbB ${ev.block.typeId} ${ev.blockFace}`); });
world.beforeEvents.playerInteractWithEntity.subscribe((ev) => { all(`ab iweB ${ev.target.typeId}`); });
world.afterEvents.playerInteractWithEntity.subscribe((ev) => { all(`ab iwe ${ev.target.typeId}`); });
world.afterEvents.itemUse.subscribe((ev) => { all(`ab use ${ev.itemStack?.typeId}`); });
world.afterEvents.playerHotbarSelectedSlotChange.subscribe((ev) => { all(`ab slot ${ev.previousSlotSelected}->${ev.newSlotSelected}`); });
world.afterEvents.playerGameModeChange.subscribe((ev) => { all(`ab gm ${ev.fromGameMode}->${ev.toGameMode}`); });
world.beforeEvents.explosion.subscribe((ev) => {
    const n = ev.getImpactedBlocks().length;
    ev.setImpactedBlocks([]);
    all(`ab explB n=${n > 0}`);
});
world.afterEvents.explosion.subscribe((ev) => { all(`ab expl n=${ev.getImpactedBlocks().length}`); });
