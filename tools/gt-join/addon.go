package main

// 行動パックの部品（12/7、src/game/bp/・mobs/custom_ai.rs）の試験。試験用パック testdata/bppack を KARO_BP_DIRS に入れ、
// ワールドの world_behavior_packs.json に a7d1c0e2-5b3f-4e8a-9c6d-1f2e3a4b5c6d を書いて起こす。
//
//	bpx: 1. t:guard が is_family の filters で t:prey を狙い（on_target_acquired → queue_command の say）、殴って倒す・celebrate_hunt で祝い終わりに say
//	     2. t:ticker の timer → sequence の has_tag filters → 1 回目は tag、2 回目に say
//	     3. /event で Molang の set_property（q.property + 2）を 2 回 → アニメーションコントローラーの移り変わり → on_entry の /say
//	     4. t:pet に触る（interact の filters is_family player）→ say
//	     5. t:layer の spawn_entity で t:chick 2 体 → tick.json の function が見つけて say → 3 秒で t:grown に変わる（transformation）
//	     6. t:archer が t:target を狙い、独自の飛び道具 t:bolt を撃つ → 当たる（damage_sensor の has_damage projectile → say）→ 倒れる
//	     7. 投げる物（throwable + projectile の t:pebble）・cooldown（3 秒の間は 2 個目が出ない）
//	     8. shooter（t:sling を引いて放す → 弾 t:pellet が 1 つ減り t:pebble が飛ぶ）
//	     9. entity_placer（石の上に t:prey）
//	    10. placement_filter（石の上には置けない・土の上に置ける・土を石にすると壊れる）・y_rotation_offset 180
//	    11. fuel（t:fuelrod でかまどが点く）
//	    12. 醸造・鍛冶台のレシピが CraftingData に入る（potion 3 件・potion_container 1 件・smithing_transform 1 件）
//	    13. 古い形のブロック（geometry も material_instances も無い 1.19.80）を置ける
//	    14. friction 0.02 の床では、殴られたモブがふつうの床より遠くへ滑る（ノックバックの多くは宙なので差は 1.4 倍ほど）
//	    15. redstone_conductivity: redstone_conductor true のブロックはレバーの信号をランプへ通し、false は通さない
//	    16. cameras/presets が CameraPresets に足され（8 個）、/camera set t:cam_a が通る
//	    17. rideable + input_ground_controlled: 触ると乗り、前へ押すと進む
//	    18. dialogue: /dialogue change で場面を決めた t:npc に触ると開く・開いた/ボタン/閉じたのコマンド（@initiator）・/dialogue open
//	    19. 乗り物の属性: t:steed の AddActor に movement 0.3・horse.jump_strength 0.8 と、印 KeyboardControlled（44）・PowerJump（45）
//	    20. 取引: trade_table の t:trader に触ると UpdateTrade（名前 Tess・はじめの段の 2 件）・economy_trade_table の t:etrader（1 件）
//	    21. equipment: t:knight は鉄の剣（手）と鉄のかぶと（頭）で出る・ダイヤの剣とパンを拾う（持ち物へ。手は鉄の剣のまま）・棒は拾わない・
//	        死ぬと slot_drop_chance 1.0 の剣とかぶとを落とす
//	    22. navigation: can_open_doors の t:opener は扉を開けて部屋の中の人へ来る・t:blind は来ない
//	    23. spell_effects: /effect で弱体化を付けた t:spell に /event t:cast（spell_effects の組を足す）→ 鈍化が付き弱体化が消える（has_mob_effect → say spell-ok）
//	bpsamples: Mojang のサンプルの行動パックを読んだサーバーで、パックのモブを summon して出るか（BPX_SUMMON=id,id,...。飛び道具は消えてよい）

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var (
	bpCraftMu sync.Mutex
	bpCraft   *packet.CraftingData
	bpCams    *packet.CameraPresets
	bpCamIns  int
	bpDialog  []packet.NPCDialogue
	bpTrades  []packet.UpdateTrade
	bpEquip   []string
	bpTaken   []uint64
	bpDrops   []string
	bpAdd     = map[string]*packet.AddActor{}
)

func addonTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	hooks = append(hooks, func(pk packet.Packet) {
		bpCraftMu.Lock()
		switch p := pk.(type) {
		case *packet.CraftingData:
			bpCraft = p
		case *packet.CameraPresets:
			bpCams = p
		case *packet.CameraInstruction:
			bpCamIns++
		case *packet.NPCDialogue:
			bpDialog = append(bpDialog, *p)
		case *packet.UpdateTrade:
			bpTrades = append(bpTrades, *p)
		case *packet.MobEquipment:
			bpEquip = append(bpEquip, fmt.Sprintf("hand %d %d", p.EntityRuntimeID, p.NewItem.Stack.NetworkID))
		case *packet.MobArmourEquipment:
			bpEquip = append(bpEquip, fmt.Sprintf("head %d %d", p.EntityRuntimeID, p.Helmet.Stack.NetworkID))
		case *packet.TakeItemActor:
			bpTaken = append(bpTaken, p.TakerEntityRuntimeID)
		case *packet.AddItemActor:
			bpDrops = append(bpDrops, fmt.Sprintf("%d", p.Item.Stack.NetworkID))
		case *packet.AddActor:
			if strings.HasPrefix(p.EntityType, "t:") {
				bpAdd[p.EntityType] = p
			}
		}
		bpCraftMu.Unlock()
	})
	g := newGx(conn, gd, name)
	go func() {
		time.Sleep(1500 * time.Millisecond)
		switch mode {
		case "bpx":
			bpx(g)
		case "bpcap":
			bpCap(g)
		case "bpgear":
			// bpx の 19〜22 だけ（乗り物の属性・取引・equipment・扉）
			g.cmd("/gamerule sendcommandfeedback true")
			g.cmd("/difficulty normal")
			base := g.at
			x, y, z := int(base[0]), int(base[1]-1.62), int(base[2])
			g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x-12, y-1, z-12, x+12, y-1, z+12))
			g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-12, y, z-12, x+12, y+4, z+12))
			g.sleep(1)
			bpGear(g, x, y, z)
		case "bpsamples":
			bpSamples(g)
		case "bpabsorb":
			bpAbsorb(g)
		}
		g.done()
	}()
}

// 話された言葉が来たか（g.mu を持って呼ぶ。wait の中から）
func (g *gx) said(word string) bool {
	for _, t := range g.texts {
		if strings.Contains(t, word) {
			return true
		}
	}
	return false
}

func bpx(g *gx) {
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamemode creative")
	g.cmd("/difficulty normal")
	base := g.at
	x, y, z := int(base[0]), int(base[1]-1.62), int(base[2])
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x-12, y-1, z-12, x+12, y-1, z+12))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-12, y, z-12, x+12, y+4, z+12))
	g.sleep(1)
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})

	// 1. 狙って殴る
	g.cmd(fmt.Sprintf("/summon t:prey %d %d %d", x+6, y, z))
	g.cmd(fmt.Sprintf("/summon t:guard %d %d %d", x+2, y, z))
	ok := g.wait(5, func() bool { return len(g.findL("t:prey")) == 1 && len(g.findL("t:guard")) == 1 })
	g.result(ok, "t:prey と t:guard が出る")
	g.result(g.wait(6, func() bool { return g.said("guard-found") }), "on_target_acquired → queue_command（say guard-found）")
	g.result(g.wait(12, func() bool { return len(g.findL("t:prey")) == 0 }), "t:guard が t:prey を殴って倒す（nearest_attackable_target の is_family・melee_box_attack）")
	g.cmd("/kill @e[type=t:guard]")

	// 1b. celebrate_hunt: t:prey（family prey）を倒した t:guard が祝い、1 秒で on_celebration_end_event
	g.result(g.wait(15, func() bool { return g.said("guard-celebrated") }), "celebrate_hunt → 祝い終わりの出来事（say guard-celebrated）")

	// 2. timer・sequence・has_tag
	g.cmd(fmt.Sprintf("/summon t:ticker %d %d %d", x-3, y, z))
	g.result(g.wait(5, func() bool { return g.said("ticker-second") }), "timer → has_tag の filters（2 回目だけ say）")
	g.result(!g.wait(0.1, func() bool { return g.said("ticker-four") }), "アニメーションコントローラーは初め default")

	// 3. Molang の set_property → コントローラー
	g.cmd("/event entity @e[type=t:ticker] t:inc")
	g.sleep(0.5)
	g.result(!g.wait(0.1, func() bool { return g.said("ticker-four") }), "2 ではまだ移らない")
	g.cmd("/event entity @e[type=t:ticker] t:inc")
	g.result(g.wait(3, func() bool { return g.said("ticker-four") }), "set_property の Molang（+2 を 2 回）→ q.property >= 4 → on_entry の /say")
	g.cmd("/kill @e[type=t:ticker]")

	// 4. 触る
	g.cmd(fmt.Sprintf("/summon t:pet %d %d %d", x+1, y, z+1))
	g.wait(3, func() bool { return len(g.findL("t:pet")) == 1 })
	if ps := g.find("t:pet"); len(ps) == 1 {
		g.interact(ps[0], 0)
		g.result(g.wait(3, func() bool { return g.said("pet-petted") }), "interact（filters is_family player）→ 出来事")
	} else {
		g.result(false, "t:pet が出ない")
	}
	g.cmd("/kill @e[type=t:pet]")

	// 5. spawn_entity・tick.json・transformation
	g.cmd(fmt.Sprintf("/summon t:layer %d %d %d", x, y, z-4))
	g.result(g.wait(5, func() bool { return len(g.findL("t:chick")) == 2 }), fmt.Sprintf("spawn_entity で t:chick 2 体（%d）", len(g.find("t:chick"))))
	g.result(g.wait(3, func() bool { return g.said("tickfn-chick") }), "tick.json の function が毎 tick 動く")
	g.result(g.wait(5, func() bool { return len(g.findL("t:grown")) == 1 && len(g.findL("t:layer")) == 0 }), "transformation（3 秒で t:grown）")
	g.cmd("/kill @e[type=t:grown]")
	g.cmd("/kill @e[type=t:chick]")

	// 6. 独自の飛び道具
	g.cmd(fmt.Sprintf("/summon t:target %d %d %d", x+8, y, z+6))
	g.cmd(fmt.Sprintf("/summon t:archer %d %d %d", x-6, y, z+6))
	g.result(g.wait(8, func() bool { return len(g.findL("t:bolt")) >= 1 || len(g.findL("t:target")) == 0 }), "t:archer が t:bolt を撃つ（ranged_attack・shooter の独自の飛び道具）")
	g.result(g.wait(8, func() bool { return g.said("target-shot") }), "当たる → damage_sensor の has_damage projectile → 出来事")
	g.result(g.wait(8, func() bool { return len(g.findL("t:target")) == 0 }), "t:target が倒れる")
	g.cmd("/kill @e[type=t:archer]")
	g.cmd("/kill @e[type=t:bolt]")

	bpItems(g, x, y, z)
	bpMore(g, x, y, z)
	bpGear(g, x, y, z)
}

