package main

// チェストから取る試験（12/13 Earth の「チェストから取れない」）。
//   chesttake: CHEST_AT="x,y,z;x,y,z..." があればそのチェスト（BDS から変換したワールドの物）を、無ければ足もとの近くに置いたチェストで、
//              サバイバルで 取る（チェスト → カーソル）・置く（カーソル → 持ち物）・持ち物 → チェスト（Place）・直接 持ち物へ（shift 相当の Place）・
//              スワップ を送り、ItemStackResponse の成否と、開き直したときの中身を見る。
//   CHEST_STAND="x,y,z" で立つ所（足）を決める（無ければ最初のチェストの 1 つ上）。

import (
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func parse3(s string) (int32, int32, int32, bool) {
	p := strings.Split(strings.TrimSpace(s), ",")
	if len(p) != 3 {
		return 0, 0, 0, false
	}
	var v [3]int32
	for i := range p {
		n, err := strconv.Atoi(strings.TrimSpace(p[i]))
		if err != nil {
			return 0, 0, 0, false
		}
		v[i] = int32(n)
	}
	return v[0], v[1], v[2], true
}

func itemDesc(it protocol.ItemInstance) string {
	s := it.Stack
	return fmt.Sprintf("net=%d id=%d meta=%d n=%d brid=%d nbt=%v place=%v break=%v", it.StackNetworkID, s.NetworkID, s.MetadataValue, s.Count, s.BlockRuntimeID, s.NBTData, s.CanBePlacedOn, s.CanBreak)
}

// チェストの上面を素手で使う（BDS が受ける形: TriggerType・ClientPrediction も付ける）
func chestClick(g *gx, x, y, z int32) {
	g.mu.Lock()
	held := g.hot[8]
	g.mu.Unlock()
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
		BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, HotBarSlot: 8, Position: g.at, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, HeldItem: held,
	}})
	time.Sleep(150 * time.Millisecond)
}

func mkTake(n byte, src, dst protocol.StackRequestSlotInfo) protocol.StackRequestAction {
	a := &protocol.TakeStackRequestAction{}
	a.Count, a.Source, a.Destination = n, src, dst
	return a
}

func mkPlace(n byte, src, dst protocol.StackRequestSlotInfo) protocol.StackRequestAction {
	a := &protocol.PlaceStackRequestAction{}
	a.Count, a.Source, a.Destination = n, src, dst
	return a
}

func chestTakeTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	var mu sync.Mutex
	var opens []*packet.ContainerOpen
	content := map[byte][]protocol.ItemInstance{}
	inv := map[uint32]protocol.ItemInstance{}
	resp := map[int32]protocol.ItemStackResponse{}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.ContainerOpen:
			opens = append(opens, p)
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					inv[uint32(i)] = it
				}
			} else if p.WindowID < 100 {
				content[byte(p.WindowID)] = append([]protocol.ItemInstance(nil), p.Content...)
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				inv[p.Slot] = p.NewItem
			} else if p.WindowID < 100 {
				c := content[byte(p.WindowID)]
				if int(p.Slot) < len(c) {
					c[p.Slot] = p.NewItem
				}
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				resp[r.RequestID] = r
				if r.Status == protocol.ItemStackResponseStatusOK {
					for _, ci := range r.ContainerInfo {
						for _, si := range ci.SlotInfo {
							switch ci.Container.ContainerID {
							case protocol.ContainerLevelEntity:
								if len(opens) > 0 {
									c := content[opens[len(opens)-1].WindowID]
									if int(si.Slot) < len(c) {
										c[si.Slot].StackNetworkID = si.StackNetworkID
										c[si.Slot].Stack.Count = uint16(si.Count)
									}
								}
							case protocol.ContainerHotBar, protocol.ContainerInventory, protocol.ContainerCombinedHotBarAndInventory:
								it := inv[uint32(si.Slot)]
								it.StackNetworkID = si.StackNetworkID
								it.Stack.Count = uint16(si.Count)
								if si.Count > 0 && it.Stack.NetworkID == 0 {
									it.Stack.NetworkID = 1
								}
								inv[uint32(si.Slot)] = it
							}
						}
					}
				}
				fmt.Printf("[%s]   応答 %d status=%d %+v\n", name, r.RequestID, r.Status, r.ContainerInfo)
			}
		}
	})
	nOpens := func() int { mu.Lock(); defer mu.Unlock(); return len(opens) }
	reqID := int32(-1)
	send := func(acts ...protocol.StackRequestAction) int32 {
		reqID -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: acts}}})
		id := reqID
		g.wait(2, func() bool { mu.Lock(); defer mu.Unlock(); _, ok := resp[id]; return ok })
		return id
	}
	okOf := func(id int32) bool {
		mu.Lock()
		defer mu.Unlock()
		r, ok := resp[id]
		return ok && r.Status == protocol.ItemStackResponseStatusOK
	}
	cursorOf := func(id int32) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		var sid int32
		if r, ok := resp[id]; ok {
			for _, ci := range r.ContainerInfo {
				if ci.Container.ContainerID == protocol.ContainerCursor {
					for _, si := range ci.SlotInfo {
						sid = si.StackNetworkID
					}
				}
			}
		}
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: sid}
	}
	chestSlot := func(win byte, slot byte) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		var sid int32
		if c := content[win]; int(slot) < len(c) {
			sid = c[slot].StackNetworkID
		}
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerLevelEntity}, Slot: slot, StackNetworkID: sid}
	}
	invSlot := func(slot byte) protocol.StackRequestSlotInfo {
		mu.Lock()
		defer mu.Unlock()
		c := byte(protocol.ContainerHotBar)
		if slot >= 9 {
			c = protocol.ContainerInventory
		}
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: slot, StackNetworkID: inv[uint32(slot)].StackNetworkID}
	}
	cursor := func(sid int32) protocol.StackRequestSlotInfo {
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: sid}
	}
	open := func(x, y, z int32) byte {
		n0 := nOpens()
		chestClick(g, x, y, z)
		g.wait(2, func() bool { return len(opens) > n0 })
		mu.Lock()
		defer mu.Unlock()
		if len(opens) > n0 {
			w := opens[len(opens)-1].WindowID
			return w
		}
		return 0
	}
	firstItem := func(win byte, skip int) (byte, protocol.ItemInstance, bool) {
		mu.Lock()
		defer mu.Unlock()
		k := 0
		for i, it := range content[win] {
			if it.Stack.Count > 0 && it.Stack.NetworkID != 0 {
				if k == skip {
					return byte(i), it, true
				}
				k++
			}
		}
		return 0, protocol.ItemInstance{}, false
	}
	dump := func(win byte) {
		mu.Lock()
		defer mu.Unlock()
		for i, it := range content[win] {
			if it.Stack.Count > 0 {
				fmt.Printf("[%s]   中身 %d: %s\n", name, i, itemDesc(it))
			}
		}
	}
	closeW := func(win byte) {
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: win})
		g.sleep(0.5)
	}

	go func() {
		defer g.done()
		if n, err := strconv.Atoi(os.Getenv("CHEST_WAIT")); err == nil {
			g.sleep(float64(n)) // BDS: コンソールで op するのを待つ
		}
		var chests [][3]int32
		for _, s := range strings.Split(os.Getenv("CHEST_AT"), ";") {
			if x, y, z, ok := parse3(s); ok {
				chests = append(chests, [3]int32{x, y, z})
			}
		}
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		if len(chests) == 0 {
			g.stand(mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5})
			g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-4, fy-1, fz-4, fx+4, fy-1, fz+4))
			g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-4, fy, fz-4, fx+4, fy+3, fz+4))
			cx := fx + 2
			g.try(fmt.Sprintf("/setblock %d %d %d chest", cx, fy, fz))
			g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 diamond 5", cx, fy, fz))
			g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 1 emerald 3", cx, fy, fz))
			g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 2 iron_ingot 7", cx, fy, fz))
			g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 3 gold_ingot 9", cx, fy, fz))
			chests = append(chests, [3]int32{cx, fy, fz})
		} else {
			st := [3]int32{chests[0][0], chests[0][1] + 1, chests[0][2]}
			if x, y, z, ok := parse3(os.Getenv("CHEST_STAND")); ok {
				st = [3]int32{x, y, z}
			}
			g.try(fmt.Sprintf("/tp @s %d %d %d", st[0], st[1], st[2]))
			g.sleep(2)
			g.stand(mgl32.Vec3{float32(st[0]) + 0.5, float32(st[1]), float32(st[2]) + 0.5})
			settle := 3.0
			if n, err := strconv.Atoi(os.Getenv("CHEST_SETTLE")); err == nil {
				settle = float64(n)
			}
			g.sleep(settle)
		}
		g.try("/clear @s")
		g.try("/gamemode survival @s")
		g.sleep(1)
		for _, c := range chests {
			x, y, z := c[0], c[1], c[2]
			fmt.Printf("[%s] ==== チェスト %d %d %d\n", name, x, y, z)
			win := open(x, y, z)
			g.result(win != 0, fmt.Sprintf("開いた（窓 %d）", win))
			if win == 0 {
				continue
			}
			g.sleep(0.5)
			dump(win)
			// 1) 取る（チェスト → カーソル）→ 置く（カーソル → 持ち物 0）
			sl, it, ok := firstItem(win, 0)
			if !ok {
				g.result(false, "中身が無い")
				closeW(win)
				continue
			}
			n := byte(it.Stack.Count)
			id := send(mkTake(n, chestSlot(win, sl), cursor(0)))
			ok1 := okOf(id)
			g.result(ok1, fmt.Sprintf("取る チェスト %d → カーソル（%d 個）", sl, n))
			var csid int32
			mu.Lock()
			if r, ok := resp[id]; ok {
				for _, ci := range r.ContainerInfo {
					if ci.Container.ContainerID == protocol.ContainerCursor {
						for _, si := range ci.SlotInfo {
							csid = si.StackNetworkID
						}
					}
				}
			}
			mu.Unlock()
			if ok1 {
				id = send(mkPlace(n, cursor(csid), invSlot(0)))
				g.result(okOf(id), "置く カーソル → 持ち物 0")
				g.sleep(0.3)
				// 2) 持ち物 0 → チェストの元の場所（Place 直接 = shift 相当）
				id = send(mkPlace(n, invSlot(0), chestSlot(win, sl)))
				g.result(okOf(id), "戻す 持ち物 0 → チェスト（Place）")
			}
			g.sleep(0.3)
			// 3) shift 相当: チェスト → 持ち物 1 へ直接 Place
			sl, it, ok = firstItem(win, 0)
			if ok {
				n = byte(it.Stack.Count)
				id = send(mkPlace(n, chestSlot(win, sl), invSlot(1)))
				g.result(okOf(id), fmt.Sprintf("shift 相当 チェスト %d → 持ち物 1（Place %d 個）", sl, n))
				g.sleep(0.3)
				// 4) スワップ: 持ち物 1 とチェストの 2 つ目
				if sl2, _, ok2 := firstItem(win, 0); ok2 {
					id = send(&protocol.SwapStackRequestAction{Source: invSlot(1), Destination: chestSlot(win, sl2)})
					g.result(okOf(id), fmt.Sprintf("スワップ 持ち物 1 ↔ チェスト %d", sl2))
				}
				// 5) 半分だけ取る
				if sl3, it3, ok3 := firstItem(win, 0); ok3 && it3.Stack.Count >= 2 {
					h := byte(it3.Stack.Count / 2)
					id = send(mkTake(h, chestSlot(win, sl3), cursor(0)))
					ok := okOf(id)
					g.result(ok, fmt.Sprintf("半分 取る チェスト %d → カーソル（%d 個）", sl3, h))
					if ok {
						// カーソルに残さない（閉じたときにサーバーのカーソルに残ると、次のチェストの取る要求が断られる）
						g.result(send(mkPlace(h, cursorOf(id), chestSlot(win, sl3))) != 0 && okOf(reqID), "半分をチェストへ戻す")
					}
				}
			}
			// ラージチェスト（54）: 後ろの半分（27〜）からも取る・戻す
			mu.Lock()
			size := len(content[win])
			mu.Unlock()
			fmt.Printf("[%s]   窓の大きさ %d\n", name, size)
			if size == 54 {
				var sl4 byte
				var it4 protocol.ItemInstance
				found := false
				mu.Lock()
				for i := 27; i < 54; i++ {
					if c := content[win][i]; c.Stack.Count > 0 && c.Stack.NetworkID != 0 {
						sl4, it4, found = byte(i), c, true
						break
					}
				}
				mu.Unlock()
				if found {
					n4 := byte(it4.Stack.Count)
					id = send(mkTake(n4, chestSlot(win, sl4), cursor(0)))
					ok := okOf(id)
					g.result(ok, fmt.Sprintf("後ろの半分 取る チェスト %d → カーソル（%d 個）", sl4, n4))
					if ok {
						g.result(send(mkPlace(n4, cursorOf(id), chestSlot(win, sl4))) != 0 && okOf(reqID), "後ろの半分へ戻す")
					}
					id = send(mkPlace(n4, chestSlot(win, sl4), invSlot(5)))
					g.result(okOf(id), fmt.Sprintf("後ろの半分 shift 相当 チェスト %d → 持ち物 5", sl4))
				}
			}
			closeW(win)
			g.sleep(0.5)
			win = open(x, y, z)
			if win != 0 {
				fmt.Printf("[%s]   開き直した中身:\n", name)
				dump(win)
				closeW(win)
			}
			mu.Lock()
			for i := uint32(0); i < 9; i++ {
				if it := inv[i]; it.Stack.Count > 0 {
					fmt.Printf("[%s]   持ち物 %d: %s\n", name, i, itemDesc(it))
				}
			}
			mu.Unlock()
		}
		time.Sleep(time.Second)
	}()
}
