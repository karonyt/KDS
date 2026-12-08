package main

// "map" モード: 地図の試験（karo-server の src/game/maps.rs）。
//
//	1. 位置つきの白紙の地図（empty_map 2）を使う → 描いた地図（map_uuid つき）に替わるか
//	2. MapInfoRequest → 128×128 の全体が来るか
//	3. 持って立っていると、近くの区画（16×16）が届くか・位置の印（Decorations）が来るか
//	4. 頭の上に金ブロックを置く → 5 秒ほどでその画素が金の色になるか
//	5. 地図製作台で広げる（紙）→ 持つと縮尺 1 の新しい地図に替わるか
//	6. 地図製作台で固定（ガラス板）→ 持つと固定された新しい地図に替わり、LockedMap が来るか
//
// "banner" モード: 旗の試験（src/game/blocks の置く・壊す、inventory.rs の機織り機と作業台）。
//
//	1. 機織り機: 白い旗 + 赤の染料 → 模様 cre（クリーパーの模様の物が無い）は断られ、bo（縁）は通る
//	2. 模様の付いた旗を置く → BlockActorData に Base と Patterns
//	3. サバイバルで壊す → 落ちた旗の tag に Patterns
//	4. 作業台（2×2）: 盾 + 青い旗 → 盾の tag に Base 4（落として確かめる）

