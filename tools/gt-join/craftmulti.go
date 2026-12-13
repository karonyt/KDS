package main

// 作業台の特別なレシピ（BDS の multi・user_data_shapeless）の試験。src/game/craft_special.rs。
//   craftmulti: 作業台を開いて 3×3（32〜40）に並べ、multi の番号で CraftRecipe を送り、ItemStackResponse の状態と
//               出来上がり（hotbar に届いた物の tag）を確かめる。花火・花火の星・星の色あせ・地図を広げる・位置を出す・
//               道具を直す・飾り壺・署名した本の写し・シュルカーボックスの染め直し（中身が残る）。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func craftMultiTest(conn *minecraft.Conn, gd minecraft.GameData, name string, t stationTools) {
	var mu sync.Mutex
	type held struct {
		name  string
		count uint16
		tag   map[string]any
	}
	rtn := map[int32]string{}
	for _, it := range gd.Items {
		rtn[int32(it.RuntimeID)] = it.Name
	}
	hot := map[byte]held{}
	status := map[int32]uint8{}
	recipeByID := map[string]uint32{}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 36 {
				hot[byte(p.Slot)] = held{rtn[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count, p.NewItem.Stack.NBTData}
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					if i < 36 {
						hot[byte(i)] = held{rtn[it.Stack.NetworkID], it.Stack.Count, it.Stack.NBTData}
					}
				}
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				status[r.RequestID] = r.Status
			}
		case *packet.CraftingData:
			for _, r := range p.UserDataShapelessRecipes {
				recipeByID[r.RecipeID] = r.RecipeNetworkID
			}
		}
	})
	ok := true
	check := func(cond bool, what string) {
		if cond {
			fmt.Printf("[%s] [CM] OK %s\n", name, what)
		} else {
			ok = false
			fmt.Printf("[%s] [CM] NG %s\n", name, what)
		}
	}
	at := func(s byte) held {
		mu.Lock()
		defer mu.Unlock()
		return hot[s]
	}
	find := func(n string) (byte, bool) {
		mu.Lock()
		defer mu.Unlock()
		for i := byte(0); i < 9; i++ {
			if hot[i].name == n && hot[i].count > 0 {
				return i, true
			}
		}
		return 0, false
	}
	req := int32(-8000)
	GI := byte(protocol.ContainerCraftingInput)
	// layout: 3×3 の升（0〜8）→ 物の名前。並べて recipe で作り、n 個を hotbar 8 へ
	craft := func(what string, recipe uint32, layout map[int]string, n byte) (held, bool) {
		for cell, it := range layout {
			from, found := find(it)
			if !found {
				check(false, fmt.Sprintf("%s: hotbar に %s が無い", what, it))
				return held{}, false
			}
			t.place(from, GI, byte(32+cell), 1)
			time.Sleep(150 * time.Millisecond)
		}
		req -= 2
		acts := []protocol.StackRequestAction{&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: recipe, NumberOfCrafts: 1}}
		for cell := range layout {
			d := &protocol.ConsumeStackRequestAction{}
			d.Count, d.Source = 1, t.slotInfo(GI, byte(32+cell))
			acts = append(acts, d)
		}
		tk := &protocol.TakeStackRequestAction{}
		tk.Count = n
		tk.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: req}
		tk.Destination = t.slotInfo(protocol.ContainerHotBar, 8)
		acts = append(acts, tk)
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
		for i := 0; i < 30; i++ {
			time.Sleep(100 * time.Millisecond)
			mu.Lock()
			st, got := status[req]
			mu.Unlock()
			if got {
				time.Sleep(400 * time.Millisecond)
				h := at(8)
				if st != 0 {
					check(false, fmt.Sprintf("%s: 断られた（状態 %d）", what, st))
					return h, false
				}
				return h, true
			}
		}
		check(false, what+": 返事が無い")
		return held{}, false
	}
	reset := func(gives ...string) {
		t.cmd("/clear")
		time.Sleep(300 * time.Millisecond)
		for _, g := range gives {
			t.cmd("/give @s " + g)
			time.Sleep(150 * time.Millisecond)
		}
		time.Sleep(500 * time.Millisecond)
	}
	js := func(v any) string { return strings.ReplaceAll(fmt.Sprintf("%v", v), " ", "") }
	time.Sleep(2000 * time.Millisecond)
	t.cmd("/gamemode survival")
	t.openBlock("crafting_table")

	// 花火: 紙 + 火薬 2 → 3 本・Flight 2
	reset("paper 1", "gunpowder 2")
	if h, good := craft("花火", 2862, map[int]string{0: "minecraft:paper", 1: "minecraft:gunpowder", 2: "minecraft:gunpowder"}, 3); good {
		fw, _ := h.tag["Fireworks"].(map[string]any)
		check(h.name == "minecraft:firework_rocket" && h.count == 3 && fmt.Sprint(fw["Flight"]) == "2", fmt.Sprintf("花火 %s ×%d %s", h.name, h.count, js(h.tag)))
	}
	// 花火の星: 火薬 + 赤の染料 + 金塊（星形）+ ダイヤ（尾）
	reset("gunpowder 1", "red_dye 1", "gold_nugget 1", "diamond 1")
	star, good := craft("花火の星", 2862, map[int]string{0: "minecraft:gunpowder", 1: "minecraft:red_dye", 2: "minecraft:gold_nugget", 3: "minecraft:diamond"}, 1)
	if good {
		fi, _ := star.tag["FireworksItem"].(map[string]any)
		check(star.name == "minecraft:firework_star" && fmt.Sprint(fi["FireworkType"]) == "2" && fmt.Sprint(fi["FireworkTrail"]) == "1" && strings.Contains(js(fi["FireworkColor"]), "[1]"), fmt.Sprintf("花火の星 %s %s", star.name, js(star.tag)))
		// 星の色あせ: 星 + 青の染料
		t.cmd("/give @s blue_dye 1")
		time.Sleep(400 * time.Millisecond)
		if h, good := craft("星の色あせ", 2862, map[int]string{0: "minecraft:firework_star", 1: "minecraft:blue_dye"}, 1); good {
			fi, _ := h.tag["FireworksItem"].(map[string]any)
			check(strings.Contains(js(fi["FireworkFade"]), "[4]") && strings.Contains(js(fi["FireworkColor"]), "[1]"), fmt.Sprintf("星の色あせ %s", js(h.tag)))
			// 星を入れた花火
			t.cmd("/give @s paper 1")
			t.cmd("/give @s gunpowder 1")
			time.Sleep(400 * time.Millisecond)
			if h, good := craft("星入りの花火", 2862, map[int]string{0: "minecraft:paper", 1: "minecraft:gunpowder", 2: "minecraft:firework_star"}, 3); good {
				check(strings.Contains(js(h.tag), "FireworkFade:[4]") || strings.Contains(js(h.tag), "FireworkFade:[4"), fmt.Sprintf("星入りの花火 %s", js(h.tag)))
			}
		}
	}
	// 地図を広げる（作業台）: 地図を描いてから、真ん中に置いて紙 8 枚
	reset("empty_map 1", "paper 8", "compass 1")
	if s, found := find("minecraft:empty_map"); found {
		t.hold(s)
		t.useAir(s, t.itemID("minecraft:empty_map"))
		time.Sleep(1200 * time.Millisecond)
	}
	lay := map[int]string{4: "minecraft:filled_map"}
	for _, c := range []int{0, 1, 2, 3, 5, 6, 7, 8} {
		lay[c] = "minecraft:paper"
	}
	if h, good := craft("地図を広げる", 2865, lay, 1); good {
		check(h.name == "minecraft:filled_map" && fmt.Sprint(h.tag["map_scale"]) == "1", fmt.Sprintf("広げた地図 %s", js(h.tag)))
		// 位置を出す: 地図 + コンパス
		if h, good := craft("地図に位置", 2868, map[int]string{0: "minecraft:filled_map", 1: "minecraft:compass"}, 1); good {
			check(fmt.Sprint(h.tag["map_display_players"]) == "1", fmt.Sprintf("位置を出す地図 %s", js(h.tag)))
		}
	}
	// 道具を直す: 傷んだ鉄の剣 2 本
	reset("iron_sword 1 200", "iron_sword 1 150")
	if h, good := craft("道具を直す", 2870, map[int]string{0: "minecraft:iron_sword", 1: "minecraft:iron_sword"}, 1); good {
		// 250 − ((250−200)+(250−150)+12) = 88
		check(h.name == "minecraft:iron_sword" && fmt.Sprint(h.tag["Damage"]) == "88", fmt.Sprintf("直した剣 Damage=%v", h.tag["Damage"]))
	}
	// 飾り壺: 陶片 3 + レンガ（上・左・右・下）
	reset("angler_pottery_sherd 1", "archer_pottery_sherd 1", "skull_pottery_sherd 1", "brick 1")
	if h, good := craft("飾り壺", 2872, map[int]string{1: "minecraft:angler_pottery_sherd", 3: "minecraft:archer_pottery_sherd", 5: "minecraft:skull_pottery_sherd", 7: "minecraft:brick"}, 1); good {
		check(h.name == "minecraft:decorated_pot" && strings.Contains(js(h.tag), "angler_pottery_sherd") && strings.Contains(js(h.tag), "brick"), fmt.Sprintf("飾り壺 %s", js(h.tag)))
	}
	// シュルカーボックスの染め直し（user_data_shapeless）: 名前を付けた箱 → 赤に染めても名前が残る
	reset("red_dye 1")
	mu.Lock()
	shulkerNID := recipeByID["shulkerBox_shulker_box_color_block_1_15_0"] // 白の箱 + 赤の染料
	mu.Unlock()
	fmt.Printf("[%s] [CM] シュルカーの染め直しの番号 %d\n", name, shulkerNID)
	if shulkerNID != 0 {
		t.cmd("/replaceitem entity @s slot.hotbar 0 white_shulker_box 1 0 {\"minecraft:keep_on_death\":{}}")
		time.Sleep(400 * time.Millisecond)
		before := at(0)
		if h, good := craft("シュルカーの染め直し", shulkerNID, map[int]string{0: "minecraft:white_shulker_box", 1: "minecraft:red_dye"}, 1); good {
			check(h.name == "minecraft:red_shulker_box" && len(before.tag) > 0 && js(h.tag) == js(before.tag), fmt.Sprintf("染めた箱 %s tag=%s（元 %s）", h.name, js(h.tag), js(before.tag)))
		}
	}
	if ok {
		fmt.Printf("[%s] 特別なレシピの試験: 全部 OK\n", name)
	} else {
		fmt.Printf("[%s] 特別なレシピの試験: NG あり\n", name)
	}
}
