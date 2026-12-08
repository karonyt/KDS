package main

// 動物の暮らし・取引・乗るの試験（KARO の mobs/life.rs・trade.rs・ride.rs）。
//   breed: 牛 2 頭に小麦 → 子供（AddActor + 子供のフラグ）・経験値のオーブ。バケツで乳しぼり。
//   trade: 村人に触る → UpdateTrade → 材料を置いて取引 → 応答が成功・2 度目の UpdateTrade で使った回数 1。
//   ride : ブタに鞍 → ニンジン付きの棒で乗る（SetActorLink）→ 前へ（ブタが動く）→ しゃがんで降りる。
//          ボート（水を作って置く・乗る・進む・降りる）・トロッコ（レールに置く・乗る・進む）。

import (
	"bytes"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// 受け取ったパケットを見る（main の読み込みから呼ぶ）
var hooks []func(pk packet.Packet)

type lifeState struct {
	mu       sync.Mutex
	ents     map[uint64]string // runtime id → 種類
	order    []uint64
	moved    map[uint64]int
	pos      map[uint64]mgl32.Vec3
	slots    map[byte]protocol.ItemInstance
	trades   []map[string]any
	window   byte
	links    []protocol.EntityLink
	babies   map[uint64]bool
	respOK   int
	hotbar   map[byte]byte // 応答で知らされたホットバーの数
	respNG   int
	itemName map[int32]string
}

func lifeTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string, done func()) {
	st := &lifeState{ents: map[uint64]string{}, moved: map[uint64]int{}, pos: map[uint64]mgl32.Vec3{}, slots: map[byte]protocol.ItemInstance{}, babies: map[uint64]bool{}, hotbar: map[byte]byte{}, itemName: map[int32]string{}}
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
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok && f&(1<<protocol.EntityDataFlagBaby) != 0 {
				st.babies[p.EntityRuntimeID] = true
				fmt.Printf("[%s] 子供が出た %s rid=%d scale=%v\n", name, p.EntityType, p.EntityRuntimeID, p.EntityMetadata[protocol.EntityDataKeyScale])
			}
			if len(p.EntityLinks) > 0 {
				fmt.Printf("[%s] 出た %s は乗られている %+v\n", name, p.EntityType, p.EntityLinks)
			}
		case *packet.SetActorData:
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				var tags []string
				for bit, n := range map[int]string{protocol.EntityDataFlagBaby: "子供", protocol.EntityDataFlagInLove: "恋", protocol.EntityDataFlagSaddled: "鞍", protocol.EntityDataFlagTamed: "懐いた", protocol.EntityDataFlagRiding: "乗っている", protocol.EntityDataFlagLeashed: "リード", protocol.EntityDataFlagTempted: "誘われ", protocol.EntityDataFlagSheared: "毛なし"} {
					if f&(1<<bit) != 0 {
						tags = append(tags, n)
					}
				}
				if p.EntityRuntimeID == gd.EntityRuntimeID {
					fmt.Printf("[%s] 自分の状態 %v 席=%v\n", name, tags, p.EntityMetadata[protocol.EntityDataKeySeatOffset])
				} else {
					fmt.Printf("[%s] 状態 %s rid=%d %v\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, tags)
				}
			}
		case *packet.MoveActorAbsolute:
			st.moved[p.EntityRuntimeID]++
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.SetActorLink:
			st.links = append(st.links, p.EntityLink)
			fmt.Printf("[%s] つながり 乗り物=%d 乗る人=%d type=%d\n", name, p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID, p.EntityLink.Type)
		case *packet.UpdateTrade:
			var m map[string]any
			if err := nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m); err != nil {
				fmt.Printf("[%s] 取引の NBT が読めない: %v\n", name, err)
				return
			}
			st.window = p.WindowID
			st.trades = nil
			rs, _ := m["Recipes"].([]any)
			for _, r := range rs {
				if x, ok := r.(map[string]any); ok {
					st.trades = append(st.trades, x)
				}
			}
			fmt.Printf("[%s] 取引の画面 窓=%d 段=%d 村人=%d %q 取引 %d 件\n", name, p.WindowID, p.TradeTier, p.VillagerUniqueID, p.DisplayName, len(st.trades))
			for i, x := range st.trades {
				if i < 4 {
					a, _ := x["buyA"].(map[string]any)
					s, _ := x["sell"].(map[string]any)
					fmt.Printf("[%s]   #%v %v×%v → %v×%v 使った %v/%v 段 %v\n", name, x["netId"], a["Name"], x["buyCountA"], s["Name"], s["Count"], x["uses"], x["maxUses"], x["tier"])
				}
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					if i < 9 {
						st.slots[byte(i)] = it
					}
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				st.slots[byte(p.Slot)] = p.NewItem
				fmt.Printf("[%s] 持ち物 %d = %s ×%d\n", name, p.Slot, st.itemName[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count)
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				for _, c := range r.ContainerInfo {
					if c.Container.ContainerID == protocol.ContainerHotBar {
						for _, si := range c.SlotInfo {
							st.hotbar[si.Slot] = si.Count
						}
					}
				}
				if r.Status == 0 {
					st.respOK++
				} else {
					st.respNG++
				}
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
	tick := uint64(5000)
	input := func(mv mgl32.Vec2, flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Tick: tick, MoveVector: mv, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(100 * time.Millisecond)
	}
	touch := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: p,
		}})
		time.Sleep(200 * time.Millisecond)
	}
	find := func(ty string, skip int) uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, rid := range st.order {
			if strings.HasSuffix(st.ents[rid], ty) {
				if skip == 0 {
					return rid
				}
				skip--
			}
		}
		return 0
	}
	count := func(ty string) int {
		st.mu.Lock()
		defer st.mu.Unlock()
		n := 0
		for _, t := range st.ents {
			if strings.HasSuffix(t, ty) {
				n++
			}
		}
		return n
	}
	clickBlock := func(pos protocol.BlockPos, item string) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: pos, BlockFace: 1, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(300 * time.Millisecond)
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	go func() {
		if mode == "ride" {
			// 出現地点は空中。本物の人と同じく地面に立ってから乗る（浮いたままはチート対策で「飛ぶ」になり戻される）。
			// チャンクは読む側の回りで届くので、この goroutine の中で待つ
			if g := groundEye(p); g != p {
				p = g
				feet = mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
				cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", p[0], p[1]-1.62, p[2]))
				fmt.Printf("[%s] 地面へ %v\n", name, p)
			}
		}
		defer done()
		time.Sleep(1500 * time.Millisecond)
		input(mgl32.Vec2{})
		switch mode {
		case "breed":
			cmd("gamemode s")
			cmd("clear")
			cmd("give @s wheat 16")
			cmd("summon cow ~2 ~ ~")
			cmd("summon cow ~2 ~ ~1")
			time.Sleep(1200 * time.Millisecond)
			hold(0)
			a, b := find("cow", 0), find("cow", 1)
			touch(a)
			touch(b)
			for i := 0; i < 40 && count("cow") < 3; i++ {
				time.Sleep(250 * time.Millisecond)
				input(mgl32.Vec2{})
			}
			st.mu.Lock()
			nb := len(st.babies)
			st.mu.Unlock()
			result(count("cow") >= 3 && nb >= 1, fmt.Sprintf("2 頭に小麦 → 子牛（牛 %d 頭・子供 %d）", count("cow"), nb))
			time.Sleep(500 * time.Millisecond)
			result(count("xp_orb") >= 1, fmt.Sprintf("経験値のオーブ %d 個", count("xp_orb")))
			// 乳しぼり
			cmd("give @s bucket")
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			bucket := byte(255)
			for i := byte(0); i < 9; i++ {
				if st.itemName[st.slots[i].Stack.NetworkID] == "minecraft:bucket" {
					bucket = i
				}
			}
			st.mu.Unlock()
			hold(bucket)
			touch(a)
			time.Sleep(400 * time.Millisecond)
			st.mu.Lock()
			milk := false
			for i := byte(0); i < 9; i++ {
				milk = milk || st.itemName[st.slots[i].Stack.NetworkID] == "minecraft:milk_bucket"
			}
			st.mu.Unlock()
			result(milk, "バケツで乳しぼり → 牛乳")
		case "trade":
			cmd("gamemode s")
			cmd("clear")
			// /summon はニート（取引なし）にもなるので、農民系を出す出来事で
			cmd("summon villager ~2 ~ ~ 0 0 minecraft:spawn_farmer")
			time.Sleep(1200 * time.Millisecond)
			v := find("villager_v2", 0)
			hold(0)
			touch(v)
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			n := len(st.trades)
			var first map[string]any
			if n > 0 {
				first = st.trades[0]
			}
			win := st.window
			st.mu.Unlock()
			result(n > 0, fmt.Sprintf("村人に触る → UpdateTrade（%d 件）", n))
			if first == nil {
				return
			}
			a := first["buyA"].(map[string]any)
			an := fmt.Sprint(a["Name"])
			ac := byte(toInt(first["buyCountA"]))
			netID := uint32(toInt(first["netId"]))
			cmd(fmt.Sprintf("give @s %s %d", strings.TrimPrefix(an, "minecraft:"), int(ac)*2))
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			slot, sid := byte(255), int32(0)
			for i := byte(0); i < 9; i++ {
				if st.itemName[st.slots[i].Stack.NetworkID] == an && slot == 255 {
					slot, sid = i, st.slots[i].StackNetworkID
				}
			}
			empty := byte(8)
			st.mu.Unlock()
			if slot == 255 {
				result(false, "材料が持ち物に来ない "+an)
				return
			}
			// 材料を取引の入れ物（UI の 4 番）へ置く
			place := &protocol.PlaceStackRequestAction{}
			place.Count = ac
			place.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: sid}
			place.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: 0}
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -10, Actions: []protocol.StackRequestAction{place}}}})
			time.Sleep(300 * time.Millisecond)
			// 取引（CraftRecipe の番号 = netId）・材料を使う・できた物を持ち物へ
			consume := &protocol.ConsumeStackRequestAction{}
			consume.Count = ac
			consume.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: -10}
			s := first["sell"].(map[string]any)
			take := &protocol.TakeStackRequestAction{}
			take.Count = byte(toInt(s["Count"]))
			take.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: -12}
			take.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: empty, StackNetworkID: 0}
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -12, Actions: []protocol.StackRequestAction{
				&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: netID, NumberOfCrafts: 1}, consume, take,
			}}}})
			time.Sleep(800 * time.Millisecond)
			st.mu.Lock()
			uses := st.trades[0]["uses"]
			got := st.hotbar[empty]
			ok, ng := st.respOK, st.respNG
			st.mu.Unlock()
			result(ng == 0 && ok >= 2, fmt.Sprintf("取引の要求（成功 %d・失敗 %d）", ok, ng))
			result(fmt.Sprint(uses) == "1", fmt.Sprintf("2 度目の UpdateTrade で使った回数 %v", uses))
			result(int(got) == toInt(s["Count"]), fmt.Sprintf("できた物（%v）がホットバー %d に %d 個", s["Name"], empty, got))
			_ = conn.WritePacket(&packet.ContainerClose{WindowID: win, ContainerType: 15})
		case "ride":
			cmd("gamemode s")
			cmd("clear")
			cmd("give @s saddle")
			cmd("give @s carrot_on_a_stick")
			cmd("summon pig ~2 ~ ~")
			time.Sleep(1200 * time.Millisecond)
			pig := find("pig", 0)
			hold(0)
			touch(pig) // 鞍
			hold(1)
			touch(pig) // 乗る
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			linked := len(st.links) > 0 && st.links[len(st.links)-1].Type == 1
			before := st.pos[pig]
			st.mu.Unlock()
			result(linked, "鞍を付けたブタに乗る → SetActorLink")
			for i := 0; i < 30; i++ {
				input(mgl32.Vec2{0, 1})
				time.Sleep(50 * time.Millisecond)
			}
			st.mu.Lock()
			after := st.pos[pig]
			st.mu.Unlock()
			result(after.Sub(before).Len() > 1, fmt.Sprintf("棒を持って進む: ブタが %.1f ブロック動いた", after.Sub(before).Len()))
			input(mgl32.Vec2{}, packet.InputFlagStartSneaking, packet.InputFlagSneaking)
			time.Sleep(300 * time.Millisecond)
			input(mgl32.Vec2{})
			st.mu.Lock()
			off := len(st.links) > 0 && st.links[len(st.links)-1].Type == 0
			st.mu.Unlock()
			result(off, "しゃがむ → 降りる（SetActorLink type 0）")
			// 降りた所から元の位置へ戻る（本物の人は歩いて戻る。チート対策で、送る位置を飛ばさずにテレポートで戻す）
			cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", feet[0], feet[1], feet[2]))
			time.Sleep(300 * time.Millisecond)
			input(mgl32.Vec2{})
			// ボート: 足元の先に水を作って置く
			bx, by, bz := int32(feet[0])+3, int32(feet[1])-1, int32(feet[2])
			if feet[0] < 0 {
				bx--
			}
			if feet[2] < 0 {
				bz--
			}
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d water", bx, by-1, bz-3, bx+12, by, bz+3))
			cmd("give @s oak_boat")
			time.Sleep(300 * time.Millisecond)
			hold(0)
			clickBlock(protocol.BlockPos{bx + 1, by, bz}, "minecraft:oak_boat")
			time.Sleep(800 * time.Millisecond)
			boat := find("boat", 0)
			result(boat != 0, "水にボートを置く → AddActor")
			if boat != 0 {
				n := len(st.links)
				touch(boat)
				time.Sleep(300 * time.Millisecond)
				st.mu.Lock()
				ok := len(st.links) > n && st.links[len(st.links)-1].Type == 1
				b0 := st.pos[boat]
				st.mu.Unlock()
				result(ok, "ボートに乗る → SetActorLink")
				for i := 0; i < 30; i++ {
					input(mgl32.Vec2{0, 1})
					time.Sleep(50 * time.Millisecond)
				}
				st.mu.Lock()
				b1 := st.pos[boat]
				st.mu.Unlock()
				result(b1.Sub(b0).Len() > 1, fmt.Sprintf("ボートが進む %.1f ブロック（%v → %v）", b1.Sub(b0).Len(), b0, b1))
				_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionLeaveVehicle, TargetEntityRuntimeID: boat})
				time.Sleep(300 * time.Millisecond)
				st.mu.Lock()
				ok = st.links[len(st.links)-1].Type == 0
				st.mu.Unlock()
				result(ok, "Interact の降りる → SetActorLink type 0")
				cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", feet[0], feet[1], feet[2]))
				time.Sleep(300 * time.Millisecond)
				input(mgl32.Vec2{})
			}
			// トロッコ: レールを敷いて置く
			rx, ry, rz := int32(feet[0])-2, int32(feet[1]), int32(feet[2])
			if feet[0] < 0 {
				rx--
			}
			if feet[2] < 0 {
				rz--
			}
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", rx, ry-1, rz-1, rx, ry-1, rz+20))
			cmd(fmt.Sprintf("fill %d %d %d %d %d %d rail", rx, ry, rz-1, rx, ry, rz+20))
			cmd("give @s minecart")
			time.Sleep(300 * time.Millisecond)
			hold(0)
			clickBlock(protocol.BlockPos{rx, ry, rz}, "minecraft:minecart")
			time.Sleep(800 * time.Millisecond)
			cart := find("minecart", 0)
			result(cart != 0, "レールにトロッコを置く → AddActor")
			if cart != 0 {
				n := len(st.links)
				input(mgl32.Vec2{}) // ボートから降りた場所から元の位置へ
				time.Sleep(100 * time.Millisecond)
				touch(cart)
				time.Sleep(300 * time.Millisecond)
				st.mu.Lock()
				ok := len(st.links) > n && st.links[len(st.links)-1].Type == 1
				c0 := st.pos[cart]
				st.mu.Unlock()
				result(ok, "トロッコに乗る → SetActorLink")
				for i := 0; i < 30; i++ {
					input(mgl32.Vec2{0, 1})
					time.Sleep(50 * time.Millisecond)
				}
				st.mu.Lock()
				c1 := st.pos[cart]
				st.mu.Unlock()
				result(c1.Sub(c0).Len() > 1, fmt.Sprintf("トロッコがレールを進む %.1f ブロック（%v → %v）", c1.Sub(c0).Len(), c0, c1))
				input(mgl32.Vec2{}, packet.InputFlagStartSneaking, packet.InputFlagSneaking)
				time.Sleep(300 * time.Millisecond)
			}
		}
	}()
}

// NBT の数（Byte は uint8 で来る）
func toInt(v any) int {
	switch x := v.(type) {
	case uint8:
		return int(x)
	case int8:
		return int(x)
	case int16:
		return int(x)
	case int32:
		return int(x)
	case int64:
		return int(x)
	}
	return 0
}
