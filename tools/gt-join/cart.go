package main

// トロッコと馬の鎧の試験（KARO の mobs/cart.rs・ride.rs）。
//   cart  : レールを /fill・/setblock で敷く（パワードレール 4 → レール 2 → 東へ上がる坂 → 曲がり角（南西）→ パワードレール 2 → レール 3 → ディテクターレール → 壁）。
//           トロッコを置くと、壁から押し出されて走り、坂を上り（高さ +1）、曲がって南へ進み、ディテクターレールの上で止まる → 隣のランプが点く。
//           チェスト付きトロッコ: 触る → 窓の種類 10・27 個 → 土を入れる → 開き直すと残っている → 壊す → トロッコと土が落ちる。2 台目は土を入れたまま残す（cart2 で読む）。
//           ホッパー付きトロッコ: 上のチェストの土 5 個を吸い、レールの下のホッパーへ渡す。
//           TNT 付きトロッコ: 電気の来たアクティベーターレールに出す → 火がつく（フラグ 10）→ 爆発して消える（トロッコは落とさない）。
//   cart2 : cart のあとに起こし直す → 残したチェスト付きトロッコに土 2 個が残っている。
//   harmor: 飼い慣らした馬に鉄の馬鎧を持って触る → MobArmorEquipment の体に鎧・馬の持ち物の 1 番に鎧。ラマにじゅうたん → 体にじゅうたん。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type cartState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	track    map[uint64][]mgl32.Vec3
	flags    map[uint64]int64
	removed  map[uint64]bool
	body     map[uint64]int32
	opens    []*packet.ContainerOpen
	content  map[uint32][]protocol.ItemInstance
	slots    map[byte]protocol.ItemInstance
	dropped  []string
	outputs  []bool
	explode  int
	respOK   int
	respNG   int
	itemName map[int32]string
}

func cartTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &cartState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, track: map[uint64][]mgl32.Vec3{}, flags: map[uint64]int64{}, removed: map[uint64]bool{}, body: map[uint64]int32{}, content: map[uint32][]protocol.ItemInstance{}, slots: map[byte]protocol.ItemInstance{}, itemName: map[int32]string{}}
	for _, it := range gd.Items {
		st.itemName[int32(it.RuntimeID)] = it.Name
	}
	itemID := func(n string) int32 {
		for _, it := range gd.Items {
			if it.Name == n {
				return int32(it.RuntimeID)
			}
		}
		return 0
	}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
			st.pos[p.EntityRuntimeID] = p.Position
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.AddItemActor:
			st.dropped = append(st.dropped, st.itemName[p.Item.Stack.NetworkID])
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.SetActorData:
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
			if strings.Contains(st.ents[p.EntityRuntimeID], "minecart") {
				st.track[p.EntityRuntimeID] = append(st.track[p.EntityRuntimeID], p.Position)
			}
		case *packet.MobArmourEquipment:
			st.body[p.EntityRuntimeID] = p.Body.Stack.NetworkID
			fmt.Printf("[%s] 体の防具 %s rid=%d %s\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, st.itemName[p.Body.Stack.NetworkID])
		case *packet.ContainerOpen:
			st.opens = append(st.opens, p)
			fmt.Printf("[%s] 入れ物を開いた 窓=%d 種類=%d エンティティ=%d\n", name, p.WindowID, p.ContainerType, p.ContainerEntityUniqueID)
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					if i < 9 {
						st.slots[byte(i)] = it
					}
				}
			} else {
				st.content[p.WindowID] = p.Content
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				st.slots[byte(p.Slot)] = p.NewItem
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, m.Success)
			}
		case *packet.LevelEvent:
			if p.EventType == 2026 {
				st.explode++
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				if r.Status == 0 {
					st.respOK++
				} else {
					st.respNG++
				}
				for _, c := range r.ContainerInfo {
					if c.Container.ContainerID == protocol.ContainerHotBar {
						for _, si := range c.SlotInfo {
							it := st.slots[si.Slot]
							it.Stack.Count = uint16(si.Count)
							it.StackNetworkID = si.StackNetworkID
							if si.Count == 0 {
								it = protocol.ItemInstance{}
							}
							st.slots[si.Slot] = it
						}
					}
				}
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(200 * time.Millisecond)
	}
	p := gd.PlayerPosition
	feet := mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
	bx, by, bz := int32(feet[0]), int32(feet[1]), int32(feet[2])
	if feet[0] < 0 {
		bx--
	}
	if feet[2] < 0 {
		bz--
	}
	tick := uint64(20000)
	sneaking := false
	input := func(mv mgl32.Vec2, flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Tick: tick, MoveVector: mv, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if sneaking {
			pk.InputData.Set(packet.InputFlagSneaking)
		}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	sneak := func(on bool) {
		sneaking = on
		if on {
			input(mgl32.Vec2{}, packet.InputFlagStartSneaking)
		} else {
			input(mgl32.Vec2{}, packet.InputFlagStopSneaking)
		}
		time.Sleep(150 * time.Millisecond)
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	holdItem := func(item string) byte {
		st.mu.Lock()
		slot := byte(255)
		for i := byte(0); i < 9; i++ {
			if st.itemName[st.slots[i].Stack.NetworkID] == item && st.slots[i].Stack.Count > 0 && slot == 255 {
				slot = i
			}
		}
		st.mu.Unlock()
		if slot != 255 {
			hold(slot)
		}
		return slot
	}
	touch := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: p,
		}})
		time.Sleep(250 * time.Millisecond)
	}
	attack := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, Position: p,
		}})
	}
	clickBlock := func(pos protocol.BlockPos, item string) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: pos, BlockFace: 1, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(300 * time.Millisecond)
	}
	waitFor := func(secs float64, f func() bool) bool {
		for i := 0; i < int(secs*10); i++ {
			st.mu.Lock()
			ok := f()
			st.mu.Unlock()
			if ok {
				return true
			}
			time.Sleep(100 * time.Millisecond)
			if i%5 == 0 {
				input(mgl32.Vec2{})
			}
		}
		return false
	}
	// 新しく出た種類 ty（skip 番目）を探す（鍵を持っているとき用）
	findL := func(ty string, after int) uint64 {
		for _, rid := range st.order[after:] {
			if st.ents[rid] == "minecraft:"+ty && !st.removed[rid] {
				return rid
			}
		}
		return 0
	}
	nOrder := func() int {
		st.mu.Lock()
		defer st.mu.Unlock()
		return len(st.order)
	}
	spawned := func(ty string, after int) uint64 {
		var r uint64
		waitFor(3, func() bool { r = findL(ty, after); return r != 0 })
		return r
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	reqID := int32(-3000)
	putInto := func(slot byte, n byte, container byte, dst byte) bool {
		st.mu.Lock()
		sid := st.slots[slot].StackNetworkID
		before := st.respOK + st.respNG
		ng := st.respNG
		st.mu.Unlock()
		reqID -= 2
		place := &protocol.PlaceStackRequestAction{}
		place.Count = n
		place.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: sid}
		place.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: container}, Slot: dst, StackNetworkID: 0}
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{place}}}})
		waitFor(2, func() bool { return st.respOK+st.respNG > before })
		st.mu.Lock()
		defer st.mu.Unlock()
		return st.respNG == ng
	}
	lastOpen := func() *packet.ContainerOpen {
		st.mu.Lock()
		defer st.mu.Unlock()
		if len(st.opens) == 0 {
			return nil
		}
		return st.opens[len(st.opens)-1]
	}
	// 開いた入れ物の物の数（合計）
	contentCount := func(op *packet.ContainerOpen) (int, int) {
		if op == nil {
			return 0, 0
		}
		st.mu.Lock()
		defer st.mu.Unlock()
		c := st.content[uint32(op.WindowID)]
		n := 0
		for _, it := range c {
			n += int(it.Stack.Count)
		}
		return len(c), n
	}
	// 命令の結果（最後の 1 つ）
	cmdOK := func(line string) bool {
		st.mu.Lock()
		n := len(st.outputs)
		st.mu.Unlock()
		cmd(line)
		ok := false
		waitFor(2, func() bool {
			if len(st.outputs) > n {
				ok = st.outputs[len(st.outputs)-1]
				return true
			}
			return false
		})
		return ok
	}
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input(mgl32.Vec2{})
		switch mode {
		case "cart":
			cmd("gamemode s")
			cmd("clear")
			cmd("gamerule domobspawning false")
			cmd("gamerule sendcommandfeedback true")
			// 場所を空けて床を敷く
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-5, by-1, bz-13), bp(bx+12, by+4, bz+11)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-5, by-1, bz-13), bp(bx+12, by-1, bz+11)))
			// ---- 走る線路（O = bx+3, by, bz+3）----
			ox, oy, oz := bx+3, by, bz+3
			cmd(fmt.Sprintf("setblock %s stone", bp(ox-1, oy, oz)))
			cmd(fmt.Sprintf("fill %s %s redstone_block", bp(ox, oy-1, oz), bp(ox+3, oy-1, oz)))
			cmd(fmt.Sprintf(`fill %s %s golden_rail ["rail_direction"=1]`, bp(ox, oy, oz), bp(ox+3, oy, oz)))
			cmd(fmt.Sprintf(`fill %s %s rail ["rail_direction"=1]`, bp(ox+4, oy, oz), bp(ox+5, oy, oz)))
			cmd(fmt.Sprintf(`setblock %s rail ["rail_direction"=2]`, bp(ox+6, oy, oz)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(ox+7, oy, oz), bp(ox+7, oy, oz+7)))
			cmd(fmt.Sprintf(`setblock %s rail ["rail_direction"=7]`, bp(ox+7, oy+1, oz)))
			cmd(fmt.Sprintf("fill %s %s redstone_block", bp(ox+7, oy, oz+1), bp(ox+7, oy, oz+2)))
			cmd(fmt.Sprintf(`fill %s %s golden_rail ["rail_direction"=0]`, bp(ox+7, oy+1, oz+1), bp(ox+7, oy+1, oz+2)))
			cmd(fmt.Sprintf(`fill %s %s rail ["rail_direction"=0]`, bp(ox+7, oy+1, oz+3), bp(ox+7, oy+1, oz+5)))
			cmd(fmt.Sprintf(`setblock %s detector_rail ["rail_direction"=0]`, bp(ox+7, oy+1, oz+6)))
			cmd(fmt.Sprintf("setblock %s stone", bp(ox+7, oy+1, oz+7)))
			cmd(fmt.Sprintf("setblock %s redstone_lamp", bp(ox+8, oy+1, oz+6)))
			result(cmdOK(fmt.Sprintf("testforblock %s redstone_lamp", bp(ox+8, oy+1, oz+6))), "ランプは消えている（トロッコを置く前）")
			result(cmdOK(fmt.Sprintf(`testforblock %s golden_rail ["rail_data_bit"=true]`, bp(ox+1, oy, oz))), "レッドストーンブロックの上のパワードレールに電気")
			cmd("give @s minecart")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:minecart")
			n0 := nOrder()
			clickBlock(protocol.BlockPos{ox, oy, oz}, "minecraft:minecart")
			cart := spawned("minecart", n0)
			result(cart != 0, "パワードレールにトロッコを置く → AddActor")
			// 止まるまで待つ（最後の位置が 1.5 秒変わらない）
			var last mgl32.Vec3
			same := 0
			for i := 0; i < 100 && same < 15; i++ {
				time.Sleep(100 * time.Millisecond)
				if i%5 == 0 {
					input(mgl32.Vec2{})
				}
				st.mu.Lock()
				cur := st.pos[cart]
				st.mu.Unlock()
				if cur == last {
					same++
				} else {
					same = 0
				}
				last = cur
			}
			st.mu.Lock()
			tr := append([]mgl32.Vec3(nil), st.track[cart]...)
			st.mu.Unlock()
			maxY, maxZ, onLine := float32(-1e9), float32(-1e9), true
			for _, q := range tr {
				if q[1] > maxY {
					maxY = q[1]
				}
				if q[2] > maxZ {
					maxZ = q[2]
				}
				// 東西の区間は z が線の上・南北の区間は x が線の上
				if q[2] < float32(oz)+0.9 && q[0] < float32(ox+7) && (q[2] < float32(oz)+0.45 || q[2] > float32(oz)+0.55) {
					onLine = false
				}
				if q[2] > float32(oz)+1.1 && (q[0] < float32(ox+7)+0.45 || q[0] > float32(ox+7)+0.55) {
					onLine = false
				}
			}
			fmt.Printf("[%s] トロッコの通り道 %d 点 最後 %v\n", name, len(tr), last)
			for _, q := range tr {
				fmt.Printf("[%s]   %.2f %.2f %.2f\n", name, q[0]-float32(ox), q[1]-float32(oy), q[2]-float32(oz))
			}
			result(len(tr) > 10, fmt.Sprintf("壁から押し出されてパワードレールで走る（動いた %d 回）", len(tr)))
			result(maxY >= float32(oy)+0.99, fmt.Sprintf("坂を上る（いちばん高い %.2f・レール %d）", maxY, oy))
			result(maxZ > float32(oz)+3, fmt.Sprintf("曲がり角で南へ曲がる（z の最大 %.2f）", maxZ))
			result(onLine, "レールの線の上を通る（東西は z=+0.5・南北は x=+0.5）")
			result(int32(last[0]) == ox+7 && last[2] >= float32(oz+6) && last[2] < float32(oz+7) && last[1] > float32(oy)+0.9, fmt.Sprintf("ディテクターレールの上（壁の手前）で止まる %v", last))
			result(cmdOK(fmt.Sprintf("testforblock %s lit_redstone_lamp", bp(ox+8, oy+1, oz+6))), "ディテクターレールの隣のランプが点く")
			result(cmdOK(fmt.Sprintf(`testforblock %s detector_rail ["rail_data_bit"=true]`, bp(ox+7, oy+1, oz+6))), "ディテクターレールの rail_data_bit")

			// ---- チェスト付き・ホッパー付き（z = bz-3 の東西のレール）----
			rz := bz - 3
			cmd(fmt.Sprintf(`fill %s %s rail ["rail_direction"=1]`, bp(bx-4, by, rz), bp(bx+4, by, rz)))
			cmd("give @s chest_minecart 2")
			cmd("give @s dirt 16")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:chest_minecart")
			n0 = nOrder()
			clickBlock(protocol.BlockPos{bx - 3, by, rz}, "minecraft:chest_minecart")
			ca := spawned("chest_minecart", n0)
			n0 = nOrder()
			clickBlock(protocol.BlockPos{bx, by, rz}, "minecraft:chest_minecart")
			cb := spawned("chest_minecart", n0)
			result(ca != 0 && cb != 0, "レールにチェスト付きトロッコを 2 台置く")
			hold(8)
			touch(ca)
			op := lastOpen()
			if op != nil {
				waitFor(1, func() bool { return len(st.content[uint32(op.WindowID)]) > 0 })
			}
			size := 0
			if op != nil {
				size, _ = contentCount(op)
			}
			result(op != nil && op.ContainerType == 10 && op.ContainerEntityUniqueID == int64(ca) && size == 27, fmt.Sprintf("触る → チェスト付きトロッコの持ち物（種類 10・%d 個）", size))
			if op != nil {
				ds := holdItem("minecraft:dirt")
				ok := putInto(ds, 3, protocol.ContainerLevelEntity, 0)
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: 10})
				time.Sleep(300 * time.Millisecond)
				hold(8)
				touch(ca)
				op2 := lastOpen()
				if op2 != nil {
					waitFor(1, func() bool { return len(st.content[uint32(op2.WindowID)]) > 0 })
				}
				_, n := contentCount(op2)
				result(ok && op2 != op && n == 3, fmt.Sprintf("土 3 個を入れて閉じる → 開き直すと %d 個", n))
				if op2 != nil {
					_ = conn.WritePacket(&packet.ContainerClose{WindowID: op2.WindowID, ContainerType: 10})
				}
				time.Sleep(200 * time.Millisecond)
			}
			// 2 台目は残す（cart2 で読む）
			hold(8)
			touch(cb)
			if op3 := lastOpen(); op3 != nil && op3.ContainerEntityUniqueID == int64(cb) {
				ds := holdItem("minecraft:dirt")
				putInto(ds, 2, protocol.ContainerLevelEntity, 0)
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op3.WindowID, ContainerType: 10})
				time.Sleep(200 * time.Millisecond)
			}
			// 1 台目を壊す
			hold(8)
			st.mu.Lock()
			nd := len(st.dropped)
			st.mu.Unlock()
			for i := 0; i < 12; i++ {
				attack(ca)
				time.Sleep(600 * time.Millisecond)
				input(mgl32.Vec2{})
				st.mu.Lock()
				gone := st.removed[ca]
				st.mu.Unlock()
				if gone {
					break
				}
			}
			waitFor(2, func() bool { return len(st.dropped) >= nd+2 })
			st.mu.Lock()
			got := strings.Join(st.dropped[nd:], ",")
			gone := st.removed[ca]
			st.mu.Unlock()
			result(gone && strings.Contains(got, "minecraft:chest_minecart") && strings.Contains(got, "minecraft:dirt"), "壊す → チェスト付きトロッコと中身が落ちる（"+got+"）")

			// ホッパー付き: 上にチェスト（土 5）・レールの下にホッパー
			hx := bx + 3
			cmd(fmt.Sprintf("setblock %s hopper", bp(hx, by-1, rz)))
			cmd(fmt.Sprintf(`setblock %s rail ["rail_direction"=1]`, bp(hx, by, rz)))
			cmd(fmt.Sprintf("setblock %s chest", bp(hx, by+1, rz)))
			// 土 5 個をチェストへ（開いて入れて閉じる）
			hold(8)
			clickBlock(protocol.BlockPos{hx, by + 1, rz}, "")
			if opc := lastOpen(); opc != nil {
				ds := holdItem("minecraft:dirt")
				putInto(ds, 5, protocol.ContainerLevelEntity, 0)
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: opc.WindowID, ContainerType: opc.ContainerType})
				time.Sleep(200 * time.Millisecond)
			}
			cmd("give @s hopper_minecart")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:hopper_minecart")
			n0 = nOrder()
			clickBlock(protocol.BlockPos{hx, by, rz}, "minecraft:hopper_minecart")
			hc := spawned("hopper_minecart", n0)
			result(hc != 0, "ホッパー付きトロッコを置く")
			time.Sleep(4 * time.Second)
			hold(8)
			clickBlock(protocol.BlockPos{hx, by + 1, rz}, "")
			opc := lastOpen()
			_, inChest := contentCount(opc)
			if opc != nil {
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: opc.WindowID, ContainerType: opc.ContainerType})
			}
			time.Sleep(200 * time.Millisecond)
			clickBlock(protocol.BlockPos{hx, by - 1, rz}, "")
			oph := lastOpen()
			_, inHopper := contentCount(oph)
			if oph != nil {
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: oph.WindowID, ContainerType: oph.ContainerType})
			}
			time.Sleep(200 * time.Millisecond)
			result(opc != oph && inChest < 5 && inHopper > 0, fmt.Sprintf("ホッパー付きトロッコ: 上のチェスト 5 → %d 個・下のホッパー %d 個", inChest, inHopper))
			touch(hc)
			oph2 := lastOpen()
			hs, _ := contentCount(oph2)
			result(oph2 != nil && oph2.ContainerType == 11 && oph2.ContainerEntityUniqueID == int64(hc) && hs == 5, fmt.Sprintf("触る → ホッパー付きトロッコの持ち物（%d 個）", hs))
			if oph2 != nil {
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: oph2.WindowID, ContainerType: 11})
			}
			time.Sleep(200 * time.Millisecond)

			// ---- TNT 付き（z = bz-12、電気の来たアクティベーターレール）----
			tz := bz - 12
			cmd(fmt.Sprintf("fill %s %s redstone_block", bp(bx, by-1, tz), bp(bx+2, by-1, tz)))
			cmd(fmt.Sprintf(`fill %s %s activator_rail ["rail_direction"=1]`, bp(bx, by, tz), bp(bx+2, by, tz)))
			st.mu.Lock()
			nd = len(st.dropped)
			ex := st.explode
			st.mu.Unlock()
			n0 = nOrder()
			cmd(fmt.Sprintf("summon tnt_minecart %d %d %d", bx+1, by, tz))
			tc := spawned("tnt_minecart", n0)
			lit := waitFor(3, func() bool { return st.flags[tc]&(1<<10) != 0 })
			result(tc != 0 && lit, "アクティベーターレールの上の TNT 付きトロッコに火がつく（フラグ 10）")
			boom := waitFor(8, func() bool { return st.removed[tc] && st.explode > ex })
			st.mu.Lock()
			got = strings.Join(st.dropped[nd:], ",")
			st.mu.Unlock()
			result(boom && !strings.Contains(got, "tnt_minecart"), fmt.Sprintf("爆発して消える（爆発 %d 回・落ちた物 %q）", st.explode-ex, got))
		case "cart2":
			waitFor(4, func() bool { return findL("chest_minecart", 0) != 0 })
			st.mu.Lock()
			cb := findL("chest_minecart", 0)
			st.mu.Unlock()
			result(cb != 0, "起こし直してもチェスト付きトロッコが残っている")
			if cb == 0 {
				return
			}
			hold(8)
			touch(cb)
			op := lastOpen()
			if op != nil {
				waitFor(1, func() bool { return len(st.content[uint32(op.WindowID)]) > 0 })
			}
			n := 0
			first := ""
			if op != nil {
				_, n = contentCount(op)
				st.mu.Lock()
				if c := st.content[uint32(op.WindowID)]; len(c) > 0 {
					first = st.itemName[c[0].Stack.NetworkID]
				}
				st.mu.Unlock()
			}
			result(op != nil && n == 2 && first == "minecraft:dirt", fmt.Sprintf("中身が残っている（%s ×%d）", first, n))
		case "harmor":
			cmd("gamemode s")
			cmd("clear")
			cmd("give @s iron_horse_armor")
			cmd("give @s white_carpet")
			n0 := nOrder()
			cmd(fmt.Sprintf("summon horse %d %d %d 0 0 minecraft:on_tame", bx+2, by, bz))
			h := spawned("horse", n0)
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:iron_horse_armor")
			touch(h)
			ok := waitFor(2, func() bool { return st.body[h] == itemID("minecraft:iron_horse_armor") })
			result(h != 0 && ok, "飼い慣らした馬に鉄の馬鎧を持って触る → 体に鎧（MobArmorEquipment）")
			sneak(true)
			hold(8)
			touch(h)
			op := lastOpen()
			armor := ""
			if op != nil {
				waitFor(1, func() bool { return len(st.content[uint32(op.WindowID)]) > 1 })
				st.mu.Lock()
				if c := st.content[uint32(op.WindowID)]; len(c) > 1 {
					armor = st.itemName[c[1].Stack.NetworkID]
				}
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: 12})
				time.Sleep(200 * time.Millisecond)
			}
			sneak(false)
			result(armor == "minecraft:iron_horse_armor", "馬の持ち物の 1 番に鎧（"+armor+"）")
			n0 = nOrder()
			cmd(fmt.Sprintf("summon llama %d %d %d 0 0 minecraft:on_tame", bx-2, by, bz))
			l := spawned("llama", n0)
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:white_carpet")
			touch(l)
			ok = waitFor(2, func() bool { return st.body[l] == itemID("minecraft:white_carpet") })
			result(l != 0 && ok, "飼い慣らしたラマにじゅうたん → 体にじゅうたん")
		}
	}()
}
