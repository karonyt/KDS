package main

// 新しいモブ・スカルク・トライアルチャンバーの試験（KARO の mobs/newmob.rs・sculk.rs・trial.rs）。サーバーは KARO_NEWMOB_FAST=1 で起こす。
//   warden : スカルクセンサー（隣のランプが点く）→ シュリーカー（呼べる）で暗闇 → 4 段でウォーデンが出てくる（出てくるフラグ）→
//            殴ると吠える → 離れるとソニックブーム（フラグ・体力が減る）。遠くのウォーデンは 10 秒で潜って消える。
//            触媒のそばで倒したゾンビ → 触媒が咲く（bloom）。
//   breeze : ブリーズが風のチャージを撃つ（ためるフラグ・弾）→ 押される・近くのドアが開く。自分で風のチャージを足元へ投げる → 押し上げられる。
//   trial  : トライアルスポナー（人が来て active → ゾンビ 6 体 → 片付けると物を出す → 休み）。不吉な予感 → 試練の予感・不吉なスポナー。
//            保管庫: 近づくと active → トライアルの鍵で開いて物を出す → 2 回目は断られる（鍵は減らない）。
//   newmob : カエルがスライムを食べてフロッグライト・カエルの卵 → オタマジャクシ → カエル・アルマジロが丸まる・ブラシで甲羅・
//            アレイが同じ物を拾って届ける・スニッファーが掘って種・スニッファーの卵が孵る・ミツバチが花から巣へ・巣から瓶でハチミツ・
//            ラクダに鞍で乗ってダッシュ。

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

type nmState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	lo       map[uint64]int64
	hi       map[uint64]int64
	hiSeen   map[uint64]int64 // 一度でも立った FlagsTwo
	loSeen   map[uint64]int64
	prop     map[uint64]int32
	removed  map[uint64]bool
	dropped  []string
	effects  map[int32]int
	motion   []mgl32.Vec3 // 自分に来た SetActorMotion
	mobMove  map[uint64][]mgl32.Vec3
	health   float32
	outputs  []bool
	slots    map[byte]protocol.ItemInstance
	equip    map[uint64]string
	links    []protocol.EntityLink
	itemName map[int32]string
}

func newmobTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &nmState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, lo: map[uint64]int64{}, hi: map[uint64]int64{}, hiSeen: map[uint64]int64{}, loSeen: map[uint64]int64{}, prop: map[uint64]int32{},
		removed: map[uint64]bool{}, effects: map[int32]int{}, mobMove: map[uint64][]mgl32.Vec3{}, health: 20, slots: map[byte]protocol.ItemInstance{}, equip: map[uint64]string{}, itemName: map[int32]string{}}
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
	me := gd.EntityRuntimeID
	meta := func(rid uint64, m protocol.EntityMetadata, props protocol.EntityProperties) {
		if f, ok := m[protocol.EntityDataKeyFlags].(int64); ok {
			st.lo[rid] = f
			st.loSeen[rid] |= f
		}
		if f, ok := m[protocol.EntityDataKeyFlagsTwo].(int64); ok {
			st.hi[rid] = f
			st.hiSeen[rid] |= f
		}
		for _, p := range props.IntegerProperties {
			if p.Index == 0 {
				st.prop[rid] = p.Value
			}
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
			meta(p.EntityRuntimeID, p.EntityMetadata, p.EntityProperties)
			fmt.Printf("[%s] 出た %s rid=%d 位置 %.1f,%.1f,%.1f hi=%#x\n", name, p.EntityType, p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2], st.hi[p.EntityRuntimeID])
		case *packet.AddItemActor:
			n := st.itemName[p.Item.Stack.NetworkID]
			st.dropped = append(st.dropped, n)
			fmt.Printf("[%s] 物が出た %s×%d\n", name, n, p.Item.Stack.Count)
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.SetActorData:
			before := st.hi[p.EntityRuntimeID]
			pb, hadProp := st.prop[p.EntityRuntimeID]
			meta(p.EntityRuntimeID, p.EntityMetadata, p.EntityProperties)
			if st.hi[p.EntityRuntimeID] != before {
				fmt.Printf("[%s] %s rid=%d FlagsTwo %#x\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, st.hi[p.EntityRuntimeID])
			}
			if v, ok := st.prop[p.EntityRuntimeID]; ok && (!hadProp || v != pb) {
				fmt.Printf("[%s] %s rid=%d property0=%d\n", name, st.ents[p.EntityRuntimeID], p.EntityRuntimeID, v)
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == me {
				st.motion = append(st.motion, p.Velocity)
				fmt.Printf("[%s] 押された %.2f,%.2f,%.2f\n", name, p.Velocity[0], p.Velocity[1], p.Velocity[2])
			} else {
				st.mobMove[p.EntityRuntimeID] = append(st.mobMove[p.EntityRuntimeID], p.Velocity)
			}
		case *packet.MobEffect:
			if p.EntityRuntimeID == me && p.Operation == packet.MobEffectAdd {
				st.effects[p.EffectType]++
				fmt.Printf("[%s] 効果 %d（%d tick）\n", name, p.EffectType, p.Duration)
			}
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == me {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						st.health = a.Value
						fmt.Printf("[%s] 体力 %.1f\n", name, a.Value)
					}
				}
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, m.Success)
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
		case *packet.MobEquipment:
			if p.EntityRuntimeID != me {
				st.equip[p.EntityRuntimeID] = st.itemName[p.NewItem.Stack.NetworkID]
			}
		case *packet.SetActorLink:
			st.links = append(st.links, p.EntityLink)
			fmt.Printf("[%s] つながり 乗り物=%d 乗る人=%d type=%d\n", name, p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID, p.EntityLink.Type)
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
	tick := uint64(30000)
	var pitch float32
	input := func(mv mgl32.Vec2, flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Pitch: pitch, Tick: tick, MoveVector: mv, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	// 立っている所を変える（足の位置）
	stand := func(x, y, z float32) {
		p = mgl32.Vec3{x, y + 1.62, z}
		input(mgl32.Vec2{})
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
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
	// 錠を持たずに数える（waitFor の中から）
	countIn := func(item string) int {
		n := 0
		for i := byte(0); i < 9; i++ {
			if st.itemName[st.slots[i].Stack.NetworkID] == item {
				n += int(st.slots[i].Stack.Count)
			}
		}
		return n
	}
	countOf := func(item string) int {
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
	touch := func(rid uint64, item string) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(250 * time.Millisecond)
	}
	attack := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, Position: p,
		}})
		time.Sleep(150 * time.Millisecond)
	}
	clickBlock := func(x, y, z int32, item string, slot byte) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, Position: p, HotBarSlot: int32(slot),
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(300 * time.Millisecond)
	}
	useAir := func(item string, slot byte) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(slot), Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		time.Sleep(200 * time.Millisecond)
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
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
	// 種類で探す（skip 番目・消えていないもの）
	find := func(ty string, skip int) uint64 {
		for _, rid := range st.order {
			if strings.HasSuffix(st.ents[rid], ty) && !st.removed[rid] {
				if skip == 0 {
					return rid
				}
				skip--
			}
		}
		return 0
	}
	findL := func(ty string, skip int) uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		return find(ty, skip)
	}
	dropped := func(sub string) int {
		n := 0
		for _, d := range st.dropped {
			if strings.Contains(d, sub) {
				n++
			}
		}
		return n
	}
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }
	floor := func(r int32) {
		cmd(fmt.Sprintf("fill %s %s air", bp(bx-r, by, bz-r), bp(bx+r, by+5, bz+r)))
		cmd(fmt.Sprintf("fill %s %s stone", bp(bx-r, by-1, bz-r), bp(bx+r, by-1, bz+r)))
	}
	cx, cy, cz := float32(bx)+0.5, float32(by), float32(bz)+0.5

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input(mgl32.Vec2{})
		cmd("gamerule sendcommandfeedback true")
		cmd("difficulty normal")
		cmd("time set day")
		cmd("weather clear")
		cmd("gamemode s")
		cmd("clear")
		cmd("kill @e[type=!player]")
		switch mode {
		case "warden":
			cmd("gamerule domobspawning true")
			floor(12)
			// 触媒: そばでゾンビを倒す
			cmd(fmt.Sprintf("setblock %s sculk_catalyst", bp(bx-4, by-1, bz-4)))
			cmd("give @s netherite_sword")
			time.Sleep(400 * time.Millisecond)
			holdItem("minecraft:netherite_sword")
			cmd(fmt.Sprintf("summon zombie %d %d %d", bx-3, by, bz-3))
			time.Sleep(800 * time.Millisecond)
			stand(float32(bx-2)+0.5, cy, float32(bz-2)+0.5)
			z := findL("zombie", 0)
			for i := 0; i < 12 && z != 0; i++ {
				st.mu.Lock()
				zp := st.pos[z]
				gone := st.removed[z]
				st.mu.Unlock()
				if gone {
					break
				}
				stand(zp[0]+1, cy, zp[2])
				attack(z)
				time.Sleep(450 * time.Millisecond)
			}
			// 倒れた所の下（3×3）のどこかがスカルクになっている
			st.mu.Lock()
			zp := st.pos[z]
			st.mu.Unlock()
			bloomed := false
			for dx := int32(-1); dx <= 1 && !bloomed; dx++ {
				for dz := int32(-1); dz <= 1 && !bloomed; dz++ {
					x, zz := int32(zp[0]), int32(zp[2])
					if zp[0] < 0 {
						x--
					}
					bloomed = cmdOK(fmt.Sprintf("testforblock %s sculk", bp(x+dx, by-1, zz+dz)))
				}
			}
			result(bloomed, "触媒のそばで倒したゾンビ → 足元がスカルクに広がる")
			stand(cx, cy, cz)
			// 遠くのウォーデン（24 より外）: 10 秒騒がれなければ潜って消える
			cmd(fmt.Sprintf("summon warden %d %d %d", bx+40, by, bz))
			// センサー・ランプ・シュリーカー
			cmd(fmt.Sprintf("setblock %s sculk_sensor", bp(bx+3, by, bz)))
			cmd(fmt.Sprintf("setblock %s redstone_lamp", bp(bx+3, by, bz+1)))
			cmd(fmt.Sprintf(`setblock %s sculk_shrieker ["can_summon"=true]`, bp(bx+5, by, bz)))
			time.Sleep(1500 * time.Millisecond)
			lit := false
			var wrid uint64
			for i := 0; i < 16; i++ {
				cmd(fmt.Sprintf("setblock %s cobblestone", bp(bx+1, by, bz-2)))
				cmd(fmt.Sprintf("setblock %s air", bp(bx+1, by, bz-2)))
				if !lit {
					time.Sleep(300 * time.Millisecond)
					lit = cmdOK(fmt.Sprintf("testforblock %s lit_redstone_lamp", bp(bx+3, by, bz+1)))
				}
				if waitFor(4, func() bool {
					for _, r := range st.order {
						if strings.HasSuffix(st.ents[r], "warden") && st.pos[r].Sub(mgl32.Vec3{cx, cy, cz}).Len() < 12 {
							wrid = r
							return true
						}
					}
					return false
				}) {
					break
				}
			}
			result(lit, "ブロックを置いた振動 → センサーが感じてランプが点く")
			st.mu.Lock()
			dark := st.effects[30]
			emerg := wrid != 0 && st.hiSeen[wrid]&(1<<(104-64)) != 0
			st.mu.Unlock()
			result(dark >= 1, fmt.Sprintf("シュリーカーが叫んで暗闇（%d 回）", dark))
			result(wrid != 0, "警告 4 段でウォーデンがシュリーカーのそばに出る")
			result(emerg, "出てくるフラグ（Emerging）")
			if wrid == 0 {
				break
			}
			// 出てくるのを待つ（7 秒）
			waitFor(9, func() bool { return st.hi[wrid]&(1<<(104-64)) == 0 })
			st.mu.Lock()
			wp := st.pos[wrid]
			st.mu.Unlock()
			stand(wp[0]-2, cy, wp[2])
			attack(wrid)
			roared := waitFor(4, func() bool { return st.hiSeen[wrid]&(1<<(84-64)) != 0 })
			result(roared, "殴ると怒って吠える（Roaring）")
			// 離れる（10 ブロック）→ ソニックブーム
			stand(wp[0]-12, cy, wp[2])
			hp0 := st.health
			boom := waitFor(20, func() bool { return st.hiSeen[wrid]&(1<<(107-64)) != 0 })
			result(boom, "離れるとソニックブーム（SonicBoom フラグ）")
			hurt := waitFor(5, func() bool { return st.health < hp0 })
			result(hurt, fmt.Sprintf("ソニックブームで体力が減る（%.1f → %.1f）", hp0, st.health))
			// 遠くのウォーデンは潜った
			st.mu.Lock()
			far := uint64(0)
			for _, r := range st.order {
				if strings.HasSuffix(st.ents[r], "warden") && r != wrid {
					far = r
				}
			}
			dug := far != 0 && st.hiSeen[far]&(1<<(106-64)) != 0
			gone := far != 0 && st.removed[far]
			st.mu.Unlock()
			result(dug, "遠くのウォーデンは騒がれず潜る（Digging）")
			result(gone, "潜ったウォーデンは消える")
		case "breeze":
			cmd("gamerule domobspawning false")
			floor(12)
			cmd(fmt.Sprintf(`setblock %s wooden_door ["upper_block_bit"=false]`, bp(bx+1, by, bz+1)))
			cmd(fmt.Sprintf(`setblock %s wooden_door ["upper_block_bit"=true]`, bp(bx+1, by+1, bz+1)))
			cmd(fmt.Sprintf("summon breeze %d %d %d", bx+7, by, bz))
			shot := waitFor(15, func() bool { return find("breeze_wind_charge_projectile", 0) != 0 })
			br := findL("breeze", 0)
			st.mu.Lock()
			charging := st.loSeen[br]&(1<<43) != 0
			st.mu.Unlock()
			result(shot, "ブリーズが風のチャージを撃つ")
			result(charging, "撃つ前にためる（Charging）")
			pushed := waitFor(4, func() bool { return len(st.motion) > 0 })
			result(pushed, "風のチャージで押される")
			cmd("kill @e[type=breeze]")
			// 1 発目の破裂でドアが開く（2 発目が来ていれば閉まるので、すぐ見る）
			result(cmdOK(fmt.Sprintf(`testforblock %s wooden_door ["open_bit"=true]`, bp(bx+1, by, bz+1))), "破裂でそばのドアが開く")
			time.Sleep(500 * time.Millisecond)
			// 自分で投げる（足元へ）
			st.mu.Lock()
			st.motion = nil
			st.mu.Unlock()
			cmd("give @s wind_charge 4")
			time.Sleep(400 * time.Millisecond)
			slot := holdItem("minecraft:wind_charge")
			pitch = 89
			input(mgl32.Vec2{})
			time.Sleep(200 * time.Millisecond)
			useAir("minecraft:wind_charge", slot)
			thrown := waitFor(3, func() bool {
				for _, t := range st.ents {
					if t == "minecraft:wind_charge_projectile" {
						return true
					}
				}
				return false
			})
			result(thrown, "風のチャージを投げる（wind_charge_projectile）")
			up := waitFor(3, func() bool {
				for _, v := range st.motion {
					if v[1] > 0.3 {
						return true
					}
				}
				return false
			})
			result(up, "足元の破裂で押し上げられる")
			result(countOf("minecraft:wind_charge") == 3, fmt.Sprintf("風のチャージが 1 つ減る（残り %d）", countOf("minecraft:wind_charge")))
		case "trial":
			cmd("gamerule domobspawning false")
			floor(12)
			cmd(fmt.Sprintf("setblock %s trial_spawner", bp(bx+4, by, bz)))
			active := false
			for i := 0; i < 10 && !active; i++ {
				time.Sleep(500 * time.Millisecond)
				input(mgl32.Vec2{})
				active = cmdOK(fmt.Sprintf(`testforblock %s trial_spawner ["trial_spawner_state"=2]`, bp(bx+4, by, bz)))
			}
			result(active, "人が来るとトライアルスポナーが active（state 2）")
			// ゾンビを片付け続ける
			var ejected bool
			for i := 0; i < 40; i++ {
				time.Sleep(1000 * time.Millisecond)
				input(mgl32.Vec2{})
				cmd("kill @e[type=zombie]")
				if cmdOK(fmt.Sprintf(`testforblock %s trial_spawner ["trial_spawner_state"=5]`, bp(bx+4, by, bz))) {
					ejected = true
					break
				}
			}
			st.mu.Lock()
			zs := 0
			for _, t := range st.ents {
				if strings.HasSuffix(t, "zombie") {
					zs++
				}
			}
			items := append([]string{}, st.dropped...)
			st.mu.Unlock()
			result(zs == 6, fmt.Sprintf("1 人なのでゾンビを 6 体出す（%d 体）", zs))
			result(ejected, "片付けると物を出して休み（state 5）")
			fmt.Printf("[%s] 出た物 %v\n", name, items)
			nonZombie := 0
			for _, it := range items {
				if it != "minecraft:rotten_flesh" && it != "minecraft:iron_ingot" && it != "minecraft:carrot" && it != "minecraft:potato" {
					nonZombie++
				}
			}
			result(nonZombie >= 1, "報酬（鍵か消耗品）が出る")
			// 不吉な予感 → 試練の予感・不吉なスポナー（早回しで休み 10 秒）
			cmd("effect @s bad_omen 600 0")
			omen := waitFor(20, func() bool { return st.effects[31] > 0 })
			result(omen, "不吉な予感でスポナーに近づくと試練の予感（Trial Omen）")
			time.Sleep(600 * time.Millisecond)
			result(cmdOK(fmt.Sprintf(`testforblock %s trial_spawner ["ominous"=true]`, bp(bx+4, by, bz))), "不吉なトライアルスポナー（ominous）")
			cmd("kill @e[type=zombie]")
			// 保管庫
			cmd(fmt.Sprintf("setblock %s vault", bp(bx-2, by, bz)))
			act := false
			for i := 0; i < 6 && !act; i++ {
				time.Sleep(500 * time.Millisecond)
				input(mgl32.Vec2{})
				act = cmdOK(fmt.Sprintf(`testforblock %s vault ["vault_state"="active"]`, bp(bx-2, by, bz)))
			}
			result(act, "近づくと保管庫が active")
			cmd("give @s trial_key 2")
			time.Sleep(500 * time.Millisecond)
			slot := holdItem("minecraft:trial_key")
			st.mu.Lock()
			n0 := len(st.dropped)
			st.mu.Unlock()
			clickBlock(bx-2, by, bz, "minecraft:trial_key", slot)
			got := waitFor(8, func() bool { return len(st.dropped) > n0 })
			time.Sleep(3000 * time.Millisecond)
			st.mu.Lock()
			got2 := append([]string{}, st.dropped[n0:]...)
			st.mu.Unlock()
			result(got, fmt.Sprintf("鍵で保管庫が開いて物を出す %v", got2))
			result(countOf("minecraft:trial_key") == 1, fmt.Sprintf("鍵が 1 つ減る（残り %d）", countOf("minecraft:trial_key")))
			waitFor(6, func() bool { return false })
			st.mu.Lock()
			n1 := len(st.dropped)
			st.mu.Unlock()
			clickBlock(bx-2, by, bz, "minecraft:trial_key", slot)
			again := waitFor(3, func() bool { return len(st.dropped) > n1 })
			result(!again && countOf("minecraft:trial_key") == 1, "2 回目は断られる（物なし・鍵は減らない）")
		case "newmob":
			cmd("gamerule domobspawning false")
			floor(14)
			// --- カエルとスライム ---
			cmd(fmt.Sprintf("summon frog %d %d %d", bx+3, by, bz+3))
			cmd(fmt.Sprintf("summon slime %d %d %d 0 0 minecraft:spawn_small", bx+6, by, bz+3))
			ball := waitFor(15, func() bool { return dropped("slime_ball") > 0 })
			result(ball, "カエルがスライムを食べてスライムボール（frog.json）")
			cmd(fmt.Sprintf("summon magma_cube %d %d %d 0 0 minecraft:spawn_small", bx+6, by, bz+3))
			ate := waitFor(15, func() bool { return dropped("froglight") > 0 })
			result(ate, "カエルがマグマキューブを食べてフロッグライト（種類 0 は ochre）")
			fmt.Printf("[%s] フロッグライト: ochre=%d verdant=%d pearlescent=%d\n", name, dropped("ochre"), dropped("verdant"), dropped("pearlescent"))
			// --- カエルの卵 → オタマジャクシ → カエル ---
			cmd(fmt.Sprintf("setblock %s water", bp(bx-6, by-1, bz+6)))
			cmd(fmt.Sprintf("setblock %s frog_spawn", bp(bx-6, by, bz+6)))
			hatched := waitFor(12, func() bool { return find("tadpole", 0) != 0 })
			result(hatched, "カエルの卵が孵ってオタマジャクシ")
			grown := waitFor(15, func() bool {
				n := 0
				for _, r := range st.order {
					if strings.HasSuffix(st.ents[r], "frog") {
						n++
					}
				}
				return n >= 2
			})
			result(grown, "オタマジャクシが育ってカエル")
			// --- アルマジロ ---
			cmd(fmt.Sprintf("summon armadillo %d %d %d", bx-3, by, bz))
			time.Sleep(800 * time.Millisecond)
			ar := findL("armadillo", 0)
			attack(ar)
			rolled := waitFor(3, func() bool { return st.prop[ar] == 1 })
			result(rolled, "アルマジロが殴られて丸まる（armadillo_state=1）")
			cmd("give @s brush")
			time.Sleep(400 * time.Millisecond)
			holdItem("minecraft:brush")
			touch(ar, "minecraft:brush")
			scute := waitFor(3, func() bool { return dropped("armadillo_scute") > 0 })
			result(scute, "ブラシでこすると甲羅")
			unrolled := waitFor(8, func() bool { return st.prop[ar] == 0 })
			result(unrolled, "脅威が去ると戻る（armadillo_state=0）")
			// --- アレイ ---
			cmd("clear")
			cmd("give @s dirt 1")
			time.Sleep(400 * time.Millisecond)
			cmd(fmt.Sprintf("summon allay %d %d %d", bx, by+1, bz-3))
			time.Sleep(800 * time.Millisecond)
			al := findL("allay", 0)
			holdItem("minecraft:dirt")
			touch(al, "minecraft:dirt")
			gave := waitFor(3, func() bool { return st.equip[al] == "minecraft:dirt" })
			result(gave, "アレイに土を渡すと手に持つ")
			cmd(fmt.Sprintf("setblock %s grass_block", bp(bx+8, by, bz-8)))
			cmd(fmt.Sprintf("setblock %s air destroy", bp(bx+8, by, bz-8)))
			before := countOf("minecraft:dirt")
			brought := waitFor(25, func() bool {
				n := 0
				for _, d := range st.dropped {
					if d == "minecraft:dirt" {
						n++
					}
				}
				return n >= 2 // 壊して出た土・アレイが投げた土
			})
			result(brought, "アレイが同じ物を拾って届ける（投げる）")
			fmt.Printf("[%s] 土 %d → %d\n", name, before, countOf("minecraft:dirt"))
			// --- スニッファー ---
			cmd(fmt.Sprintf("fill %s %s grass_block", bp(bx+2, by-1, bz+2), bp(bx+14, by-1, bz+14)))
			cmd(fmt.Sprintf("summon sniffer %d %d %d", bx+8, by, bz+8))
			time.Sleep(600 * time.Millisecond)
			sn := findL("sniffer", 0)
			dug := waitFor(60, func() bool { return dropped("torchflower_seeds") > 0 || dropped("pitcher_pod") > 0 })
			st.mu.Lock()
			flag := st.hiSeen[sn]&(1<<(106-64)) != 0
			scent := st.hiSeen[sn]&(1<<(110-64)) != 0
			st.mu.Unlock()
			result(scent, "スニッファーが嗅ぐ（Scenting）")
			result(flag, "スニッファーが掘る（Digging）")
			result(dug, "スニッファーが種を掘り出す")
			// --- スニッファーの卵 ---
			cmd(fmt.Sprintf("setblock %s sniffer_egg", bp(bx-8, by, bz-8)))
			egg := waitFor(15, func() bool { return find("sniffer", 1) != 0 })
			result(egg, "スニッファーの卵が 3 段割れて孵る")
			// --- ミツバチ・巣 ---
			cmd(fmt.Sprintf(`setblock %s beehive ["direction"=0,"honey_level"=0]`, bp(bx-8, by, bz)))
			cmd(fmt.Sprintf("fill %s %s grass_block", bp(bx-10, by-1, bz+2), bp(bx-6, by-1, bz+4)))
			cmd(fmt.Sprintf("fill %s %s poppy", bp(bx-10, by, bz+2), bp(bx-6, by, bz+4)))
			cmd(fmt.Sprintf("summon bee %d %d %d", bx-8, by+1, bz+3))
			time.Sleep(600 * time.Millisecond)
			bee := findL("bee", 0)
			nectar := waitFor(20, func() bool { return st.prop[bee] == 1 })
			result(nectar, "ミツバチが花で蜜を集める（has_nectar）")
			home := waitFor(15, func() bool { return st.removed[bee] })
			result(home, "蜜を持って巣に入る")
			out := waitFor(10, func() bool { b := find("bee", 0); return b != 0 && b != bee })
			result(out, "巣から出てくる")
			time.Sleep(500 * time.Millisecond)
			result(cmdOK(fmt.Sprintf(`testforblock %s beehive ["honey_level"=1]`, bp(bx-8, by, bz))), "巣の蜜が 1 段増える")
			cmd(fmt.Sprintf(`setblock %s beehive ["direction"=0,"honey_level"=5]`, bp(bx-8, by, bz)))
			cmd("give @s glass_bottle")
			time.Sleep(500 * time.Millisecond)
			stand(float32(bx-8)+0.5, cy, float32(bz-2)+0.5)
			slot := holdItem("minecraft:glass_bottle")
			clickBlock(bx-8, by, bz, "minecraft:glass_bottle", slot)
			honey := waitFor(3, func() bool { return countIn("minecraft:honey_bottle") == 1 })
			result(honey, "蜜 5 段の巣に瓶 → ハチミツ瓶")
			result(cmdOK(fmt.Sprintf(`testforblock %s beehive ["honey_level"=0]`, bp(bx-8, by, bz))), "巣の蜜が 0 に戻る")
			// --- ラクダ ---
			stand(cx, cy, cz)
			cmd("kill @e[type=bee]")
			cmd(fmt.Sprintf("summon camel %d %d %d", bx+2, by, bz-6))
			time.Sleep(800 * time.Millisecond)
			cm := findL("camel", 0)
			cmd("give @s saddle")
			time.Sleep(400 * time.Millisecond)
			stand(float32(bx+2)+0.5, cy, float32(bz-4)+0.5)
			holdItem("minecraft:saddle")
			touch(cm, "minecraft:saddle")
			cmd("clear")
			time.Sleep(300 * time.Millisecond)
			hold(0)
			touch(cm, "")
			rode := waitFor(3, func() bool {
				for _, l := range st.links {
					if l.RiddenEntityUniqueID == int64(cm) {
						return true
					}
				}
				return false
			})
			result(rode, "鞍をつけたラクダに乗る（飼い慣らさなくてよい）")
			st.mu.Lock()
			st.mobMove[cm] = nil
			st.mu.Unlock()
			input(mgl32.Vec2{0, 1}, packet.InputFlagJumping, packet.InputFlagJumpDown, packet.InputFlagStartJumping)
			dash := waitFor(3, func() bool {
				for _, v := range st.mobMove[cm] {
					if v[1] > 0.5 {
						return true
					}
				}
				return false
			})
			result(dash, "跳ぶキーでダッシュ（縦 0.6）")
			result(waitFor(2, func() bool { return st.hiSeen[cm]&(1<<(108-64)) != 0 }), "ダッシュの待ち（HasDashTimeout）")
		}
		fmt.Printf("[%s] 試験おわり\n", name)
	}()
}
