package main

// 地図の写しを止める（担当 F・jfx）の試験。
//   mapcopy: 試験用パック（script-pack/KaroScriptMC）を入れたワールドで、作業台（持ち物の 2×2）と製図台で地図を写し、
//            karo.maps の印（持ち主なし・持ち主あり）・mapCopy の取消・印を付けたときの固定を、
//            ItemStackResponse の状態・持ち物（InventorySlot の map_uuid と数）・パックの「KT:mc」で確かめる。
//   KARO_MC_LOCK=1: server.properties の karo-map-copy-lock=true で起こしたとき（印で固定されること）。無ければ固定されないこと。
//   KARO_MC_OFF=1: server.properties の karo-map-copy=false で起こしたとき。印が無くても作業台・製図台の両方で断られること。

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

func mapCopyTest(conn *minecraft.Conn, gd minecraft.GameData, name string, t stationTools) {
	var mu sync.Mutex
	type held struct {
		uuid  int64
		count uint16
	}
	hot := map[byte]held{}
	status := map[int32]uint8{}
	var texts []string
	locked := map[int64]bool{}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				u, _ := p.NewItem.Stack.NBTData["map_uuid"].(int64)
				hot[byte(p.Slot)] = held{u, p.NewItem.Stack.Count}
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					if i < 9 {
						u, _ := it.Stack.NBTData["map_uuid"].(int64)
						hot[byte(i)] = held{u, it.Stack.Count}
					}
				}
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				status[r.RequestID] = r.Status
				// 通った要求の hotbar の数（サーバーは InventorySlot を送らない。地図の番号は試験の側で付け直す）
				for _, c := range r.ContainerInfo {
					if c.Container.ContainerID != protocol.ContainerHotBar {
						continue
					}
					for _, si := range c.SlotInfo {
						h := hot[si.Slot]
						h.count = uint16(si.Count)
						if si.Count == 0 {
							h.uuid = 0
						}
						hot[si.Slot] = h
					}
				}
			}
		case *packet.Text:
			if strings.Contains(p.Message, "KT:mc") {
				texts = append(texts, p.Message)
				fmt.Printf("[%s] [MC] %s\n", name, p.Message)
			}
		case *packet.ClientBoundMapItemData:
			locked[p.MapID] = p.LockedMap
		}
	})
	ok := true
	check := func(cond bool, what string) {
		if cond {
			fmt.Printf("[%s] [MC] OK %s\n", name, what)
		} else {
			ok = false
			fmt.Printf("[%s] [MC] NG %s\n", name, what)
		}
	}
	saw := func(sub string) bool {
		mu.Lock()
		defer mu.Unlock()
		for _, s := range texts {
			if strings.Contains(s, sub) {
				return true
			}
		}
		return false
	}
	clearTexts := func() {
		mu.Lock()
		texts = nil
		mu.Unlock()
	}
	at := func(s byte) held {
		mu.Lock()
		defer mu.Unlock()
		return hot[s]
	}
	// hotbar の場所に地図（番号 u）があることにする（ItemStackResponse は種類を運ばない）
	setMap := func(slot byte, u int64) {
		mu.Lock()
		h := hot[slot]
		h.uuid = u
		hot[slot] = h
		mu.Unlock()
	}
	var mapID int64 // 描いた地図の番号（下で決まる）
	req := int32(-7000)
	// 写す: 入れた 2 か所を 1 つずつ使い、出来上がり n 枚を hotbar の out へ。状態（0 = 通った）を返す
	copyAt := func(recipe uint32, c1, s1, c2, s2 byte, out byte, n byte) (uint8, bool) {
		req -= 2
		acts := []protocol.StackRequestAction{&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: recipe, NumberOfCrafts: 1}}
		for _, cs := range [][2]byte{{c1, s1}, {c2, s2}} {
			d := &protocol.ConsumeStackRequestAction{}
			d.Count, d.Source = 1, t.slotInfo(cs[0], cs[1])
			acts = append(acts, d)
		}
		tk := &protocol.TakeStackRequestAction{}
		tk.Count = n
		tk.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: req}
		tk.Destination = t.slotInfo(protocol.ContainerHotBar, out)
		acts = append(acts, tk)
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
		for i := 0; i < 30; i++ {
			time.Sleep(100 * time.Millisecond)
			mu.Lock()
			st, got := status[req]
			mu.Unlock()
			if got {
				time.Sleep(300 * time.Millisecond)
				return st, true
			}
		}
		return 0, false
	}
	// 入れ物から hotbar へ戻す（断られて残った物）
	back := func(c, s, to byte) {
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = 1, t.slotInfo(c, s), t.slotInfo(protocol.ContainerHotBar, to)
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: []protocol.StackRequestAction{a}}}})
		time.Sleep(300 * time.Millisecond)
		// 地図は hotbar 0 へ戻す（白紙は 1）
		if to == 0 && at(0).count > 0 {
			setMap(0, mapID)
		}
	}
	const crafting, cartography = 2863, 2864
	CI, CA := byte(protocol.ContainerCartographyInput), byte(protocol.ContainerCartographyAdditional)
	GI := byte(protocol.ContainerCraftingInput)
	time.Sleep(2500 * time.Millisecond)
	check(saw("KT:mc ready"), "パックが karo.maps を持っている")
	t.cmd("/gamemode survival")
	t.cmd("/clear")
	// 製図台を置く所（openBlock は (posX, 50, 15016) に置いて隣から開く）の近くへ先に移る（遠いと開けない・チャンクが無い）
	x := posX()
	t.cmd(fmt.Sprintf("/fill %d 49 15013 %d 49 15019 stone", x-3, x+4))
	t.cmd(fmt.Sprintf("/fill %d 50 15013 %d 53 15019 air", x-3, x+4))
	t.cmd(fmt.Sprintf("/tp @s %d.5 50 15016.5", x+1))
	time.Sleep(2500 * time.Millisecond)
	t.move(mgl32.Vec3{float32(x) + 1.5, 51.62, 15016.5})
	time.Sleep(300 * time.Millisecond)
	t.cmd("/give @s empty_map 1")
	time.Sleep(400 * time.Millisecond)
	t.hold(0)
	t.useAir(0, t.itemID("minecraft:empty_map"))
	var id int64
	for i := 0; i < 50 && id == 0; i++ {
		time.Sleep(100 * time.Millisecond)
		id = at(0).uuid
	}
	check(id != 0, fmt.Sprintf("描いた地図 %d", id))
	if id == 0 {
		return
	}
	mapID = id
	t.cmd("/give @s empty_map 8")
	time.Sleep(500 * time.Millisecond)
	// 白紙は hotbar 1 に入る
	try := func(what string, recipe uint32, c1, s1, c2, s2 byte, wantOK bool, ev string) {
		clearTexts()
		t.place(0, c1, s1, 1)
		time.Sleep(200 * time.Millisecond)
		t.place(1, c2, s2, 1)
		time.Sleep(200 * time.Millisecond)
		st, got := copyAt(recipe, c1, s1, c2, s2, 5, 2)
		if got && st == 0 && at(5).count > 0 {
			setMap(5, id)
		}
		h := at(5)
		if wantOK {
			check(got && st == 0 && h.uuid == id && h.count >= 2, fmt.Sprintf("%s: 写せる（状態 %d・hotbar 5 = 地図 %d ×%d）", what, st, h.uuid, h.count))
			// 1 枚を hotbar 0 へ戻して次に使う
			if at(0).uuid == 0 {
				a := &protocol.PlaceStackRequestAction{}
				a.Count, a.Source, a.Destination = 1, t.slotInfo(protocol.ContainerHotBar, 5), t.slotInfo(protocol.ContainerHotBar, 0)
				req -= 2
				_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: []protocol.StackRequestAction{a}}}})
				time.Sleep(300 * time.Millisecond)
				if at(0).count > 0 {
					setMap(0, id)
				}
			}
		} else {
			check(got && st != 0, fmt.Sprintf("%s: 断られる（状態 %d）", what, st))
			back(c1, s1, 0)
			back(c2, s2, 1)
			check(at(0).uuid == id, fmt.Sprintf("%s: 元の地図は戻る（hotbar 0 = %d）", what, at(0).uuid))
		}
		if ev != "" {
			time.Sleep(300 * time.Millisecond)
			check(saw(ev), fmt.Sprintf("%s: パックに「%s」", what, ev))
		}
		// 出来上がりを片付ける
		t.cmd("/replaceitem entity @s slot.hotbar 5 air")
		time.Sleep(300 * time.Millisecond)
	}
	if os.Getenv("KARO_MC_OFF") != "" {
		try("karo-map-copy=false・作業台", crafting, GI, 28, GI, 29, false, "blockedBy=server")
		t.openBlock("cartography_table")
		try("karo-map-copy=false・製図台", cartography, CI, 12, CA, 13, false, "blockedBy=server")
	} else {
		try("印なし・作業台", crafting, GI, 28, GI, 29, true, "copy map=")
		t.cmd(fmt.Sprintf("/scriptevent karotest:lock %d", id))
		time.Sleep(1000 * time.Millisecond)
		check(saw("KT:mc lock true true owner=-"), "印を付けた")
		_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id})
		time.Sleep(600 * time.Millisecond)
		mu.Lock()
		lk := locked[id]
		mu.Unlock()
		if os.Getenv("KARO_MC_LOCK") != "" {
			check(lk, "karo-map-copy-lock=true: 印を付けると地図が固定される")
		} else {
			check(!lk, "karo-map-copy-lock 既定（false）: 印を付けても地図は固定されない")
		}
		t.cmd("/scriptevent karotest:held 0")
		time.Sleep(400 * time.Millisecond)
		check(saw(fmt.Sprintf("held minecraft:filled_map id=%d locked=true", id)), "ItemStack からも番号と印が読める")
		try("印あり・作業台", crafting, GI, 28, GI, 29, false, "blockedBy=mark")
		// 持ち主がほかの人: 作業台でも製図台でも写せない。持ち主（試験の人）は両方で写せる
		t.cmd(fmt.Sprintf("/scriptevent karotest:other %d", id))
		time.Sleep(500 * time.Millisecond)
		check(saw("KT:mc other true true owner=-424242"), "持ち主をほかの人にした")
		try("持ち主ではない・作業台", crafting, GI, 28, GI, 29, false, "blockedBy=mark")
		t.cmd(fmt.Sprintf("/scriptevent karotest:own %d", id))
		time.Sleep(500 * time.Millisecond)
		check(saw("KT:mc own true true owner=true"), "持ち主を付けた")
		try("持ち主・作業台", crafting, GI, 28, GI, 29, true, "copy map=")
		t.openBlock("cartography_table")
		t.cmd(fmt.Sprintf("/scriptevent karotest:lock %d", id))
		time.Sleep(500 * time.Millisecond)
		try("印あり・製図台", cartography, CI, 12, CA, 13, false, "blockedBy=mark")
		t.cmd(fmt.Sprintf("/scriptevent karotest:other %d", id))
		time.Sleep(500 * time.Millisecond)
		try("持ち主ではない・製図台", cartography, CI, 12, CA, 13, false, "blockedBy=mark")
		t.cmd(fmt.Sprintf("/scriptevent karotest:own %d", id))
		time.Sleep(500 * time.Millisecond)
		try("持ち主・製図台", cartography, CI, 12, CA, 13, true, "copy map=")
		t.cmd(fmt.Sprintf("/scriptevent karotest:unlock %d", id))
		t.cmd("/scriptevent karotest:cancel on")
		time.Sleep(500 * time.Millisecond)
		check(saw("KT:mc unlock true false"), "印を外した")
		try("mapCopy を取消・製図台", cartography, CI, 12, CA, 13, false, "blockedBy=-")
		t.cmd("/scriptevent karotest:cancel off")
		time.Sleep(300 * time.Millisecond)
		try("印を外した・製図台", cartography, CI, 12, CA, 13, true, "copy map=")
	}
	if ok {
		fmt.Printf("[%s] 地図の写し試験: 全部 OK（地図 %d）\n", name, id)
	} else {
		fmt.Printf("[%s] 地図の写し試験: NG あり\n", name)
	}
}
