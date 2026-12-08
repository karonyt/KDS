package main

// 村人の暮らし・スライム・エンダーマン・襲撃の続きの試験（KARO の mobs/vlife.rs・slime.rs・nether_spawn.rs の end_spawn・raid.rs）。
// サーバーは KARO_VLIFE_FAST=1（畑の間隔・子供の育ちを短く）で起こす。
//   vlife    : 囲いの中にベッド 4・鐘・堆肥箱・育ちきった小麦 10。農民が小麦を取って植え直す → 夜に村人がベッドで眠る（FlagsTwo の 76）→ 朝に起きる
//              → パンを 3 つずつ落として 2 人に拾わせる → 恋（ハート）→ 子供の村人 → 殴ると値段が上がる（噂）→ 逃げる村人 3 体でアイアンゴーレム。
//   slime    : 大きいスライム（Variant 4・幅 2.08）→ 倒すと中 2〜4 → 倒すと小。マグマキューブの小。カエルは中を食べず小を食べる。
//              エンダーマンが草を持ち上げる（CarryBlockRuntimeID）。エンドへ行くとエンダーマンが湧く。
//   raidsave : 村で不吉な予感 → 襲撃が始まる → 隊長の頭に不吉な旗。ここでサーバーを止める（呼ぶ側）。
//   raidback : 起こし直したサーバーに入る → 襲撃のボスバーが戻る・襲撃者がいる。

import (
	"bytes"
	"fmt"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type vlState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	lo       map[uint64]int64
	hi       map[uint64]int64
	hiSeen   map[uint64]int64
	loSeen   map[uint64]int64
	variant  map[uint64]int32
	width    map[uint64]float32
	carry    map[uint64]int32
	removed  map[uint64]bool
	items    []uint64
	itemName map[uint64]string
	taken    map[uint64]uint64
	outs     map[string][]string
	trades   []map[string]any
	tradeN   int
	window   byte
	slots    map[byte]protocol.ItemInstance
	names    map[int32]string
	helmet   map[uint64]string
	helmetNB map[uint64]map[string]any
	boss     []string
}

func vlifeTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &vlState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, lo: map[uint64]int64{}, hi: map[uint64]int64{}, hiSeen: map[uint64]int64{}, loSeen: map[uint64]int64{},
		variant: map[uint64]int32{}, width: map[uint64]float32{}, carry: map[uint64]int32{}, removed: map[uint64]bool{}, itemName: map[uint64]string{}, taken: map[uint64]uint64{},
		outs: map[string][]string{}, slots: map[byte]protocol.ItemInstance{}, names: map[int32]string{}, helmet: map[uint64]string{}, helmetNB: map[uint64]map[string]any{}}
	for _, it := range gd.Items {
		st.names[int32(it.RuntimeID)] = it.Name
	}
	me := gd.EntityRuntimeID
	meta := func(rid uint64, m protocol.EntityMetadata) {
		if f, ok := m[protocol.EntityDataKeyFlags].(int64); ok {
			st.lo[rid] = f
			st.loSeen[rid] |= f
		}
		if f, ok := m[protocol.EntityDataKeyFlagsTwo].(int64); ok {
			st.hi[rid] = f
			st.hiSeen[rid] |= f
		}
		if v, ok := m[protocol.EntityDataKeyVariant].(int32); ok {
			st.variant[rid] = v
		}
		if v, ok := m[protocol.EntityDataKeyWidth].(float32); ok {
			st.width[rid] = v
		}
		if v, ok := m[protocol.EntityDataKeyCarryBlockRuntimeID].(int32); ok {
			st.carry[rid] = v
		} else if _, had := st.carry[rid]; had {
			delete(st.carry, rid)
		}
	}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
			st.pos[p.EntityRuntimeID] = p.Position
			meta(p.EntityRuntimeID, p.EntityMetadata)
			fmt.Printf("[%s] 出た %s rid=%d 位置 %.1f,%.1f,%.1f Variant=%d 幅=%.2f\n", name, p.EntityType, p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2], st.variant[p.EntityRuntimeID], st.width[p.EntityRuntimeID])
		case *packet.AddItemActor:
			st.items = append(st.items, p.EntityRuntimeID)
			st.itemName[p.EntityRuntimeID] = st.names[p.Item.Stack.NetworkID]
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.TakeItemActor:
			st.taken[p.ItemEntityRuntimeID] = p.TakerEntityRuntimeID
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.SetActorData:
			before := st.hi[p.EntityRuntimeID]
			_, hadCarry := st.carry[p.EntityRuntimeID]
			meta(p.EntityRuntimeID, p.EntityMetadata)
			if st.hi[p.EntityRuntimeID] != before {
				fmt.Printf("[%s] %s rid=%d FlagsTwo %#x\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, st.hi[p.EntityRuntimeID])
			}
			if c, ok := st.carry[p.EntityRuntimeID]; ok && !hadCarry {
				fmt.Printf("[%s] %s rid=%d がブロックを持った %d\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, c)
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				s := m.Message
				if len(m.Parameters) > 0 {
					s += " " + strings.Join(m.Parameters, ",")
				}
				st.outs[p.CommandOrigin.RequestID] = append(st.outs[p.CommandOrigin.RequestID], fmt.Sprint(m.Success)+" "+s)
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
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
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
		case *packet.MobArmourEquipment:
			st.helmet[p.EntityRuntimeID] = st.names[p.Helmet.Stack.NetworkID]
			st.helmetNB[p.EntityRuntimeID] = p.Helmet.Stack.NBTData
		case *packet.BossEvent:
			st.boss = append(st.boss, fmt.Sprintf("%d:%s", p.EventType, p.BossBarTitle))
		case *packet.UpdateTrade:
			var m map[string]any
			if err := nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m); err != nil {
				return
			}
			st.window = p.WindowID
			st.tradeN++
			st.trades = nil
			rs, _ := m["Recipes"].([]any)
			for _, r := range rs {
				if x, ok := r.(map[string]any); ok {
					st.trades = append(st.trades, x)
				}
			}
		}
	})
	p := gd.PlayerPosition
	feet := mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
	bx, by, bz := int32(feet[0]), int32(feet[1]), int32(feet[2])
	if feet[0] < 0 {
		bx--
	}
	if feet[2] < 0 {
		bz--
	}
	tick := uint64(50000)
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	req := 0
	ask := func(line string) string {
		req++
		id := "v" + strconv.Itoa(req)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: id}, Version: "latest"})
		for i := 0; i < 30; i++ {
			time.Sleep(50 * time.Millisecond)
			st.mu.Lock()
			o := st.outs[id]
			st.mu.Unlock()
			if len(o) > 0 {
				return strings.Join(o, ";")
			}
		}
		return ""
	}
	cmd := func(line string) {
		r := ask(line)
		fmt.Printf("[%s] > %s → %s\n", name, line, r)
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
				input()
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
	// 鍵を持っているとき用
	all := func(ty string) []uint64 {
		var out []uint64
		for _, rid := range st.order {
			if st.ents[rid] == "minecraft:"+ty && !st.removed[rid] {
				out = append(out, rid)
			}
		}
		return out
	}
	allL := func(ty string) []uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		return all(ty)
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	slotOf := func(item string) byte {
		st.mu.Lock()
		defer st.mu.Unlock()
		for i := byte(0); i < 9; i++ {
			if st.names[st.slots[i].Stack.NetworkID] == item && st.slots[i].Stack.Count > 0 {
				return i
			}
		}
		return 255
	}
	reqID := int32(-3000)
	drop := func(slot byte, n byte) {
		st.mu.Lock()
		sid := st.slots[slot].StackNetworkID
		st.mu.Unlock()
		reqID -= 2
		d := &protocol.DropStackRequestAction{}
		d.Count = n
		d.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: sid}
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{d}}}})
		time.Sleep(300 * time.Millisecond)
	}
	touch := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: p,
		}})
		time.Sleep(300 * time.Millisecond)
	}
	attack := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, Position: p,
		}})
		time.Sleep(200 * time.Millisecond)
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
	at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		// 成功の返事も受け取る（testforblock で使う）
		cmd("gamerule sendcommandfeedback true")
		switch mode {
		case "vlife":
			cmd("gamemode c")
			cmd("gamerule mobgriefing true")
			cmd("clear")
			cmd("gamerule dodaylightcycle false")
			cmd("gamerule domobspawning false")
			cmd("time set 3000")
			cmd("fill " + at(-11, -1, -11) + " " + at(11, 4, 11) + " glass")
			cmd("fill " + at(-10, 0, -10) + " " + at(10, 4, 10) + " air")
			cmd("fill " + at(-10, -1, -10) + " " + at(10, -1, 10) + " grass_block")
			// ベッド 4 つ（足 z-8・頭 z-7）・鐘・堆肥箱・畑（耕地と育ちきった小麦 10・水）
			for i := int32(0); i < 4; i++ {
				cmd("setblock " + at(-8+2*i, 0, -8) + ` bed ["direction"=0,"head_piece_bit"=false]`)
				cmd("setblock " + at(-8+2*i, 0, -7) + ` bed ["direction"=0,"head_piece_bit"=true]`)
			}
			cmd("setblock " + at(0, 0, 8) + " bell")
			cmd("setblock " + at(6, 0, 0) + " composter")
			cmd("fill " + at(7, -1, -2) + " " + at(8, -1, 2) + " farmland")
			cmd("setblock " + at(9, -1, 0) + " water")
			cmd("fill " + at(7, 0, -2) + " " + at(8, 0, 2) + ` wheat ["growth"=7]`)
			// 農民
			cmd("summon villager " + at(4, 0, 0) + " 0 0 minecraft:become_farmer F")
			ok := waitFor(3, func() bool { return len(all("villager_v2")) > 0 })
			result(ok, "農民の村人")
			// 小麦を取って植え直す
			replanted := 0
			ok = false
			for i := 0; i < 40 && !ok; i++ {
				time.Sleep(1 * time.Second)
				input()
				replanted = 0
				for x := int32(7); x <= 8; x++ {
					for z := int32(-2); z <= 2; z++ {
						if strings.HasPrefix(ask("testforblock "+at(x, 0, z)+` wheat ["growth"=0]`), "true") {
							replanted++
						}
					}
				}
				ok = replanted >= 2
			}
			result(ok, fmt.Sprintf("農民が育ちきった小麦を取って植え直す（%d / 10 か所が growth 0）", replanted))
			// 夜: 眠る
			cmd(fmt.Sprintf("summon villager %s 0 0 minecraft:become_unskilled A", at(-2, 0, 0)))
			cmd(fmt.Sprintf("summon villager %s 0 0 minecraft:become_unskilled B", at(-3, 0, 1)))
			waitFor(3, func() bool { return len(all("villager_v2")) >= 3 })
			cmd("time set 15000")
			sleeping := func() int {
				n := 0
				for _, v := range all("villager_v2") {
					if st.hi[v]&(1<<12) != 0 {
						n++
					}
				}
				return n
			}
			ok = waitFor(40, func() bool { return sleeping() >= 3 })
			st.mu.Lock()
			ns := sleeping()
			st.mu.Unlock()
			result(ok, fmt.Sprintf("夜に村人がベッドへ歩いて眠る（FlagsTwo の 76、%d 体）", ns))
			cmd("time set 5000")
			ok = waitFor(5, func() bool { return sleeping() == 0 })
			result(ok, "朝に起きる")
			// パンを 3 つずつ落として A・B に拾わせる
			st.mu.Lock()
			nv := len(all("villager_v2"))
			st.mu.Unlock()
			for _, who := range []string{"A", "B"} {
				cmd("give @s bread 3")
				time.Sleep(500 * time.Millisecond)
				s := slotOf("minecraft:bread")
				if s == 255 {
					result(false, "パンが無い")
					break
				}
				hold(s)
				st.mu.Lock()
				n0 := len(st.items)
				st.mu.Unlock()
				drop(s, 3)
				cmd("gamemode spectator")
				var item uint64
				waitFor(3, func() bool {
					if len(st.items) > n0 {
						item = st.items[len(st.items)-1]
						return true
					}
					return false
				})
				time.Sleep(1200 * time.Millisecond)
				st.mu.Lock()
				ip := st.pos[item]
				st.mu.Unlock()
				cmd(fmt.Sprintf("tp @e[name=%s] %.1f %d %.1f", who, ip[0], by, ip[2]))
				ok = waitFor(6, func() bool { _, t := st.taken[item]; return t || st.removed[item] })
				st.mu.Lock()
				taker := st.taken[item]
				st.mu.Unlock()
				result(ok && taker != me, fmt.Sprintf("%s が落ちたパン 3 つを拾う（拾ったのは %s %d）", who, st.ents[taker], taker))
				cmd("gamemode c")
			}
			// 恋 → 子供（パンを拾ってすぐに産まれることもあるので、数はパンを落とす前の nv）
			ok = waitFor(30, func() bool {
				if len(all("villager_v2")) > nv {
					return true
				}
				for _, v := range all("villager_v2") {
					if st.loSeen[v]&(1<<7) != 0 {
						return true
					}
				}
				return false
			})
			result(ok, "食べ物の足りた 2 人が恋をする（ハートか子供）")
			var baby uint64
			ok = waitFor(30, func() bool {
				vs := all("villager_v2")
				if len(vs) > nv {
					baby = vs[len(vs)-1]
					return st.lo[baby]&(1<<11) != 0
				}
				return false
			})
			result(ok, fmt.Sprintf("子供の村人が産まれる（rid %d・子供のフラグ）", baby))
			// 噂: 殴ると値段が上がる
			cmd("tp @e[name=F] " + fmt.Sprintf("%.1f %.1f %.1f", feet[0]+1, feet[1], feet[2]))
			time.Sleep(300 * time.Millisecond)
			f := uint64(0)
			st.mu.Lock()
			for _, v := range all("villager_v2") {
				if st.variant[v] == 1 {
					f = v
				}
			}
			n0 := st.tradeN
			st.mu.Unlock()
			touch(f)
			waitFor(2, func() bool { return st.tradeN > n0 })
			p0 := price()
			closeTrade()
			attack(f)
			time.Sleep(700 * time.Millisecond)
			cmd("tp @e[name=F] " + fmt.Sprintf("%.1f %.1f %.1f", feet[0]+1, feet[1], feet[2]))
			attack(f)
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			n1 := st.tradeN
			st.mu.Unlock()
			touch(f)
			waitFor(2, func() bool { return st.tradeN > n1 })
			p1 := price()
			closeTrade()
			result(p0 > 0 && p1 > p0, fmt.Sprintf("農民を 2 回殴る → 噂で値段が上がる（%d → %d）", p0, p1))
			// 司書のエンチャントの本（1 段目の 1/3 くらいなので 6 人に聞く）
			books := 0
			for i := 0; i < 6 && books == 0; i++ {
				cmd(fmt.Sprintf("summon villager %.1f %.1f %.1f 0 0 minecraft:become_librarian L%d", feet[0]+1, feet[1], feet[2]+float32(i%2), i))
				var lib uint64
				waitFor(3, func() bool {
					for _, v := range all("villager_v2") {
						if st.variant[v] == 5 && v > lib {
							lib = v
						}
					}
					return lib != 0
				})
				st.mu.Lock()
				n0 := st.tradeN
				st.mu.Unlock()
				touch(lib)
				waitFor(2, func() bool { return st.tradeN > n0 })
				st.mu.Lock()
				for _, t := range st.trades {
					sell, _ := t["sell"].(map[string]any)
					if sell["Name"] == "minecraft:enchanted_book" {
						tag, _ := sell["tag"].(map[string]any)
						if e, ok := tag["ench"].([]any); ok && len(e) > 0 {
							books++
							fmt.Printf("[%s] エンチャントの本 %v 値段 %v\n", name, e, t["buyCountA"])
						}
					}
				}
				st.mu.Unlock()
				closeTrade()
				cmd(fmt.Sprintf("kill @e[name=L%d]", i))
			}
			result(books > 0, "司書がエンチャントの本を売る（ench つき）")
			// 逃げる村人 3 体 → アイアンゴーレム
			cmd("tp @e[type=villager] " + fmt.Sprintf("%.1f %.1f %.1f", feet[0]+1.5, feet[1], feet[2]))
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			vs := all("villager_v2")
			st.mu.Unlock()
			for _, v := range vs {
				attack(v)
			}
			ok = waitFor(5, func() bool { return len(all("iron_golem")) > 0 })
			result(ok, fmt.Sprintf("逃げる村人 %d 体 → アイアンゴーレムが出る", len(vs)))
		case "slime":
			cmd("gamemode c")
			cmd("gamerule mobgriefing true")
			cmd("gamerule domobspawning false")
			cmd("gamerule dodaylightcycle false")
			cmd("time set 14000")
			cmd("fill " + at(-8, -1, -8) + " " + at(8, -1, 8) + " grass_block")
			cmd("fill " + at(-8, 0, -8) + " " + at(8, 5, 8) + " air")
			cmd("summon slime " + at(3, 0, 0) + " 0 0 spawn_large")
			ok := waitFor(3, func() bool { return len(all("slime")) == 1 })
			var big uint64
			if ok {
				big = allL("slime")[0]
			}
			st.mu.Lock()
			v, w := st.variant[big], st.width[big]
			st.mu.Unlock()
			result(ok && v == 4 && w > 2.0, fmt.Sprintf("大きいスライム（Variant %d・幅 %.2f）", v, w))
			cmd("kill @e[type=slime]")
			ok = waitFor(4, func() bool {
				n := 0
				for _, s := range all("slime") {
					if st.variant[s] == 2 {
						n++
					}
				}
				return n >= 2
			})
			result(ok, fmt.Sprintf("倒すと中のスライムに分かれる（%d 体）", len(allL("slime"))))
			cmd("kill @e[type=slime]")
			ok = waitFor(4, func() bool {
				n := 0
				for _, s := range all("slime") {
					if st.variant[s] == 1 {
						n++
					}
				}
				return n >= 4
			})
			result(ok, fmt.Sprintf("中を倒すと小のスライムに（%d 体）", len(allL("slime"))))
			cmd("kill @e[type=slime]")
			time.Sleep(1500 * time.Millisecond)
			ok = waitFor(3, func() bool { return len(all("slime")) == 0 })
			result(ok, "小は分かれない")
			cmd("summon magma_cube " + at(-3, 0, 0) + " 0 0 spawn_small")
			ok = waitFor(3, func() bool {
				m := all("magma_cube")
				return len(m) == 1 && st.variant[m[0]] == 1
			})
			result(ok, "小さいマグマキューブ（Variant 1）")
			cmd("kill @e[type=magma_cube]")
			// カエル: 中は食べず、小を食べる
			cmd("summon frog " + at(0, 0, 4))
			cmd("summon slime " + at(1, 0, 5) + " 0 0 spawn_medium")
			waitFor(3, func() bool { return len(all("slime")) == 1 })
			time.Sleep(8 * time.Second)
			med := allL("slime")
			result(len(med) == 1, "カエルは中のスライムを食べない")
			cmd("kill @e[type=slime]")
			time.Sleep(1500 * time.Millisecond)
			cmd("kill @e[type=slime]")
			time.Sleep(1500 * time.Millisecond)
			cmd("summon slime " + at(1, 0, 5) + " 0 0 spawn_small")
			var small uint64
			waitFor(3, func() bool {
				s := all("slime")
				if len(s) > 0 {
					small = s[len(s)-1]
				}
				return small != 0
			})
			ok = waitFor(20, func() bool { return st.removed[small] })
			result(ok, "カエルが小のスライムを食べる")
			// エンダーマンが草を持つ
			cmd("kill @e[type=frog]")
			// 足の高さに土の柱を並べる（持つのは足の高さから上の 3 段。Java の EndermanTakeBlockGoal と同じ）
			cmd("fill " + at(-8, -2, -8) + " " + at(8, -2, 8) + " stone")
			for x := int32(-8); x <= 8; x += 2 {
				for z := int32(-8); z <= 8; z += 2 {
					cmd("setblock " + at(x, 0, z) + " dirt")
				}
			}
			cmd("gamemode spectator")
			cmd("summon enderman " + at(-3, 0, -3))
			var en uint64
			waitFor(3, func() bool {
				e := all("enderman")
				if len(e) > 0 {
					en = e[0]
				}
				return en != 0
			})
			ok = waitFor(30, func() bool { _, c := st.carry[en]; return c })
			result(ok, "エンダーマンがブロックを持ち上げる（CarryBlockRuntimeID）")
			cmd("kill @e[type=enderman]")
			cmd("gamemode c")
			// エンドでエンダーマンが湧く
			cmd("gamerule domobspawning true")
			cmd("execute in the_end run tp @s 60 70 0")
			p = mgl32.Vec3{60.5, 71.62, 0.5}
			input()
			st.mu.Lock()
			ne := len(all("enderman"))
			st.mu.Unlock()
			ok = waitFor(40, func() bool { return len(all("enderman")) > ne })
			result(ok, fmt.Sprintf("エンドでエンダーマンが自然に湧く（見えている %d 体）", len(allL("enderman"))))
		case "vperf":
			// 重さを見る: 村人 50・ベッド 30・仕事場 20 を置いて、時刻を進めたまま待つ（サーバーは KARO_MOB_STATS=1）
			cmd("gamemode c")
			cmd("gamerule mobgriefing true")
			cmd("gamerule domobspawning false")
			cmd("gamerule dodaylightcycle true")
			cmd("fill " + at(-20, -1, -20) + " " + at(20, -1, 20) + " grass_block")
			cmd("fill " + at(-20, 0, -20) + " " + at(20, 4, 20) + " air")
			for i := int32(0); i < 30; i++ {
				x, z := -18+(i%10)*4, -18+(i/10)*3
				cmd("setblock " + at(x, 0, z) + ` bed ["direction"=0,"head_piece_bit"=false]`)
				cmd("setblock " + at(x, 0, z+1) + ` bed ["direction"=0,"head_piece_bit"=true]`)
			}
			jobs := []string{"composter", "lectern", "barrel", "smoker", "blast_furnace", "cartography_table", "brewing_stand", "fletching_table", "loom", "grindstone"}
			for i := int32(0); i < 20; i++ {
				cmd("setblock " + at(-18+(i%10)*4, 0, 6+(i/10)*4) + " " + jobs[i%10])
			}
			cmd("fill " + at(-18, -1, 14) + " " + at(-10, -1, 18) + " farmland")
			cmd("fill " + at(-18, 0, 14) + " " + at(-10, 0, 18) + ` wheat ["growth"=7]`)
			cmd("setblock " + at(0, 0, 0) + " bell")
			for i := int32(0); i < 50; i++ {
				cmd(fmt.Sprintf("summon villager %s", at(-15+(i%10)*3, 0, -8+(i/10)*3)))
			}
			cmd("time set 0")
			fmt.Printf("[%s] 村人 %d 体\n", name, len(allL("villager_v2")))
		case "raidsave":
			cmd("gamemode s")
			cmd("gamerule dodaylightcycle false")
			cmd("time set 3000")
			cmd("difficulty normal")
			cmd("fill " + at(-12, -1, -12) + " " + at(14, -1, 12) + " stone")
			cmd("fill " + at(-12, 0, -12) + " " + at(14, 4, 12) + " air")
			cmd("setblock " + at(4, 0, 0) + " bed")
			cmd("setblock " + at(6, 0, 0) + " composter")
			cmd("summon villager " + at(2, 0, 2) + " 0 0 minecraft:become_unskilled")
			time.Sleep(1500 * time.Millisecond)
			cmd("effect @s bad_omen 600 1")
			ok := waitFor(60, func() bool { return len(all("pillager"))+len(all("vindicator")) > 0 })
			result(ok, "襲撃が始まって襲撃者が出る")
			ok = waitFor(5, func() bool {
				for rid, h := range st.helmet {
					if h == "minecraft:banner" && (st.ents[rid] == "minecraft:pillager" || st.ents[rid] == "minecraft:vindicator") {
						return toInt(st.helmetNB[rid]["Type"]) == 1
					}
				}
				return false
			})
			result(ok, "隊長の頭に不吉な旗（banner の Type 1）")
			st.mu.Lock()
			bs := strings.Join(st.boss, " ")
			st.mu.Unlock()
			result(strings.Contains(bs, "Raid"), "襲撃のボスバー")
			// 保存は止めるとき（SIGTERM）に書く。呼ぶ側が止める
		case "raidback":
			ok := waitFor(30, func() bool {
				for _, b := range st.boss {
					if strings.HasPrefix(b, "0:Raid") {
						return true
					}
				}
				return false
			})
			result(ok, "起こし直したあとも襲撃のボスバーが出る")
			ok = waitFor(10, func() bool { return len(all("pillager"))+len(all("vindicator"))+len(all("evocation_illager"))+len(all("witch"))+len(all("ravager")) > 0 })
			result(ok, "襲撃者が残っている")
			ok = waitFor(5, func() bool {
				for rid, h := range st.helmet {
					if h == "minecraft:banner" && !st.removed[rid] {
						return true
					}
				}
				return false
			})
			result(ok, "隊長の旗も残る")
		}
	}()
}
