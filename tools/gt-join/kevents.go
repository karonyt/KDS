package main

// karo だけのイベント（globalThis.karo）の試験。
//   kevents: 試験用パック（tools/gt-join/script-pack/KaroScriptKE）を入れたワールドで、入力の印・持ち替え・装備・経験値・掘る・範囲・
//            チャンク・足のブロック・着地・近く・tickEnd を実際に起こし、パックが「KT:ke」で返す文字を確かめる。
//            正式の playerButtonInput（押した・離した）と InputInfo（getButtonState・getMovementVector・lastInputModeUsed）も見る。
//   走らせ方: script-pack/run.sh 40 kevents pack:eb4823ea-e3a9-4c8e-91e4-d4d283945a9c

import (
	"fmt"
	"math"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kEventsTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	// 位置と入力の印は、ここの pump が 50 ms ごとに送る（g.input は印を送らないので止める）
	g.quiet = true
	var im sync.Mutex
	held := map[int]bool{}
	var pulses []int
	var acts []protocol.PlayerBlockAction
	mv := mgl32.Vec2{}
	send := func() {
		im.Lock()
		f := protocol.NewInputFlags(packet.InputFlagCount)
		for b, on := range held {
			if on {
				f.Set(b)
			}
		}
		for _, b := range pulses {
			f.Set(b)
		}
		pulses = nil
		pk := &packet.PlayerAuthInput{Position: g.at, MoveVector: mv, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair}
		if len(acts) > 0 {
			f.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option(acts)
			acts = nil
		}
		pk.InputData = f
		g.tick++
		pk.Tick = g.tick
		im.Unlock()
		_ = conn.WritePacket(pk)
	}
	stop := make(chan struct{})
	go func() {
		for {
			select {
			case <-stop:
				return
			case <-time.After(50 * time.Millisecond):
				send()
			}
		}
	}()
	setHeld := func(on bool, bs ...int) {
		im.Lock()
		for _, b := range bs {
			held[b] = on
		}
		im.Unlock()
	}
	pulse := func(bs ...int) {
		im.Lock()
		pulses = append(pulses, bs...)
		im.Unlock()
	}
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(200 * time.Millisecond)
	}
	// 「KT:ke」で始まり subs を全部含む文字（mark より後に来た物）
	mark := 0
	setMark := func() {
		g.mu.Lock()
		mark = len(g.texts)
		g.mu.Unlock()
	}
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:ke") {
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
	// 歩く（1 回に 0.4 ブロック。動きの検査に止められない速さ）
	walk := func(to mgl32.Vec3) {
		for {
			cur := g.at.Sub(mgl32.Vec3{0, 1.62, 0})
			d := to.Sub(cur)
			if d.Len() < 0.05 {
				return
			}
			if d.Len() > 0.4 {
				d = d.Normalize().Mul(0.4)
			}
			g.at = cur.Add(d).Add(mgl32.Vec3{0, 1.62, 0})
			time.Sleep(60 * time.Millisecond)
		}
	}

	go func() {
		defer close(stop)
		defer g.done()
		g.result(seenIn(10, "ready true 66"), "globalThis.karo がある（isKaro・inputButtons 66 個）")
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		g.try("/gamemode creative @s")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-8, fy-1, fz-8, fx+24, fy-1, fz+8))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+24, fy+6, fz+8))
		g.try("/clear @s")
		g.try("/xp -100L @s")
		g.sleep(1)
		g.result(seenIn(5, "tickEnd true tps="), "karo.afterEvents.tickEnd（tick・tps・ms）")

		// ---- しゃがむ（入力の印・正式の playerButtonInput・InputInfo）----
		setMark()
		setHeld(true, packet.InputFlagSneaking, packet.InputFlagSneakDown)
		pulse(packet.InputFlagStartSneaking)
		g.result(seen("sneak true"), "karo.afterEvents.playerSneak（しゃがんだ）")
		g.result(seen("button Sneak Pressed"), "正式 playerButtonInput Sneak Pressed")
		g.result(seen("input +SneakDown -"), "karo.afterEvents.playerInput（SneakDown を押した。buttons で絞る）")
		chat("!btn")
		g.result(seen("btnstate jump=Released sneak=Pressed mode=KeyboardAndMouse"), "正式 InputInfo.getButtonState・lastInputModeUsed")
		setMark()
		setHeld(false, packet.InputFlagSneaking, packet.InputFlagSneakDown)
		pulse(packet.InputFlagStopSneaking)
		g.result(seen("sneak false"), "playerSneak（立った）")
		g.result(seen("button Sneak Released"), "正式 playerButtonInput Sneak Released")
		g.result(seen("input + -SneakDown"), "playerInput（SneakDown を離した）")

		// ---- 跳ぶ ----
		setMark()
		setHeld(true, packet.InputFlagJumpDown, packet.InputFlagJumping)
		pulse(packet.InputFlagStartJumping)
		g.result(seen("jump "+name), "karo.afterEvents.playerJump")
		g.result(seen("button Jump Pressed"), "正式 playerButtonInput Jump Pressed")
		g.result(seen("input +JumpDown+StartJumping -"), "playerInput（押し続ける印と、その時だけの印）")
		setMark()
		setHeld(false, packet.InputFlagJumpDown, packet.InputFlagJumping)
		g.result(seen("button Jump Released"), "正式 playerButtonInput Jump Released（前は出ていなかった）")

		// ---- 動かす向き ----
		setMark()
		im.Lock()
		mv = mgl32.Vec2{0, 1}
		im.Unlock()
		setHeld(true, packet.InputFlagUp)
		g.result(seen("mv 0,1"), "karo.afterEvents.playerMoveVector")
		g.result(seen("input +Up -"), "playerInput（Up）")
		chat("!btn")
		g.result(seen("btnstate", "mv=1"), "正式 InputInfo.getMovementVector")
		im.Lock()
		mv = mgl32.Vec2{}
		im.Unlock()
		setHeld(false, packet.InputFlagUp)
		g.sleep(0.3)

		// ---- 手の物・装備・経験値 ----
		setMark()
		g.try("/give @s diamond 2")
		g.result(seen("held 0->0 -->minecraft:diamondx2"), "karo.afterEvents.playerHeldItemChange（同じ枠の中身）")
		g.hold(1)
		g.result(seen("held 0->1 minecraft:diamondx2->-"), "playerHeldItemChange（持ち替え）")
		g.try("/replaceitem entity @s slot.armor.head 0 diamond_helmet")
		g.result(seen("equip Head -->minecraft:diamond_helmetx1"), "karo.afterEvents.playerEquipmentChange（頭）")
		g.try("/xp 5L @s")
		g.result(seen("xp 0->5"), "karo.afterEvents.playerXpChange")

		// ---- 掘る ----
		setMark()
		im.Lock()
		acts = []protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: protocol.BlockPos{fx + 1, fy - 1, fz}, Face: 1}}
		im.Unlock()
		g.result(seen("dig Start minecraft:stone Up"), "karo.afterEvents.playerBlockDig（Start）")
		im.Lock()
		acts = []protocol.PlayerBlockAction{{Action: protocol.PlayerActionAbortBreak, BlockPos: protocol.BlockPos{fx + 1, fy - 1, fz}, Face: 1}}
		im.Unlock()
		g.result(seen("dig Abort minecraft:stone"), "playerBlockDig（Abort）")

		// ---- 範囲 ----
		setMark()
		chat("!region")
		g.result(seen("regions box,deny"), "karo.regions.add（箱・円柱）")
		walk(home.Add(mgl32.Vec3{4, 0, 0}))
		g.result(seen("enter box"), "karo.afterEvents.regionEnter")
		chat("!mine")
		g.result(seen("mine [box]"), "karo.regions.getPlayerRegions")
		walk(home)
		g.result(seen("leave box"), "karo.afterEvents.regionLeave")
		setMark()
		walk(home.Add(mgl32.Vec3{-4, 0, 0}))
		g.result(seen("enterB deny cancel=true"), "karo.beforeEvents.regionEnter（cancel）")
		g.sleep(1)
		g.result(!has("enter deny"), "止めた範囲では regionEnter の after が出ない")
		g.stand(home)
		g.sleep(0.5)

		// ---- チャンク・足のブロック ----
		setMark()
		walk(home.Add(mgl32.Vec3{18, 0, 0}))
		g.result(seen("chunk "), "karo.afterEvents.playerChunkChange")
		walk(home)
		setMark()
		g.try(fmt.Sprintf("/setblock %d %d %d water", fx, fy, fz))
		g.stand(home.Add(mgl32.Vec3{0, 0, 0.01}))
		g.result(seen("feet minecraft:air->minecraft:water"), "karo.afterEvents.playerBlockEnter（足が水に入った）")
		g.try(fmt.Sprintf("/setblock %d %d %d air", fx, fy, fz))
		walk(home.Add(mgl32.Vec3{2, 0, 0}))
		walk(home)

		// ---- 落ちる・着地（サバイバル）----
		setMark()
		g.try("/gamemode survival @s")
		g.try(fmt.Sprintf("/tp @s %d %d %d", fx, fy+4, fz))
		top := home.Add(mgl32.Vec3{0, 4, 0})
		g.stand(top)
		g.sleep(0.5)
		for y := float32(4); y > 0; y -= 0.4 {
			g.stand(home.Add(mgl32.Vec3{0, y, 0}))
			time.Sleep(60 * time.Millisecond)
		}
		g.stand(home)
		g.result(seen("fallStart"), "karo.afterEvents.playerFallStart")
		g.result(seen("land 4", "minecraft:stone"), "karo.afterEvents.playerLand（落ちた高さ・下のブロック。minFallDistance 1）")
		g.try("/gamemode creative @s")

		// ---- 近く ----
		setMark()
		chat("!near")
		g.result(seen("nearby set"), "karo.nearby.add")
		g.try(fmt.Sprintf("/summon pig %d %d %d", fx+2, fy, fz))
		g.result(seen("near pigs minecraft:pig"), "karo.afterEvents.entityNear")
		g.try("/kill @e[type=pig]")
		g.result(seen("far pigs"), "karo.afterEvents.entityFar（消えた）")
	}()
	time.Sleep(1 * time.Second)
}