func bpMore(g *gx, x, y, z int) {
	g.cmd("/gamemode creative")
	// 13. 古い形のブロック
	g.cmd(fmt.Sprintf("/setblock %d %d %d t:old", x+5, y, z-5))
	g.result(g.count(fmt.Sprintf("/testforblock %d %d %d t:old", x+5, y, z-5)) == 1, "古い形のブロック（geometry も material_instances も無い）を読む")

	// 14. friction
	slide := func(floor string, ox int) float32 {
		g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d %s", x+ox-1, y-1, z-10, x+ox+1, y-1, z+10, floor))
		old := map[uint64]bool{}
		g.wait(0.1, func() bool {
			for id, t := range g.ents {
				if t == "t:sled" {
					old[id] = true
				}
			}
			return true
		})
		g.cmd(fmt.Sprintf("/summon t:sled %d %d %d", x+ox, y, z))
		var r uint64
		g.wait(3, func() bool {
			for id, t := range g.ents {
				if t == "t:sled" && !g.removed[id] && !old[id] {
					r = id
				}
			}
			return r != 0
		})
		if r == 0 {
			return -1
		}
		g.sleep(1)
		p0 := g.posOf(r)
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x+ox)+0.5, y, float32(z)-2))
		g.stand(mgl32.Vec3{float32(x+ox) + 0.5, float32(y), float32(z) - 2})
		g.sleep(0.5)
		g.attack(r, mgl32.Vec3{0, 0.5, 0})
		g.sleep(3)
		p1 := g.posOf(r)
		g.cmd("/kill @e[type=t:sled]")
		d := p1.Sub(p0)
		return mgl32.Vec2{d[0], d[2]}.Len()
	}
	g.cmd("/gamemode survival")
	dStone := slide("stone", -9)
	dSlick := slide("t:slick", 9)
	g.result(dStone > 0 && dSlick > dStone*1.25, fmt.Sprintf("friction 0.02 の床で遠くへ滑る（石 %.2f・t:slick %.2f）", dStone, dSlick))
	g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x)+0.5, y, float32(z)+0.5))
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
	g.cmd("/gamemode creative")

	// 15. redstone_conductivity
	lamp := func(blk string, ox int) bool {
		cx, cz := x+ox, z+8
		g.cmd(fmt.Sprintf("/setblock %d %d %d %s", cx, y, cz, blk))
		g.cmd(fmt.Sprintf("/setblock %d %d %d redstone_lamp", cx+1, y, cz))
		g.cmd(fmt.Sprintf(`/setblock %d %d %d lever ["lever_direction"="up_north_south"]`, cx, y+1, cz))
		g.sleep(0.5)
		g.clickBlock(int32(cx), int32(y+1), int32(cz), 1, 8)
		g.sleep(1)
		return g.count(fmt.Sprintf("/testforblock %d %d %d lit_redstone_lamp", cx+1, y, cz)) == 1
	}
	g.cmd("/clear @s")
	g.sleep(0.3)
	g.result(lamp("t:cond", -6), "redstone_conductor true のブロックはレバーの信号でランプを点ける")
	g.result(!lamp("t:nocond", -2), "redstone_conductor false のブロックは信号を通さない")
	g.result(lamp("stone", 2), "（比べ）石は通す")

	// 16. カメラのプリセット
	bpCraftMu.Lock()
	cams := bpCams
	bpCraftMu.Unlock()
	names := []string{}
	if cams != nil {
		for _, p := range cams.Presets {
			names = append(names, p.Name)
		}
	}
	g.result(len(names) == 8 && names[6] == "t:cam_b" && names[7] == "t:cam_a", fmt.Sprintf("CameraPresets にパックの 2 つ（%v）", names))
	bpCraftMu.Lock()
	n0 := bpCamIns
	bpCraftMu.Unlock()
	g.result(g.count("/camera @s set t:cam_a") == 1, "/camera set t:cam_a が通る")
	ok := false
	for i := 0; i < 20 && !ok; i++ {
		g.sleep(0.1)
		bpCraftMu.Lock()
		ok = bpCamIns > n0
		bpCraftMu.Unlock()
	}
	g.result(ok, "CameraInstruction が届く")
	g.cmd("/camera @s clear")

	// 17. 乗る
	g.cmd("/gamemode survival")
	mx, mz := x+3, z-8
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", mx-2, y-1, mz-2, mx+2, y-1, mz+14))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", mx-2, y, mz-2, mx+2, y+3, mz+14))
	g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(mx)+0.5, y, float32(mz)-1.5))
	g.stand(mgl32.Vec3{float32(mx) + 0.5, float32(y), float32(mz) - 1.5})
	g.sleep(0.5)
	g.cmd(fmt.Sprintf("/summon t:mount %d %d %d", mx, y, mz))
	g.wait(3, func() bool { return len(g.findL("t:mount")) == 1 })
	ms := g.find("t:mount")
	if len(ms) != 1 {
		g.result(false, "t:mount が出ない")
		return
	}
	g.sleep(0.5)
	g.interact(ms[0], 8)
	g.result(g.wait(3, func() bool {
		for _, l := range g.links {
			if l.RiddenEntityUniqueID == int64(ms[0]) || l.RiderEntityUniqueID == int64(g.gd.EntityUniqueID) {
				return true
			}
		}
		return false
	}), "rideable: 触ると乗る（SetActorLink）")
	p0 := g.posOf(ms[0])
	for i := 0; i < 30; i++ {
		g.mu.Lock()
		g.tick++
		_ = g.conn.WritePacket(&packet.PlayerAuthInput{Position: g.at, Tick: g.tick, Yaw: 0, HeadYaw: 0, MoveVector: mgl32.Vec2{0, 1}, RawMoveVector: mgl32.Vec2{0, 1},
			InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		g.mu.Unlock()
		time.Sleep(100 * time.Millisecond)
	}
	p1 := g.posOf(ms[0])
	g.result(p1[2]-p0[2] > 1.5, fmt.Sprintf("input_ground_controlled: 前へ押すと進む（%.2f → %.2f）", p0[2], p1[2]))
	g.cmd("/kill @e[type=t:mount]")

	// 18. 会話
	g.cmd("/gamemode creative")
	g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x)+0.5, y, float32(z)+0.5))
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
	g.cmd(fmt.Sprintf("/summon t:npc %d %d %d", x+2, y, z+2))
	g.wait(3, func() bool { return len(g.findL("t:npc")) == 1 })
	ns := g.find("t:npc")
	if len(ns) != 1 {
		g.result(false, "t:npc が出ない")
		return
	}
	dlg := func() []packet.NPCDialogue {
		bpCraftMu.Lock()
		defer bpCraftMu.Unlock()
		return append([]packet.NPCDialogue{}, bpDialog...)
	}
	g.result(g.count("/dialogue change @e[type=t:npc] t_hello") == 1, "/dialogue change が通る")
	// サバイバルで触る（BDS はクリエイティブの人には NpcDialogue を送らない。クライアントが NPC の編集画面を出す）
	g.cmd("/gamemode survival")
	g.interact(ns[0], 8)
	opened := false
	for i := 0; i < 30 && !opened; i++ {
		g.sleep(0.1)
		for _, d := range dlg() {
			if d.ActionType == packet.NPCDialogueActionOpen && d.SceneName == "t_hello" && d.Dialogue == "Hello new friend" && d.NPCName == "Ducky" && d.EntityUniqueID == ns[0] {
				opened = true
			}
		}
	}
	g.result(opened, "minecraft:npc に触ると場面が開く（NpcDialogue）")
	req := func(t byte, a byte) {
		_ = g.conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: ns[0], RequestType: t, ActionType: a, SceneName: "t_hello"})
	}
	req(packet.NPCRequestActionExecuteOpeningCommands, 0)
	g.result(g.wait(3, func() bool { return g.said("npc-opened") }), "開いたときのコマンド")
	req(packet.NPCRequestActionExecuteAction, 0)
	g.result(g.wait(3, func() bool { return g.said("btn-Tester") }), "ボタンのコマンド（@initiator は押した人）")
	nd0 := len(dlg())
	okc := g.count("/dialogue open @e[type=t:npc] @s t_hello") == 1
	for i := 0; i < 30 && len(dlg()) <= nd0; i++ {
		g.sleep(0.1)
	}
	g.result(okc && len(dlg()) > nd0, "/dialogue open で開く")
	req(packet.NPCRequestActionExecuteClosingCommands, 0)
	g.result(g.wait(3, func() bool { return g.said("npc-closed") }), "閉じたときのコマンド")
	req(packet.NPCRequestActionExecuteAction, 0)
	g.sleep(0.5)
	g.cmd("/kill @e[type=t:npc]")
}

