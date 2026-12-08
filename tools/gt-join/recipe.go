package main

// "recipe" モード: 行動パックのレシピの試験（サバイバル）。Earth のパック＋試験用パック（タグの材料）を入れたサーバーで動かす。
//
//	CraftingData からパックのレシピの番号を引き、持ち物から直接材料を使って作る（CraftRecipe / CraftRecipeAuto）。
//	1. 形あり   mc:mixer_recipe（鉄インゴット 2・ガラス 1 → mc:mixer）
//	2. 形なし   mc:safe_tnt_recipe を 2 回まとめて（TNT 2 → mc:safe_tnt_item 2）
//	3. パックの物が材料 mc:sl_recycle_mob_173（mc:sl_relic_173 → mc:sl_shadow_dust）
//	4. タグの材料 KARO_RCP_TAG（既定 karotest:planks_to_emerald: minecraft:planks のタグ 2 → エメラルド 3。オークとトウヒの板）
//	5. 断られるはず: 土 3 で mixer・鉄 1 とガラス 1 で mixer（数が足りない）
//	6. かまど: 牛乳バケツ → mc:cheese_bucket（mc:cheese_bucket_recipe）、生の牛肉は焼けない（minecraft:furnace_beef を tags "delete" で上書き）
//
// 最後に「確認OK/確認NG: …」を出す。

