package main

// karo だけのイベント（担当 E: 作業台・取引・寝る・落とす）の試験。
//   kevwork: 試験用パック（tools/gt-join/script-pack/KaroScriptKW）を入れたワールドで、作業台（書き換え・取消）・金床の名前付け・砥石・
//            エンチャント・取引（行商人）・かまどの取り出し（取消）・醸造・ベッド（取消・起きる）・Q で落とす（取消）を ItemStackRequest で起こし、
//            パックが「KT:kw」で返す文字と、持ち物（/testfor）・要求の返事（ItemStackResponse）を確かめる。
//   走らせ方: script-pack/run.sh 120 kevwork pack:80ee2edf-4480-42af-a75a-fc56fcb3a020

import (
	"bytes"
	"fmt"
	"math"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kWorkTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	// 持ち物・作業ブロックの番号（入れ物, 場所）→ stack id。返事（状態）。作業台のレシピの番号。エンチャントの候補。取引
	var km sync.Mutex
	ids := map[[2]byte]int32{}
	status := map[int32]uint8{}
	recipes := map[string]uint32{}
	var enchOpts []uint32
	var trades []map[string]any
	hot := func(c byte) bool {
		return c == protocol.ContainerHotBar || c == protocol.ContainerInventory || c == protocol.ContainerCombinedHotBarAndInventory
	}
	hooks = append(hooks, func(pk packet.Packet) {
		km.Lock()
		defer km.Unlock()
		switch p := pk.(type) {
		case *packet.CraftingData:
			for _, r := range p.ShapedRecipes {
				recipes[r.RecipeID] = r.RecipeNetworkID
			}
			for _, r := range p.ShapelessRecipes {
				recipes[r.RecipeID] = r.RecipeNetworkID
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					ids[[2]byte{protocol.ContainerHotBar, byte(i)}] = it.StackNetworkID
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				ids[[2]byte{protocol.ContainerHotBar, byte(p.Slot)}] = p.NewItem.StackNetworkID
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				status[r.RequestID] = r.Status
				for _, ci := range r.ContainerInfo {
					c := ci.Container.ContainerID
					if hot(c) {
						c = protocol.ContainerHotBar
					}
					for _, sl := range ci.SlotInfo {
						ids[[2]byte{c, sl.Slot}] = sl.StackNetworkID
					}
				}
			}
		case *packet.PlayerEnchantOptions:
			enchOpts = nil
			for _, o := range p.Options {
				enchOpts = append(enchOpts, o.RecipeNetworkID)
			}
		case *packet.UpdateTrade:
			var m map[string]any
			if err := nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m); err == nil {
				trades = nil
				rs, _ := m["Recipes"].([]any)
				for _, r := range rs {
					if x, ok := r.(map[string]any); ok {
						trades = append(trades, x)
					}
				}
			}
		}
	})
	slot := func(c, s byte) protocol.StackRequestSlotInfo {
		km.Lock()
		defer km.Unlock()
		k := c
		if hot(c) {
			k = protocol.ContainerHotBar
		}
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: s, StackNetworkID: ids[[2]byte{k, s}]}
	}
	req := int32(-7000)
	send := func(acts []protocol.StackRequestAction, filters []string) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts, FilterStrings: filters}}})
		return req
	}
	// 返事の状態（0 = 通った。来なければ 255）
	answer := func(id int32) uint8 {
		var st uint8 = 255
		g.wait(3, func() bool {
			km.Lock()
			defer km.Unlock()
			s, ok := status[id]
			if ok {
				st = s
			}
			return ok
		})
		return st
	}
	place := func(from byte, c, s byte, n byte) uint8 {
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = n, slot(protocol.ContainerHotBar, from), slot(c, s)
		return answer(send([]protocol.StackRequestAction{a}, nil))
	}
	// 作って（craft）材料を使い（consume: 入れ物, 場所, 数）、できた物を n 個 ホットバー to へ
	make1 := func(craft protocol.StackRequestAction, consume [][3]byte, n byte, to byte, filters []string) uint8 {
		acts := []protocol.StackRequestAction{craft}
		for _, c := range consume {
			d := &protocol.ConsumeStackRequestAction{}
			d.Count, d.Source = c[2], slot(c[0], c[1])
			acts = append(acts, d)
		}
		t := &protocol.TakeStackRequestAction{}
		t.Count = n
		t.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: req - 2}
		t.Destination = slot(protocol.ContainerHotBar, to)
		acts = append(acts, t)
		return answer(send(acts, filters))
	}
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
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:kw") {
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
	setMode := func(m string) {
		chat("!mode " + m)
		seen("mode " + m)
	}

	go func() {
		defer g.done()
		g.result(seenIn(10, "ready true"), "globalThis.karo がある（KaroScriptKW）")
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		g.try("/gamemode survival @s")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-6, fy-1, fz-6, fx+6, fy-1, fz+6))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-6, fy, fz-6, fx+6, fy+4, fz+6))
		g.try("/kill @e[type=!player]")
		reset := func() {
			g.try("/clear @s")
			g.sleep(0.4)
		}
		// 作業ブロックを置いて開く（東 2 ブロック）
		openAt := func(block string) {
			g.try(fmt.Sprintf("/setblock %d %d %d %s", fx+2, fy, fz, block))
			g.sleep(0.3)
			g.clickBlock(fx+2, fy, fz, 1, 0)
			g.sleep(0.4)
		}
		closeWin := func() {
			_ = conn.WritePacket(&packet.ContainerClose{WindowID: 0, ContainerType: 0})
			g.sleep(0.3)
		}

		// ---- 作業台: 書き換え（板 → ダイヤ）----
		km.Lock()
		planks := recipes["minecraft:oak_planks"]
		km.Unlock()
		g.result(planks != 0, fmt.Sprintf("CraftingData にオークの板のレシピがある（%d）", planks))
		reset()
		g.try("/give @s oak_log 1")
		g.sleep(0.3)
		setMode("craftRewrite")
		setMark()
		st := make1(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: planks, NumberOfCrafts: 1}, [][3]byte{{protocol.ContainerHotBar, 0, 1}}, 4, 1, nil)
		g.result(st == 0, fmt.Sprintf("板を作る要求が通った（%d）", st))
		g.result(seen("craftB", "minecraft:oak_planksx4"), "karo.beforeEvents.playerCraft（recipeId・result）")
		g.result(g.try("/testfor @s[hasitem={item=diamond,quantity=4}]"), "playerCraft で書き換えた出来上がり（ダイヤ 4）が持ち物にある")
		g.result(g.try("/testfor @s[hasitem={item=oak_planks,quantity=0}]"), "板は来ていない")

		// ---- 作業台: 取消 ----
		reset()
		g.try("/give @s oak_log 1")
		g.sleep(0.3)
		setMode("craftCancel")
		setMark()
		st = make1(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: planks, NumberOfCrafts: 1}, [][3]byte{{protocol.ContainerHotBar, 0, 1}}, 4, 1, nil)
		g.result(st != 0 && st != 255, fmt.Sprintf("止めた作る要求は断られた（%d）", st))
		g.result(seen("craftB"), "playerCraft の before は呼ばれた")
		g.sleep(0.5)
		g.result(g.try("/testfor @s[hasitem={item=oak_log,quantity=1}]"), "止めたので原木は残る")
		g.result(!has("crafted"), "止めたので正式の playerCraftRecipe は出ない")
		setMode("none")

		// ---- Q で落とす（取消 → 通す）----
		reset()
		g.try("/give @s dirt 5")
		g.sleep(0.3)
		setMode("dropCancel")
		setMark()
		d := &protocol.DropStackRequestAction{}
		d.Count, d.Source = 2, slot(protocol.ContainerHotBar, 0)
		st = answer(send([]protocol.StackRequestAction{d}, nil))
		g.result(seen("dropB minecraft:dirtx2 slot=0"), "karo.beforeEvents.playerItemDrop（数・場所）")
		g.result(st != 0, fmt.Sprintf("止めた Drop は断られた（%d）", st))
		g.sleep(0.4)
		g.result(g.try("/testfor @s[hasitem={item=dirt,quantity=5}]"), "止めたので土 5 のまま")
		setMode("none")
		d = &protocol.DropStackRequestAction{}
		d.Count, d.Source = 2, slot(protocol.ContainerHotBar, 0)
		st = answer(send([]protocol.StackRequestAction{d}, nil))
		g.result(st == 0, "止めなければ落とせる")
		g.sleep(0.4)
		g.result(g.try("/testfor @s[hasitem={item=dirt,quantity=3}]"), "土 3 になった")
		g.try("/kill @e[type=item]")

		// ---- 金床: 名前付け（before で名前を付け直す）----
		reset()
		g.try("/xp 30L @s")
		g.try("/give @s diamond_sword")
		g.sleep(0.3)
		openAt("anvil")
		g.result(place(0, protocol.ContainerAnvilInput, 1, 1) == 0, "金床に剣を置いた")
		setMark()
		st = make1(&protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: 0, FilterStringIndex: 0}, [][3]byte{{protocol.ContainerAnvilInput, 1, 1}}, 1, 1, []string{"Blade"})
		g.result(st == 0, fmt.Sprintf("金床の要求が通った（%d）", st))
		g.result(seen("anvilB minecraft:diamond_swordx1", "name=Blade"), "karo.beforeEvents.anvilUse（left・name・levelCost）")
		g.result(seen("anvil ", "name=Karo Blade", "evname=Karo Blade"), "anvilUse で付け直した名前が結果と after に入る")
		closeWin()

		// ---- 砥石: 経験値を書き換える ----
		reset()
		g.try("/give @s diamond_sword")
		g.sleep(0.3)
		g.try("/enchant @s sharpness 3")
		openAt("grindstone")
		g.result(place(0, protocol.ContainerGrindstoneInput, 16, 1) == 0, "砥石に剣を置いた")
		setMark()
		st = make1(&protocol.CraftGrindstoneRecipeStackRequestAction{RecipeNetworkID: 0, NumberOfCrafts: 1}, [][3]byte{{protocol.ContainerGrindstoneInput, 16, 1}}, 1, 1, nil)
		g.result(st == 0, fmt.Sprintf("砥石の要求が通った（%d）", st))
		g.result(seen("grindB minecraft:diamond_swordx1"), "karo.beforeEvents.grindstoneUse（inputs・result・experience）")
		g.result(seen("grind xp=7"), "grindstoneUse で書き換えた経験値が after に入る")
		closeWin()

		// ---- エンチャント ----
		reset()
		g.try("/xp 30L @s")
		g.try("/give @s diamond_sword")
		g.try("/give @s lapis_lazuli 3")
		g.sleep(0.3)
		openAt("enchanting_table")
		km.Lock()
		enchOpts = nil
		km.Unlock()
		place(0, protocol.ContainerEnchantingInput, 14, 1)
		place(1, protocol.ContainerEnchantingMaterial, 15, 3)
		var opt uint32
		g.wait(3, func() bool {
			km.Lock()
			defer km.Unlock()
			if len(enchOpts) > 0 {
				opt = enchOpts[0]
			}
			return opt != 0
		})
		g.result(opt != 0, "エンチャントの候補が来た")
		setMark()
		st = make1(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: opt, NumberOfCrafts: 1}, [][3]byte{{protocol.ContainerEnchantingInput, 14, 1}}, 1, 2, nil)
		g.result(st == 0, fmt.Sprintf("エンチャントの要求が通った（%d）", st))
		g.result(seen("enchB minecraft:diamond_swordx1", "cost=1"), "karo.beforeEvents.itemEnchant（itemStack・enchantments・levelCost）")
		g.result(seen("ench minecraft:diamond_swordx1 block=minecraft:enchanting_table"), "karo.afterEvents.itemEnchant（block）")
		closeWin()

		// ---- かまどの出来上がりを取る（取消 → 通す）。試験では出来上がりの場所へ直に置いてから取る ----
		reset()
		g.try("/give @s iron_ingot 3")
		g.sleep(0.3)
		openAt("furnace")
		g.result(place(0, protocol.ContainerFurnaceResult, 2, 3) == 0, "かまどの出来上がりの場所に鉄を置いた（試験の近道）")
		setMode("furnaceCancel")
		setMark()
		tk := &protocol.TakeStackRequestAction{}
		tk.Count, tk.Source, tk.Destination = 3, slot(protocol.ContainerFurnaceResult, 2), slot(protocol.ContainerHotBar, 0)
		st = answer(send([]protocol.StackRequestAction{tk}, nil))
		g.result(seen("furnaceB minecraft:iron_ingotx3 block=minecraft:furnace"), "karo.beforeEvents.furnaceTake")
		g.result(st != 0, fmt.Sprintf("止めた取り出しは断られた（%d）", st))
		setMode("none")
		setMark()
		tk = &protocol.TakeStackRequestAction{}
		tk.Count, tk.Source, tk.Destination = 3, slot(protocol.ContainerFurnaceResult, 2), slot(protocol.ContainerHotBar, 0)
		st = answer(send([]protocol.StackRequestAction{tk}, nil))
		g.result(st == 0 && seen("furnace minecraft:iron_ingotx3"), "karo.afterEvents.furnaceTake（取った数）")
		closeWin()

		// ---- 取引（行商人。もらう物をダイヤに書き換える）----
		reset()
		g.try("/give @s emerald 64")
		g.sleep(0.3)
		g.try(fmt.Sprintf("/summon wandering_trader %d %d %d", fx+3, fy, fz))
		g.sleep(1)
		tr := g.find("wandering_trader")
		if len(tr) > 0 {
			g.interact(tr[0], 0)
		}
		g.wait(3, func() bool { km.Lock(); defer km.Unlock(); return len(trades) > 0 })
		km.Lock()
		var t0 map[string]any
		for _, t := range trades {
			if a, ok := t["buyA"].(map[string]any); ok && fmt.Sprint(a["Name"]) == "minecraft:emerald" && t["buyB"] == nil {
				t0 = t
				break
			}
		}
		km.Unlock()
		g.result(t0 != nil, "行商人の取引の一覧が来た（エメラルドだけの取引がある）")
		if t0 != nil {
			ac := byte(toInt(t0["buyCountA"]))
			sc := byte(toInt(t0["sell"].(map[string]any)["Count"]))
			net := uint32(toInt(t0["netId"]))
			place(0, protocol.ContainerTradeTwoIngredientOne, 4, ac)
			setMode("tradeRewrite")
			setMark()
			st = make1(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: net, NumberOfCrafts: 1}, [][3]byte{{protocol.ContainerTradeTwoIngredientOne, 4, ac}}, sc, 1, nil)
			g.result(st == 0, fmt.Sprintf("取引の要求が通った（%d）", st))
			g.result(seen("tradeB minecraft:wandering_trader minecraft:emerald"), "karo.beforeEvents.villagerTrade（entity・inputs・result）")
			g.result(seen("trade minecraft:diamondx1"), "villagerTrade で書き換えたもらう物が after に入る")
			g.sleep(0.4)
			g.result(g.try("/testfor @s[hasitem={item=diamond,quantity=1}]"), "書き換えたもらう物（ダイヤ）が持ち物にある")
			setMode("none")
		}
		closeWin()
		g.try("/kill @e[type=wandering_trader]")

		// ---- 醸造（20 秒）----
		reset()
		g.try("/give @s nether_wart")
		g.try("/give @s potion 1 0")
		g.try("/give @s blaze_powder")
		g.sleep(0.4)
		openAt("brewing_stand")
		place(0, protocol.ContainerBrewingStandInput, 0, 1)
		place(1, protocol.ContainerBrewingStandResult, 1, 1)
		place(2, protocol.ContainerBrewingStandFuel, 4, 1)
		setMark()
		g.result(seenIn(25, "brew minecraft:potionx1", "block=minecraft:brewing_stand"), "karo.afterEvents.brewComplete（できた瓶・block）")
		closeWin()

		// ---- ベッド（取消 → 眠る → 起きる）----
		reset()
		g.try(fmt.Sprintf("/setblock %d %d %d air", fx+2, fy, fz))
		g.try(fmt.Sprintf("/setblock %d %d %d bed", fx+2, fy, fz))
		g.try("/time set midnight")
		g.try("/weather clear")
		g.try("/kill @e[type=!player]")
		g.sleep(0.4)
		setMode("sleepCancel")
		setMark()
		g.clickBlock(fx+2, fy, fz, 1, 0)
		g.result(seen("sleepB minecraft:bed"), "karo.beforeEvents.playerSleep")
		g.sleep(0.5)
		g.result(!has("sleep "+name), "止めたので眠らない（after が出ない）")
		setMode("none")
		setMark()
		g.clickBlock(fx+2, fy, fz, 1, 0)
		g.result(seen("sleep "+name), "karo.afterEvents.playerSleep")
		_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: gd.EntityRuntimeID, ActionType: protocol.PlayerActionStopSleeping})
		g.result(seen("wake Left"), "karo.afterEvents.playerWake（自分で起きた: Left）")
		g.try("/time set day")
	}()
	time.Sleep(1 * time.Second)
}