import (
	"fmt"
	"image/color"
	"os"
	"strconv"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type stationTools struct {
	cmd       func(string)
	hold      func(byte)
	useAir    func(byte, int32)
	move      func(mgl32.Vec3, ...int)
	itemID    func(string) int32
	openBlock func(string)
	place     func(byte, byte, byte, byte)
	takeOut   func(protocol.StackRequestAction, []protocol.StackRequestSlotInfo, byte, []string)
	slotInfo  func(byte, byte) protocol.StackRequestSlotInfo
}

func mapTest(conn *minecraft.Conn, gd minecraft.GameData, name string, t stationTools) {
	var mu sync.Mutex
	hot := map[byte]map[string]any{} // ホットバーの地図の tag
	type mapView struct {
		origin  protocol.BlockPos
		scale   byte
		locked  bool
		pixels  []color.RGBA
		parts   int
		decos   int
		full    bool
		lastDec []protocol.MapDecoration
	}
	views := map[int64]*mapView{}
	view := func(id int64) *mapView {
		v := views[id]
		if v == nil {
			v = &mapView{pixels: make([]color.RGBA, 128*128)}
			views[id] = v
		}
		return v
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				hot[byte(p.Slot)] = p.NewItem.Stack.NBTData
			}
		case *packet.ClientBoundMapItemData:
			v := view(p.MapID)
			v.origin, v.locked = p.Origin, p.LockedMap
			if s, ok := p.Scale.Value(); ok {
				v.scale = s
			}
			if d, ok := p.Decorations.Value(); ok && len(d) > 0 {
				v.decos++
				v.lastDec = d
			}
			if px, ok := p.Pixels.Value(); ok {
				w, _ := p.Width.Value()
				h, _ := p.Height.Value()
				x0, _ := p.XOffset.Value()
				y0, _ := p.YOffset.Value()
				for i, c := range px {
					x, y := x0+int32(i)%w, y0+int32(i)/w
					if x < 128 && y < 128 {
						v.pixels[y*128+x] = c
					}
				}
				if w == 128 && h == 128 {
					v.full = true
					n := 0
					for _, c := range v.pixels {
						if c.A != 0 {
							n++
						}
					}
					fmt.Printf("[%s] [M] 地図の全体 id=%d 中心=%v 縮尺=%d 固定=%v 色のある画素=%d\n", name, p.MapID, p.Origin, v.scale, p.LockedMap, n)
				} else {
					v.parts++
				}
			}
		}
	})
	uuidAt := func(slot byte) int64 {
		mu.Lock()
		defer mu.Unlock()
		if v, ok := hot[slot]["map_uuid"].(int64); ok {
			return v
		}
		return 0
	}
	waitUUID := func(slot byte, not int64) int64 {
		for i := 0; i < 60; i++ {
			if id := uuidAt(slot); id != 0 && id != not {
				return id
			}
			time.Sleep(100 * time.Millisecond)
		}
		return 0
	}
	ok := true
	check := func(cond bool, what string) {
		if cond {
			fmt.Printf("[%s] [M] OK %s\n", name, what)
		} else {
			ok = false
			fmt.Printf("[%s] [M] NG %s\n", name, what)
		}
	}
	time.Sleep(1500 * time.Millisecond)
	// KARO_MAP_ASK=番号: 前に作った地図（保存したもの）を先に求める（入れ直したあとに読めるか）
	if v := os.Getenv("KARO_MAP_ASK"); v != "" {
		id, _ := strconv.ParseInt(v, 10, 64)
		_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id})
		time.Sleep(500 * time.Millisecond)
		mu.Lock()
		check(views[id] != nil && views[id].full, fmt.Sprintf("保存した地図 %d を読める", id))
		mu.Unlock()
	}
	t.cmd("/gamerule commandblocksenabled false")
	t.cmd("/gamemode survival")
	t.cmd("/clear")
	time.Sleep(300 * time.Millisecond)
	x := posX()
	stand := mgl32.Vec3{float32(x) + 0.5, 51.62, 15016.5}
	t.move(stand)
	t.cmd("/give @s empty_map 1 2")
	time.Sleep(500 * time.Millisecond)
	t.hold(0)
	t.useAir(0, t.itemID("minecraft:empty_map"))
	id1 := waitUUID(0, 0)
	check(id1 != 0, fmt.Sprintf("白紙の地図 → 描いた地図 map_uuid=%d tag=%v", id1, hot[0]))
	if id1 == 0 {
		return
	}
	_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id1})
	// 持って立つ（区画が順に描かれる）
	for i := 0; i < 80; i++ {
		t.move(stand)
		time.Sleep(50 * time.Millisecond)
	}
	mu.Lock()
	v := view(id1)
	n := 0
	for _, c := range v.pixels {
		if c.A != 0 {
			n++
		}
	}
	check(v.full, "MapInfoRequest に全体が返る")
	check(v.parts > 0 && n > 1000, fmt.Sprintf("持っていると区画が届く（%d 回・色のある画素 %d）", v.parts, n))
	check(v.decos > 0, fmt.Sprintf("位置の印 %+v", v.lastDec))
	origin := v.origin
	mu.Unlock()
	// 金ブロックを高い所に置く → その画素が金色になる
	gx, gz := x+3, int32(15016)
	t.cmd(fmt.Sprintf("/fill %d 90 %d %d 90 %d gold_block", gx, gz, gx+1, gz+1))
	for i := 0; i < 140; i++ {
		t.move(stand)
		time.Sleep(50 * time.Millisecond)
	}
	mu.Lock()
	px, pz := gx-(origin.X()-64), gz-(origin.Z()-64)
	var c color.RGBA
	if px >= 0 && px < 128 && pz >= 0 && pz < 128 {
		c = view(id1).pixels[pz*128+px]
	}
	mu.Unlock()
	gold := func(c color.RGBA) bool {
		for _, m := range []int{180, 220, 255} {
			if int(c.R) == 250*m/255 && int(c.G) == 238*m/255 && int(c.B) == 77*m/255 {
				return true
			}
		}
		return false
	}
	check(gold(c), fmt.Sprintf("金ブロックの画素 (%d,%d) = %v", px, pz, c))
	t.cmd(fmt.Sprintf("/fill %d 90 %d %d 90 %d air", gx, gz, gx+1, gz+1))
	// 地図製作台: 広げる（紙）
	t.cmd("/give @s paper 1")
	t.cmd("/give @s glass_pane 1")
	time.Sleep(500 * time.Millisecond)
	t.openBlock("cartography_table")
	t.place(0, protocol.ContainerCartographyInput, 12, 1)
	time.Sleep(200 * time.Millisecond)
	t.place(1, protocol.ContainerCartographyAdditional, 13, 1)
	time.Sleep(200 * time.Millisecond)
	t.takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 2866, NumberOfCrafts: 1}, []protocol.StackRequestSlotInfo{
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyInput}, Slot: 12},
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyAdditional}, Slot: 13},
	}, 3, nil)
	time.Sleep(400 * time.Millisecond)
	t.hold(3)
	// 持つと新しい地図に替わる（InventorySlot で届く）
	id2 := waitUUID(3, id1)
	check(id2 != 0 && id2 != id1, fmt.Sprintf("広げた地図 → 新しい地図 %d tag=%v", id2, hot[3]))
	if id2 != 0 {
		_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id2})
		time.Sleep(500 * time.Millisecond)
		mu.Lock()
		check(view(id2).full && view(id2).scale == 1, fmt.Sprintf("広げた地図の縮尺 %d 中心 %v", view(id2).scale, view(id2).origin))
		mu.Unlock()
		// 縮尺 1 は升（2×2 列）のいちばん多い色で塗る（maps.rs）。持っている間に描かれる
		colored := 0
		for i := 0; i < 20 && colored < 500; i++ {
			time.Sleep(300 * time.Millisecond)
			_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id2})
			mu.Lock()
			colored = 0
			for _, c := range view(id2).pixels {
				if c.A != 0 {
					colored++
				}
			}
			mu.Unlock()
		}
		check(colored >= 500, fmt.Sprintf("縮尺 1 の地図にも色が付く（色のある画素 %d）", colored))
	}
	// 固定（ガラス板）
	t.place(3, protocol.ContainerCartographyInput, 12, 1)
	time.Sleep(200 * time.Millisecond)
	t.place(2, protocol.ContainerCartographyAdditional, 13, 1)
	time.Sleep(200 * time.Millisecond)
	t.takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 2867, NumberOfCrafts: 1}, []protocol.StackRequestSlotInfo{
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyInput}, Slot: 12},
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyAdditional}, Slot: 13},
	}, 4, nil)
	time.Sleep(400 * time.Millisecond)
	t.hold(4)
	id3 := waitUUID(4, id2)
	check(id3 != 0 && id3 != id2, fmt.Sprintf("固定した地図 → 新しい地図 %d tag=%v", id3, hot[4]))
	if id3 != 0 {
		_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id3})
		time.Sleep(500 * time.Millisecond)
		mu.Lock()
		check(view(id3).full && view(id3).locked, fmt.Sprintf("固定した地図の LockedMap=%v", view(id3).locked))
		mu.Unlock()
	}
	t.cmd("/save hold")
	time.Sleep(300 * time.Millisecond)
	t.cmd("/save resume")
	if ok {
		fmt.Printf("[%s] 地図試験: 全部 OK（地図 %d %d %d）\n", name, id1, id2, id3)
	} else {
		fmt.Printf("[%s] 地図試験: NG あり\n", name)
	}
}

