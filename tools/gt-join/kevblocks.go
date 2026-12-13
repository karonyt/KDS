package main

// karo だけのイベント A: ブロックの変化（karo.beforeEvents.blockChange・karo.afterEvents.blockChange）の試験。
//   kevblocks: 試験用パック（tools/gt-join/script-pack/KaroScriptKA）を入れたワールドで、原因ごとに 1 つずつ起こし、
//              after が出る（「KT:ka bc <原因> 前->後」）・before の cancel で変わらない（!deny <原因> → bcB と !at で前のまま）を見る。
//              after は範囲 "kb" で絞った購読（範囲の外の変化は来ない）、bcG は causes: ["Grow"] で絞った購読。
//   走らせ方: script-pack/run.sh 200 kevblocks pack:010e01a6-dda2-4c96-85b4-97eb8db40136

import (
	"fmt"
	"math"
	"strings"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kevBlocksTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		g.sleep(0.3)
	}
	mark := 0
	setMark := func() {
		g.mu.Lock()
		mark = len(g.texts)
		g.mu.Unlock()
	}
	// 「KT:ka」で始まり subs を全部含む文字（mark より後。g.mu を持って呼ぶ）
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:ka") {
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
	// どれか 1 つ
	anyIn := func(secs float64, alts ...[]string) bool {
		return g.wait(secs, func() bool {
			for _, a := range alts {
				if has(a...) {
					return true
				}
			}
			return false
		})
	}
	// mark より後の bc（after）が全部 r=kb を含むか（範囲で絞れているか）
	allInKb := func() bool {
		g.mu.Lock()
		defer g.mu.Unlock()
		for _, t := range g.texts[mark:] {
			if strings.Contains(t, "KT:ka bc ") && !strings.Contains(t, "r=kb") {
				fmt.Printf("[%s]   範囲の外: %s\n", name, t)
				return false
			}
		}
		return true
	}

	go func() {
		defer g.done()
		g.result(seenIn(10, "ready true function function"), "karo.afterEvents.blockChange・beforeEvents.blockChange がある")
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		at := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", fx+x, fy+y, fz+z) }
		set := func(x, y, z int32, b string) { g.try(fmt.Sprintf("/setblock %s %s", at(x, y, z), b)) }
		probe := func(x, y, z int32, want string) bool {
			setMark()
			chat("!at " + at(x, y, z))
			return seenIn(3, fmt.Sprintf("at %d,%d,%d %s", fx+x, fy+y, fz+z, want))
		}
		g.try("/gamemode creative @s")
		g.try("/gamerule dofiretick false")
		g.try("/gamerule randomtickspeed 0")
		g.try("/gamerule mobgriefing true")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-8, fy-1, fz-8, fx+25, fy-1, fz+16))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+25, fy+8, fz+16))
		setMark()
		chat("!kb")
		g.result(seenIn(3, "kb kb"), "範囲 kb を登録")
		g.sleep(1)

		// ---- Fluid: 水が流れ込む（after）・範囲の外は来ない ----
		setMark()
		set(2, 0, 4, "water")
		g.result(seenIn(5, "bc Fluid air->flowing_water", "r=kb", "src=-", "dim=true"), "Fluid: 水が流れ込む（after。source なし・範囲 kb）")
		g.result(!seenIn(1, "bcG Fluid"), "causes: [\"Grow\"] の購読には Fluid が来ない")
		setMark()
		set(2, 0, 14, "water") // 範囲の外（z が kb の外）
		g.sleep(3)
		g.result(allInKb(), "範囲の外の流れは regionIds: [\"kb\"] の購読に来ない")
		// ---- Fluid: 溶岩＋水で固まる ----
		setMark()
		set(6, 0, -4, "lava")
		set(8, 0, -4, "water")
		g.result(anyIn(8, []string{"bc Fluid", "->cobblestone"}, []string{"bc Fluid", "->obsidian"}, []string{"bc Fluid", "->stone "}), "Fluid: 溶岩と水で丸石・黒曜石・石")
		// ---- Fluid: before の cancel で流れない ----
		setMark()
		chat("!deny Fluid")
		set(12, 0, 4, "water")
		g.result(seenIn(5, "bcB Fluid", "cancel=true"), "Fluid: before が呼ばれ cancel")
		g.sleep(1)
		g.result(probe(13, 0, 4, "air"), "Fluid: cancel したので隣へ流れていない")
		chat("!deny -")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+25, fy+8, fz+16))
		g.sleep(1)

		// ---- Fire: 燃え広がる・燃え尽きる ----
		g.try("/gamerule dofiretick true")
		setMark()
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d planks", fx+16, fy, fz-2, fx+18, fy, fz))
		set(17, 1, -1, "fire")
		g.result(anyIn(20, []string{"bc Fire", "->fire"}, []string{"bc Fire", "->air"}), "Fire: 燃え広がる・燃え尽きる（after）")
		setMark()
		chat("!deny Fire")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d planks", fx+20, fy, fz+2, fx+22, fy, fz+4))
		set(21, 1, 3, "fire")
		g.result(seenIn(20, "bcB Fire", "cancel=true"), "Fire: before が呼ばれ cancel")
		g.result(probe(21, 0, 3, "planks"), "Fire: cancel したので板は燃え尽きていない")
		chat("!deny -")
		g.try("/gamerule dofiretick false")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+25, fy+8, fz+16))

		// ---- Grow: ランダム tick で小麦が育つ（causes で絞った購読にも来る）----
		setMark()
		set(2, -1, -4, `farmland ["moisturized_amount"=7]`)
		set(2, 0, -4, "wheat")
		g.try("/gamerule randomtickspeed 1000")
		g.result(seenIn(15, "bc Grow wheat->wheat"), "Grow: 小麦が育つ（after）")
		g.result(seenIn(3, "bcG Grow"), "Grow: causes: [\"Grow\"] の購読に来る")
		g.try("/gamerule randomtickspeed 0")
		setMark()
		chat("!deny Grow")
		set(4, -1, -4, `farmland ["moisturized_amount"=7]`)
		set(4, 0, -4, "wheat")
		g.try("/gamerule randomtickspeed 1000")
		g.result(seenIn(15, "bcB Grow", "cancel=true"), "Grow: before が呼ばれ cancel")
		g.try("/gamerule randomtickspeed 0")
		g.result(probe(4, 0, -4, "wheat g0"), "Grow: cancel したので育っていない")
		chat("!deny -")

		// ---- Melt: 光の横の氷が溶ける ----
		setMark()
		set(6, 0, 6, "ice")
		set(7, 0, 6, "glowstone")
		g.try("/gamerule randomtickspeed 1000")
		g.result(seenIn(15, "bc Melt ice->"), "Melt: 氷が溶ける（after）")
		// ---- LeafDecay: 原木の無い葉が枯れる ----
		setMark()
		set(10, 2, 6, `oak_leaves ["update_bit"=true]`)
		g.result(seenIn(15, "bc LeafDecay oak_leaves->air"), "LeafDecay: 葉が枯れる（after）")
		g.try("/gamerule randomtickspeed 0")

		// ---- Dispenser: 水入りバケツを置く（source はディスペンサー）----
		setMark()
		set(14, 0, 6, `dispenser ["facing_direction"=5]`)
		g.try(fmt.Sprintf("/replaceitem block %s slot.container 0 water_bucket", at(14, 0, 6)))
		set(14, 1, 6, "redstone_block")
		g.result(seenIn(5, "bc Dispenser air->water", "src=dispenser"), "Dispenser: 水を置く（after・source はディスペンサー）")
		setMark()
		chat("!deny Dispenser")
		set(14, 0, 9, `dispenser ["facing_direction"=5]`)
		g.try(fmt.Sprintf("/replaceitem block %s slot.container 0 water_bucket", at(14, 0, 9)))
		set(14, 1, 9, "redstone_block")
		g.result(seenIn(5, "bcB Dispenser", "cancel=true"), "Dispenser: before が呼ばれ cancel")
		g.result(probe(15, 0, 9, "air"), "Dispenser: cancel したので水は置かれていない")
		chat("!deny -")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+25, fy+8, fz+16))

		// ---- Piston: 上向きのピストンが土を押す ----
		setMark()
		set(18, 0, 6, `piston ["facing_direction"=1]`)
		set(18, 1, 6, "dirt")
		set(19, 0, 6, "redstone_block")
		g.result(seenIn(5, "bc Piston", "src=piston"), "Piston: 押す（after・source はピストン）")
		setMark()
		chat("!deny Piston")
		set(21, 0, 6, `piston ["facing_direction"=1]`)
		set(21, 1, 6, "dirt")
		set(22, 0, 6, "redstone_block")
		g.result(seenIn(5, "bcB Piston", "cancel=true", "n="), "Piston: before（blocks つき）が呼ばれ cancel")
		g.sleep(1)
		g.result(probe(21, 1, 6, "dirt"), "Piston: cancel したので土は動いていない")
		chat("!deny -")

		// ---- Explosion: TNT で土が壊れる ----
		setMark()
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d dirt", fx+20, fy, fz-6, fx+24, fy+2, fz-2))
		g.try(fmt.Sprintf("/summon tnt %s", at(22, 3, -4)))
		g.result(seenIn(8, "bc Explosion dirt->air"), "Explosion: 壊れる（after）")
		setMark()
		chat("!deny Explosion")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d dirt", fx+20, fy, fz-6, fx+24, fy+2, fz-2))
		g.try(fmt.Sprintf("/summon tnt %s", at(22, 3, -4)))
		g.result(seenIn(8, "bcB Explosion", "cancel=true", "n="), "Explosion: before（blocks つき・1 回）が呼ばれ cancel")
		g.result(probe(22, 2, -4, "dirt"), "Explosion: cancel したので土は残る")
		chat("!deny -")

		// ---- Mob: 羊が草を食べる（ゆっくり。来なければ NG）----
		setMark()
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d grass_block", fx-6, fy-1, fz+2, fx-3, fy-1, fz+5))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d glass", fx-7, fy, fz+1, fx-2, fy+1, fz+6))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-6, fy, fz+2, fx-3, fy+1, fz+5))
		for i := 0; i < 4; i++ {
			g.try(fmt.Sprintf("/summon sheep %s", at(-5+int32(i%2)*2, 0, 3+int32(i/2)*2)))
		}
		g.result(seenIn(60, "bc Mob grass_block->dirt", "src=sheep"), "Mob: 羊が草を食べる（after・source は羊）")
	}()
}
