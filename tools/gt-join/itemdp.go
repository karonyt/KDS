package main

// 品の動的プロパティ（12/13 Earth の「バックパックの中身が消えた」）の試験。
//   itemdp: 試験用パック KaroScriptDP（script-pack/KaroScriptDP）を入れたワールドで、持ち物の剣（重ねられない＝バックパックと同じ）と紙に
//           動的プロパティを付け、チェストへ入れる（取る→置く）・チェストから shift 相当で戻す・スワップ・持ち物の中で動かす・持ち替え・
//           チェストを閉じたときカーソルに残す、のあとで値が残っているかを見る。
//   itemdp2: 入り直したあと（ワールドはそのまま）で、同じ値が残っているかを見る。
//   ITEMDP_CHEST="x,y,z" で、BDS から変換したチェストの中身の動的プロパティを読むだけもする。

import (
	"fmt"
	"math"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// 入れ物の窓と持ち物の stack id を追う道具（chesttake と同じ）
type invKit struct {
	g       *gx
	conn    *minecraft.Conn
	name    string
	mu      sync.Mutex
	opens   []*packet.ContainerOpen
	content map[byte][]protocol.ItemInstance
	inv     map[uint32]protocol.ItemInstance
	resp    map[int32]protocol.ItemStackResponse
	reqID   int32
}

func newInvKit(conn *minecraft.Conn, g *gx, name string) *invKit {
	k := &invKit{g: g, conn: conn, name: name, content: map[byte][]protocol.ItemInstance{}, inv: map[uint32]protocol.ItemInstance{}, resp: map[int32]protocol.ItemStackResponse{}, reqID: -1}
	hooks = append(hooks, func(pk packet.Packet) {
		k.mu.Lock()
		defer k.mu.Unlock()
		switch p := pk.(type) {
		case *packet.ContainerOpen:
			k.opens = append(k.opens, p)
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					k.inv[uint32(i)] = it
				}
			} else if p.WindowID < 100 {
				k.content[byte(p.WindowID)] = append([]protocol.ItemInstance(nil), p.Content...)
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				k.inv[p.Slot] = p.NewItem
			} else if p.WindowID < 100 {
				c := k.content[byte(p.WindowID)]
				if int(p.Slot) < len(c) {
					c[p.Slot] = p.NewItem
				}
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				k.resp[r.RequestID] = r
				if r.Status != protocol.ItemStackResponseStatusOK {
					continue
				}
				for _, ci := range r.ContainerInfo {
					for _, si := range ci.SlotInfo {
						switch ci.Container.ContainerID {
						case protocol.ContainerLevelEntity:
							if len(k.opens) > 0 {
								c := k.content[k.opens[len(k.opens)-1].WindowID]
								if int(si.Slot) < len(c) {
									c[si.Slot].StackNetworkID = si.StackNetworkID
									c[si.Slot].Stack.Count = uint16(si.Count)
								}
							}
						case protocol.ContainerHotBar, protocol.ContainerInventory, protocol.ContainerCombinedHotBarAndInventory:
							it := k.inv[uint32(si.Slot)]
							it.StackNetworkID = si.StackNetworkID
							it.Stack.Count = uint16(si.Count)
							k.inv[uint32(si.Slot)] = it
						}
					}
				}
			}
		}
	})
	return k
}

func (k *invKit) send(acts ...protocol.StackRequestAction) bool {
	k.reqID -= 2
	id := k.reqID
	_ = k.conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: id, Actions: acts}}})
	k.g.wait(2, func() bool { k.mu.Lock(); defer k.mu.Unlock(); _, ok := k.resp[id]; return ok })
	k.mu.Lock()
	defer k.mu.Unlock()
	r, ok := k.resp[id]
	return ok && r.Status == protocol.ItemStackResponseStatusOK
}

func (k *invKit) chest(win byte, slot byte) protocol.StackRequestSlotInfo {
	k.mu.Lock()
	defer k.mu.Unlock()
	var sid int32
	if c := k.content[win]; int(slot) < len(c) {
		sid = c[slot].StackNetworkID
	}
	return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerLevelEntity}, Slot: slot, StackNetworkID: sid}
}

func (k *invKit) slot(slot byte) protocol.StackRequestSlotInfo {
	k.mu.Lock()
	defer k.mu.Unlock()
	c := byte(protocol.ContainerHotBar)
	if slot >= 9 {
		c = protocol.ContainerInventory
	}
	return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: slot, StackNetworkID: k.inv[uint32(slot)].StackNetworkID}
}

