package main

// 村人の職業・値段・補充・ゾンビ村人の治療、馬の跳ぶ・持ち物、ボートの 2 人目の試験（KARO の mobs/villager.rs・trade.rs・ride.rs）。
//   villager: 無職の村人 → 堆肥箱を置くと農民（Variant 1）→ 取引を 5 回で段が上がる → 1 つ目を使い切る → 補充で需要が上がり値段が上がる
//             → 村の英雄で値段が下がる。2 人目の村人: 書見台で司書 → 書見台を壊すと無職に戻る（取引していないので）。
//             ゾンビ村人に弱体化 + 金のリンゴ → 震える → 村人に治る → 値段が下がっている（KARO_CURE_TICKS・KARO_RESTOCK_TICKS で短くして動かす）。
//   horse   : 飼い慣らした馬（minecraft:on_tame）に鞍 → 乗る → 跳ぶキーを 10 tick 押して離す → 馬が上がる。
//             しゃがんで触る → 馬の持ち物（窓の種類 12）→ 鞍を取り出す → 鞍が外れる。
//             ロバにチェスト → チェスト付き → 持ち物 16 → 土を入れる → 殺す → チェストと土が落ちる。
//             チェスト付きボート: しゃがんで触る → 持ち物 27（種類 34）→ 入れて閉じる → 開き直すと残っている。
//   boat2   : ボートを置いて乗る（操る人）。boat2p: 同じボートに触って 2 人目（SetActorLink 2）→ 操る人が降りると繰り上がる（SetActorLink 1）。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"

	"bytes"
)

type vilState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	variant  map[uint64]int32
	flags    map[uint64]int64
	removed  map[uint64]bool
	events   map[uint64][]byte
	trades   []map[string]any
	tier     int32
	window   byte
	tradeN   int
	links    []protocol.EntityLink
	opens    []*packet.ContainerOpen
	content  map[uint32][]protocol.ItemInstance
	slots    map[byte]protocol.ItemInstance
	dropped  []string
	respOK   int
	respNG   int
	itemName map[int32]string
}

func vilTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &vilState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, variant: map[uint64]int32{}, flags: map[uint64]int64{}, removed: map[uint64]bool{}, events: map[uint64][]byte{}, content: map[uint32][]protocol.ItemInstance{}, slots: map[byte]protocol.ItemInstance{}, itemName: map[int32]string{}}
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
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyVariant].(int32); ok {
				st.variant[p.EntityRuntimeID] = v
			}
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
			for _, a := range p.Attributes {
				if a.Name == "minecraft:horse.jump_strength" {
					fmt.Printf("[%s] %s の跳ぶ力 %.2f\n", name, p.EntityType, a.Value)
				}
			}
		case *packet.AddItemActor:
			st.dropped = append(st.dropped, st.itemName[p.Item.Stack.NetworkID])
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.SetActorData:
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyVariant].(int32); ok {
				if st.variant[p.EntityRuntimeID] != v {
					fmt.Printf("[%s] %s rid=%d の Variant %d → %d\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, st.variant[p.EntityRuntimeID], v)
				}
				st.variant[p.EntityRuntimeID] = v
			}
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.ActorEvent:
			st.events[p.EntityRuntimeID] = append(st.events[p.EntityRuntimeID], p.EventType)
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.SetActorLink:
			st.links = append(st.links, p.EntityLink)
			fmt.Printf("[%s] つながり 乗り物=%d 乗る人=%d type=%d\n", name, p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID, p.EntityLink.Type)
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
		case *packet.UpdateTrade:
			var m map[string]any
			if err := nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m); err != nil {
				return
			}
			st.window = p.WindowID
			st.tier = p.TradeTier
			st.tradeN++
			st.trades = nil
			rs, _ := m["Recipes"].([]any)
			for _, r := range rs {
				if x, ok := r.(map[string]any); ok {
					st.trades = append(st.trades, x)
				}
			}
			if len(st.trades) > 0 {
				a, _ := st.trades[0]["buyA"].(map[string]any)
				fmt.Printf("[%s] 取引の画面 段=%d %q %d 件 #0 %v×%v 使った %v/%v\n", name, p.TradeTier, p.DisplayName, len(st.trades), a["Name"], st.trades[0]["buyCountA"], st.trades[0]["uses"], st.trades[0]["maxUses"])
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(250 * time.Millisecond)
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
	tick := uint64(9000)
	sneaking := false // しゃがんでいる間は、本物のクライアントと同じく毎回 Sneaking を付ける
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
	sneak := func(on bool) {
		sneaking = on
		if on {
			input(mgl32.Vec2{}, packet.InputFlagStartSneaking)
		} else {
			input(mgl32.Vec2{}, packet.InputFlagStopSneaking)
		}
		time.Sleep(150 * time.Millisecond)
	}
	// findL: 鍵を持っているとき用（waitFor の中）
	findL := func(ty string, skip int) uint64 {
		for _, rid := range st.order {
			if st.ents[rid] == "minecraft:"+ty && !st.removed[rid] {
				if skip == 0 {
					return rid
				}
				skip--
			}
		}
		return 0
	}
	find := func(ty string, skip int) uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, rid := range st.order {
			if st.ents[rid] == "minecraft:"+ty && !st.removed[rid] {
				if skip == 0 {
					return rid
				}
				skip--
			}
		}
		return 0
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
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	reqID := int32(-1000)
	// 取引 1 回（取引 i の材料を持ち物から置いて、取引して、できた物をホットバー 8 へ）
	trade := func(i int) bool {
		st.mu.Lock()
		if i >= len(st.trades) {
			st.mu.Unlock()
			return false
		}
		tr := st.trades[i]
		an := fmt.Sprint(tr["buyA"].(map[string]any)["Name"])
		ac := byte(toInt(tr["buyCountA"]))
		netID := uint32(toInt(tr["netId"]))
		sc := byte(toInt(tr["sell"].(map[string]any)["Count"]))
		slot, sid := byte(255), int32(0)
		for k := byte(0); k < 9; k++ {
			if st.itemName[st.slots[k].Stack.NetworkID] == an && byte(st.slots[k].Stack.Count) >= ac && slot == 255 {
				slot, sid = k, st.slots[k].StackNetworkID
			}
		}
		before := st.respOK
		st.mu.Unlock()
		if slot == 255 {
			fmt.Printf("[%s] 材料 %s×%d が無い\n", name, an, ac)
			return false
		}
		reqID -= 2
		place := &protocol.PlaceStackRequestAction{}
		place.Count = ac
		place.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: sid}
		place.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: 0}
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{place}}}})
		time.Sleep(150 * time.Millisecond)
		consume := &protocol.ConsumeStackRequestAction{}
		consume.Count = ac
		consume.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: reqID}
		drop := &protocol.DropStackRequestAction{}
		drop.Count = sc
		drop.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: reqID - 1}
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID - 1, Actions: []protocol.StackRequestAction{
			&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: netID, NumberOfCrafts: 1}, consume, drop,
		}}}})
		return waitFor(2, func() bool { return st.respOK >= before+2 })
	}
	closeTrade := func() {
		st.mu.Lock()
		w := st.window
		st.mu.Unlock()
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: w, ContainerType: 15})
		time.Sleep(200 * time.Millisecond)
	}
	price := func() int {
		st.mu.Lock()
		defer st.mu.Unlock()
		if len(st.trades) == 0 {
			return -1
		}
		return toInt(st.trades[0]["buyCountA"])
	}
	// 持ち物の入れ物へ: ホットバーの slot から n 個を container の dst へ
	putInto := func(slot byte, n byte, container byte, dst byte) bool {
		st.mu.Lock()
		sid := st.slots[slot].StackNetworkID
		before := st.respOK + st.respNG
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
		return st.respNG == 0
	}
	lastOpen := func() *packet.ContainerOpen {
		st.mu.Lock()
		defer st.mu.Unlock()
		if len(st.opens) == 0 {
			return nil
		}
		return st.opens[len(st.opens)-1]
	}

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input(mgl32.Vec2{})
		switch mode {
		case "villager":
			cmd("gamemode s")
			cmd("clear")
			cmd("time set 3000")
			// 村人が歩いて離れないように、ガラスの囲い（床 by-1・中は x bx+2..bx+5、z bz-5..bz+5）
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d glass", bx+1, by-1, bz-6, bx+6, by+2, bz+6))
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx+2, by, bz-5, bx+5, by+2, bz+5))
			cmd(fmt.Sprintf("summon villager %d %d %d 0 0 minecraft:become_unskilled", bx+3, by, bz))
			v := uint64(0)
			waitFor(3, func() bool { return len(st.order) > 0 })
			v = find("villager_v2", 0)
			st.mu.Lock()
			v0 := st.variant[v]
			n0 := st.tradeN
			st.mu.Unlock()
			result(v != 0 && v0 == 0, fmt.Sprintf("無職の村人（Variant %d）", v0))
			touch(v)
			time.Sleep(400 * time.Millisecond)
			st.mu.Lock()
			none := st.tradeN == n0
			st.mu.Unlock()
			result(none, "無職の村人に触っても取引は出ない")
			cmd(fmt.Sprintf("setblock %d %d %d composter", bx+5, by, bz))
			ok := waitFor(8, func() bool { return st.variant[v] == 1 })
			result(ok, "堆肥箱を置く → 農民（Variant 1）になる")
			touch(v)
			waitFor(2, func() bool { return st.tradeN > n0 })
			st.mu.Lock()
			n := len(st.trades)
			tier0 := st.tier
			var an string
			if n > 0 {
				an = fmt.Sprint(st.trades[0]["buyA"].(map[string]any)["Name"])
			}
			st.mu.Unlock()
			result(n > 0 && tier0 == 0, fmt.Sprintf("農民の取引（%d 件・段 %d・#0 は %s）", n, tier0, an))
			if n == 0 {
				return
			}
			base := price()
			cmd(fmt.Sprintf("give @s %s %d", strings.TrimPrefix(an, "minecraft:"), base*40))
			time.Sleep(500 * time.Millisecond)
			done := 0
			for i := 0; i < 16; i++ {
				if trade(0) {
					done++
				}
			}
			st.mu.Lock()
			tier1 := st.tier
			n1 := len(st.trades)
			uses := toInt(st.trades[0]["uses"])
			st.mu.Unlock()
			result(done == 16 && uses == 16, fmt.Sprintf("1 つ目の取引を使い切る（通った %d・使った %d）", done, uses))
			result(tier1 >= 1 && n1 > n, fmt.Sprintf("村人の経験で段が上がる（段 %d・取引 %d → %d 件）", tier1, n, n1))
			closeTrade()
			// 補充（KARO_RESTOCK_TICKS）を待つ: 村人が喜ぶ（ActorEvent 23）まで
			st.mu.Lock()
			ne := len(st.events[v])
			st.mu.Unlock()
			waitFor(40, func() bool {
				for _, e := range st.events[v][ne:] {
					if e == 23 {
						return true
					}
				}
				return false
			})
			touch(v)
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			uses = toInt(st.trades[0]["uses"])
			st.mu.Unlock()
			after := price()
			result(uses == 0 && after > base, fmt.Sprintf("補充で使った回数 0・需要で値段が上がる（%d → %d）", base, after))
			closeTrade()
			cmd("effect @s village_hero 60 0")
			touch(v)
			time.Sleep(500 * time.Millisecond)
			hero := price()
			result(hero < after, fmt.Sprintf("村の英雄で値段が下がる（%d → %d）", after, hero))
			closeTrade()
			cmd("effect @s clear")
			// 2 人目: 書見台で司書 → 壊すと無職へ
			cmd(fmt.Sprintf("summon villager %d %d %d 0 0 minecraft:become_unskilled", bx+3, by, bz-4))
			waitFor(3, func() bool { return findL("villager_v2", 1) != 0 })
			v2 := find("villager_v2", 1)
			cmd(fmt.Sprintf("setblock %d %d %d lectern", bx+5, by, bz-4))
			ok = waitFor(8, func() bool { return st.variant[v2] == 5 })
			result(ok, "書見台 → 司書（Variant 5）")
			cmd(fmt.Sprintf("setblock %d %d %d air", bx+5, by, bz-4))
			ok = waitFor(8, func() bool { return st.variant[v2] == 0 })
			result(ok, "書見台を壊す → 取引していない司書は無職に戻る")
			// ゾンビ村人を治す
			cmd("gamemode c")
			// 昼だとゾンビ村人が燃える。持ち物は取引の残りでいっぱいなので空にする
			cmd("time set 14000")
			cmd("clear")
			cmd(fmt.Sprintf("summon zombie_villager %d %d %d 0 0 minecraft:spawn_skilled_adult", bx+3, by, bz+4))
			waitFor(3, func() bool { return findL("zombie_villager_v2", 0) != 0 })
			z := find("zombie_villager_v2", 0)
			st.mu.Lock()
			zv := st.variant[z]
			st.mu.Unlock()
			cmd("effect @e[type=zombie_villager] weakness 60 0")
			cmd("give @s golden_apple")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:golden_apple")
			touch(z)
			ok = waitFor(2, func() bool {
				for _, e := range st.events[z] {
					if e == 16 {
						return true
					}
				}
				return false
			})
			result(ok, "弱体化のゾンビ村人に金のリンゴ → 震える（ActorEvent 16）")
			ok = waitFor(8, func() bool { return st.removed[z] && findL("villager_v2", 2) != 0 })
			cv := find("villager_v2", 2)
			st.mu.Lock()
			cvv := st.variant[cv]
			st.mu.Unlock()
			result(ok && cvv == zv, fmt.Sprintf("ゾンビ村人 → 村人に治る（職業 %d → %d）", zv, cvv))
			if ok {
				hold(8)
				n0 := st.tradeN
				touch(cv)
				waitFor(2, func() bool { return st.tradeN > n0 })
				st.mu.Lock()
				var got string
				var cheap bool
				for _, t := range st.trades {
					a := toInt(t["buyCountA"])
					got += fmt.Sprintf("%v×%d ", strings.TrimPrefix(fmt.Sprint(t["buyA"].(map[string]any)["Name"]), "minecraft:"), a)
					cheap = cheap || a == 1
				}
				st.mu.Unlock()
				result(st.tradeN > n0, fmt.Sprintf("治した村人の取引（値段 %s）", got))
				_ = cheap
				closeTrade()
			}
		case "horse":
			cmd("gamemode s")
			cmd("clear")
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx-6, by, bz-6, bx+6, by+4, bz+6))
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d grass_block", bx-6, by-1, bz-6, bx+6, by-1, bz+6))
			cmd("give @s saddle")
			cmd(fmt.Sprintf("summon horse %d %d %d 0 0 minecraft:on_tame", bx+2, by, bz))
			waitFor(3, func() bool { return findL("horse", 0) != 0 })
			h := find("horse", 0)
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:saddle")
			touch(h)
			ok := waitFor(2, func() bool { return st.flags[h]&(1<<protocol.EntityDataFlagSaddled) != 0 })
			result(ok, "飼い慣らした馬に鞍")
			hold(8)
			n := len(st.links)
			touch(h)
			ok = waitFor(2, func() bool { return len(st.links) > n && st.links[len(st.links)-1].Type == 1 })
			result(ok, "馬に乗る → SetActorLink")
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			y0 := st.pos[h][1]
			st.mu.Unlock()
			for i := 0; i < 10; i++ {
				input(mgl32.Vec2{}, packet.InputFlagJumping, packet.InputFlagJumpDown)
				time.Sleep(50 * time.Millisecond)
			}
			maxY := y0
			for i := 0; i < 20; i++ {
				input(mgl32.Vec2{})
				time.Sleep(50 * time.Millisecond)
				st.mu.Lock()
				if st.pos[h][1] > maxY {
					maxY = st.pos[h][1]
				}
				st.mu.Unlock()
			}
			result(maxY-y0 > 1.0, fmt.Sprintf("跳ぶキーをためて離す → 馬が %.2f ブロック跳ぶ", maxY-y0))
			sneak(true)
			sneak(false)
			time.Sleep(300 * time.Millisecond)
			// 馬の持ち物
			sneak(true)
			touch(h)
			op := lastOpen()
			result(op != nil && op.ContainerType == 12 && op.ContainerEntityUniqueID == int64(h), "しゃがんで触る → 馬の持ち物（種類 12）")
			if op != nil {
				st.mu.Lock()
				c := st.content[uint32(op.WindowID)]
				saddleIn := len(c) == 2 && st.itemName[c[0].Stack.NetworkID] == "minecraft:saddle"
				sid := int32(0)
				if len(c) > 0 {
					sid = c[0].StackNetworkID
				}
				st.mu.Unlock()
				result(saddleIn, fmt.Sprintf("持ち物 %d 個・0 番に鞍", len(c)))
				reqID -= 2
				take := &protocol.TakeStackRequestAction{}
				take.Count = 1
				take.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHorseEquip}, Slot: 0, StackNetworkID: sid}
				take.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 7, StackNetworkID: 0}
				_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{take}}}})
				ok = waitFor(2, func() bool { return st.flags[h]&(1<<protocol.EntityDataFlagSaddled) == 0 })
				result(ok, "鞍を取り出す → 鞍が外れる")
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: 12})
				time.Sleep(200 * time.Millisecond)
			}
			sneak(false)
			// ロバにチェスト
			cmd("give @s chest")
			cmd("give @s dirt 5")
			cmd(fmt.Sprintf("summon donkey %d %d %d 0 0 minecraft:on_tame", bx-2, by, bz))
			waitFor(3, func() bool { return findL("donkey", 0) != 0 })
			dk := find("donkey", 0)
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:chest")
			touch(dk)
			ok = waitFor(2, func() bool { return st.flags[dk]&(1<<protocol.EntityDataFlagChested) != 0 })
			result(ok, "ロバにチェスト → チェスト付き")
			sneak(true)
			touch(dk)
			op = lastOpen()
			st.mu.Lock()
			nc := 0
			if op != nil {
				nc = len(st.content[uint32(op.WindowID)])
			}
			st.mu.Unlock()
			result(op != nil && op.ContainerEntityUniqueID == int64(dk) && nc == 16, fmt.Sprintf("ロバの持ち物（%d 個）", nc))
			if op != nil {
				ds := holdItem("minecraft:dirt")
				ok = putInto(ds, 3, protocol.ContainerLevelEntity, 1)
				result(ok, "ロバのチェストに土を 3 個入れる")
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: 12})
				time.Sleep(300 * time.Millisecond)
			}
			sneak(false)
			st.mu.Lock()
			nd := len(st.dropped)
			st.mu.Unlock()
			cmd("kill @e[type=donkey]")
			waitFor(3, func() bool { return len(st.dropped) >= nd+2 })
			st.mu.Lock()
			got := strings.Join(st.dropped[nd:], ",")
			st.mu.Unlock()
			result(strings.Contains(got, "minecraft:chest") && strings.Contains(got, "minecraft:dirt"), "ロバが死ぬ → チェストと中身が落ちる（"+got+"）")
			// チェスト付きボート
			cmd("give @s oak_chest_boat")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:oak_chest_boat")
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bx, by - 1, bz + 3}, BlockFace: 1, Position: p,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:oak_chest_boat")}, Count: 1}},
			}})
			waitFor(3, func() bool { return findL("chest_boat", 0) != 0 })
			cb := find("chest_boat", 0)
			sneak(true)
			touch(cb)
			op = lastOpen()
			result(op != nil && op.ContainerType == 34 && op.ContainerEntityUniqueID == int64(cb), "しゃがんで触る → チェスト付きボートの持ち物（種類 34）")
			if op != nil {
				ds := holdItem("minecraft:dirt")
				ok = putInto(ds, 2, protocol.ContainerLevelEntity, 5)
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: 34})
				time.Sleep(300 * time.Millisecond)
				touch(cb)
				op2 := lastOpen()
				st.mu.Lock()
				c := st.content[uint32(op2.WindowID)]
				kept := len(c) == 27 && st.itemName[c[5].Stack.NetworkID] == "minecraft:dirt" && c[5].Stack.Count == 2
				st.mu.Unlock()
				result(ok && op2 != op && kept, "入れて閉じる → 開き直すと 5 番に土 2 個")
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: op2.WindowID, ContainerType: 34})
			}
			sneak(false)
		case "spawnrule":
			// 行動パックの spawn_rules: karo:testmob_a（overworld・密度 地上 2）は湧き、karo:testmob_b（the_end のタグ）は湧かない
			cmd("time set 3000")
			cmd("gamerule domobspawning true")
			maxA, sawB, addA := 0, 0, 0
			for i := 0; i < 250; i++ {
				time.Sleep(100 * time.Millisecond)
				if i%5 == 0 {
					input(mgl32.Vec2{})
				}
				st.mu.Lock()
				a, b, added := 0, 0, 0
				for _, rid := range st.order {
					if st.ents[rid] == "karo:testmob_a" {
						added++
						if !st.removed[rid] {
							a++
						}
					}
					if st.ents[rid] == "karo:testmob_b" {
						b++
					}
				}
				st.mu.Unlock()
				if a > maxA {
					maxA = a
				}
				sawB, addA = b, added
			}
			result(addA >= 1, fmt.Sprintf("spawn_rules の独自モブが自然に湧く（karo:testmob_a %d 体）", addA))
			result(maxA <= 2, fmt.Sprintf("density_limit 地上 2 を超えない（同時に最大 %d 体）", maxA))
			result(sawB == 0, fmt.Sprintf("バイオームが合わないモブは湧かない（karo:testmob_b %d 体）", sawB))
		case "boat2":
			cmd("gamemode s")
			cmd("clear")
			wx := bx + 3
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d water", wx, by-2, bz-3, wx+8, by-1, bz+3))
			cmd("give @s oak_boat")
			time.Sleep(300 * time.Millisecond)
			holdItem("minecraft:oak_boat")
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{wx + 1, by - 1, bz}, BlockFace: 1, Position: p,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:oak_boat")}, Count: 1}},
			}})
			waitFor(3, func() bool { return findL("boat", 0) != 0 })
			b := find("boat", 0)
			hold(8)
			touch(b)
			// 2 人目がすぐ乗るので、最後のつながりではなく「自分が操る人」のつながりを探す
			ok := waitFor(2, func() bool {
				for _, l := range st.links {
					if l.Type == 1 && l.RiderEntityUniqueID == gd.EntityUniqueID {
						return true
					}
				}
				return false
			})
			result(ok, "ボートに乗る（操る人）")
			// 2 人目を待つ
			ok = waitFor(10, func() bool {
				for _, l := range st.links {
					if l.Type == 2 {
						return true
					}
				}
				return false
			})
			result(ok, "2 人目が後ろの席に乗る（SetActorLink 2）")
			time.Sleep(1 * time.Second)
			_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionLeaveVehicle, TargetEntityRuntimeID: b})
			time.Sleep(1500 * time.Millisecond)
		case "boat2p":
			cmd("gamemode s")
			time.Sleep(2500 * time.Millisecond)
			waitFor(6, func() bool { return findL("boat", 0) != 0 })
			b := find("boat", 0)
			// 操る人が乗るのを待つ
			waitFor(4, func() bool { return len(st.links) > 0 })
			hold(8)
			n := len(st.links)
			touch(b)
			ok := waitFor(2, func() bool {
				for _, l := range st.links[n:] {
					if l.Type == 2 && l.RiderEntityUniqueID == gd.EntityUniqueID {
						return true
					}
				}
				return false
			})
			result(ok, "動いているボートに触る → 後ろの席（SetActorLink 2）")
			// 操る人が降りると繰り上がる
			ok = waitFor(6, func() bool {
				for _, l := range st.links[n:] {
					if l.Type == 1 && l.RiderEntityUniqueID == gd.EntityUniqueID {
						return true
					}
				}
				return false
			})
			result(ok, "操る人が降りる → 2 人目が操る人になる（SetActorLink 1）")
		}
	}()
}