import (
	"fmt"
	"os"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func recipeTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), move func(mgl32.Vec3, ...int)) {
	var mu sync.Mutex
	hot := map[byte]protocol.ItemInstance{}
	recipes := map[string]uint32{} // identifier#台 → 番号
	results := map[int32]uint8{}
	cmdOK := make(chan bool, 8)
	var window byte
	win := map[byte]protocol.ItemInstance{} // 開いている入れ物の中身（場所 → 物）
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	show := func(it protocol.ItemInstance) string {
		if it.Stack.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d", names[it.Stack.NetworkID], it.Stack.Count)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.CraftingData:
			for _, r := range p.ShapedRecipes {
				recipes[r.RecipeID+"#"+r.Block] = r.RecipeNetworkID
			}
			for _, r := range p.ShapelessRecipes {
				recipes[r.RecipeID+"#"+r.Block] = r.RecipeNetworkID
			}
			fmt.Printf("[%s] [R] CraftingData 形あり %d・形なし %d\n", name, len(p.ShapedRecipes), len(p.ShapelessRecipes))
		case *packet.CommandOutput:
			select {
			case cmdOK <- p.SuccessCount > 0:
			default:
			}
		case *packet.ContainerOpen:
			window = p.WindowID
			win = map[byte]protocol.ItemInstance{}
		case *packet.InventoryContent:
			for i, it := range p.Content {
				if p.WindowID == 0 && i < 9 {
					hot[byte(i)] = it
				} else if p.WindowID == uint32(window) && window != 0 {
					win[byte(i)] = it
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				hot[byte(p.Slot)] = p.NewItem
			} else if p.WindowID == uint32(window) && window != 0 {
				win[byte(p.Slot)] = p.NewItem
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				results[r.RequestID] = r.Status
				fmt.Printf("[%s] [R] 返事 要求=%d 結果=%d\n", name, r.RequestID, r.Status)
				for _, ci := range r.ContainerInfo {
					c := ci.Container.ContainerID
					for _, sl := range ci.SlotInfo {
						if c == protocol.ContainerHotBar || c == protocol.ContainerInventory || c == protocol.ContainerCombinedHotBarAndInventory {
							it := hot[sl.Slot]
							it.StackNetworkID = sl.StackNetworkID
							it.Stack.Count = uint16(sl.Count)
							if sl.Count == 0 {
								it = protocol.ItemInstance{}
							}
							hot[sl.Slot] = it
						}
					}
				}
			}
		}
	})
	hotSlot := func(s byte) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: s, StackNetworkID: hot[s].StackNetworkID}
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	req := int32(-1)
	// 作る: craft（CraftRecipe か AutoCraft）、材料は持ち物の (場所, 数)、できた物を n 個 持ち物 to へ
	craft := func(a protocol.StackRequestAction, use [][2]byte, n byte, to byte) int32 {
		req -= 2
		acts := []protocol.StackRequestAction{a}
		for _, u := range use {
			d := &protocol.ConsumeStackRequestAction{}
			d.Count, d.Source = u[1], hotSlot(u[0])
			acts = append(acts, d)
		}
		t := &protocol.TakeStackRequestAction{}
		t.Count = n
		t.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: req}
		t.Destination = hotSlot(to)
		acts = append(acts, t)
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
		time.Sleep(600 * time.Millisecond)
		return req
	}
	status := func(id int32) int {
		mu.Lock()
		defer mu.Unlock()
		s, ok := results[id]
		if !ok {
			return -1
		}
		return int(s)
	}
	// 持ち物に item が n 個あるか（/testfor の返事で）
	has := func(item string, n int) bool {
		for len(cmdOK) > 0 {
			<-cmdOK
		}
		cmd(fmt.Sprintf("/testfor @s[hasitem={item=%s,quantity=%d}]", item, n))
		select {
		case ok := <-cmdOK:
			return ok
		case <-time.After(2 * time.Second):
			return false
		}
	}
	id := func(k string) uint32 {
		mu.Lock()
		defer mu.Unlock()
		return recipes[k]
	}
	reset := func(gives ...string) {
		cmd("/clear")
		time.Sleep(300 * time.Millisecond)
		for _, g := range gives {
			cmd("/give @s " + g)
			time.Sleep(200 * time.Millisecond)
		}
		time.Sleep(500 * time.Millisecond)
	}
	// 材料をそろえて作るのは別の goroutine で（CraftingData を読み落とさないよう、hooks は先に足す）
	go func() {
		time.Sleep(1500 * time.Millisecond)
		cmd("/gamerule commandblocksenabled false")
		cmd("/gamerule sendcommandfeedback true")
		cmd("/gamemode survival")
		time.Sleep(300 * time.Millisecond)

		// 1. 形あり
		mixer := id("mc:mixer_recipe#crafting_table")
		fmt.Printf("[%s] [R] 番号 mixer=%d\n", name, mixer)
		reset("iron_ingot 2", "glass 1")
		r := craft(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: mixer, NumberOfCrafts: 1}, [][2]byte{{0, 2}, {1, 1}}, 1, 5)
		result(mixer != 0 && status(r) == 0 && has("mc:mixer", 1), fmt.Sprintf("形あり mc:mixer_recipe（返事 %d）", status(r)))

		// 2. 形なしを 2 回まとめて（レシピの本から）
		tnt := id("mc:safe_tnt_recipe#crafting_table")
		reset("tnt 2")
		r = craft(&protocol.AutoCraftRecipeStackRequestAction{RecipeNetworkID: tnt, NumberOfCrafts: 2}, [][2]byte{{0, 2}}, 2, 5)
		result(tnt != 0 && status(r) == 0 && has("mc:safe_tnt_item", 2) && has("tnt", 0), fmt.Sprintf("形なし×2 mc:safe_tnt_recipe（返事 %d）", status(r)))

		// 3. パックの物が材料
		relic := id("mc:sl_recycle_mob_173#crafting_table")
		reset("mc:sl_relic_173 1")
		r = craft(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: relic, NumberOfCrafts: 1}, [][2]byte{{0, 1}}, 1, 5)
		result(relic != 0 && status(r) == 0 && has("mc:sl_shadow_dust", 1), fmt.Sprintf("パックの材料 mc:sl_recycle_mob_173（返事 %d）", status(r)))

		// 4. タグの材料
		tk := os.Getenv("KARO_RCP_TAG")
		if tk == "" {
			tk = "karotest:planks_to_emerald"
		}
		tag := id(tk + "#crafting_table")
		reset("oak_planks 1", "spruce_planks 1")
		r = craft(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: tag, NumberOfCrafts: 1}, [][2]byte{{0, 1}, {1, 1}}, 3, 5)
		result(tag != 0 && status(r) == 0 && has("emerald", 3) && has("oak_planks", 0), fmt.Sprintf("タグの材料 %s（返事 %d）", tk, status(r)))

		// 5. 断られるはず
		reset("dirt 3")
		r = craft(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: mixer, NumberOfCrafts: 1}, [][2]byte{{0, 3}}, 1, 5)
		result(status(r) > 0 && has("dirt", 3), fmt.Sprintf("違う材料で mixer は断る（返事 %d）", status(r)))
		reset("iron_ingot 1", "glass 1")
		r = craft(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: mixer, NumberOfCrafts: 1}, [][2]byte{{0, 1}, {1, 1}}, 1, 5)
		result(status(r) > 0 && has("iron_ingot", 1) && has("mc:mixer", 0), fmt.Sprintf("材料が足りない mixer は断る（返事 %d）", status(r)))

		// 6. かまど（A: 牛乳バケツ → チーズ、B: 生の牛肉 → 焼けない）
		reset("milk_bucket 1", "coal 2", "beef 1")
		x := posX()
		p := mgl32.Vec3{float32(x) + 0.5, 51.62, 15014.5}
		move(p)
		open := func(bx int32) {
			cmd(fmt.Sprintf("/setblock %d 50 15016 furnace", bx))
			time.Sleep(300 * time.Millisecond)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bx, 50, 15016}, BlockFace: 2, Position: p,
			}})
			time.Sleep(500 * time.Millisecond)
		}
		reopen := func(bx int32) {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bx, 50, 15016}, BlockFace: 2, Position: p,
			}})
			time.Sleep(500 * time.Millisecond)
		}
		closeWin := func() {
			mu.Lock()
			w := window
			mu.Unlock()
			_ = conn.WritePacket(&packet.ContainerClose{WindowID: w})
			time.Sleep(300 * time.Millisecond)
		}
		put := func(from byte, c byte, slot byte) {
			a := &protocol.PlaceStackRequestAction{}
			a.Count, a.Source = 1, hotSlot(from)
			a.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: slot}
			req -= 2
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: []protocol.StackRequestAction{a}}}})
			time.Sleep(400 * time.Millisecond)
			fmt.Printf("[%s] [R] かまどへ hotbar %d → %d/%d 返事 %d\n", name, from, c, slot, status(req))
		}
		open(x)
		put(0, protocol.ContainerFurnaceIngredient, 0)
		put(1, protocol.ContainerFurnaceFuel, 1)
		closeWin()
		open(x + 2)
		put(2, protocol.ContainerFurnaceIngredient, 0)
		put(1, protocol.ContainerFurnaceFuel, 1)
		closeWin()
		fmt.Printf("[%s] [R] 11 秒待つ\n", name)
		for i := 0; i < 22; i++ {
			move(p)
			time.Sleep(500 * time.Millisecond)
		}
		look := func(bx int32) (string, string) {
			reopen(bx)
			mu.Lock()
			in, out := show(win[0]), show(win[2])
			mu.Unlock()
			closeWin()
			return in, out
		}
		in, out := look(x)
		result(out == "mc:cheese_bucket×1", fmt.Sprintf("かまど 牛乳バケツ → %s（材料 %s）", out, in))
		in, out = look(x + 2)
		result(out == "空" && in == "minecraft:beef×1", fmt.Sprintf("かまど 生の牛肉は焼けない（材料 %s・できた物 %s）", in, out))
	}()
}
