package main

// ScriptAPI の「操作で起きるイベント」の試験。
//   scriptev: 試験用パック（tools/gt-join/script-pack/KaroScriptEV）を入れたワールドで、ボタン・レバー・感圧板・叩く・入れ物・拾う・落とす・
//             カーソル・クラフト・飼い慣らし・弓・エモート・コマンドのパケットを実際に起こし、パックが「KT:ev」で返す文字を確かめる。
//             スクリプトから出した矢（ProjectileComponent の owner・shoot・動的プロパティ・remove）も見る。
//   evwatch:  2 人目。もう 1 人（Tester）の名札（SetActorData の 4 番）が「KT名札2」→「KT名札3」と見えるかを確かめる。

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

func scriptEVTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	recipes := map[string]uint32{}
	var window byte
	hooks = append(hooks, func(pk packet.Packet) {
		g.mu.Lock()
		defer g.mu.Unlock()
		switch p := pk.(type) {
		case *packet.CraftingData:
			for _, r := range p.ShapedRecipes {
				recipes[r.RecipeID] = r.RecipeNetworkID
			}
			for _, r := range p.ShapelessRecipes {
				recipes[r.RecipeID] = r.RecipeNetworkID
			}
		case *packet.ContainerOpen:
			window = p.WindowID
		case *packet.ItemStackResponse:
			// 通った要求で変わった持ち物の番号（次の要求で使う）
			for _, r := range p.Responses {
				for _, ci := range r.ContainerInfo {
					c := ci.Container.ContainerID
					if c != protocol.ContainerHotBar && c != protocol.ContainerInventory && c != protocol.ContainerCombinedHotBarAndInventory {
						continue
					}
					for _, sl := range ci.SlotInfo {
						it := g.hot[uint32(sl.Slot)]
						it.StackNetworkID = sl.StackNetworkID
						it.Stack.Count = uint16(sl.Count)
						if sl.Count == 0 {
							it = protocol.ItemInstance{}
						}
						g.hot[uint32(sl.Slot)] = it
					}
				}
			}
		}
	})
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(200 * time.Millisecond)
	}
	seenIn := func(secs float64, subs ...string) bool {
		return g.wait(secs, func() bool {
			for _, t := range g.texts {
				if !strings.Contains(t, "KT:ev") {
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
	seen := func(subs ...string) bool { return seenIn(4, subs...) }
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
	slot := func(s byte) protocol.StackRequestSlotInfo {
		g.mu.Lock()
		defer g.mu.Unlock()
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: s, StackNetworkID: g.hot[uint32(s)].StackNetworkID}
	}
	req := int32(-1)
	request := func(acts ...protocol.StackRequestAction) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
		time.Sleep(400 * time.Millisecond)
		return req
	}
	authInput := func(pitch float32, acts []protocol.PlayerBlockAction) {
		g.tick++
		pk := &packet.PlayerAuthInput{Position: g.at, Pitch: pitch, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if len(acts) > 0 {
			pk.InputData.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option(acts)
		}
		_ = conn.WritePacket(pk)
	}

	go func() {
		time.Sleep(1500 * time.Millisecond)
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		g.try("/gamemode creative @s")
		g.result(seen("KT:ev packet CommandRequestPacket "+name), "server-net beforeEvents.packetReceive（monitoredPacketIds: CommandRequestPacket）")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-7, fy-1, fz-7, fx+7, fy-1, fz+7))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-7, fy, fz-7, fx+7, fy+5, fz+7))
		g.try("/clear @s")
		g.sleep(0.5)

		// ---- 名札（2 人目の evwatch が見る） ----
		chat("!name")
		g.result(seen("KT:ev name set"), "Player.nameTag を書いた（見えるかは evwatch）")

		// ---- ボタン・レバー ----
		g.try(fmt.Sprintf(`/setblock %d %d %d stone_button ["facing_direction"=1]`, fx+2, fy, fz))
		g.try(fmt.Sprintf(`/setblock %d %d %d lever ["lever_direction"="up_north_south"]`, fx-2, fy, fz))
		g.sleep(0.3)
		g.clickBlock(fx+2, fy, fz, 1, 8)
		g.result(seen("KT:ev buttonPush minecraft:player minecraft:stone_button"), "afterEvents.buttonPush（押した人・ブロック）")
		g.clickBlock(fx-2, fy, fz, 1, 8)
		g.result(seen("KT:ev lever "+name+" true"), "afterEvents.leverAction（isPowered）")

		// ---- 叩く ----
		authInput(0, []protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: protocol.BlockPos{fx + 1, fy - 1, fz}, Face: 1}})
		g.result(seen("KT:ev hitBlock minecraft:player minecraft:stone Up"), "afterEvents.entityHitBlock（叩いたブロック・面）")
		authInput(0, []protocol.PlayerBlockAction{{Action: protocol.PlayerActionAbortBreak, BlockPos: protocol.BlockPos{fx + 1, fy - 1, fz}, Face: 1}})

		// ---- 入れ物 ----
		g.try(fmt.Sprintf("/setblock %d %d %d chest", fx-2, fy, fz-2))
		g.sleep(0.3)
		g.clickBlock(fx-2, fy, fz-2, 1, 8)
		g.result(seen("KT:ev open "+name+" minecraft:chest"), "afterEvents.blockContainerOpened")
		g.mu.Lock()
		w := window
		g.mu.Unlock()
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: w, ContainerType: 0})
		g.result(seen("KT:ev close "+name+" minecraft:chest"), "afterEvents.blockContainerClosed")

		// ---- 感圧板 ----
		g.try(fmt.Sprintf("/setblock %d %d %d stone_pressure_plate", fx+2, fy, fz+2))
		g.sleep(0.3)
		g.stand(mgl32.Vec3{float32(fx) + 2.5, float32(fy), float32(fz) + 2.5})
		g.result(seen("KT:ev plate minecraft:player minecraft:stone_pressure_plate 0->"), "afterEvents.pressurePlatePush（乗った人・強さ）")
		g.stand(home)

		// ---- 拾う ----
		chat("!item")
		g.result(seen("KT:ev item spawned"), "物を落とした")
		g.sleep(0.6) // 拾えるまで 10 tick
		g.stand(mgl32.Vec3{home[0] + 2, home[1], home[2]})
		g.result(seen("KT:ev pickupB minecraft:player minecraft:item"), "beforeEvents.entityItemPickup")
		g.result(seen("KT:ev pickup minecraft:player minecraft:diamondx2"), "afterEvents.entityItemPickup（拾った物と数）")
		g.stand(home)

		// ---- 落とす・カーソル ----
		g.try("/clear @s")
		g.try("/give @s stick 3")
		g.sleep(0.5)
		request(&protocol.DropStackRequestAction{Count: 1, Source: slot(0)})
		g.result(seen("KT:ev drop minecraft:player minecraft:stick"), "afterEvents.entityItemDrop（落ちた物の Entity と中身）")
		g.sleep(0.3)
		take := &protocol.TakeStackRequestAction{}
		take.Count, take.Source = 1, slot(0)
		take.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0}
		r1 := request(take)
		g.result(seen("KT:ev grab minecraft:stickx1"), "afterEvents.playerCursorItemGrab（d.ts に無い・MakeCountry が使う）")
		place := &protocol.PlaceStackRequestAction{}
		place.Count = 1
		place.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: r1}
		place.Destination = slot(4)
		request(place)
		g.result(seen("KT:ev release minecraft:stickx1"), "afterEvents.playerCursorItemRelease")

		// ---- クラフト ----
		g.try("/clear @s")
		g.try("/give @s oak_log 1")
		g.sleep(0.5)
		g.mu.Lock()
		rid := recipes["minecraft:oak_planks"]
		if rid == 0 {
			for k, v := range recipes {
				if strings.Contains(k, "oak_planks") {
					rid = v
					break
				}
			}
		}
		g.mu.Unlock()
		use := &protocol.ConsumeStackRequestAction{}
		use.Count, use.Source = 1, slot(0)
		out := &protocol.TakeStackRequestAction{}
		out.Count = 4
		out.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: req - 2}
		out.Destination = slot(5)
		request(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: rid, NumberOfCrafts: 1}, use, out)
		g.result(seen("KT:ev craft "+name+" minecraft:oak_planksx4"), fmt.Sprintf("afterEvents.playerCraftRecipe（d.ts に無い・MakeCountry が使う。レシピ %d）", rid))

		// ---- 飼い慣らす ----
		g.try("/clear @s")
		g.try("/give @s bone 64")
		g.try(fmt.Sprintf("/summon wolf %d %d %d", fx, fy, fz-4))
		g.sleep(0.8)
		g.hold(0)
		wolves := g.find("wolf")
		tamed := false
		if len(wolves) > 0 {
			for i := 0; i < 40 && !tamed; i++ {
				g.interact(wolves[len(wolves)-1], 0)
				tamed = seenIn(0.4, "KT:ev tamed minecraft:wolf by=minecraft:player")
			}
		}
		g.result(tamed, "afterEvents.entityTamed（d.ts に無い・MakeCountry が使う）")

		// ---- エモート ----
		_ = conn.WritePacket(&packet.Emote{EntityRuntimeID: gd.EntityRuntimeID, EmoteID: "kt-emote-1"})
		g.result(seen("KT:ev emote "+name+" kt-emote-1"), "afterEvents.playerEmote")

		// ---- スクリプトの矢（Entity として） ----
		chat("!arrow")
		g.result(seen("KT:ev arrow valid=true type=minecraft:arrow dp=7 owner="+name+" found=true"), "スクリプトの矢: spawnEntity・isValid・typeId・動的プロパティ・ProjectileComponent.owner・getEntities")
		g.result(seen("KT:ev projBlock minecraft:arrow valid=true src=minecraft:player block=minecraft:stone dp=7"), "afterEvents.projectileHitBlock（撃った人・当たったブロック・矢の動的プロパティ）")
		g.result(seen("KT:ev removed minecraft:arrow"), "矢の remove → afterEvents.entityRemove")
		chat("!rm")
		g.result(seen("KT:ev rm valid=false"), "矢の remove（すぐ isValid が false）")
		chat("!cow")
		g.result(seen("KT:ev projEnt minecraft:arrow src=minecraft:player hit=minecraft:cow"), "afterEvents.projectileHitEntity（撃った人・当たった牛）")
		g.result(seen("KT:ev hurtProj minecraft:cow proj=minecraft:arrow by=minecraft:player"), "entityHurt の damageSource.damagingProjectile・damagingEntity")

		// ---- 弓（プレイヤーが撃つ） ----
		g.try("/clear @s")
		g.try("/give @s bow")
		g.try("/give @s arrow 8")
		g.sleep(0.5)
		g.hold(0)
		authInput(60, nil)
		g.mu.Lock()
		held := g.hot[0]
		g.mu.Unlock()
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{ActionType: protocol.UseItemActionClickAir, HotBarSlot: 0, Position: g.at, HeldItem: held}})
		g.sleep(1.2)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0, HeldItem: held, HeadPosition: g.at}})
		g.result(seen("KT:ev stopUse minecraft:bow"), "afterEvents.itemStopUse（弓を放した）")
		g.result(seenIn(6, "KT:ev projBlock minecraft:arrow valid=true src=minecraft:player"), "弓の矢が地面に当たる（projectileHitBlock・撃った人）")

		// ---- 名札を変える（evwatch が見る） ----
		g.sleep(2)
		chat("!name3")
		g.result(seen("KT:ev name3 set"), "Player.nameTag を書き直した")
		fmt.Printf("[%s]   %s\n", name, line("KT:ev arrow"))
		g.done()
	}()
}

// 2 人目: Tester の名札が見えるか
func evWatch(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	tester := uint64(0)
	names := []string{}
	hooks = append(hooks, func(pk packet.Packet) {
		g.mu.Lock()
		defer g.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddPlayer:
			if p.Username == "Tester" {
				tester = p.EntityRuntimeID
				fmt.Printf("[%s] Tester が見えた rid=%d\n", name, tester)
			}
		case *packet.SetActorData:
			if p.EntityRuntimeID == tester && tester != 0 {
				if v, ok := p.EntityMetadata[protocol.EntityDataKeyName]; ok {
					names = append(names, fmt.Sprint(v))
					fmt.Printf("[%s] Tester の名札 %v\n", name, v)
				}
			}
		}
	})
	has := func(s string) func() bool {
		return func() bool {
			for _, n := range names {
				if n == s {
					return true
				}
			}
			return false
		}
	}
	go func() {
		g.result(g.wait(30, has("KT名札2")), "あとから入った人にも、ほかの人の名札（KT名札2）が見える")
		g.result(g.wait(120, has("KT名札3")), "名札を書き直すと、ほかの人に見える（KT名札3）")
		g.done()
	}()
}