// これまでに出た数（消えたものも）
func (g *gx) seenL(ty string) int {
	n := 0
	for _, t := range g.ents {
		if strings.Contains(t, ty) {
			n++
		}
	}
	return n
}

func (g *gx) clickAir(slot int32) {
	g.mu.Lock()
	held := g.hot[uint32(slot)]
	g.mu.Unlock()
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickAir, HotBarSlot: slot, Position: g.at, HeldItem: held,
	}})
	time.Sleep(100 * time.Millisecond)
}

func (g *gx) releaseItem(slot int32) {
	g.mu.Lock()
	held := g.hot[uint32(slot)]
	g.mu.Unlock()
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{
		ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: slot, HeldItem: held, HeadPosition: g.at,
	}})
	time.Sleep(100 * time.Millisecond)
}

func (g *gx) slotCount(slot uint32) int {
	g.mu.Lock()
	defer g.mu.Unlock()
	return int(g.hot[slot].Stack.Count)
}

func bpItems(g *gx, x, y, z int) {
	g.cmd("/gamemode survival")
	g.cmd("/clear @s")
	g.sleep(0.5)
	// 7. 投げる・cooldown
	g.cmd("/replaceitem entity @s slot.hotbar 0 t:ball 8")
	g.hold(0)
	g.wait(2, func() bool { return g.hot[0].Stack.Count == 8 })
	n0 := 0
	g.wait(0.1, func() bool { n0 = g.seenL("t:pebble"); return true })
	g.clickAir(0)
	g.result(g.wait(3, func() bool { return g.seenL("t:pebble") == n0+1 }), "throwable → t:pebble が飛ぶ")
	g.result(g.slotCount(0) == 7, fmt.Sprintf("投げた分が減る（%d）", g.slotCount(0)))
	g.clickAir(0)
	g.sleep(1)
	g.result(g.wait(0.1, func() bool { return g.seenL("t:pebble") == n0+1 }) && g.slotCount(0) == 7, "cooldown の間は投げられない")
	g.sleep(2.5)
	g.clickAir(0)
	g.result(g.wait(3, func() bool { return g.seenL("t:pebble") == n0+2 }), "cooldown が明けたら投げられる")
	g.cmd("/kill @e[type=t:pebble]")

	// 8. shooter
	g.cmd("/replaceitem entity @s slot.hotbar 1 t:sling 1")
	g.cmd("/replaceitem entity @s slot.hotbar 2 t:pellet 5")
	g.hold(1)
	g.wait(2, func() bool { return g.hot[2].Stack.Count == 5 })
	g.wait(0.1, func() bool { n0 = g.seenL("t:pebble"); return true })
	g.clickAir(1)
	g.sleep(1.2)
	g.releaseItem(1)
	g.result(g.wait(3, func() bool { return g.seenL("t:pebble") == n0+1 }), "shooter を引いて放す → 弾の t:pebble が飛ぶ")
	g.result(g.wait(2, func() bool { return g.hot[2].Stack.Count == 4 }), fmt.Sprintf("弾が 1 つ減る（%d）", g.slotCount(2)))
	g.cmd("/kill @e[type=t:pebble]")

	// 9. entity_placer
	g.cmd("/replaceitem entity @s slot.hotbar 3 t:placer 2")
	g.hold(3)
	g.wait(2, func() bool { return g.hot[3].Stack.Count == 2 })
	g.wait(0.1, func() bool { n0 = len(g.findL("t:prey")); return true })
	g.clickBlock(int32(x+3), int32(y-1), int32(z+3), 1, 3)
	g.result(g.wait(3, func() bool { return len(g.findL("t:prey")) == n0+1 }), "entity_placer（石の上）→ t:prey")
	g.result(g.wait(2, func() bool { return g.hot[3].Stack.Count == 1 }), "置いた分が減る")
	g.cmd(fmt.Sprintf("/setblock %d %d %d dirt", x+4, y-1, z-4))
	g.clickBlock(int32(x+4), int32(y-1), int32(z-4), 1, 3)
	g.sleep(1)
	g.result(g.wait(0.1, func() bool { return len(g.findL("t:prey")) == n0+1 }), "use_on に無い土の上には置かない")
	g.cmd("/kill @e[type=t:prey]")

	// 10. placement_filter・y_rotation_offset
	g.cmd("/gamemode creative")
	g.cmd("/replaceitem entity @s slot.hotbar 4 t:flower 4")
	g.hold(4)
	g.wait(2, func() bool { return g.hot[4].Stack.Count == 4 })
	fx, fz := x-4, z+4
	g.clickBlock(int32(fx), int32(y-1), int32(fz), 1, 4)
	g.sleep(0.5)
	g.result(g.count(fmt.Sprintf("/testforblock %d %d %d t:flower", fx, y, fz)) == 0, "placement_filter: 石の上には置けない")
	g.cmd(fmt.Sprintf("/setblock %d %d %d dirt", fx, y-1, fz))
	g.clickBlock(int32(fx), int32(y-1), int32(fz), 1, 4)
	g.sleep(0.5)
	g.result(g.count(fmt.Sprintf("/testforblock %d %d %d t:flower", fx, y, fz)) == 1, "placement_filter: 土の上に置ける")
	// 南を向いて置いた（yaw 0）→ 180 度回して north
	g.result(g.count(fmt.Sprintf(`/testforblock %d %d %d t:flower ["minecraft:cardinal_direction"="north"]`, fx, y, fz)) == 1, "y_rotation_offset 180 で向きが逆")
	// 支えの土を壊す（/setblock はまわりに知らせないので、手で壊す）
	g.mu.Lock()
	g.tick++
	_ = g.conn.WritePacket(&packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount),
		BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: protocol.BlockPos{int32(fx), int32(y - 1), int32(fz)}, Face: 1}})})
	g.mu.Unlock()
	g.sleep(1)
	g.result(g.count(fmt.Sprintf("/testforblock %d %d %d t:flower", fx, y, fz)) == 0, "支えが合わなくなると壊れる")
	g.cmd("/gamemode survival")

	// 11. fuel
	fp := [3]int{x - 6, y, z - 6}
	g.cmd(fmt.Sprintf("/setblock %d %d %d furnace", fp[0], fp[1], fp[2]))
	g.cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 iron_ore 1", fp[0], fp[1], fp[2]))
	g.cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 1 t:fuelrod 1", fp[0], fp[1], fp[2]))
	lit := false
	for i := 0; i < 4 && !lit; i++ {
		g.sleep(1)
		lit = g.count(fmt.Sprintf("/testforblock %d %d %d lit_furnace", fp[0], fp[1], fp[2])) == 1
	}
	g.result(lit, "fuel（t:fuelrod）でかまどが点く")

	// 12. CraftingData
	bpCraftMu.Lock()
	cd := bpCraft
	bpCraftMu.Unlock()
	if cd == nil {
		g.result(false, "CraftingData を受け取っていない")
		return
	}
	fr, ball := g.ids["t:fuelrod"], g.ids["t:ball"]
	np, nc, ns := 0, 0, 0
	for _, r := range cd.PotionRecipes {
		if r.ReagentItemID == fr && r.InputPotionMetadata == 4 && r.OutputPotionMetadata == 31 {
			np++
		}
	}
	for _, r := range cd.PotionContainerChangeRecipes {
		if r.ReagentItemID == ball {
			nc++
		}
	}
	for _, t := range cd.SmithingTransformRecipes {
		if t.RecipeID == "t:smith_pick" {
			if d, ok := t.Base.Descriptor.(*protocol.DefaultItemDescriptor); ok && d.Name == "t:pick" && t.Result.NetworkID == g.ids["t:pick2"] {
				ns++
			} else {
				ns += 100
			}
		}
	}
	g.result(np == 3, fmt.Sprintf("brewing_mix が 3 種類の瓶に広がって入る（%d）", np))
	g.result(nc == 1, fmt.Sprintf("brewing_container が入る（%d）", nc))
	g.result(ns == 1, fmt.Sprintf("smithing_transform が入る（%d）", ns))
	g.result(len(cd.PotionRecipes) == 213, fmt.Sprintf("バニラの醸造 210 件にパックの 3 件（%d）", len(cd.PotionRecipes)))
}

