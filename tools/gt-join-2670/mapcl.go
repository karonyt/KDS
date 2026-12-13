package main

// "mapcl" モード（12/13 fix-map-clone）: 地図の写し・広げる・固定・位置・名前を、作業台と製図台で BDS と KDS で試す。
// CraftingData の multi（UUID と番号）も書き出す。

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func mapclTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	st := func(it protocol.ItemStack) string {
		if it.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d nbt=%v", strings.TrimPrefix(names[it.NetworkID], "minecraft:"), it.Count, it.NBTData)
	}
	phase := "準備"
	ids := map[string]int32{}
	multi := map[string]uint32{}
	var tblRID uint32
	fy := 100
	fmt.Sscan(envOr("KARO_MAPCL_Y", "100"), &fy)
	pos := gd.PlayerPosition
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		pf := func(f string, a ...any) { fmt.Printf("MC %s "+f+"\n", append([]any{phase}, a...)...) }
		switch p := pk.(type) {
		case *packet.CraftingData:
			pf("CraftingData 形あり %d 形なし %d multi %d user_data %d", len(p.ShapedRecipes), len(p.ShapelessRecipes), len(p.MultiRecipes), len(p.UserDataShapelessRecipes))
			var maxid uint32
			for _, x := range p.ShapedRecipes {
				if x.RecipeNetworkID > maxid {
					maxid = x.RecipeNetworkID
				}
			}
			for _, x := range p.ShapelessRecipes {
				if x.RecipeNetworkID > maxid {
					maxid = x.RecipeNetworkID
				}
			}
			pf("形あり・形なしの最大の番号 %d", maxid)
			for _, x := range p.MultiRecipes {
				multi[x.UUID.String()] = x.RecipeNetworkID
				pf("multi %s %d", x.UUID, x.RecipeNetworkID)
			}
			for _, x := range p.UserDataShapelessRecipes {
				pf("user_data %s %d", x.RecipeID, x.RecipeNetworkID)
			}
		case *packet.InventorySlot:
			ids[fmt.Sprintf("%d:%d", p.WindowID, p.Slot)] = p.NewItem.StackNetworkID
			if p.WindowID == 0 && p.Slot < 9 {
				pf("InventorySlot 窓 %d 場所 %d id %d %s", p.WindowID, p.Slot, p.NewItem.StackNetworkID, st(p.NewItem.Stack))
			}
		case *packet.InventoryContent:
			var b []string
			for i, it := range p.Content {
				ids[fmt.Sprintf("%d:%d", p.WindowID, i)] = it.StackNetworkID
				if it.Stack.NetworkID != 0 && p.WindowID == 0 {
					b = append(b, fmt.Sprintf("%d=%s#%d", i, st(it.Stack), it.StackNetworkID))
				}
			}
			if p.WindowID == 0 {
				pf("InventoryContent 窓 %d 中身 %v", p.WindowID, b)
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				var b []string
				for _, ci := range r.ContainerInfo {
					for _, sl := range ci.SlotInfo {
						b = append(b, fmt.Sprintf("[c%d %d 数%d id%d 名%q]", ci.Container.ContainerID, sl.Slot, sl.Count, sl.StackNetworkID, sl.CustomName))
						ids[fmt.Sprintf("c%d:%d", ci.Container.ContainerID, sl.Slot)] = sl.StackNetworkID
						if ci.Container.ContainerID == protocol.ContainerHotBar || ci.Container.ContainerID == protocol.ContainerInventory || ci.Container.ContainerID == protocol.ContainerCombinedHotBarAndInventory {
							ids[fmt.Sprintf("0:%d", sl.Slot)] = sl.StackNetworkID
						}
					}
				}
				pf("返事 要求 %d 結果 %d %v", r.RequestID, r.Status, b)
			}
		case *packet.UpdateBlock:
			if p.Position == (protocol.BlockPos{2, int32(fy), 0}) {
				tblRID = p.NewBlockRuntimeID
			}
		case *packet.ContainerOpen:
			pf("ContainerOpen 窓 %d 種 %d", p.WindowID, p.ContainerType)
		case *packet.ClientBoundMapItemData:
			pf("MapItemData id=%d scale=%v locked=%v", p.MapID, p.Scale, p.LockedMap)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				pf("コマンド %s %v %v", m.Message, m.Parameters, m.Success)
			}
		case *packet.Text:
			pf("文字 %s %v", p.Message, p.Parameters)
		}
	})
	tick := uint64(1000)
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	set := func(p string) {
		mu.Lock()
		phase = p
		mu.Unlock()
		fmt.Printf("MC ==== %s\n", p)
	}
	get := func(k string) int32 {
		mu.Lock()
		defer mu.Unlock()
		return ids[k]
	}
	mid := func(u string) uint32 {
		mu.Lock()
		defer mu.Unlock()
		return multi[u]
	}
	wait := func(ms int) {
		for i := 0; i < ms/50; i++ {
			time.Sleep(50 * time.Millisecond)
			input()
		}
	}
	req := int32(-1)
	send := func(filters []string, acts ...protocol.StackRequestAction) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts, FilterStrings: filters}}})
		return req
	}
	slot := func(c byte, s byte, id int32) protocol.StackRequestSlotInfo {
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: s, StackNetworkID: id}
	}
	take := func(n byte, a, b protocol.StackRequestSlotInfo) protocol.StackRequestAction {
		t := &protocol.TakeStackRequestAction{}
		t.Count, t.Source, t.Destination = n, a, b
		return t
	}
	place := func(n byte, a, b protocol.StackRequestSlotInfo) protocol.StackRequestAction {
		t := &protocol.PlaceStackRequestAction{}
		t.Count, t.Source, t.Destination = n, a, b
		return t
	}
	consume := func(n byte, a protocol.StackRequestSlotInfo) protocol.StackRequestAction {
		t := &protocol.ConsumeStackRequestAction{}
		t.Count, t.Source = n, a
		return t
	}
	results := func(it string, n byte) protocol.StackRequestAction {
		return &protocol.CraftResultsDeprecatedStackRequestAction{ResultItems: []protocol.StackRequestItem{{Identifier: "minecraft:" + it, Count: uint16(n)}}, TimesCrafted: 1}
	}
	useAir := func(slotN int, it string) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: byte(slotN), HotBarSlot: byte(slotN), WindowID: 0})
		wait(300)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			ActionType: protocol.UseItemActionClickAir, BlockFace: -1, HotBarSlot: int32(slotN), Position: pos,
			HeldItem: protocol.ItemInstance{StackNetworkID: get(fmt.Sprintf("0:%d", slotN)), Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemRID(gd, it)}, Count: 1}},
		}})
		wait(1500)
	}
	// 描いた地図を場所 0 に作る（白紙の地図を使う）
	makeMap := func() {
		cmd("/clear @s")
		wait(500)
		cmd("/replaceitem entity @s slot.hotbar 0 empty_map 1")
		wait(800)
		useAir(0, "empty_map")
		cmd("/testfor @s[hasitem={item=filled_map,quantity=1}]")
		wait(500)
	}
	openInv := func() {
		_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionOpenInventory, TargetEntityRuntimeID: gd.EntityRuntimeID})
		wait(400)
	}
	closeWin := func(w byte) {
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: w, ContainerType: 0xff})
		wait(600)
	}
	tbl := protocol.BlockPos{2, int32(fy), 0}
	openTable := func() {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: 8, HotBarSlot: 8, WindowID: 0})
		wait(200)
		d := protocol.UseItemTransactionData{
			TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: tbl, BlockFace: 1, HotBarSlot: 8, Position: pos, BlockRuntimeID: tblRID,
			ClickedPosition: mgl32.Vec3{0.5, 1, 0.5},
		}
		tick++
		pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Pitch: 60, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		pk.InputData.Set(packet.InputFlagPerformItemInteraction)
		pk.ItemInteractionData = protocol.Option(d)
		_ = conn.WritePacket(pk)
		wait(300)
		tick++
		pk.Tick = tick
		_ = conn.WritePacket(pk)
		wait(800)
	}
	const (
		cIn  = protocol.ContainerCartographyInput
		cAdd = protocol.ContainerCartographyAdditional
		cOut = protocol.ContainerCreatedOutput
		cCur = protocol.ContainerCursor
		cHot = protocol.ContainerHotBar
	)
	want := os.Getenv("KARO_MAPCL")
	on := func(k string) bool { return want == "" || strings.Contains(want, k) }
	go func() {
		wait(9000)
		cmd("/gamerule sendcommandfeedback true")
		cmd("/gamemode survival")
		cmd(fmt.Sprintf("/fill -4 %d -4 4 %d 4 stone", fy-1, fy-1))
		cmd(fmt.Sprintf("/fill -4 %d -4 4 %d 4 air", fy, fy+3))
		cmd(fmt.Sprintf("/tp @s 0 %d 0", fy))
		pos = mgl32.Vec3{0.5, float32(fy) + 1.62, 0.5}
		wait(1500)
		cmd(fmt.Sprintf("/setblock 2 %d 0 cartography_table", fy))
		wait(500)
		cmd(fmt.Sprintf("/testforblock 2 %d 0 cartography_table", fy))
		wait(500)
		fmt.Printf("MC multi 地図を写す(作業台) %d 製図台 写す %d 広げる %d 固定 %d 位置 %d\n", mid("85939755-ba10-4d9d-a4cc-efb7a8e943c4"), mid("442d85ed-8272-4543-a6f1-418f90ded05d"), mid("8b36268c-1829-483c-a0f1-993b7156a8f2"), mid("602234e4-cac1-4353-8bb7-b1ebff70024b"), mid("98c84b38-1085-46bd-b1ce-dd38c159e6cc"))
		if on("craft") {
			set("作業台 写す（持ち物の 2×2）")
			makeMap()
			cmd("/replaceitem entity @s slot.hotbar 1 empty_map 1")
			wait(800)
			openInv()
			send(nil, place(1, slot(cHot, 0, get("0:0")), slot(protocol.ContainerCraftingInput, 28, 0)))
			wait(500)
			send(nil, place(1, slot(cHot, 1, get("0:1")), slot(protocol.ContainerCraftingInput, 29, 0)))
			wait(500)
			r := mid("85939755-ba10-4d9d-a4cc-efb7a8e943c4")
			send(nil, &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: r, NumberOfCrafts: 1}, results("filled_map", 2),
				consume(1, slot(protocol.ContainerCraftingInput, 28, get("c13:28"))), consume(1, slot(protocol.ContainerCraftingInput, 29, get("c13:29"))),
				take(2, slot(cOut, 50, req-2), slot(cCur, 0, 0)))
			wait(600)
			send(nil, place(2, slot(cCur, 0, get("c58:0")), slot(cHot, 5, 0)))
			wait(600)
			closeWin(0)
			cmd("/testfor @s[hasitem={item=filled_map,quantity=2}]")
			cmd("/testfor @s[hasitem={item=empty_map,quantity=0}]")
			wait(800)
		}
		type cart struct{ name, uuid, add, out string; n byte }
		for _, c := range []cart{
			{"写す", "442d85ed-8272-4543-a6f1-418f90ded05d", "empty_map", "filled_map", 2},
			{"広げる", "8b36268c-1829-483c-a0f1-993b7156a8f2", "paper", "filled_map", 1},
			{"固定", "602234e4-cac1-4353-8bb7-b1ebff70024b", "glass_pane", "filled_map", 1},
			{"位置", "98c84b38-1085-46bd-b1ce-dd38c159e6cc", "compass", "filled_map", 1},
		} {
			if !on("cart") {
				break
			}
			for _, variant := range strings.Split(envOr("KARO_MAPCL_VAR", "plain,results"), ",") {
				set("製図台 " + c.name + " " + variant)
				makeMap()
				cmd("/replaceitem entity @s slot.hotbar 1 " + c.add + " 1")
				wait(800)
				openTable()
				send(nil, place(1, slot(cHot, 0, get("0:0")), slot(cIn, 12, 0)))
				wait(500)
				send(nil, place(1, slot(cHot, 1, get("0:1")), slot(cAdd, 13, 0)))
				wait(500)
				acts := []protocol.StackRequestAction{&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: mid(c.uuid), NumberOfCrafts: 1}}
				var filters []string
				if variant == "opt" {
					acts = []protocol.StackRequestAction{&protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: mid(c.uuid), FilterStringIndex: 0}}
					filters = []string{"なまえ" + c.name}
				}
				if variant == "results" {
					acts = append(acts, results(c.out, c.n))
				}
				acts = append(acts, consume(1, slot(cIn, 12, get(fmt.Sprintf("c%d:12", cIn)))), consume(1, slot(cAdd, 13, get(fmt.Sprintf("c%d:13", cAdd)))),
					take(c.n, slot(cOut, 50, req-2), slot(cCur, 0, 0)))
				send(filters, acts...)
				wait(600)
				send(nil, place(c.n, slot(cCur, 0, get("c58:0")), slot(cHot, 5, 0)))
				wait(600)
				closeWin(1)
				cmd(fmt.Sprintf("/testfor @s[hasitem={item=filled_map,quantity=%d}]", c.n))
				cmd("/testfor @s[hasitem={item=" + c.add + ",quantity=0}]")
				wait(800)
				// 持った地図の絵（MapInfoRequest）
				_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: 5, HotBarSlot: 5, WindowID: 0})
				wait(1500)
			}
		}
		if on("rename") {
			for _, rid := range []uint32{0, mid("442d85ed-8272-4543-a6f1-418f90ded05d")} {
				set(fmt.Sprintf("製図台 名前 番号 %d", rid))
				makeMap()
				openTable()
				send(nil, place(1, slot(cHot, 0, get("0:0")), slot(cIn, 12, 0)))
				wait(500)
				send([]string{"なまえ"}, &protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: rid, FilterStringIndex: 0},
					consume(1, slot(cIn, 12, get(fmt.Sprintf("c%d:12", cIn)))), take(1, slot(cOut, 50, req-2), slot(cCur, 0, 0)))
				wait(600)
				send(nil, place(1, slot(cCur, 0, get("c58:0")), slot(cHot, 5, 0)))
				wait(600)
				closeWin(1)
				cmd("/testfor @s[hasitem={item=filled_map,quantity=1}]")
				wait(800)
			}
		}
		set("終わり")
	}()
}

func envOr(k, d string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return d
}