func (k *invKit) cursorSlot() protocol.StackRequestSlotInfo {
	k.mu.Lock()
	defer k.mu.Unlock()
	// カーソルの番号は、最後に成功した応答の 59 番から
	var sid int32
	var last int32 = 1
	for id, r := range k.resp {
		if id < last && r.Status == protocol.ItemStackResponseStatusOK {
			for _, ci := range r.ContainerInfo {
				if ci.Container.ContainerID == protocol.ContainerCursor {
					for _, si := range ci.SlotInfo {
						sid = si.StackNetworkID
						last = id
					}
				}
			}
		}
	}
	return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: sid}
}

func (k *invKit) open(x, y, z int32) byte {
	k.mu.Lock()
	n0 := len(k.opens)
	k.mu.Unlock()
	chestClick(k.g, x, y, z)
	k.g.wait(2, func() bool { k.mu.Lock(); defer k.mu.Unlock(); return len(k.opens) > n0 })
	k.mu.Lock()
	defer k.mu.Unlock()
	if len(k.opens) > n0 {
		return k.opens[len(k.opens)-1].WindowID
	}
	return 0
}

func (k *invKit) close(win byte) {
	_ = k.conn.WritePacket(&packet.ContainerClose{WindowID: win})
	k.g.sleep(0.5)
}