func bpSamples(g *gx) {
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamemode creative")
	base := g.at
	x, y, z := int(base[0]), int(base[1]-1.62), int(base[2])
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x-12, y-1, z-12, x+12, y-1, z+12))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-12, y, z-12, x+12, y+4, z+12))
	g.sleep(1)
	ids := strings.Split(os.Getenv("BPX_SUMMON"), ",")
	for i, id := range ids {
		if id == "" {
			continue
		}
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", id, x-8+(i%8)*2, y, z+4+(i/8)*2))
	}
	g.sleep(8)
	for _, id := range ids {
		if id == "" {
			continue
		}
		seen, alive := false, false
		g.mu.Lock()
		for r, t := range g.ents {
			if t == id {
				seen = true
				if !g.removed[r] {
					alive = true
				}
			}
		}
		g.mu.Unlock()
		g.result(seen, fmt.Sprintf("出る: %s（8 秒後 %v）", id, alive))
	}
}

func bpGear(g *gx, x, y, z int) {
	// 番号は先に引いておく（g.wait の中は g.mu を持っているので、そこで g.mu を取ると止まる）
	ids := map[string]int32{}
	g.mu.Lock()
	for _, n := range []string{"iron_sword", "iron_helmet", "diamond_sword", "bread"} {
		ids[n] = g.ids["minecraft:"+n]
	}
	g.mu.Unlock()
	id := func(n string) int32 { return ids[n] }
	// 19. 乗り物の属性
	g.cmd("/gamemode creative")
	g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x)+0.5, y, float32(z)+0.5))
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
	g.cmd(fmt.Sprintf("/summon t:steed %d %d %d", x+3, y, z+3))
	g.wait(3, func() bool { return len(g.findL("t:steed")) == 1 })
	bpCraftMu.Lock()
	a := bpAdd["t:steed"]
	bpCraftMu.Unlock()
	mv, js := float32(-1), float32(-1)
	var fl int64
	if a != nil {
		for _, at := range a.Attributes {
			switch at.Name {
			case "minecraft:movement":
				mv = at.Value
			case "minecraft:horse.jump_strength":
				js = at.Value
			}
		}
		fl, _ = a.EntityMetadata[0].(int64)
	}
	g.result(mv == 0.3 && js == 0.8 && fl&(1<<44) != 0 && fl&(1<<45) != 0, fmt.Sprintf("乗り物の属性（movement %.2f・horse.jump_strength %.2f・印 %#x）", mv, js, fl))
	g.cmd("/kill @e[type=t:steed]")

	// 20. 取引
	for _, c := range []struct {
		ty, name string
		n    int
	}{{"t:trader", "Tess", 2}, {"t:etrader", "Eco", 1}} {
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", c.ty, x+2, y, z-2))
		g.wait(3, func() bool { return len(g.findL(c.ty)) == 1 })
		ts := g.find(c.ty)
		if len(ts) != 1 {
			g.result(false, c.ty+" が出ない")
			continue
		}
		bpCraftMu.Lock()
		n0 := len(bpTrades)
		bpCraftMu.Unlock()
		g.interact(ts[0], 0)
		var tr *packet.UpdateTrade
		g.wait(3, func() bool {
			bpCraftMu.Lock()
			defer bpCraftMu.Unlock()
			if len(bpTrades) > n0 {
				tr = &bpTrades[len(bpTrades)-1]
			}
			return tr != nil
		})
		recipes := -1
		if tr != nil {
			var offers map[string]any
			if nbt.UnmarshalEncoding(tr.SerialisedOffers, &offers, nbt.NetworkLittleEndian) == nil {
				if r, ok := offers["Recipes"].([]any); ok {
					recipes = len(r)
				}
			}
		}
		g.result(tr != nil && tr.DisplayName == c.name && recipes == c.n, fmt.Sprintf("%s に触ると取引の画面（%v・%d 件）", c.ty, tr != nil && tr.DisplayName == c.name, recipes))
		_ = g.conn.WritePacket(&packet.ContainerClose{WindowID: 0})
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", c.ty))
		g.sleep(0.3)
	}

	// 21. equipment・拾う
	bpCraftMu.Lock()
	e0 := len(bpEquip)
	bpCraftMu.Unlock()
	kx, kz := x-4, z+4
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", kx-3, y-1, kz-3, kx+3, y-1, kz+5))
	g.cmd(fmt.Sprintf("/summon t:knight %d %d %d", kx, y, kz))
	g.wait(3, func() bool { return len(g.findL("t:knight")) == 1 })
	ks := g.find("t:knight")
	if len(ks) != 1 {
		g.result(false, "t:knight が出ない")
		return
	}
	k := ks[0]
	has := func(s string) bool {
		bpCraftMu.Lock()
		defer bpCraftMu.Unlock()
		for _, e := range bpEquip[e0:] {
			if e == s {
				return true
			}
		}
		return false
	}
	g.result(g.wait(3, func() bool { return has(fmt.Sprintf("hand %d %d", k, id("iron_sword"))) && has(fmt.Sprintf("head %d %d", k, id("iron_helmet"))) }), "equipment の表: 鉄の剣を手に・鉄のかぶとを頭に")
	taken := func() int {
		bpCraftMu.Lock()
		defer bpCraftMu.Unlock()
		n := 0
		for _, t := range bpTaken {
			if t == k {
				n++
			}
		}
		return n
	}
	g.cmd(fmt.Sprintf("/loot spawn %d %d %d loot \"t_dsword\"", kx, y, kz+2))
	g.result(g.wait(8, func() bool { return taken() == 1 }), "shareables のダイヤの剣を拾う（TakeItemActor）")
	g.sleep(1)
	g.result(!has(fmt.Sprintf("hand %d %d", k, id("diamond_sword"))), "持ち物のあるモブは拾った剣を持ち物へ（手は鉄の剣のまま。BDS と同じ）")
	g.cmd(fmt.Sprintf("/loot spawn %d %d %d loot \"t_bread\"", kx, y, kz+2))
	g.result(g.wait(8, func() bool { return taken() == 2 }), "パン（stored_in_inventory）を拾う")
	g.cmd(fmt.Sprintf("/loot spawn %d %d %d loot \"t_stick\"", kx, y, kz+1))
	g.sleep(4)
	g.result(taken() == 2, "shareables に無い棒は拾わない")
	bpCraftMu.Lock()
	d0 := len(bpDrops)
	bpCraftMu.Unlock()
	g.cmd("/kill @e[type=t:knight]")
	dropped := func(n string) bool {
		bpCraftMu.Lock()
		defer bpCraftMu.Unlock()
		for _, d := range bpDrops[d0:] {
			if d == fmt.Sprint(id(n)) {
				return true
			}
		}
		return false
	}
	g.result(g.wait(3, func() bool { return dropped("iron_sword") && dropped("iron_helmet") }), "slot_drop_chance 1.0 の剣とかぶとを落とす")
	g.sleep(0.5)
	g.result(!dropped("diamond_sword") && !dropped("bread"), "private の持ち物は落とさない")
	g.cmd("/kill @e[type=item]")

	// 22. navigation: 扉
	rx, rz := x+8, z+8
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", rx-2, y-1, rz-10, rx+2, y-1, rz+2))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", rx-2, y, rz-2, rx+2, y+2, rz+2))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", rx-1, y, rz-1, rx+1, y+1, rz+1))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", rx-2, y+3, rz-2, rx+2, y+3, rz+2))
	// 扉は z の向きに通る向き（統合版の扉の cardinal_direction はほかのブロックと 90 度ずれる: east = 南北に通る）
	door := func() {
		g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=false]", rx, y, rz-2))
		g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=true]", rx, y+1, rz-2))
	}
	for _, c := range []struct {
		ty string
		in bool
	}{{"t:opener", true}, {"t:blind", false}} {
		door()
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(rx)+0.5, y, float32(rz)+0.5))
		g.stand(mgl32.Vec3{float32(rx) + 0.5, float32(y), float32(rz) + 0.5})
		g.cmd("/effect @s resistance 30 255 true")
		g.cmd("/gamemode survival")
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", c.ty, rx, y, rz-8))
		g.wait(3, func() bool { return len(g.findL(c.ty)) == 1 })
		ms := g.find(c.ty)
		if len(ms) != 1 {
			g.result(false, c.ty+" が出ない")
			continue
		}
		inside := g.wait(15, func() bool {
			p := g.pos[ms[0]]
			// 部屋の中（扉の升の向こう）まで入ったら
			return p[2] > float32(rz)-0.7 && p[2] < float32(rz)+2
		})
		p := g.posOf(ms[0])
		g.result(inside == c.in, fmt.Sprintf("%s: 扉の向こうの人へ %v（z %.1f）", c.ty, c.in, p[2]-float32(rz)))
		g.cmd("/gamemode creative")
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", c.ty))
		g.sleep(0.5)
	}
	g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x)+0.5, y, float32(z)+0.5))
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})

	// 23. spell_effects
	g.cmd(fmt.Sprintf("/summon t:spell %d %d %d", x+3, y, z+3))
	g.wait(3, func() bool { return len(g.findL("t:spell")) == 1 })
	g.cmd("/effect @e[type=t:spell] weakness 60 0 true")
	g.sleep(1.5)
	g.mu.Lock()
	early := g.said("spell-ok")
	g.mu.Unlock()
	g.cmd("/event entity @e[type=t:spell] t:cast")
	got := g.wait(4, func() bool { return g.said("spell-ok") })
	g.result(!early && got, fmt.Sprintf("spell_effects: 組を足すと鈍化が付き弱体化が消える（前 %v・後 %v）", early, got))
	g.cmd("/kill @e[type=t:spell]")
}
