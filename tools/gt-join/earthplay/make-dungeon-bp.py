#!/usr/bin/env python3
"""make-dungeon-bp.py <Earth の BP の写し> <作る場所>: ダンジョン鯖（role dungeon）として起こす試験用の BP を作る。

本物のアドオンは直さない。写しの karoearth/scripts/index.js だけを置き換え、ほかは元へのシンボリックリンク。
入れるもの（どれも試験の見張り用。アドオンの働きは変えない。epdbg:* は運営の操作の代わり）:
- role "earth"→"dungeon"・serverId "karoearth-main"→"hunterdungeon"（偽 Core の FAKE_DUNGEON と組む）
- [EPDBG] ログ: 近接の当たり（cannot melee / melee ready）・敵の HP の減り（dmg 前→後）・スキルの対象なし（周りの敵と目の向き）
  動的プロパティはパックごとなので、プローブのパックからは敵の HP が読めないため
- scriptevent epdbg:open（その門の階のノルマを 0 に。ボス部屋を開ける）・epdbg:boss（ボス部屋の真ん中へ飛ぶ）
  雑魚 1/4 のノルマ（E 級 560 部屋で 258 体）を bot で倒し切らずにボス戦を試すため
"""
import os
import sys

src, dst = sys.argv[1], sys.argv[2]
os.makedirs(os.path.join(dst, "karoearth", "scripts"), exist_ok=True)
for name in os.listdir(src):
    if name != "karoearth" and not os.path.exists(os.path.join(dst, name)):
        os.symlink(os.path.join(src, name), os.path.join(dst, name))
for name in os.listdir(os.path.join(src, "karoearth")):
    if name != "scripts" and not os.path.exists(os.path.join(dst, "karoearth", name)):
        os.symlink(os.path.join(src, "karoearth", name), os.path.join(dst, "karoearth", name))
for name in os.listdir(os.path.join(src, "karoearth", "scripts")):
    if name != "index.js" and not os.path.exists(os.path.join(dst, "karoearth", "scripts", name)):
        os.symlink(os.path.join(src, "karoearth", "scripts", name), os.path.join(dst, "karoearth", "scripts", name))

s = open(os.path.join(src, "karoearth", "scripts", "index.js"), encoding="utf-8").read()


def sub(old, new, count=1):
    global s
    n = s.count(old)
    if n != count:
        sys.exit(f"見つからない（{n} 個）: {old[:80]}")
    s = s.replace(old, new)


ROLE = '\trole: "earth",\n\tserverId: "karoearth-main",'
if ROLE not in s:
    sys.exit("role の行が見つからない")
s = s.replace(ROLE, '\trole: "dungeon",\n\tserverId: "hunterdungeon",')
sub('''		if (playerAttackingMonster && !canMeleeDamageMonster(attacker)) return;''',
    '''		if (playerAttackingMonster && !canMeleeDamageMonster(attacker)) { console.warn(`[EPDBG] cannot melee ${attacker.typeId}`); return; }
		if (playerAttackingMonster) console.warn(`[EPDBG] melee ${target.typeId} ready=${playerAttackReady(attacker.id, system.currentTick)} cls=${meleeWeaponClass(heldMainhand(attacker))}`);''')
sub('''	const next = current - damage;
	raidMonsterDamage(entity, player, Math.min(current, damage), current, options.skillId);''',
    '''	const next = current - damage;
	console.warn(`[EPDBG] dmg ${entity.typeId} ${current}->${next} dmg=${damage} raw=${rawDamage} skill=${options.skillId ?? ""}`);
	raidMonsterDamage(entity, player, Math.min(current, damage), current, options.skillId);''')
sub('''	if (!executeSkill(player, skill)) {
		if (!auto) player.sendMessage(raw("§7対象が見つかりません。"));''',
    '''	if (!executeSkill(player, skill)) {
		try {
			const h = player.getHeadLocation(), v = player.getViewDirection();
			const ms = player.dimension.getEntities({ location: h, maxDistance: 8, tags: ["karoearth_dungeon_mob"] }).map((e) => { let hd; try { hd = e.getHeadLocation(); } catch {} return `${e.typeId}@${e.location.x.toFixed(1)},${e.location.y.toFixed(1)},${e.location.z.toFixed(1)} head=${hd ? hd.y.toFixed(2) : "?"}`; });
			console.warn(`[EPDBG] skill ${skill.id} no target head=${h.x.toFixed(1)},${h.y.toFixed(2)},${h.z.toFixed(1)} view=${v.x.toFixed(2)},${v.y.toFixed(2)},${v.z.toFixed(2)} wall=${wallDistance(player, 8)} mobs=${ms.join(" | ")}`);
		} catch (e) { console.warn(`[EPDBG] skill dbg ${e}`); }
		if (!auto) player.sendMessage(raw("§7対象が見つかりません。"));''')
sub('const FLOOR_CLEAR_SHARE = .25;', '''const FLOOR_CLEAR_SHARE = .25;
system.afterEvents.scriptEventReceive.subscribe((ev) => {
	if (ev.id !== "epdbg:boss" && ev.id !== "epdbg:open") return;
	const p = ev.sourceEntity, st = p ? instances.get(playerGate.get(p.id)) : void 0;
	if (!st) { console.warn("[EPDBG] no gate state"); return; }
	if (ev.id === "epdbg:open") { floorQuotas.set(st.gate.id, floorQuotaFor(st).map(() => 0)); console.warn("[EPDBG] quotas opened"); return; }
	const c = roomCenter(st, st.layout.bossRoomId, 1);
	console.warn(`[EPDBG] boss room ${JSON.stringify(c)}`);
	p.teleport(c);
});''')
open(os.path.join(dst, "karoearth", "scripts", "index.js"), "w", encoding="utf-8").write(s)
print("作った:", dst)