func itemDPTest(conn *minecraft.Conn, gd minecraft.GameData, name string, second bool) {
	g := newGx(conn, gd, name)
	k := newInvKit(conn, g, name)
	mark := 0
	setMark := func() { g.mu.Lock(); mark = len(g.texts); g.mu.Unlock() }
	last := func(prefix string) string {
		for i := len(g.texts) - 1; i >= mark; i-- {
			if j := strings.Index(g.texts[i], "KT:dp "+prefix); j >= 0 {
				return g.texts[i][j+6:]
			}
		}
		return ""
	}
	ask := func(msg, prefix string) string {
		setMark()
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		var s string
		g.wait(4, func() bool { s = last(prefix); return s != "" })
		fmt.Printf("[%s] %s → %s\n", name, msg, s)
		return s
	}
	const want0 = "bp:data:len=1;bp:data_0=\"sword\";flag=true;num=7;vec={\"x\":1,\"y\":2,\"z\":3}"
	const want1 = "bp:data:len=1;bp:data_0=\"paper\";flag=true;num=7;vec={\"x\":1,\"y\":2,\"z\":3}"
	has := func(s, item, want string) bool { return strings.Contains(s, item+"{"+want+"}") }

	go func() {
		defer g.done()
		g.wait(10, func() bool {
			for _, t := range g.texts {
				if strings.Contains(t, "KT:dp ready") {
					return true
				}
			}
			return false
		})
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		g.stand(mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5})
		cx := fx + 2
		if second {
			// 入り直し: 前の回の持ち物とチェストを読むだけ
			s := ask("!dpall", "all")
			g.result(has(s, "minecraft:diamond_sword", want0), "入り直したあと: 剣の動的プロパティが残る")
			g.result(has(s, "minecraft:paper", want1), "入り直したあと: 紙の動的プロパティが残る")
			c := ask(fmt.Sprintf("!dpchest %d %d %d", cx, fy, fz), "chest")
			fmt.Printf("[%s] チェスト: %s\n", name, c)
			time.Sleep(time.Second)
			return
		}
		if x, y, z, ok := parse3(os.Getenv("ITEMDP_CHEST")); ok {
			g.try(fmt.Sprintf("/tp @s %d %d %d", x, y+1, z))
			g.sleep(3)
			ask(fmt.Sprintf("!dpchest %d %d %d", x, y, z), "chest")
			g.try(fmt.Sprintf("/tp @s %d %d %d", fx, fy, fz))
			g.sleep(3)
		}
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-4, fy-1, fz-4, fx+4, fy-1, fz+4))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-4, fy, fz-4, fx+4, fy+3, fz+4))
		g.try(fmt.Sprintf("/setblock %d %d %d chest", cx, fy, fz))
		g.try("/clear @s")
		g.try("/gamemode survival @s")
		g.try("/give @s diamond_sword 1")
		g.try("/give @s paper 1")
		g.sleep(1)
		g.result(has(ask("!dpset 0 sword", "set 0"), "minecraft:diamond_sword", want0), "剣に動的プロパティを付けた")
		g.result(has(ask("!dpset 1 paper", "set 1"), "minecraft:paper", want1), "紙に動的プロパティを付けた")
		g.sleep(0.5)

		win := k.open(cx, fy, fz)
		g.result(win != 0, fmt.Sprintf("チェストを開いた（窓 %d）", win))
		// 1) 剣: 持ち物 0 → カーソル → チェスト 0
		g.result(k.send(mkTake(1, k.slot(0), cursor0())), "剣を取る（持ち物 0 → カーソル）")
		g.result(k.send(mkPlace(1, k.cursorSlot(), k.chest(win, 0))), "剣を置く（カーソル → チェスト 0）")
		// 2) 紙: 持ち物 1 → チェスト 5（Place 直接＝shift 相当）
		g.result(k.send(mkPlace(1, k.slot(1), k.chest(win, 5))), "紙を shift 相当でチェスト 5 へ")
		c := ask(fmt.Sprintf("!dpchest %d %d %d", cx, fy, fz), "chest")
		g.result(has(c, "minecraft:diamond_sword", want0), "チェストの中の剣の動的プロパティ")
		g.result(has(c, "minecraft:paper", want1), "チェストの中の紙の動的プロパティ")
		// 3) スワップ: チェスト 0（剣）↔ チェスト 5（紙）
		g.result(k.send(&protocol.SwapStackRequestAction{Source: k.chest(win, 0), Destination: k.chest(win, 5)}), "チェストの中でスワップ")
		// 4) チェスト 0（紙）→ 持ち物 2（shift 相当）、チェスト 5（剣）→ カーソル → 持ち物 12
		g.result(k.send(mkPlace(1, k.chest(win, 0), k.slot(2))), "紙をチェストから持ち物 2 へ")
		g.result(k.send(mkTake(1, k.chest(win, 5), cursor0())), "剣をチェストからカーソルへ")
		g.result(k.send(mkPlace(1, k.cursorSlot(), k.slot(12))), "剣をカーソルから持ち物 12 へ")
		k.close(win)
		s := ask("!dpall", "all")
		g.result(strings.Contains(s, "2:minecraft:paper{"+want1+"}"), "持ち物 2 の紙の動的プロパティ")
		g.result(strings.Contains(s, "12:minecraft:diamond_sword{"+want0+"}"), "持ち物 12 の剣の動的プロパティ")
		// 5) 持ち物の中で動かす・スワップ（窓なし）
		g.result(k.send(&protocol.SwapStackRequestAction{Source: k.slot(2), Destination: k.slot(12)}), "持ち物 2 ↔ 12 のスワップ")
		g.result(k.send(mkPlace(1, k.slot(2), k.slot(4))), "持ち物 2 → 4")
		// 6) 持ち替え
		g.hold(4)
		g.sleep(0.3)
		g.hold(12)
		g.sleep(0.3)
		g.hold(0)
		s = ask("!dpall", "all")
		g.result(strings.Contains(s, "4:minecraft:diamond_sword{"+want0+"}"), "動かしたあと 持ち物 4 の剣")
		g.result(strings.Contains(s, "12:minecraft:paper{"+want1+"}"), "動かしたあと 持ち物 12 の紙")
		// 7) チェストを開いて剣をカーソルに持ったまま閉じる（閉じたときのカーソル）
		win = k.open(cx, fy, fz)
		g.result(k.send(mkTake(1, k.slot(4), cursor0())), "剣をカーソルに持つ")
		k.close(win)
		g.sleep(0.5)
		s = ask("!dpall", "all")
		fmt.Printf("[%s] カーソルを持ったまま閉じたあと: %s\n", name, s)
		g.result(strings.Contains(s, "minecraft:diamond_sword{"+want0+"}"), "カーソルに持ったまま閉じた剣が持ち物に戻る（動的プロパティつき）")
		// 8) 閉じたあと、もう一度チェストから取れる（サーバーのカーソルに物が残っていない）
		win = k.open(cx, fy, fz)
		g.result(k.send(mkPlace(1, k.slot(12), k.chest(win, 3))), "紙をチェスト 3 へ")
		g.result(k.send(mkTake(1, k.chest(win, 3), cursor0())), "閉じたあと、チェストからカーソルへ取れる（サーバーのカーソルが空）")
		g.result(k.send(mkPlace(1, k.cursorSlot(), k.slot(12))), "紙を持ち物 12 へ戻す")
		k.close(win)
		time.Sleep(time.Second)
	}()
}

func cursor0() protocol.StackRequestSlotInfo {
	return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: 0}
}
