package main

// "bundle" モード: バンドルの試験。本物の BDS（KARO_RAKNET=1）と karo-server の両方で同じ手順を流す。
//
//	持ち物 0 = バンドル、1 = 土 32、2 = ダイヤの剣、3 = エンダーパール 16
//	1. 土 32 をバンドルへ（重さ 32/64）
//	   バンドルは 64 か所の入れ物（窓 125・入れ物 63・dyn = バンドルの bundle_id）。場所を指して入れる
//	2. 剣をバンドルへ（重ならない物は 64 → 入らない）
//	3. パール 8 をバンドルへ（1 個 4 → 32 で 64/64）
//	4. パールをもう 1 個（いっぱい → 入らない）
//	5. バンドルの 1 番（パール）を 1 個 持ち物 5 へ取り出す
//	6. バンドルの 0 番（土）を全部 持ち物 6 へ
//	7. 土 16 をバンドルの 0 番へ戻す
//	8. バンドルを捨てて拾い直し、中身が残っているか（KARO_BUNDLE_DROP=1）
//
// 返事・入れ物の中身・バンドルの NBT をそのまま出す。最後に「バンドル試験: …」を出す。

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

func bundleTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), move func(mgl32.Vec3, ...int)) {
	var mu sync.Mutex
	hot := map[byte]protocol.ItemInstance{}
	dyn := map[byte]int32{} // バンドルの中の場所 → 番号
	var bundleID uint32
	var itemPos mgl32.Vec3 // 落ちた物の場所（拾いに行く）
	var itemRID uint64
	results := map[int32]uint8{}
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	show := func(it protocol.ItemInstance) string {
		if it.Stack.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d 番号=%d nbt=%v", names[it.Stack.NetworkID], it.Stack.Count, it.StackNetworkID, it.Stack.NBTData)
	}
	findBundle := func(it protocol.ItemInstance) {
		if v, ok := it.Stack.NBTData["bundle_id"]; ok {
			if n, ok := v.(int32); ok {
				bundleID = uint32(n)
			}
		}
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventoryContent:
			dc, _ := p.Container.DynamicContainerID.Value()
			fmt.Printf("[%s] [B] 中身 窓=%d 入れ物=%d dyn=%d 器=%s 数=%d\n", name, p.WindowID, p.Container.ContainerID, dc, show(p.StorageItem), len(p.Content))
			for i, it := range p.Content {
				if it.Stack.NetworkID != 0 {
					fmt.Printf("[%s] [B]   %d: %s\n", name, i, show(it))
				}
				if p.WindowID == 0 && i < 9 {
					hot[byte(i)] = it
					findBundle(it)
				}
				if p.Container.ContainerID == protocol.ContainerDynamic {
					dyn[byte(i)] = it.StackNetworkID
				}
			}
		case *packet.InventorySlot:
			c, okc := p.Container.Value()
			si, oks := p.StorageItem.Value()
			dc, _ := c.DynamicContainerID.Value()
			fmt.Printf("[%s] [B] 1か所 窓=%d 場所=%d 入れ物=%v/%d/%d 器=%v %s → %s\n", name, p.WindowID, p.Slot, okc, c.ContainerID, dc, oks, show(si), show(p.NewItem))
			if p.WindowID == 0 && p.Slot < 9 {
				hot[byte(p.Slot)] = p.NewItem
				findBundle(p.NewItem)
			}
			if okc && c.ContainerID == protocol.ContainerDynamic {
				dyn[byte(p.Slot)] = p.NewItem.StackNetworkID
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				results[r.RequestID] = r.Status
				fmt.Printf("[%s] [B] 返事 要求=%d 結果=%d\n", name, r.RequestID, r.Status)
				for _, ci := range r.ContainerInfo {
					dc, _ := ci.Container.DynamicContainerID.Value()
					for _, sl := range ci.SlotInfo {
						fmt.Printf("[%s] [B]   入れ物=%d dyn=%d 場所=%d 数=%d 番号=%d\n", name, ci.Container.ContainerID, dc, sl.Slot, sl.Count, sl.StackNetworkID)
						if ci.Container.ContainerID == protocol.ContainerDynamic {
							dyn[sl.Slot] = sl.StackNetworkID
						} else if ci.Container.ContainerID == protocol.ContainerHotBar || ci.Container.ContainerID == protocol.ContainerInventory || ci.Container.ContainerID == protocol.ContainerCombinedHotBarAndInventory {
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
		case *packet.LevelSoundEvent:
			fmt.Printf("[%s] [B] 音 %s\n", name, p.SoundType)
		case *packet.AddItemActor:
			fmt.Printf("[%s] [B] 落ちた物 %s\n", name, show(p.Item))
			itemPos, itemRID = p.Position, p.EntityRuntimeID
		case *packet.MoveActorAbsolute:
			if p.EntityRuntimeID == itemRID {
				itemPos = p.Position
			}
		case *packet.TakeItemActor:
			fmt.Printf("[%s] [B] 拾った\n", name)
		case *packet.PacketViolationWarning:
			fmt.Printf("[%s] [B] 違反 %+v\n", name, p)
		}
	})
	hotSlot := func(s byte) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: s, StackNetworkID: hot[s].StackNetworkID}
	}
	dynSlot := func(s byte) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerDynamic, DynamicContainerID: protocol.Option(bundleID)}, Slot: s, StackNetworkID: dyn[s]}
	}
	req := int32(-1)
	send := func(a protocol.StackRequestAction) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: []protocol.StackRequestAction{a}}}})
		time.Sleep(500 * time.Millisecond)
		return req
	}
	put := func(from byte, n byte, to byte) int32 {
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = n, hotSlot(from), dynSlot(to)
		fmt.Printf("[%s] [B] 入れる hotbar %d ×%d → バンドル %d の %d\n", name, from, n, bundleID, to)
		return send(a)
	}
	take := func(from byte, to byte, n byte) int32 {
		a := &protocol.TakeStackRequestAction{}
		a.Count, a.Source, a.Destination = n, dynSlot(from), hotSlot(to)
		fmt.Printf("[%s] [B] 出す バンドル %d の %d ×%d → hotbar %d\n", name, bundleID, from, n, to)
		return send(a)
	}
	status := func(id int32) string {
		mu.Lock()
		defer mu.Unlock()
		s, ok := results[id]
		if !ok {
			return "返事なし"
		}
		if s == 0 {
			return "ok"
		}
		return "断られた"
	}
	if os.Getenv("KARO_BUNDLE_LOOK") != "" {
		// 入り直したときに何が届くかを見るだけ
		return
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule commandblocksenabled false")
	cmd("/gamemode survival")
	cmd("/clear")
	time.Sleep(300 * time.Millisecond)
	bundle := "bundle"
	if v := os.Getenv("KARO_BUNDLE"); v != "" {
		bundle = v
	}
	cmd("/give @s " + bundle)
	time.Sleep(200 * time.Millisecond)
	cmd("/give @s dirt 32")
	time.Sleep(200 * time.Millisecond)
	cmd("/give @s diamond_sword")
	time.Sleep(200 * time.Millisecond)
	cmd("/give @s ender_pearl 16")
	time.Sleep(800 * time.Millisecond)
	mu.Lock()
	fmt.Printf("[%s] [B] バンドル %s id=%d\n", name, show(hot[0]), bundleID)
	mu.Unlock()
	r1 := put(1, 32, 0)
	r2 := put(2, 1, 1)
	r3 := put(3, 8, 1)
	r4 := put(3, 1, 2)
	r5 := take(1, 5, 1)
	r6 := take(0, 6, 32)
	r7 := put(6, 16, 0)
	time.Sleep(300 * time.Millisecond)
	mu.Lock()
	fmt.Printf("[%s] [B] 終わりのバンドル %s\n", name, show(hot[0]))
	mu.Unlock()
	fmt.Printf("[%s] バンドル試験: 土32=%s 剣=%s パール8=%s パール1=%s 1個出す=%s 全部出す=%s 戻す=%s\n", name, status(r1), status(r2), status(r3), status(r4), status(r5), status(r6), status(r7))
	if os.Getenv("KARO_BUNDLE_DROP") != "" {
		a := &protocol.DropStackRequestAction{Count: 1, Source: hotSlot(0)}
		send(a)
		fmt.Printf("[%s] [B] バンドルを捨てた\n", name)
		// その場に立って拾う（拾えるまで 2 秒ほど待つ）
		for i := 0; i < 80; i++ {
			mu.Lock()
			p := itemPos
			mu.Unlock()
			move(mgl32.Vec3{p[0], p[1] + 1.62, p[2]})
			time.Sleep(50 * time.Millisecond)
		}
		mu.Lock()
		fmt.Printf("[%s] [B] 拾ったあとの持ち物 0..8: ", name)
		for i := byte(0); i < 9; i++ {
			if hot[i].Stack.NetworkID != 0 {
				fmt.Printf("%d=%s ", i, show(hot[i]))
			}
		}
		fmt.Println()
		mu.Unlock()
	}
}