func bannerTest(conn *minecraft.Conn, gd minecraft.GameData, name string, t stationTools) {
	var mu sync.Mutex
	var bannerBE map[string]any
	var dropped []map[string]any
	results := map[int32]uint8{}
	// 置ける所（hold の試験と同じあたり。出現地点の近くは deny で置けない）
	bp := protocol.BlockPos{-147, 61, 14898}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.BlockActorData:
			if p.Position == bp {
				bannerBE = p.NBTData
			}
		case *packet.AddItemActor:
			fmt.Printf("[%s] [F] 落ちた物 id=%d meta=%d %v\n", name, p.Item.Stack.NetworkID, p.Item.Stack.MetadataValue, p.Item.Stack.NBTData)
			dropped = append(dropped, p.Item.Stack.NBTData)
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				results[r.RequestID] = r.Status
			}
		}
	})
	ok := true
	check := func(cond bool, what string) {
		if cond {
			fmt.Printf("[%s] [F] OK %s\n", name, what)
		} else {
			ok = false
			fmt.Printf("[%s] [F] NG %s\n", name, what)
		}
	}
	lastStatus := func() (uint8, bool) {
		mu.Lock()
		defer mu.Unlock()
		min := int32(0)
		for k := range results {
			if k < min {
				min = k
			}
		}
		s, ok := results[min]
		return s, ok
	}
	time.Sleep(1500 * time.Millisecond)
	t.cmd("/gamerule commandblocksenabled false")
	t.cmd("/gamemode survival")
	t.cmd("/clear")
	t.cmd(fmt.Sprintf("/setblock %d %d %d stone", bp.X(), bp.Y()-1, bp.Z()))
	t.cmd(fmt.Sprintf("/setblock %d %d %d air", bp.X(), bp.Y(), bp.Z()))
	time.Sleep(200 * time.Millisecond)
	t.cmd("/give @s banner 2 15")
	t.cmd("/give @s red_dye 2")
	time.Sleep(500 * time.Millisecond)
	t.openBlock("loom")
	t.place(0, protocol.ContainerLoomInput, 9, 1)
	time.Sleep(200 * time.Millisecond)
	t.place(1, protocol.ContainerLoomDye, 10, 1)
	time.Sleep(200 * time.Millisecond)
	loomTake := func(pat string, to byte) {
		t.takeOut(&protocol.CraftLoomRecipeStackRequestAction{Pattern: pat, TimesCrafted: 1}, []protocol.StackRequestSlotInfo{
			{Container: protocol.FullContainerName{ContainerID: protocol.ContainerLoomInput}, Slot: 9},
			{Container: protocol.FullContainerName{ContainerID: protocol.ContainerLoomDye}, Slot: 10},
		}, to, nil)
		time.Sleep(400 * time.Millisecond)
	}
	loomTake("cre", 3)
	st, got := lastStatus()
	check(got && st != 0, fmt.Sprintf("クリーパーの模様は物が無いと断られる（結果 %d）", st))
	loomTake("bo", 3)
	st, got = lastStatus()
	check(got && st == 0, fmt.Sprintf("縁の模様は通る（結果 %d）", st))
	_ = conn.WritePacket(&packet.ContainerClose{WindowID: 1})
	time.Sleep(200 * time.Millisecond)
	// 置く（石の上面）
	t.hold(3)
	time.Sleep(200 * time.Millisecond)
	stand := mgl32.Vec3{float32(bp.X()) + 0.5, float32(bp.Y()) + 1.62, float32(bp.Z()) - 2.5}
	t.move(stand)
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bp.X(), bp.Y() - 1, bp.Z()}, BlockFace: 1, HotBarSlot: 3,
		HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: t.itemID("minecraft:banner"), MetadataValue: 15}, Count: 1}},
	}})
	time.Sleep(600 * time.Millisecond)
	mu.Lock()
	be := bannerBE
	mu.Unlock()
	pats, _ := be["Patterns"].([]any)
	check(be != nil && be["Base"] == int32(15) && len(pats) == 1, fmt.Sprintf("置いた旗の BlockActorData %v", be))
	// サバイバルで壊す
	_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: 5000,
		BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: bp, Face: 1}})})
	time.Sleep(800 * time.Millisecond)
	mu.Lock()
	var dropPats []any
	for _, d := range dropped {
		if p, ok := d["Patterns"].([]any); ok {
			dropPats = p
		}
	}
	mu.Unlock()
	check(len(dropPats) == 1, fmt.Sprintf("壊した旗のドロップに模様 %v", dropPats))
	// 盾 + 青い旗（持ち物の 2×2 の作業台）
	t.cmd("/clear")
	t.cmd("/give @s shield")
	t.cmd("/give @s banner 1 4")
	time.Sleep(500 * time.Millisecond)
	t.place(0, protocol.ContainerCraftingInput, 28, 1)
	time.Sleep(200 * time.Millisecond)
	t.place(1, protocol.ContainerCraftingInput, 29, 1)
	time.Sleep(200 * time.Millisecond)
	t.takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 2861, NumberOfCrafts: 1}, []protocol.StackRequestSlotInfo{
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCraftingInput}, Slot: 28},
		{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCraftingInput}, Slot: 29},
	}, 5, nil)
	time.Sleep(400 * time.Millisecond)
	st, got = lastStatus()
	check(got && st == 0, fmt.Sprintf("盾 + 旗のクラフト（結果 %d）", st))
	mu.Lock()
	dropped = nil
	mu.Unlock()
	// 捨てて、落ちた盾の tag を見る
	drop := &protocol.DropStackRequestAction{Count: 1, Source: t.slotInfo(protocol.ContainerHotBar, 5)}
	_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -9001, Actions: []protocol.StackRequestAction{drop}}}})
	time.Sleep(600 * time.Millisecond)
	mu.Lock()
	var base any
	for _, d := range dropped {
		if b, ok := d["Base"]; ok {
			base = b
		}
	}
	mu.Unlock()
	check(base == int32(4), fmt.Sprintf("盾の tag の Base = %v", base))
	time.Sleep(600 * time.Millisecond)
	if ok {
		fmt.Printf("[%s] 旗の試験: 全部 OK\n", name)
	} else {
		fmt.Printf("[%s] 旗の試験: NG あり\n", name)
	}
}
