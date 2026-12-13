package main

// karo だけのイベント（担当 C: 傷・飛び道具・ワープ・湧き・チャンク）の試験。
//   kevdmg: 試験用パック（tools/gt-join/script-pack/KaroScriptKC）を入れたワールドで、
//           ゾンビを殴る（entityDamage の weapon・isCritical・書き換え・取消）、雪玉・矢（projectileHit・正式の projectileHitBlock）、
//           エンダーパール（playerWarp の before・after・行き先の書き換え・取消）、ポータル（playerPortal の取消）、
//           /summon・スポーンエッグ（entitySpawn の before・取消）、遠くへ飛んでチャンクの読み込み・手放し（chunkLoad・chunkUnload）を起こし、
//           パックが「KT:kc」で返す文字を確かめる。
//   走らせ方: script-pack/run.sh 60 kevdmg pack:78177b36-a59a-46a9-af95-9399c5b61bc4

import (
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kevDmgTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(200 * time.Millisecond)
	}
	mark := 0
	setMark := func() {
		g.mu.Lock()
		mark = len(g.texts)
		g.mu.Unlock()
	}
	// 「KT:kc」で始まり subs を全部含む文字（mark より後。g.mu を持って呼ぶ）
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:kc") {
				continue
			}
			all := true
			for _, s := range subs {
				if !strings.Contains(t, s) {
					all = false
					break
				}
			}
			if all {
				return true
			}
		}
		return false
	}
	seenIn := func(secs float64, subs ...string) bool { return g.wait(secs, func() bool { return has(subs...) }) }
	seen := func(subs ...string) bool { return seenIn(4, subs...) }
	notSeen := func(secs float64, subs ...string) bool { return !seenIn(secs, subs...) }
	flag := func(n string, on bool) {
		v := "off"
		if on {
			v = "on"
		}
		chat("!flag " + n + " " + v)
		seen("flag " + n)
	}

	go func() {
		defer g.done()
		g.result(seenIn(10, "ready true"), "globalThis.karo がある")
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		g.try("/gamemode creative @s")
		g.try("/time set midnight")
		g.try("/gamerule domobspawning false")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-8, fy-1, fz-8, fx+8, fy-1, fz+12))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+8, fy+8, fz+12))
		// 南（向き 0 の正面）6 ブロック先に壁
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-3, fy, fz+6, fx+3, fy+4, fz+6))
		g.try("/kill @e[type=!player]")
		g.try("/clear @s")
		g.sleep(1)

		// ---- 傷: ゾンビを剣で殴る（weapon・raw と防具の後・書き換え）----
		setMark()
		g.try(fmt.Sprintf("/summon zombie %d %d %d", fx, fy, fz+2))
		g.try("/give @s diamond_sword")
		g.hold(0)
		g.sleep(1)
		z := g.find("zombie")
		g.result(len(z) == 1, "ゾンビを出した")
		if len(z) == 1 {
			flag("dmgset", true)
			g.attack(z[0], mgl32.Vec3{0, 1, 0})
			g.result(seen("dmg minecraft:zombie entityAttack w=minecraft:diamond_sword crit=false by=minecraft:player", "set1.5"), "karo.beforeEvents.entityDamage（weapon・cause・damagingEntity）")
			g.result(seen("hurt minecraft:zombie 1.5"), "entityDamage の damage の書き換えが効く（正式 entityHurt の after が 1.5）")
			flag("dmgset", false)
			// 無敵時間（10 tick）が明けてから、取消
			g.sleep(1)
			setMark()
			flag("dmgcancel", true)
			g.attack(z[0], mgl32.Vec3{0, 1, 0})
			g.result(seen("dmg minecraft:zombie", "cancel"), "entityDamage の cancel")
			g.result(notSeen(1.5, "hurt minecraft:zombie"), "取消すと傷を受けない（entityHurt の after が無い）")
			flag("dmgcancel", false)
			// 落ちながら殴る（クリティカル）
			g.sleep(1)
			setMark()
			g.stand(home.Add(mgl32.Vec3{0, 1.5, 0}))
			g.sleep(0.2)
			for _, y := range []float32{1.3, 1.0, 0.7} {
				g.stand(home.Add(mgl32.Vec3{0, y, 0}))
				time.Sleep(60 * time.Millisecond)
			}
			g.attack(z[0], mgl32.Vec3{0, 1, 0})
			g.result(seen("dmg minecraft:zombie", "crit=true"), "entityDamage の isCritical（落ちながら）")
			g.stand(home)
			g.sleep(0.5)
		}
		g.try("/kill @e[type=zombie]")
		g.try("/clear @s")

		// ---- 飛び道具: 雪玉を壁へ（before・正式の projectileHitBlock も出る）----
		setMark()
		g.try("/give @s snowball 4")
		g.hold(0)
		g.sleep(0.3)
		g.clickAir(0)
		g.result(seen("proj minecraft:snowball src=minecraft:player ent=- blk=minecraft:stone face=North cancel=false"), "karo.beforeEvents.projectileHit（雪玉・壁・面）")
		g.result(seen("phb minecraft:snowball minecraft:stone"), "正式 projectileHitBlock が投げ物でも出る（12/8 直した）")
		setMark()
		flag("projcancel", true)
		g.clickAir(0)
		g.result(seen("proj minecraft:snowball", "cancel=true"), "projectileHit の cancel")
		g.result(notSeen(1.5, "phb minecraft:snowball"), "取消すると正式の projectileHitBlock も出ない（その場で消える）")
		flag("projcancel", false)
		g.try("/clear @s")

		// ---- 矢: 弓で撃って取消 ----
		setMark()
		g.try("/give @s bow")
		g.try("/give @s arrow 4")
		g.hold(0)
		g.sleep(0.3)
		flag("projcancel", true)
		g.clickAir(0)
		g.sleep(1.2)
		g.releaseItem(0)
		g.result(seen("proj minecraft:arrow src=minecraft:player", "blk=minecraft:stone", "cancel=true"), "projectileHit（矢）の cancel")
		g.result(notSeen(1.5, "phb minecraft:arrow"), "取消した矢は刺さらない（projectileHitBlock なし）")
		flag("projcancel", false)
		g.try("/clear @s")

		// ---- エンダーパール ----
		setMark()
		g.try("/gamemode survival @s")
		g.try("/give @s ender_pearl 4")
		g.hold(0)
		g.sleep(0.3)
		flag("warpup", true)
		g.clickAir(0)
		g.result(seen("warpB EnderPearl cancel=false"), "karo.beforeEvents.playerWarp（パール）")
		g.result(seen("warp EnderPearl to="), "karo.afterEvents.playerWarp（パール。toLocation を 3 上げた）")
		flag("warpup", false)
		g.try(fmt.Sprintf("/tp @s %d %d %d", fx, fy, fz))
		g.stand(home)
		g.sleep(1)
		setMark()
		flag("warpcancel", true)
		g.clickAir(0)
		g.result(seen("warpB EnderPearl cancel=true"), "playerWarp の cancel")
		g.result(notSeen(1.5, "warp EnderPearl to="), "取消すると飛ばない（after なし）")
		flag("warpcancel", false)
		g.try("/gamemode creative @s")
		g.try("/clear @s")
		g.try(fmt.Sprintf("/tp @s %d %d %d", fx, fy, fz))
		g.stand(home)
		g.sleep(0.5)

		// ---- ポータル（パックはいつも止める）----
		setMark()
		g.try(fmt.Sprintf("/setblock %d %d %d end_portal", fx+2, fy, fz))
		g.stand(home.Add(mgl32.Vec3{2, 0, 0}))
		g.result(seen("portal End minecraft:overworld->minecraft:the_end"), "karo.beforeEvents.playerPortal（エンドポータル）")
		g.result(notSeen(1.5, "dimchg"), "取消すると次元を移らない")
		g.stand(home)
		g.try(fmt.Sprintf("/setblock %d %d %d air", fx+2, fy, fz))
		g.sleep(0.5)

		// ---- 湧く: /summon の豚は止める・羊は通す ----
		setMark()
		ok := g.try(fmt.Sprintf("/summon pig %d %d %d", fx+1, fy, fz+1))
		g.result(seen("spawnB minecraft:pig Command minecraft:overworld cancel=true"), "karo.beforeEvents.entitySpawn（/summon・Command）")
		g.result(!ok && len(g.find("pig")) == 0, "取消すると /summon は失敗して豚は出ない")
		g.try(fmt.Sprintf("/summon sheep %d %d %d", fx+1, fy, fz+1))
		g.result(seen("spawnB minecraft:sheep Command", "cancel=false"), "entitySpawn（止めない物）")
		g.sleep(0.5)
		g.result(len(g.find("sheep")) == 1, "止めない物は出る")
		// スポーンエッグの牛は止める
		setMark()
		g.try("/gamemode survival @s")
		g.try("/give @s cow_spawn_egg 2")
		g.hold(0)
		g.sleep(0.3)
		g.clickBlock(fx-2, fy-1, fz, 1, 0)
		g.result(seen("spawnB minecraft:cow SpawnEgg", "cancel=true"), "entitySpawn（スポーンエッグ・SpawnEgg）")
		g.sleep(0.5)
		g.result(len(g.find("cow")) == 0 && g.slotCount(0) == 2, "取消すると牛は出ず、卵は減らない")
		g.try("/gamemode creative @s")
		g.try("/kill @e[type=!player]")

		// ---- チャンク: 遠くへ飛ぶ ----
		setMark()
		chat("!chunks0")
		far := home.Add(mgl32.Vec3{400, 40, 0})
		g.try(fmt.Sprintf("/tp @s %d %d %d", fx+400, fy+40, fz))
		g.stand(far)
		g.sleep(6)
		chat("!chunks")
		g.result(seen("chunks load=true unload=true"), "karo.afterEvents.chunkLoad・chunkUnload（遠くへ飛んだ）")
		g.try(fmt.Sprintf("/tp @s %d %d %d", fx, fy, fz))
		g.stand(home)
	}()
	time.Sleep(1 * time.Second)
}
