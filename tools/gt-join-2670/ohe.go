package main

// "ohe" モード（12/12 fix-offhand-eat）: 左手・食べる音・レシピ画面のクラフト・レシピの一覧を BDS と KDS で撮る。
//   名前が Bob なら見るだけ（Alice の食べる音・出来事が届くか）。
//   KARO_OHE=offhand,eat,craft,recipes（既定は全部）

import (
	"fmt"
	"os"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func oheTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	st := func(it protocol.ItemInstance) string {
		if it.Stack.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d#%d", strings.TrimPrefix(names[it.Stack.NetworkID], "minecraft:"), it.Stack.Count, it.StackNetworkID)
	}
	phase := "準備"
	ids := map[string]int32{} // "窓:場所" → stack id
	recipeName := map[string]uint32{}
	pos := gd.PlayerPosition
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		pf := func(f string, a ...any) { fmt.Printf("OH %s %s "+f+"\n", append([]any{name, phase}, a...)...) }
		switch p := pk.(type) {
		case *packet.InventorySlot:
			c, _ := p.Container.Value()
			s, ok := p.StorageItem.Value()
			pf("InventorySlot 窓 %d 場所 %d 入れ物 %+v storage %v %v %s", p.WindowID, p.Slot, c, ok, st(s), st(p.NewItem))
			ids[fmt.Sprintf("%d:%d", p.WindowID, p.Slot)] = p.NewItem.StackNetworkID
		case *packet.InventoryContent:
			var b []string
			for i, it := range p.Content {
				ids[fmt.Sprintf("%d:%d", p.WindowID, i)] = it.StackNetworkID
				if it.Stack.NetworkID != 0 {
					b = append(b, fmt.Sprintf("%d=%s", i, st(it)))
				}
			}
			pf("InventoryContent 窓 %d 数 %d 入れ物 %+v storage %s 中身 %v", p.WindowID, len(p.Content), p.Container, st(p.StorageItem), b)
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				var b []string
				for _, ci := range r.ContainerInfo {
					for _, sl := range ci.SlotInfo {
						b = append(b, fmt.Sprintf("[%d/%v %d:%d 数%d id%d]", ci.Container.ContainerID, ci.Container.DynamicContainerID, sl.Slot, sl.HotbarSlot, sl.Count, sl.StackNetworkID))
						if ci.Container.ContainerID == 34 {
							ids["oh"] = sl.StackNetworkID
						}
						if ci.Container.ContainerID == protocol.ContainerHotBar || ci.Container.ContainerID == protocol.ContainerInventory || ci.Container.ContainerID == protocol.ContainerCombinedHotBarAndInventory {
							ids[fmt.Sprintf("0:%d", sl.Slot)] = sl.StackNetworkID
						}
						if ci.Container.ContainerID == protocol.ContainerCraftingInput || ci.Container.ContainerID == protocol.ContainerCursor {
							ids[fmt.Sprintf("c%d:%d", ci.Container.ContainerID, sl.Slot)] = sl.StackNetworkID
						}
					}
				}
				pf("返事 要求 %d 結果 %d %v", r.RequestID, r.Status, b)
			}
		case *packet.MobEquipment:
			pf("MobEquipment rid %d 窓 %d 場所 %d %s", p.EntityRuntimeID, p.WindowID, p.InventorySlot, st(p.NewItem))
		case *packet.LevelSoundEvent:
			pf("音 %s 場所 %v data %d 種類 %q baby %v global %v uid %d", p.SoundType, p.Position, p.ExtraData, p.EntityType, p.BabyMob, p.DisableRelativeVolume, p.EntityUniqueID)
		case *packet.ActorEvent:
			pf("出来事 rid %d 種 %d data %d", p.EntityRuntimeID, p.EventType, p.EventData)
		case *packet.Animate:
			pf("Animate rid %d %d", p.EntityRuntimeID, p.ActionType)
		case *packet.SetActorData:
			f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags]
			f2, ok2 := p.EntityMetadata[protocol.EntityDataKeyFlagsTwo]
			if ok || ok2 {
				a, _ := f.(int64)
				b, _ := f2.(int64)
				var on []int
				for i := 0; i < 64; i++ {
					if a&(1<<i) != 0 {
						on = append(on, i)
					}
					if b&(1<<i) != 0 {
						on = append(on, 64+i)
					}
				}
				pf("SetActorData rid %d tick %d 旗 %v(%v) 旗2 %v(%v) 立つ %v 他の鍵 %d", p.EntityRuntimeID, p.Tick, ok, a, ok2, b, on, len(p.EntityMetadata))
			}
		case *packet.ContainerClose:
			pf("ContainerClose 窓 %d 種 %d server %v", p.WindowID, p.ContainerType, p.ServerSide)
		case *packet.ContainerOpen:
			pf("ContainerOpen 窓 %d 種 %d", p.WindowID, p.ContainerType)
		case *packet.CraftingData:
			counts := map[string]int{}
			var all []string
			for _, x := range p.ShapedRecipes {
				counts["shaped/"+x.Block]++
				recipeName[x.RecipeID] = x.RecipeNetworkID
				all = append(all, fmt.Sprintf("shaped %s %s unlock=%s", x.RecipeID, x.Block, unl(x.UnlockRequirement)))
			}
			for _, x := range p.ShapelessRecipes {
				counts["shapeless/"+x.Block]++
				recipeName[x.RecipeID] = x.RecipeNetworkID
				all = append(all, fmt.Sprintf("shapeless %s %s unlock=%s", x.RecipeID, x.Block, unl(x.UnlockRequirement)))
			}
			pf("CraftingData 形あり %d 形なし %d %v", len(p.ShapedRecipes), len(p.ShapelessRecipes), counts)
			if f := os.Getenv("KARO_OHE_RECIPES"); f != "" {
				sort.Strings(all)
				_ = os.WriteFile(f, []byte(strings.Join(all, "\n")+"\n"), 0o644)
			}
		case *packet.UnlockedRecipes:
			r := append([]string(nil), p.Recipes...)
			sort.Strings(r)
			pf("UnlockedRecipes 型 %d 数 %d %v", p.UnlockType, len(r), r)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				pf("返事 %s %v", m.Message, m.Parameters)
			}
		}
	})
	if name == "Bob" {
		return
	}
	want := os.Getenv("KARO_OHE")
	on := func(k string) bool { return want == "" || strings.Contains(want, k) }
	tick := uint64(1000)
	input := func(flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	set := func(p string) {
		mu.Lock()
		phase = p
		mu.Unlock()
		fmt.Printf("OH %s ==== %s\n", name, p)
	}
	get := func(k string) int32 {
		mu.Lock()
		defer mu.Unlock()
		return ids[k]
	}
	wait := func(ms int) {
		for i := 0; i < ms/50; i++ {
			time.Sleep(50 * time.Millisecond)
			input()
		}
	}
	req := int32(-1)
	send := func(acts ...protocol.StackRequestAction) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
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
	openInv := func() {
		_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionOpenInventory, TargetEntityRuntimeID: gd.EntityRuntimeID})
		wait(300)
	}
	closeInv := func() {
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: 0, ContainerType: 0xff})
		wait(600)
	}
	go func() {
		wait(8000)
		cmd("/gamerule sendcommandfeedback true")
		cmd("/gamemode survival")
		if os.Getenv("KARO_OHE_NOTP") == "" {
			cmd("/tp @s 0 -60 0")
			pos = mgl32.Vec3{0.5, -58.38, 0.5}
		}
		wait(1500)
		if on("offhand") {
			set("左手A 盾を入れる")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			wait(1000)
			oh := get("119:0")
			fmt.Printf("OH %s 左手の番号 119:0=%d 119:1=%d\n", name, oh, get("119:1"))
			set("左手B 正しい番号で外す 34/1→カーソル")
			openInv()
			r := send(take(1, slot(34, 1, oh), slot(protocol.ContainerCursor, 0, 0)))
			wait(600)
			set("左手C カーソル→ホットバー3")
			send(place(1, slot(protocol.ContainerCursor, 0, r), slot(protocol.ContainerHotBar, 3, 0)))
			wait(600)
			set("左手D ホットバー3→左手 34/1")
			send(place(1, slot(protocol.ContainerHotBar, 3, get("0:3")), slot(34, 1, 0)))
			wait(600)
			set("左手E 古い番号で外す（断られる）")
			send(take(1, slot(34, 1, oh+4), slot(protocol.ContainerCursor, 0, 0)))
			wait(1000)
			set("左手F 断られたあとの番号で外す")
			fmt.Printf("OH %s 今の番号 119:0=%d oh=%d\n", name, get("119:0"), get("oh"))
			send(take(1, slot(34, 1, get("oh")), slot(protocol.ContainerCursor, 0, 0)))
			wait(600)
			closeInv()
			set("左手G F で入れ替え（手に剣・左手に盾）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 shield")
			wait(800)
			input(packet.InputFlagSwapOffhand)
			wait(1000)
			set("左手H 入れ替え後に左手を外す")
			openInv()
			fmt.Printf("OH %s 今の番号 119:0=%d oh=%d\n", name, get("119:0"), get("oh"))
			send(take(1, slot(34, 1, get("119:0")), slot(protocol.ContainerCursor, 0, 0)))
			wait(800)
			closeInv()
		}
		if on("shield") {
			set("盾 左手に盾・しゃがむ")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			wait(1500)
			fmt.Printf("OH %s しゃがみ始め tick %d\n", name, tick)
			input(packet.InputFlagStartSneaking, packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakCurrentRaw)
			for i := 0; i < 30; i++ {
				time.Sleep(50 * time.Millisecond)
				input(packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakCurrentRaw)
			}
			fmt.Printf("OH %s 立つ tick %d\n", name, tick)
			input(packet.InputFlagStopSneaking)
			wait(1000)
			set("盾 手に盾・しゃがむ")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 shield")
			wait(1500)
			input(packet.InputFlagStartSneaking, packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakCurrentRaw)
			for i := 0; i < 20; i++ {
				time.Sleep(50 * time.Millisecond)
				input(packet.InputFlagSneaking, packet.InputFlagSneakDown, packet.InputFlagSneakCurrentRaw)
			}
			input(packet.InputFlagStopSneaking)
			wait(1000)
		}
		if on("eat") {
			for _, it := range []string{"golden_apple", "potion", "bread"} {
				set("食べる " + it)
				cmd("/clear @s")
				cmd("/effect @s clear")
				cmd("/replaceitem entity @s slot.hotbar 0 " + it + " 4")
				if it == "bread" {
					cmd("/effect @s hunger 30 255")
					wait(3000)
				}
				wait(800)
				held := protocol.ItemInstance{}
				mu.Lock()
				_ = held
				mu.Unlock()
				_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
				wait(300)
				input(packet.InputFlagStartUsingItem)
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
					TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
					ActionType: protocol.UseItemActionClickAir, BlockFace: -1, HotBarSlot: 0, Position: pos,
					HeldItem: protocol.ItemInstance{StackNetworkID: get("0:0"), Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemRID(gd, it)}, Count: 4}},
				}})
				wait(2500)
				// 本物のクライアントが送る形: 自分の食べる音・出来事
				set("食べる " + it + " クライアントから音と出来事")
				if os.Getenv("KARO_OHE_SND") != "" {
					_ = conn.WritePacket(&packet.LevelSoundEvent{SoundType: packet.SoundEventEat, Position: pos, ExtraData: itemRID(gd, it), EntityType: "minecraft:player", EntityUniqueID: gd.EntityUniqueID})
				}
				_ = conn.WritePacket(&packet.ActorEvent{EntityRuntimeID: gd.EntityRuntimeID, EventType: packet.ActorEventFeed, EventData: itemRID(gd, it) << 16})
				wait(1200)
			}
			cmd("/effect @s clear")
		}
		if on("craft") {
			// 板材: オークの原木 1 → 板 4
			rid := func(k string) uint32 { mu.Lock(); defer mu.Unlock(); return recipeName[k] }
			r := rid("minecraft:oak_planks")
			fmt.Printf("OH %s 板のレシピ番号 %d\n", name, r)
			set("クラフト1 レシピ本 shift なし（グリッドへ並べて作る）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.hotbar 0 oak_log 3")
			wait(1000)
			openInv()
			// 並べる（原木 1 をグリッド 28 へ）
			send(place(1, slot(protocol.ContainerHotBar, 0, get("0:0")), slot(protocol.ContainerCraftingInput, 28, 0)))
			wait(600)
			// 作ってカーソルへ
			a := &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: r, NumberOfCrafts: 1}
			cr := send(a, consume(1, slot(protocol.ContainerCraftingInput, 28, get("c13:28"))), take(4, slot(protocol.ContainerCreatedOutput, 50, req-2), slot(protocol.ContainerCursor, 0, 0)))
			wait(600)
			send(place(4, slot(protocol.ContainerCursor, 0, get("c58:0")+0*cr), slot(protocol.ContainerHotBar, 5, 0)))
			wait(600)
			set("クラフト1 閉じる")
			closeInv()
			cmd("/testfor @s[hasitem={item=oak_planks,quantity=4}]")
			cmd("/testfor @s[hasitem={item=oak_log,quantity=2}]")
			wait(800)
			set("クラフト2 レシピ本 auto ×2")
			openInv()
			ar := &protocol.AutoCraftRecipeStackRequestAction{RecipeNetworkID: r, NumberOfCrafts: 2}
			send(ar, consume(2, slot(protocol.ContainerHotBar, 0, get("0:0"))), place(8, slot(protocol.ContainerCreatedOutput, 50, req-2), slot(protocol.ContainerHotBar, 6, 0)))
			wait(600)
			set("クラフト2 閉じる")
			closeInv()
			cmd("/testfor @s[hasitem={item=oak_planks,quantity=12}]")
			cmd("/testfor @s[hasitem={item=oak_log,quantity=0}]")
			wait(800)
			set("クラフト3 グリッドに置いたまま閉じる")
			cmd("/replaceitem entity @s slot.hotbar 0 oak_log 3")
			wait(800)
			openInv()
			send(place(2, slot(protocol.ContainerHotBar, 0, get("0:0")), slot(protocol.ContainerCraftingInput, 29, 0)))
			wait(600)
			closeInv()
			cmd("/testfor @s[hasitem={item=oak_log,quantity=3}]")
			wait(800)
		}
		set("おわり")
		fmt.Printf("OH %s DONE\n", name)
	}()
}

func itemRID(gd minecraft.GameData, n string) int32 {
	for _, it := range gd.Items {
		if it.Name == "minecraft:"+n {
			return int32(it.RuntimeID)
		}
	}
	return 0
}

func unl(o protocol.Optional[protocol.RecipeUnlockRequirement]) string {
	v, ok := o.Value()
	if !ok {
		return "なし"
	}
	var b []string
	for _, in := range v.Ingredients {
		switch d := in.Descriptor.(type) {
		case *protocol.DefaultItemDescriptor:
			b = append(b, fmt.Sprintf("%s:%d", d.Name, d.MetadataValue))
		case *protocol.ItemTagItemDescriptor:
			b = append(b, "tag:"+d.Tag)
		case *protocol.MoLangItemDescriptor:
			b = append(b, "molang:"+d.Expression)
		default:
			b = append(b, fmt.Sprintf("%T", d))
		}
	}
	return fmt.Sprintf("ctx%d[%s]", v.Context, strings.Join(b, ","))
}
