package main

// 防具立ての試験（KARO の mobs/armor_stand.rs）。
//   armorstand : 置く（向き 45 度刻み）→ 歩かない → ヘルメットを着せる → 剣を持たせる → 手が空で頭を取る → しゃがんで姿勢 →
//                1 回殴る（揺れるだけ: HurtTime 9→0・ActorEvent は出ない）→ すぐ 2 回目で壊れる（防具立て＋着ていた物が落ちる・破片 2017 は data 1）→
//                クリエイティブは 1 回で壊れ何も落ちない → /kill は着ていた物だけ落ちる → 矢 1 本（サバイバルの人）は揺れるだけ・矢は消える →
//                溶岩の中でも壊れない → 爆発は着ていた物だけ落ちる →
//                最後にヘルメット・姿勢 3 の防具立てを残す（armorstand2 で読み直しを確かめる）。
//   （BDS 1.26.66 と同じ。BDS の撮り方は standcap.go）
//   armorstand2: 残した防具立てが、ヘルメットと姿勢 3 のまま出るか。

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

type standState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	yaw      map[uint64]float32
	pose     map[uint64]int32
	removed  map[uint64]bool
	helmet   map[uint64]string // MobArmourEquipment の頭
	chest    map[uint64]string
	hand     map[uint64]string // MobEquipment
	off      map[uint64]string // MobEquipment の左手（InventorySlot 1）
	sounds   []string          // LevelSoundEvent
	hurt     map[uint64]int    // ActorEvent 2（殴っても出てはいけない。火・溶岩では出る）
	shakes   map[uint64]int    // HurtTime（メタデータ 11）が 9 になった回数 = 揺れ
	hurtTime map[uint64]int32
	ev2017   []int32        // 破片の data
	died     map[uint64]int // ActorEvent 3（倒れる動き。出てはいけない）
	items    []string       // AddItemActor の物
	levelEv  map[int32]int
	slots    map[byte]protocol.ItemInstance
	itemName map[int32]string
}

func armorStandTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &standState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, yaw: map[uint64]float32{}, pose: map[uint64]int32{}, removed: map[uint64]bool{},
		helmet: map[uint64]string{}, chest: map[uint64]string{}, hand: map[uint64]string{}, off: map[uint64]string{}, hurt: map[uint64]int{}, shakes: map[uint64]int{}, hurtTime: map[uint64]int32{}, died: map[uint64]int{}, levelEv: map[int32]int{},
		slots: map[byte]protocol.ItemInstance{}, itemName: map[int32]string{}}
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
			st.yaw[p.EntityRuntimeID] = p.Yaw
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyPoseIndex].(int32); ok {
				st.pose[p.EntityRuntimeID] = v
			}
			if strings.HasSuffix(p.EntityType, "armor_stand") {
				fmt.Printf("[%s] 防具立てが出た rid=%d 位置=%v 向き=%.0f 姿勢=%v\n", name, p.EntityRuntimeID, p.Position, p.Yaw, p.EntityMetadata[protocol.EntityDataKeyPoseIndex])
			}
		case *packet.SetActorData:
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyHurt].(int32); ok {
				st.hurtTime[p.EntityRuntimeID] = v
				if v == 9 {
					st.shakes[p.EntityRuntimeID]++
				}
			}
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyPoseIndex].(int32); ok {
				st.pose[p.EntityRuntimeID] = v
				fmt.Printf("[%s] 姿勢 rid=%d → %d\n", name, p.EntityRuntimeID, v)
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.MobArmourEquipment:
			st.helmet[p.EntityRuntimeID] = st.itemName[p.Helmet.Stack.NetworkID]
			st.chest[p.EntityRuntimeID] = st.itemName[p.Chestplate.Stack.NetworkID]
			fmt.Printf("[%s] 防具 rid=%d 頭=%q 胴=%q\n", name, p.EntityRuntimeID, st.helmet[p.EntityRuntimeID], st.chest[p.EntityRuntimeID])
		case *packet.MobEquipment:
			if p.EntityRuntimeID != gd.EntityRuntimeID && p.InventorySlot == 1 {
				st.off[p.EntityRuntimeID] = st.itemName[p.NewItem.Stack.NetworkID]
			} else if p.EntityRuntimeID != gd.EntityRuntimeID {
				st.hand[p.EntityRuntimeID] = st.itemName[p.NewItem.Stack.NetworkID]
				fmt.Printf("[%s] 手 rid=%d %q\n", name, p.EntityRuntimeID, st.hand[p.EntityRuntimeID])
			}
		case *packet.ActorEvent:
			if p.EventType == packet.ActorEventHurt {
				st.hurt[p.EntityRuntimeID]++
			}
			if p.EventType == packet.ActorEventDeath {
				st.died[p.EntityRuntimeID]++
			}
		case *packet.LevelSoundEvent:
			st.sounds = append(st.sounds, p.SoundType)
		case *packet.AddItemActor:
			st.items = append(st.items, st.itemName[p.Item.Stack.NetworkID])
			fmt.Printf("[%s] 落ちた物 %s ×%d\n", name, st.itemName[p.Item.Stack.NetworkID], p.Item.Stack.Count)
		case *packet.LevelEvent:
			st.levelEv[p.EventType]++
			if p.EventType == 2017 {
				st.ev2017 = append(st.ev2017, p.EventData)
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
	input := func(flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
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
	emptySlot := func() byte {
		st.mu.Lock()
		defer st.mu.Unlock()
		for i := byte(0); i < 9; i++ {
			if st.slots[i].Stack.NetworkID == 0 || st.slots[i].Stack.Count == 0 {
				return i
			}
		}
		return 8
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	onEntity := func(rid uint64, act int32, clickY float32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: act, Position: p, ClickedPosition: mgl32.Vec3{0, clickY, 0},
		}})
	}
	touch := func(rid uint64, y float32) {
		onEntity(rid, protocol.UseItemOnEntityActionInteract, y)
		time.Sleep(300 * time.Millisecond)
	}
	hit := func(rid uint64) {
		onEntity(rid, protocol.UseItemOnEntityActionAttack, 1)
	}
	stands := func() []uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		var v []uint64
		for _, rid := range st.order {
			if strings.HasSuffix(st.ents[rid], "armor_stand") && !st.removed[rid] {
				v = append(v, rid)
			}
		}
		return v
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	bx, by, bz := int32(feet[0])+2, int32(feet[1]), int32(feet[2])
	if feet[0] < 0 {
		bx--
	}
	if feet[2] < 0 {
		bz--
	}
	place := func() uint64 {
		before := len(stands())
		hold(slotOf("minecraft:armor_stand"))
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bx, by - 1, bz}, BlockFace: 1, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:armor_stand")}, Count: 1}},
		}})
		for i := 0; i < 20 && len(stands()) == before; i++ {
			time.Sleep(100 * time.Millisecond)
		}
		s := stands()
		if len(s) == before {
			return 0
		}
		return s[len(s)-1]
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		if mode == "armorstand2" {
			time.Sleep(1500 * time.Millisecond)
			s := stands()
			result(len(s) >= 1, fmt.Sprintf("読み直した防具立てが出る（%d 体）", len(s)))
			if len(s) == 0 {
				return
			}
			rid := s[0]
			st.mu.Lock()
			h, pose, hand, off := st.helmet[rid], st.pose[rid], st.hand[rid], st.off[rid]
			st.mu.Unlock()
			result(off == "minecraft:shield", "読み直し: 左手に盾 "+off)
			result(h == "minecraft:diamond_helmet", "読み直し: 頭にダイヤのヘルメット "+h)
			result(hand == "minecraft:iron_sword", "読み直し: 手に鉄の剣 "+hand)
			result(pose == 3, fmt.Sprintf("読み直し: 姿勢 3（%d）", pose))
			return
		}
		cmd("gamemode s")
		cmd("clear")
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", bx-1, by-1, bz-1, bx+1, by-1, bz+1))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx-1, by, bz-1, bx+1, by+2, bz+1))
		cmd("give @s armor_stand 3")
		cmd("give @s diamond_helmet")
		cmd("give @s iron_sword")
		cmd("give @s diamond_chestplate")
		time.Sleep(500 * time.Millisecond)
		// 置く
		rid := place()
		result(rid != 0, "防具立てのアイテムでブロックをクリック → AddActor armor_stand")
		if rid == 0 {
			return
		}
		st.mu.Lock()
		yaw := st.yaw[rid]
		p0 := st.pos[rid]
		st.mu.Unlock()
		snapped := float32(int(yaw/45)) * 45
		result(yaw == snapped, fmt.Sprintf("向きが 45 度刻み（%.1f）", yaw))
		result(st.levelEv[1063] >= 1, "置いた音（LevelEvent 1063）")
		time.Sleep(3 * time.Second)
		st.mu.Lock()
		p1 := st.pos[rid]
		st.mu.Unlock()
		result(p1.Sub(p0).Len() < 0.01, fmt.Sprintf("3 秒たっても歩かない（%v → %v）", p0, p1))
		// ヘルメットを着せる
		hs := slotOf("minecraft:diamond_helmet")
		hold(hs)
		touch(rid, 1.0)
		st.mu.Lock()
		h := st.helmet[rid]
		left := st.slots[hs].Stack.Count
		st.mu.Unlock()
		result(h == "minecraft:diamond_helmet" && left == 0, fmt.Sprintf("ヘルメットを持って触る → 頭に着る（%q・持ち物に残り %d）", h, left))
		// 剣を持たせる
		ss := slotOf("minecraft:iron_sword")
		hold(ss)
		touch(rid, 1.0)
		st.mu.Lock()
		hd := st.hand[rid]
		st.mu.Unlock()
		result(hd == "minecraft:iron_sword", "剣を持って触る → 手に持つ "+hd)
		// 手が空で頭を触る → ヘルメットを取る
		es := emptySlot()
		hold(es)
		touch(rid, 1.8)
		st.mu.Lock()
		h = st.helmet[rid]
		got := st.itemName[st.slots[es].Stack.NetworkID]
		st.mu.Unlock()
		result(h == "" && got == "minecraft:diamond_helmet", fmt.Sprintf("手が空で頭を触る → ヘルメットを取る（頭 %q・手 %q）", h, got))
		// もう一度着せる
		touch(rid, 1.0)
		// しゃがんで触る → 姿勢
		input(packet.InputFlagStartSneaking, packet.InputFlagSneaking)
		time.Sleep(200 * time.Millisecond)
		touch(rid, 1.0)
		time.Sleep(300 * time.Millisecond)
		input(packet.InputFlagStopSneaking)
		time.Sleep(200 * time.Millisecond)
		st.mu.Lock()
		pose := st.pose[rid]
		st.mu.Unlock()
		result(pose == 1, fmt.Sprintf("しゃがんで触る → 姿勢 1（%d）", pose))
		// 1 回殴る → 揺れるだけ
		hold(emptySlot())
		hit(rid)
		time.Sleep(1200 * time.Millisecond)
		st.mu.Lock()
		hurt1, shake1, ht1, gone1 := st.hurt[rid], st.shakes[rid], st.hurtTime[rid], st.removed[rid]
		st.mu.Unlock()
		result(shake1 == 1 && ht1 == 0 && hurt1 == 0 && !gone1, fmt.Sprintf("1 回殴る → 揺れる（HurtTime 9→0）・ActorEvent なし・壊れない（揺れ %d・残り %d・ActorEvent %d）", shake1, ht1, hurt1))
		// 間をあけた 2 回目も揺れるだけ（0.5 秒より後）
		hit(rid)
		time.Sleep(200 * time.Millisecond)
		st.mu.Lock()
		gone1 = st.removed[rid]
		n0 := len(st.items)
		st.mu.Unlock()
		result(!gone1, "間をあけて殴る → まだ壊れない")
		// すぐ 2 回目 → 壊れる
		hit(rid)
		time.Sleep(800 * time.Millisecond)
		st.mu.Lock()
		gone := st.removed[rid]
		drops := append([]string{}, st.items[n0:]...)
		died := st.died[rid]
		pe := st.levelEv[2017]
		st.mu.Unlock()
		result(gone, "すぐ 2 回目 → 壊れる（RemoveActor）")
		has := func(l []string, x string) bool {
			for _, v := range l {
				if v == x {
					return true
				}
			}
			return false
		}
		result(len(drops) == 3 && has(drops, "minecraft:armor_stand") && has(drops, "minecraft:diamond_helmet") && has(drops, "minecraft:iron_sword"), fmt.Sprintf("落ちた物 = 防具立て・ヘルメット・剣 %v", drops))
		result(died == 0, "倒れる動き（ActorEvent 3）は出ない")
		st.mu.Lock()
		d17 := append([]int32{}, st.ev2017...)
		st.mu.Unlock()
		result(pe >= 1 && d17[len(d17)-1] == 1, fmt.Sprintf("破片（LevelEvent 2017・data 1）%v", d17))
		// クリエイティブ: 1 回で壊れ、着ていた物だけ落ちる
		rid2 := place()
		result(rid2 != 0, "2 体目を置く")
		hold(slotOf("minecraft:diamond_chestplate"))
		touch(rid2, 1.2)
		st.mu.Lock()
		c := st.chest[rid2]
		st.mu.Unlock()
		result(c == "minecraft:diamond_chestplate", "胸当てを着せる "+c)
		cmd("gamemode c")
		st.mu.Lock()
		n1 := len(st.items)
		st.mu.Unlock()
		hit(rid2)
		time.Sleep(800 * time.Millisecond)
		st.mu.Lock()
		gone2 := st.removed[rid2]
		drops2 := append([]string{}, st.items[n1:]...)
		st.mu.Unlock()
		result(gone2 && len(drops2) == 0, fmt.Sprintf("クリエイティブは 1 回で壊れ、何も落ちない %v", drops2))
		// /kill: 倒れずに消え、着ていた物だけ落とす（防具立て・音・破片なし）
		cmd("gamemode s")
		cmd("give @s armor_stand 3")
		cmd("give @s diamond_chestplate")
		time.Sleep(400 * time.Millisecond)
		rid4 := place()
		hold(slotOf("minecraft:diamond_chestplate"))
		touch(rid4, 1.2)
		st.mu.Lock()
		n2, e2 := len(st.items), st.levelEv[1060]
		st.mu.Unlock()
		cmd("kill @e[type=armor_stand]")
		time.Sleep(800 * time.Millisecond)
		st.mu.Lock()
		gone4, died4, e4 := st.removed[rid4], st.died[rid4], st.levelEv[1060]
		drops4 := append([]string{}, st.items[n2:]...)
		st.mu.Unlock()
		result(rid4 != 0 && gone4 && died4 == 0 && len(drops4) == 1 && drops4[0] == "minecraft:diamond_chestplate" && e4 == e2, fmt.Sprintf("/kill → 倒れずに消え、着ていた物だけ落とす・音なし %v", drops4))
		// 矢: サバイバルの人が撃った 1 本は揺れるだけ（殴ったのと同じ）。矢は消える・ActorEvent もノックバックもない
		cmd("clear")
		cmd("give @s armor_stand")
		cmd("give @s bow")
		cmd("give @s arrow 4")
		time.Sleep(400 * time.Millisecond)
		rid5 := place()
		st.mu.Lock()
		pos5 := st.pos[rid5]
		st.mu.Unlock()
		bs := slotOf("minecraft:bow")
		hold(bs)
		// 防具立て（+2 x）の方を向く: yaw -90
		aim := func(n int) {
			for i := 0; i < n; i++ {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Yaw: -90, HeadYaw: -90, Pitch: 25, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}
		aim(3)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(bs), HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:bow")}, Count: 1}},
		}})
		aim(24)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: int32(bs)}})
		aim(20)
		st.mu.Lock()
		sh5, hu5, gone5, p5 := st.shakes[rid5], st.hurt[rid5], st.removed[rid5], st.pos[rid5]
		arrows, arrowGone := 0, 0
		for r, ty := range st.ents {
			if ty == "minecraft:arrow" {
				arrows++
				if st.removed[r] {
					arrowGone++
				}
			}
		}
		st.mu.Unlock()
		result(rid5 != 0 && sh5 == 1 && hu5 == 0 && !gone5 && p5.Sub(pos5).Len() < 0.01 && arrows == 1 && arrowGone == 1,
			fmt.Sprintf("矢 1 本 → 揺れるだけ（揺れ %d・ActorEvent %d・消えた %v・動き %v）・矢は消える（%d/%d）", sh5, hu5, gone5, p5.Sub(pos5), arrowGone, arrows))
		// 溶岩: 燃えるが壊れない（ActorEvent 2 は出る）
		cmd(fmt.Sprintf("setblock %d %d %d lava", bx, by, bz))
		time.Sleep(3000 * time.Millisecond)
		st.mu.Lock()
		gone6, hu6 := st.removed[rid5], st.hurt[rid5]
		st.mu.Unlock()
		result(!gone6 && hu6 >= 1, fmt.Sprintf("溶岩の中 3 秒 → 壊れない（ActorEvent %d）", hu6))
		// 流れた溶岩ごと片付けて床を作り直す
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx-5, by-6, bz-5, bx+5, by+2, bz+5))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", bx-1, by-1, bz-1, bx+1, by-1, bz+1))
		cmd("kill @e[type=armor_stand]")
		cmd("kill @e[type=item]")
		time.Sleep(500 * time.Millisecond)
		// 爆発: 着ていた物だけ落とす
		cmd("gamemode s")
		cmd("clear")
		cmd("give @s armor_stand")
		cmd("give @s diamond_helmet")
		time.Sleep(400 * time.Millisecond)
		rid7 := place()
		hold(slotOf("minecraft:diamond_helmet"))
		touch(rid7, 1.0)
		cmd("gamemode c")
		st.mu.Lock()
		n7 := len(st.items)
		st.mu.Unlock()
		// karo の /summon は TNT を出せないので、置いて赤石ブロックで火をつける（どちらでも同じ爆発）
		cmd("gamerule tntexplodes true")
		cmd(fmt.Sprintf("setblock %d %d %d tnt", bx+1, by, bz))
		cmd(fmt.Sprintf("setblock %d %d %d redstone_block", bx+1, by, bz+1))
		time.Sleep(5000 * time.Millisecond)
		st.mu.Lock()
		gone7 := st.removed[rid7]
		drops7 := append([]string{}, st.items[n7:]...)
		st.mu.Unlock()
		result(rid7 != 0 && gone7 && has(drops7, "minecraft:diamond_helmet") && !has(drops7, "minecraft:armor_stand"), fmt.Sprintf("爆発 → 着ていた物だけ落ちる %v", drops7))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d stone", bx-1, by-1, bz-1, bx+1, by-1, bz+1))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx-1, by, bz-1, bx+1, by+2, bz+1))
		// /replaceitem entity で着せる（BDS 1.26.66 と同じ: 素材の音・左手・generic.exception・keep は failed）
		cmd("gamemode s")
		cmd("clear")
		cmd("give @s armor_stand")
		time.Sleep(400 * time.Millisecond)
		rid8 := place()
		st.mu.Lock()
		ns := len(st.sounds)
		st.mu.Unlock()
		cmd("replaceitem entity @e[type=armor_stand] slot.armor.head 0 diamond_helmet")
		cmd("replaceitem entity @e[type=armor_stand] slot.armor.chest 0 iron_chestplate")
		cmd("replaceitem entity @e[type=armor_stand] slot.weapon.mainhand 0 diamond_sword")
		cmd("replaceitem entity @e[type=armor_stand] slot.weapon.offhand 0 shield")
		time.Sleep(600 * time.Millisecond)
		st.mu.Lock()
		h8, c8, m8, o8 := st.helmet[rid8], st.chest[rid8], st.hand[rid8], st.off[rid8]
		snd8 := append([]string{}, st.sounds[ns:]...)
		st.mu.Unlock()
		result(rid8 != 0 && h8 == "minecraft:diamond_helmet" && c8 == "minecraft:iron_chestplate" && m8 == "minecraft:diamond_sword" && o8 == "minecraft:shield",
			fmt.Sprintf("/replaceitem entity → 頭 %q・胴 %q・右手 %q・左手 %q", h8, c8, m8, o8))
		result(strings.Join(snd8, ",") == "armor.equip_diamond,armor.equip_iron,armor.equip_generic", "着せた音（右手は鳴らない） "+strings.Join(snd8, ","))
		// 壊す（拾う範囲・待ちは pickcap で BDS と見比べる。ここでは自分から 1.8 離れていて届かない）
		cmd("damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
		cmd("damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
		time.Sleep(300 * time.Millisecond)
		// 最後に 1 体残す（armorstand2 で読み直す）: ヘルメット・剣・姿勢 3
		cmd("gamemode s")
		cmd("clear")
		cmd("give @s armor_stand")
		cmd("give @s diamond_helmet")
		cmd("give @s iron_sword")
		time.Sleep(400 * time.Millisecond)
		rid3 := place()
		hold(slotOf("minecraft:diamond_helmet"))
		touch(rid3, 1.0)
		hold(slotOf("minecraft:iron_sword"))
		touch(rid3, 1.0)
		input(packet.InputFlagStartSneaking, packet.InputFlagSneaking)
		time.Sleep(200 * time.Millisecond)
		touch(rid3, 1.0)
		touch(rid3, 1.0)
		touch(rid3, 1.0)
		input(packet.InputFlagStopSneaking)
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		h3, pose3 := st.helmet[rid3], st.pose[rid3]
		st.mu.Unlock()
		result(h3 == "minecraft:diamond_helmet" && pose3 == 3, fmt.Sprintf("残す防具立て: 頭 %q・姿勢 %d", h3, pose3))
		cmd("replaceitem entity @e[type=armor_stand] slot.weapon.offhand 0 shield")
		time.Sleep(300 * time.Millisecond)
	}()
}
