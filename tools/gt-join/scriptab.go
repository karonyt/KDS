package main

// ScriptAPI のイベント（A）とエンティティ（B）の試験。
//   scriptab: 試験用パック（tools/gt-join/script-pack/KaroScriptAB）を入れたワールドで、チャットの「!ab〜」とブロック・豚への操作を送り、
//             パックが「KT:ab」で返す文字を確かめる。before の cancel（殴る・壊す・置く）が効くかはサーバーの側（testforblock・体力）でも見る（送られてきたブロックの更新）。

import (
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func scriptABTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(200 * time.Millisecond)
	}
	// KT: の文字に sub が全部入っているものを待つ
	seen := func(subs ...string) bool {
		return g.wait(4, func() bool {
			for _, t := range g.texts {
				if !strings.Contains(t, "KT:") {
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
		})
	}
	line := func(prefix string) string {
		g.mu.Lock()
		defer g.mu.Unlock()
		for i := len(g.texts) - 1; i >= 0; i-- {
			if strings.Contains(g.texts[i], prefix) {
				return g.texts[i]
			}
		}
		return ""
	}
	// その場所へ最後に送られてきたブロック（無ければ 0）
	last := func(x, y, z int32) uint32 {
		g.mu.Lock()
		defer g.mu.Unlock()
		return g.blocks[[3]int32{x, y, z}]
	}
	brk := func(x, y, z int32) {
		g.tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount),
			BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: protocol.BlockPos{x, y, z}, Face: 1}})})
		time.Sleep(300 * time.Millisecond)
	}
	useAir := func(slot int32) {
		g.mu.Lock()
		held := g.hot[uint32(slot)]
		g.mu.Unlock()
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: slot, Position: g.at, HeldItem: held}})
		time.Sleep(200 * time.Millisecond)
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		g.try("/gamemode creative @s")

		// ---- B: プレイヤー ----
		chat("!ab1")
		g.result(seen("KT:ab1 water=false sneak=false sprint=false swim=false glide=false climb=false", "slot=0 eff=speed:1:1 rm=true:true hp=15/20->20 lvl=3 next=", "view=true", "cam=true"),
			"Player の印（isInWater など）・addEffect/getEffect/getEffects/removeEffect・health の setCurrentValue/effectiveMax・addLevels/level・getViewDirection・inputPermissions")
		fmt.Printf("[%s]   %s\n", name, line("KT:ab1"))
		g.result(seen("KT:ab effectAdd minecraft:player speed 1"), "afterEvents.effectAdd（プレイヤー）")

		// ---- B: 豚 ----
		chat("!ab2")
		g.result(seen("KT:ab2 pig hp=10->8 max=10 dmg=true tag=ぶた fam=true vy=true eff=true valid=true rideable=true", "health"), "モブ: spawnEntity・health・type_family・applyDamage・applyImpulse/getVelocity・nameTag・addEffect・getComponents")
		fmt.Printf("[%s]   %s\n", name, line("KT:ab2"))
		g.result(seen("KT:ab spawn minecraft:pig"), "afterEvents.entitySpawn")
		g.result(seen("KT:ab hurt minecraft:pig 2 none by=-"), "afterEvents.entityHurt（applyDamage）")
		g.result(seen("KT:ab effectAdd minecraft:pig slowness 0"), "afterEvents.effectAdd（モブ）")

		// ---- A: 殴る ----
		pigs := g.find("pig")
		if len(pigs) == 0 {
			g.result(false, "豚が見えない")
			g.done()
			return
		}
		pr := pigs[len(pigs)-1]
		g.sleep(1.5) // 落ちた傷の無敵（10 tick）が切れるのを待つ
		g.attack(pr, mgl32.Vec3{0, 0.5, 0})
		g.result(seen("KT:ab atkB "+name+" -> minecraft:pig"), "beforeEvents.playerItemAttackEntity（d.ts に無い・MakeCountry が使う）")
		g.result(seen("KT:ab hit minecraft:player -> minecraft:pig"), "afterEvents.entityHitEntity")
		g.result(seen("KT:ab hurt minecraft:pig", "entityAttack by=minecraft:player"), "afterEvents.entityHurt（殴った人・cause）")
		g.sleep(1)
		chat("!ab3")
		g.result(seen("KT:ab3 shield"), "タグを付けた")
		g.attack(pr, mgl32.Vec3{0, 0.5, 0})
		g.result(seen("KT:ab hurtB cancel minecraft:pig"), "beforeEvents.entityHurt")
		g.sleep(0.5)
		chat("!ab4")
		g.result(seen("KT:ab4 same=true"), "beforeEvents.entityHurt の cancel で体力が減らない")
		g.interact(pr, 0)
		g.result(seen("KT:ab iweB minecraft:pig"), "beforeEvents.playerInteractWithEntity")
		g.result(seen("KT:ab iwe minecraft:pig"), "afterEvents.playerInteractWithEntity")

		// ---- A: 壊す・置く ----
		gx_, gz_ := fx+2, fz+2
		g.try(fmt.Sprintf("/setblock %d %d %d gold_block", gx_, fy, gz_))
		g.sleep(0.3)
		gold := last(gx_, fy, gz_)
		brk(gx_, fy, gz_)
		g.result(seen("KT:ab breakB cancel minecraft:gold_block"), "beforeEvents.playerBreakBlock")
		g.sleep(0.3)
		g.result(gold != 0 && last(gx_, fy, gz_) == gold, "playerBreakBlock の cancel で金ブロックが残る（戻しが届く）")
		dx, dz := fx+2, fz-2
		g.try(fmt.Sprintf("/setblock %d %d %d dirt", dx, fy, dz))
		g.sleep(0.3)
		dirt := last(dx, fy, dz)
		brk(dx, fy, dz)
		g.result(seen("KT:ab broke minecraft:dirt by="+name), "afterEvents.playerBreakBlock（brokenBlockPermutation）")
		g.sleep(0.3)
		air := last(dx, fy, dz)
		g.result(dirt != 0 && air != dirt, "cancel しないと壊れる")

		g.try("/replaceitem entity @s slot.hotbar 0 glass 1")
		g.hold(0)
		g.sleep(0.3)
		g.clickBlock(gx_, fy, gz_, 1, 0)
		g.result(seen("KT:ab iwbB minecraft:gold_block Up"), "beforeEvents.playerInteractWithBlock（blockFace）")
		g.result(seen("KT:ab placeB cancel minecraft:glass"), "beforeEvents.playerPlaceBlock（permutationToPlace）")
		g.sleep(0.3)
		g.result(last(gx_, fy+1, gz_) == 0 || last(gx_, fy+1, gz_) == air, "playerPlaceBlock の cancel でガラスが置かれない")
		g.try("/replaceitem entity @s slot.hotbar 0 cobblestone 1")
		g.sleep(0.3)
		g.clickBlock(gx_, fy, gz_, 1, 0)
		g.result(seen("KT:ab placed minecraft:cobblestone"), "afterEvents.playerPlaceBlock")
		g.sleep(0.3)
		g.result(last(gx_, fy+1, gz_) != 0 && last(gx_, fy+1, gz_) != air, "cancel しないと置ける")

		// ---- A: 使う・持ち替え ----
		g.try("/replaceitem entity @s slot.hotbar 1 snowball 4")
		g.hold(1)
		g.result(seen("KT:ab slot 0->1"), "afterEvents.playerHotbarSelectedSlotChange")
		g.sleep(0.3)
		useAir(1)
		g.result(seen("KT:ab use minecraft:snowball"), "afterEvents.itemUse")

		// ---- A: 爆発（before で壊すブロックを空にする）・ゲームモード ----
		g.result(seen("KT:ab gm Survival->Creative"), "afterEvents.playerGameModeChange")
		ex, ez := fx+7, fz
		g.try("/gamerule tntexplodes true")
		g.try(fmt.Sprintf("/setblock %d %d %d stone", ex, fy, ez))
		g.sleep(0.3)
		stone := last(ex, fy, ez)
		g.try(fmt.Sprintf("/setblock %d %d %d tnt", ex, fy+1, ez))
		g.try(fmt.Sprintf("/setblock %d %d %d redstone_block", ex, fy+2, ez))
		g.result(g.wait(8, func() bool {
			for _, t := range g.texts {
				if strings.Contains(t, "KT:ab expl n=0") {
					return true
				}
			}
			return false
		}), "afterEvents.explosion（setImpactedBlocks([]) のあと 0 個）")
		g.result(seen("KT:ab explB n=true"), "beforeEvents.explosion（getImpactedBlocks）")
		g.sleep(0.5)
		g.result(stone != 0 && last(ex, fy, ez) == stone, "setImpactedBlocks([]) で石が残る")

		// ---- A: 倒す・消す ----
		chat("!ab5")
		g.result(seen("KT:ab5 kill=true removed=true"), "Entity.kill・Entity.remove")
		g.result(seen("KT:ab die minecraft:pig", "loc=true"), "afterEvents.entityDie（消えた後も typeId・location）")
		g.result(seen("KT:ab removed minecraft:pig"), "afterEvents.entityRemove")

		// ---- 速さ ----
		chat("!abperf 20000")
		g.result(seen("KT:abperf n=20000"), "速く読む印 2 万回×4")
		fmt.Printf("[%s]   %s\n", name, line("KT:abperf"))
		chat("!abperf 20000")
		g.sleep(1)
		fmt.Printf("[%s]   %s\n", name, line("KT:abperf"))
		g.mu.Lock()
		for _, t := range g.texts {
			if strings.Contains(t, "KT:aberr") {
				fmt.Printf("[%s]   エラー: %s\n", name, t)
			}
		}
		g.mu.Unlock()
		g.done()
	}()
}
