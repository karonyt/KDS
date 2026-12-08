package main

// 壁や柵に掛かる物・飛び道具の試験（KARO の mobs/hanging.rs・eye.rs・arrows.rs）。
//   hang : 絵画（大きな壁に 4×4・1 ブロックの壁に 1×1・向き・位置・支えを壊すと落ちる・殴る・クリエイティブ・TNT・/kill）→
//          首ひもの結び目（リードでつないだ牛を柵に結ぶ・結び目を殴るとリードが落ちる）→ エンダーアイ（strongholds.json の方へ飛ぶ）→
//          ラマ（殴ると唾）→ シュルカー（弾が当たって浮遊）→ 最後に 4×4 の絵画と、牛を結んだ結び目を残す。
//   hang2: 残した絵画と結び目が読み直しで出て、牛が結び目につながっているか。
// reg.sh では、ワールドに strongholds.json（[[100000,30,0]]）を置いてから動かす。

import (
	"fmt"
	"math"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type hangState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	paint    map[uint64]*packet.AddPainting
	removed  map[uint64]bool
	holder   map[uint64]int64
	leashed  map[uint64]bool // 印 30（つながれている）
	items    []string
	levelEv  map[int32]int
	effects  map[int32]int
	slots    map[byte]protocol.ItemInstance
	itemName map[int32]string
}

var hang4x4 = map[string]bool{"Pointer": true, "Pigscene": true, "BurningSkull": true, "unpacked": true, "orb": true}
var hang1x1 = map[string]bool{"Kebab": true, "Aztec": true, "Alban": true, "Aztec2": true, "Bomb": true, "Plant": true, "Wasteland": true, "meditative": true}

func hangTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &hangState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, paint: map[uint64]*packet.AddPainting{}, removed: map[uint64]bool{},
		holder: map[uint64]int64{}, leashed: map[uint64]bool{}, levelEv: map[int32]int{}, effects: map[int32]int{}, slots: map[byte]protocol.ItemInstance{}, itemName: map[int32]string{}}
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
		case *packet.AddPainting:
			st.paint[p.EntityRuntimeID] = p
			st.ents[p.EntityRuntimeID] = "minecraft:painting"
			st.order = append(st.order, p.EntityRuntimeID)
			st.pos[p.EntityRuntimeID] = p.Position
			fmt.Printf("[%s] 絵画 rid=%d %s 向き %d 位置 %v\n", name, p.EntityRuntimeID, p.Title, p.Direction, p.Position)
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
			st.pos[p.EntityRuntimeID] = p.Position
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyLeashHolder].(int64); ok {
				st.holder[p.EntityRuntimeID] = v
			}
			if !strings.HasSuffix(p.EntityType, "item") {
				fmt.Printf("[%s] 出た %s rid=%d 位置 %v\n", name, p.EntityType, p.EntityRuntimeID, p.Position)
			}
		case *packet.SetActorData:
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.leashed[p.EntityRuntimeID] = v&(1<<30) != 0
			}
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyLeashHolder].(int64); ok {
				if st.holder[p.EntityRuntimeID] != v {
					fmt.Printf("[%s] つなぐ先 rid=%d → %d\n", name, p.EntityRuntimeID, v)
				}
				st.holder[p.EntityRuntimeID] = v
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.AddItemActor:
			st.items = append(st.items, st.itemName[p.Item.Stack.NetworkID])
			fmt.Printf("[%s] 落ちた物 %s ×%d\n", name, st.itemName[p.Item.Stack.NetworkID], p.Item.Stack.Count)
		case *packet.LevelEvent:
			st.levelEv[p.EventType]++
		case *packet.MobEffect:
			if p.EntityRuntimeID == gd.EntityRuntimeID && p.Operation == packet.MobEffectAdd {
				st.effects[p.EffectType]++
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
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	slotOf := func(item string) byte {
		st.mu.Lock()
		defer st.mu.Unlock()
		for i := byte(0); i < 9; i++ {
			if st.itemName[st.slots[i].Stack.NetworkID] == item && st.slots[i].Stack.Count > 0 {
				return i
			}
		}
		return 255
	}
	count := func(item string) int {
		st.mu.Lock()
		defer st.mu.Unlock()
		n := 0
		for i := byte(0); i < 9; i++ {
			if st.itemName[st.slots[i].Stack.NetworkID] == item {
				n += int(st.slots[i].Stack.Count)
			}
		}
		return n
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	onEntity := func(rid uint64, act int32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: act, Position: p, ClickedPosition: mgl32.Vec3{0, 0.5, 0},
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
	has := func(l []string, x string) bool {
		for _, v := range l {
			if v == x {
				return true
			}
		}
		return false
	}
	of := func(kind string) []uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		var v []uint64
		for _, rid := range st.order {
			if st.ents[rid] == kind && !st.removed[rid] {
				v = append(v, rid)
			}
		}
		return v
	}
	waitNew := func(kind string, before int, ms int) uint64 {
		for i := 0; i < ms/100; i++ {
			if s := of(kind); len(s) > before {
				return s[len(s)-1]
			}
			time.Sleep(100 * time.Millisecond)
		}
		return 0
	}
	fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]+0.01))), int32(math.Floor(float64(feet[2])))
	clickBlock := func(item string, b protocol.BlockPos, face int32) {
		hold(slotOf(item))
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: b, BlockFace: face, Position: p, ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5},
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(300 * time.Millisecond)
	}
	wall := func() {
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", fx-6, fy, fz-6, fx+8, fy+5, fz+6))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", fx-6, fy-1, fz-6, fx+8, fy-1, fz+6))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", fx-3, fy, fz+3, fx+3, fy+4, fz+3))
		time.Sleep(300 * time.Millisecond)
	}
	bigWall := protocol.BlockPos{fx, fy + 1, fz + 3}
	// 4×4 の絵（向き 2 = 北）の位置: x は fx-2〜fx+1 の真ん中、y は fy〜fy+3 の真ん中、z は壁の手前 1/32
	want4 := mgl32.Vec3{float32(fx), float32(fy) + 2, float32(fz) + 3 - 1.0/32}
	near := func(a, b mgl32.Vec3) bool { return a.Sub(b).Len() < 0.01 }
	placeBig := func() uint64 {
		before := len(of("minecraft:painting"))
		clickBlock("minecraft:painting", bigWall, 2)
		return waitNew("minecraft:painting", before, 2000)
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		if mode == "hang2" {
			time.Sleep(3000 * time.Millisecond)
			ps := of("minecraft:painting")
			result(len(ps) == 1, fmt.Sprintf("読み直した絵画が 1 枚出る（%d 枚）", len(ps)))
			if len(ps) > 0 {
				st.mu.Lock()
				ap := st.paint[ps[0]]
				st.mu.Unlock()
				result(hang4x4[ap.Title] && ap.Direction == 2 && near(ap.Position, want4), fmt.Sprintf("読み直し: 4×4・向き 2・同じ位置（%s %d %v）", ap.Title, ap.Direction, ap.Position))
			}
			ks := of("minecraft:leash_knot")
			cows := of("minecraft:cow")
			result(len(ks) == 1, fmt.Sprintf("読み直した結び目が出る（%d 個）", len(ks)))
			if len(ks) == 1 && len(cows) >= 1 {
				st.mu.Lock()
				h := st.holder[cows[0]]
				st.mu.Unlock()
				result(h == int64(ks[0]), fmt.Sprintf("読み直し: 牛が結び目につながっている（%d → %d）", h, ks[0]))
			}
			return
		}
		cmd("difficulty normal")
		cmd("gamerule domobspawning false")
		cmd("gamemode s")
		cmd("clear")
		cmd("kill @e[type=!player]")
		wall()
		cmd("give @s painting 8")
		cmd("give @s lead 3")
		cmd("give @s ender_eye 2")
		time.Sleep(500 * time.Millisecond)
		// 0. 拒否ブロック（試験のワールドは下に deny がある）の上では掛けられない（players::may_edit）
		before0 := len(of("minecraft:painting"))
		clickBlock("minecraft:painting", bigWall, 2)
		result(waitNew("minecraft:painting", before0, 800) == 0 && count("minecraft:painting") == 8, "拒否ブロックの上では掛けない・減らない（保護）")
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d allow", fx-6, fy-2, fz-6, fx+8, fy-2, fz+6))
		// 1. 大きな壁 → いちばん大きい 4×4
		rid := placeBig()
		result(rid != 0, "絵画を持って壁の横の面をクリック → AddPainting")
		if rid == 0 {
			return
		}
		st.mu.Lock()
		ap := st.paint[rid]
		st.mu.Unlock()
		result(hang4x4[ap.Title], "置ける大きさの中でいちばん大きい 4×4 を選ぶ: "+ap.Title)
		result(ap.Direction == 2, fmt.Sprintf("北の面 → Direction 2（%d）", ap.Direction))
		result(near(ap.Position, want4), fmt.Sprintf("位置が箱の真ん中・壁から 1/32（%v / %v）", ap.Position, want4))
		result(count("minecraft:painting") == 7, fmt.Sprintf("絵画が 1 つ減る（%d）", count("minecraft:painting")))
		// 上の面には掛けられない
		before := len(of("minecraft:painting"))
		clickBlock("minecraft:painting", protocol.BlockPos{fx + 6, fy - 1, fz}, 1)
		result(waitNew("minecraft:painting", before, 800) == 0 && count("minecraft:painting") == 7, "床（上の面）には掛けない・減らない")
		// 2. 1 ブロックの壁（西向き）→ 1×1
		cmd(fmt.Sprintf("setblock %d %d %d stone", fx+5, fy+1, fz))
		before = len(of("minecraft:painting"))
		clickBlock("minecraft:painting", protocol.BlockPos{fx + 5, fy + 1, fz}, 4)
		small := waitNew("minecraft:painting", before, 2000)
		result(small != 0, "1 ブロックの壁にも掛かる")
		if small != 0 {
			st.mu.Lock()
			sp := st.paint[small]
			st.mu.Unlock()
			want1 := mgl32.Vec3{float32(fx) + 5 - 1.0/32, float32(fy) + 1.5, float32(fz) + 0.5}
			result(hang1x1[sp.Title] && sp.Direction == 1 && near(sp.Position, want1), fmt.Sprintf("1×1・西の面 → Direction 1・位置（%s %d %v / %v）", sp.Title, sp.Direction, sp.Position, want1))
			// 3. 支えを壊す → 落ちる
			st.mu.Lock()
			n0 := len(st.items)
			st.mu.Unlock()
			cmd(fmt.Sprintf("setblock %d %d %d air", fx+5, fy+1, fz))
			gone := false
			for i := 0; i < 80 && !gone; i++ {
				time.Sleep(100 * time.Millisecond)
				st.mu.Lock()
				gone = st.removed[small]
				st.mu.Unlock()
			}
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			drops := append([]string{}, st.items[n0:]...)
			st.mu.Unlock()
			result(gone && has(drops, "minecraft:painting"), fmt.Sprintf("支えのブロックを壊す → 外れて絵画を落とす %v", drops))
		}
		// 4. 殴る（サバイバル）→ 壊れて落とす・音と破片
		st.mu.Lock()
		n1 := len(st.items)
		ev1041, ev2021 := st.levelEv[1041], st.levelEv[2021]
		st.mu.Unlock()
		hold(slotOf("minecraft:lead"))
		onEntity(rid, protocol.UseItemOnEntityActionAttack)
		time.Sleep(500 * time.Millisecond)
		st.mu.Lock()
		gone4 := st.removed[rid]
		drops4 := append([]string{}, st.items[n1:]...)
		e1, e2 := st.levelEv[1041]-ev1041, st.levelEv[2021]-ev2021
		st.mu.Unlock()
		result(gone4 && len(drops4) == 1 && drops4[0] == "minecraft:painting", fmt.Sprintf("殴る → 1 回で壊れて絵画を落とす %v", drops4))
		result(e1 >= 1 && e2 >= 1, fmt.Sprintf("壊れた音と破片（LevelEvent 1041 %d・2021 %d）", e1, e2))
		// 5. クリエイティブで殴る → 落とさない
		rid5 := placeBig()
		cmd("gamemode c")
		st.mu.Lock()
		n5 := len(st.items)
		st.mu.Unlock()
		onEntity(rid5, protocol.UseItemOnEntityActionAttack)
		time.Sleep(500 * time.Millisecond)
		st.mu.Lock()
		gone5 := st.removed[rid5]
		d5 := len(st.items) - n5
		st.mu.Unlock()
		result(rid5 != 0 && gone5 && d5 == 0, fmt.Sprintf("クリエイティブで殴る → 壊れて何も落とさない（落ちた %d）", d5))
		// 6. TNT → 壊れて落とす（クリエイティブのまま。爆発は人がいない）
		cmd("gamemode s")
		rid6 := placeBig()
		cmd("gamemode c")
		st.mu.Lock()
		n6 := len(st.items)
		st.mu.Unlock()
		// /summon tnt は karo では火が付かないので、TNT を置いて火打石で点ける
		cmd("gamerule tntexplodes true")
		cmd(fmt.Sprintf("setblock %d %d %d tnt", fx, fy, fz+1))
		cmd("give @s flint_and_steel")
		time.Sleep(300 * time.Millisecond)
		clickBlock("minecraft:flint_and_steel", protocol.BlockPos{fx, fy, fz + 1}, 1)
		gone6 := false
		for i := 0; i < 60 && !gone6; i++ {
			time.Sleep(100 * time.Millisecond)
			st.mu.Lock()
			gone6 = st.removed[rid6]
			st.mu.Unlock()
		}
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		drops6 := append([]string{}, st.items[n6:]...)
		st.mu.Unlock()
		result(rid6 != 0 && gone6 && has(drops6, "minecraft:painting"), fmt.Sprintf("TNT の爆発 → 壊れて絵画を落とす %v", drops6))
		// 7. /kill → 壊れて落とす
		cmd("gamemode s")
		wall()
		rid7 := placeBig()
		st.mu.Lock()
		n7 := len(st.items)
		st.mu.Unlock()
		cmd("kill @e[type=painting]")
		time.Sleep(600 * time.Millisecond)
		st.mu.Lock()
		gone7 := st.removed[rid7]
		drops7 := append([]string{}, st.items[n7:]...)
		st.mu.Unlock()
		result(rid7 != 0 && gone7 && has(drops7, "minecraft:painting"), fmt.Sprintf("/kill → 壊れて絵画を落とす %v", drops7))
		cmd("kill @e[type=item]")

		// 8. 首ひもの結び目
		cmd(fmt.Sprintf("setblock %d %d %d oak_fence", fx-2, fy, fz-2))
		cmd(fmt.Sprintf("summon cow %d %d %d", fx-2, fy, fz))
		cow := waitNew("minecraft:cow", 0, 2000)
		result(cow != 0, "牛を出す")
		hold(slotOf("minecraft:lead"))
		onEntity(cow, protocol.UseItemOnEntityActionInteract)
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		h0 := st.holder[cow]
		st.mu.Unlock()
		result(h0 == gd.EntityUniqueID, fmt.Sprintf("リードで牛をつなぐ（つなぐ先 %d）", h0))
		clickBlock("minecraft:lead", protocol.BlockPos{fx - 2, fy, fz - 2}, 1)
		knot := waitNew("minecraft:leash_knot", 0, 2000)
		result(knot != 0, "牛を連れて柵をクリック → 結び目（AddActor minecraft:leash_knot）")
		if knot != 0 {
			st.mu.Lock()
			kp := st.pos[knot]
			h1 := st.holder[cow]
			st.mu.Unlock()
			result(near(kp, mgl32.Vec3{float32(fx) - 1.5, float32(fy), float32(fz) - 1.5}), fmt.Sprintf("結び目は柵の真ん中・足元（%v）", kp))
			result(h1 == int64(knot), fmt.Sprintf("牛のつなぐ先が結び目になる（%d）", h1))
			// 結び目を殴る → 消えてリードを落とす
			st.mu.Lock()
			n8 := len(st.items)
			st.mu.Unlock()
			onEntity(knot, protocol.UseItemOnEntityActionAttack)
			time.Sleep(600 * time.Millisecond)
			st.mu.Lock()
			goneK := st.removed[knot]
			drops8 := append([]string{}, st.items[n8:]...)
			l2 := st.leashed[cow]
			st.mu.Unlock()
			result(goneK && has(drops8, "minecraft:lead") && !l2, fmt.Sprintf("結び目を殴る → 消えてリードを落とし、牛は外れる %v（つながれた印 %v）", drops8, l2))
		}
		cmd("kill @e[type=item]")

		// 9. エンダーアイ（strongholds.json は x=100000 の方）
		before = len(of("minecraft:eye_of_ender_signal"))
		hold(slotOf("minecraft:ender_eye"))
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:ender_eye")}, Count: 1}},
		}})
		eye := waitNew("minecraft:eye_of_ender_signal", before, 2000)
		result(eye != 0, "エンダーアイを使う → AddActor eye_of_ender_signal")
		if eye != 0 {
			st.mu.Lock()
			e0 := st.pos[eye]
			st.mu.Unlock()
			time.Sleep(2000 * time.Millisecond)
			st.mu.Lock()
			e1 := st.pos[eye]
			st.mu.Unlock()
			result(e1[0] > e0[0]+1 && e1[1] > e0[1], fmt.Sprintf("要塞の方（+x）へ上がりながら飛ぶ（%v → %v）", e0, e1))
			result(count("minecraft:ender_eye") == 1, fmt.Sprintf("エンダーアイが 1 つ減る（%d）", count("minecraft:ender_eye")))
			st.mu.Lock()
			n9, b9 := len(st.items), st.levelEv[2003]
			st.mu.Unlock()
			goneE := false
			for i := 0; i < 50 && !goneE; i++ {
				time.Sleep(100 * time.Millisecond)
				st.mu.Lock()
				goneE = st.removed[eye]
				st.mu.Unlock()
			}
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			d9 := append([]string{}, st.items[n9:]...)
			b := st.levelEv[2003] - b9
			st.mu.Unlock()
			result(goneE && (has(d9, "minecraft:ender_eye") || b > 0), fmt.Sprintf("4 秒ほどで止まり、落ちるか割れる（落ちた %v・割れた %d）", d9, b))
		}
		cmd("kill @e[type=item]")

		// 10. ラマ: 殴ると唾を吐き返す
		cmd(fmt.Sprintf("summon llama %d %d %d", fx+3, fy, fz-3))
		llama := waitNew("minecraft:llama", 0, 2000)
		before = len(of("minecraft:llama_spit"))
		if llama != 0 {
			onEntity(llama, protocol.UseItemOnEntityActionAttack)
		}
		spit := waitNew("minecraft:llama_spit", before, 5000)
		result(llama != 0 && spit != 0, "ラマを殴る → 唾（AddActor llama_spit）")
		cmd("kill @e[type=llama]")

		// 11. シュルカー: 弾が追ってきて当たると浮遊
		cmd(fmt.Sprintf("summon shulker %d %d %d", fx+4, fy, fz-4))
		sh := waitNew("minecraft:shulker", 0, 2000)
		var sp0 mgl32.Vec3
		if sh != 0 {
			st.mu.Lock()
			sp0 = st.pos[sh]
			st.mu.Unlock()
		}
		bullet := waitNew("minecraft:shulker_bullet", 0, 10000)
		result(sh != 0 && bullet != 0, "シュルカーが弾を撃つ（AddActor shulker_bullet）")
		lev := false
		for i := 0; i < 100 && !lev; i++ {
			time.Sleep(100 * time.Millisecond)
			st.mu.Lock()
			lev = st.effects[24] > 0
			st.mu.Unlock()
		}
		result(lev, "弾が当たると浮遊（MobEffect 24）")
		if sh != 0 {
			st.mu.Lock()
			sp1 := st.pos[sh]
			st.mu.Unlock()
			result(sp1.Sub(sp0).Len() < 0.01, fmt.Sprintf("シュルカーは歩かない（%v → %v）", sp0, sp1))
		}
		cmd("kill @e[type=shulker]")
		cmd("kill @e[type=shulker_bullet]")
		cmd("effect @s clear")

		// 12. 残す: 4×4 の絵画と、牛を結んだ結び目（hang2 で読み直す）
		cmd("gamemode s")
		wall()
		cmd(fmt.Sprintf("setblock %d %d %d oak_fence", fx-2, fy, fz-2))
		cmd("give @s painting")
		cmd("give @s lead")
		time.Sleep(300 * time.Millisecond)
		keep := placeBig()
		result(keep != 0, "残す絵画を掛ける")
		cows := of("minecraft:cow")
		cmd(fmt.Sprintf("tp @e[type=cow] %d %d %d", fx-2, fy, fz))
		time.Sleep(500 * time.Millisecond)
		if len(cows) > 0 {
			hold(slotOf("minecraft:lead"))
			onEntity(cows[0], protocol.UseItemOnEntityActionInteract)
			before = len(of("minecraft:leash_knot"))
			clickBlock("minecraft:lead", protocol.BlockPos{fx - 2, fy, fz - 2}, 1)
			k := waitNew("minecraft:leash_knot", before, 2000)
			st.mu.Lock()
			h := st.holder[cows[0]]
			st.mu.Unlock()
			result(k != 0 && h == int64(k), fmt.Sprintf("残す結び目に牛をつなぐ（%d → %d）", h, k))
		} else {
			result(false, "残す牛がいない")
		}
		time.Sleep(1000 * time.Millisecond)
		fmt.Printf("[%s] 試験おわり\n", name)
	}()
}
