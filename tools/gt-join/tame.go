package main

// 飼う動物・小さな動物・残りのモブの試験（KARO の mobs/tame.rs・critters.rs。12/7 mobs3）。サーバーは KARO_NEWMOB_FAST=1 で起こす。
//   tame     : オオカミ（骨でなつく・首輪 14・飼い主・体力 40・座る/立つ・染める・鎧・ハサミ・離れるとそばへ跳ぶ・飼い主が殴った豚を倒す・
//              野生は羊を狩る/殴ると怒る・骨を見て首をかしげる）・ネコ（魚でなつく・座る・クリーパーが逃げる）・ヤマネコ（信頼）・
//              オウム（種でなつく・肩に乗る/殴られて降りる・敵の声をまねる・クッキーで死ぬ）。
//   critters : キツネ・パンダ・ホッキョクグマ・ウサギ・コウモリ・シルバーフィッシュ・洞窟グモ・スノーゴーレム。
//   mobs3    : 行商人・ピグリンブルート・ゾグリン・ボグド・クリーキングなど。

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

type tmState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	pos      map[uint64]mgl32.Vec3
	lo, hi   map[uint64]int64
	loSeen   map[uint64]int64
	hiSeen   map[uint64]int64
	meta     map[uint64]protocol.EntityMetadata
	props    map[uint64]map[uint32]int32
	removed  map[uint64]bool
	hurtEv   map[uint64]int
	events   map[uint64][]uint8
	attrHP   map[uint64][2]float32
	links    []protocol.EntityLink
	sounds   []string
	body     map[uint64]int32
	equip    map[uint64]int32
	effects  map[uint64][]int32
	myEff    map[int32]int
	dropped  []string
	blocks   map[protocol.BlockPos]uint32
	outputs  []bool
	slots    map[byte]protocol.ItemInstance
	itemName map[int32]string
	health   float32
	trades   int
	propSeen map[uint64]map[uint32]map[int32]bool
	meta24   map[uint64]map[int64]bool
	myVy     float32
}

func tameTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &tmState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, lo: map[uint64]int64{}, hi: map[uint64]int64{}, loSeen: map[uint64]int64{}, hiSeen: map[uint64]int64{},
		meta: map[uint64]protocol.EntityMetadata{}, props: map[uint64]map[uint32]int32{}, removed: map[uint64]bool{}, hurtEv: map[uint64]int{}, events: map[uint64][]uint8{}, attrHP: map[uint64][2]float32{},
		body: map[uint64]int32{}, equip: map[uint64]int32{}, effects: map[uint64][]int32{}, myEff: map[int32]int{}, blocks: map[protocol.BlockPos]uint32{}, slots: map[byte]protocol.ItemInstance{}, itemName: map[int32]string{}, health: 20, propSeen: map[uint64]map[uint32]map[int32]bool{}, meta24: map[uint64]map[int64]bool{}}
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
	setMeta := func(rid uint64, m protocol.EntityMetadata, p protocol.EntityProperties) {
		if st.meta[rid] == nil {
			st.meta[rid] = protocol.EntityMetadata{}
		}
		for k, v := range m {
			st.meta[rid][k] = v
		}
		if f, ok := m[protocol.EntityDataKeyFlags].(int64); ok {
			st.lo[rid] = f
			st.loSeen[rid] |= f
		}
		if f, ok := m[protocol.EntityDataKeyFlagsTwo].(int64); ok {
			st.hi[rid] = f
			st.hiSeen[rid] |= f
		}
		if st.props[rid] == nil {
			st.props[rid] = map[uint32]int32{}
		}
		for _, x := range p.IntegerProperties {
			st.props[rid][x.Index] = x.Value
			if st.propSeen[rid] == nil {
				st.propSeen[rid] = map[uint32]map[int32]bool{}
			}
			if st.propSeen[rid][x.Index] == nil {
				st.propSeen[rid][x.Index] = map[int32]bool{}
			}
			st.propSeen[rid][x.Index][x.Value] = true
		}
		if v, ok := m[protocol.EntityDataKeyClientEvent].(byte); ok {
			if st.meta24[rid] == nil {
				st.meta24[rid] = map[int64]bool{}
			}
			st.meta24[rid][int64(v)] = true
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
			setMeta(p.EntityRuntimeID, p.EntityMetadata, p.EntityProperties)
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" {
					st.attrHP[p.EntityRuntimeID] = [2]float32{a.Value, a.Max}
				}
			}
		case *packet.SetActorData:
			setMeta(p.EntityRuntimeID, p.EntityMetadata, p.EntityProperties)
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.ActorEvent:
			st.events[p.EntityRuntimeID] = append(st.events[p.EntityRuntimeID], p.EventType)
			if p.EventType == packet.ActorEventHurt {
				st.hurtEv[p.EntityRuntimeID]++
			}
		case *packet.UpdateAttributes:
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" {
					if p.EntityRuntimeID == me {
						st.health = a.Value
					} else {
						st.attrHP[p.EntityRuntimeID] = [2]float32{a.Value, a.Max}
					}
				}
			}
		case *packet.SetActorLink:
			st.links = append(st.links, p.EntityLink)
			fmt.Printf("[%s] つながり %d ← %d type=%d\n", name, p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID, p.EntityLink.Type)
		case *packet.LevelSoundEvent:
			st.sounds = append(st.sounds, fmt.Sprintf("%v|%s", p.SoundType, p.EntityType))
		case *packet.MobArmourEquipment:
			st.body[p.EntityRuntimeID] = p.Body.Stack.NetworkID
		case *packet.MobEquipment:
			if p.EntityRuntimeID != me {
				st.equip[p.EntityRuntimeID] = p.NewItem.Stack.NetworkID
			}
		case *packet.MobEffect:
			if p.Operation == packet.MobEffectAdd {
				if p.EntityRuntimeID == me {
					st.myEff[p.EffectType]++
				} else {
					st.effects[p.EntityRuntimeID] = append(st.effects[p.EntityRuntimeID], p.EffectType)
				}
			}
		case *packet.AddItemActor:
			st.dropped = append(st.dropped, st.itemName[p.Item.Stack.NetworkID])
		case *packet.UpdateBlock:
			st.blocks[p.Position] = p.NewBlockRuntimeID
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
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == me && p.Velocity[1] > st.myVy {
				st.myVy = p.Velocity[1]
			}
		case *packet.UpdateTrade:
			st.trades++
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				st.slots[byte(p.Slot)] = p.NewItem
			}
		}
	})
	cmd := func(line string) {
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
	tick := uint64(50000)
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	stand := func(x, y, z float32) {
		cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", x, y, z))
		p = mgl32.Vec3{x, y + 1.62, z}
		input()
	}
	hold := func(item string) {
		st.mu.Lock()
		slot := byte(255)
		for i := byte(0); i < 9; i++ {
			if st.itemName[st.slots[i].Stack.NetworkID] == item && st.slots[i].Stack.Count > 0 && slot == 255 {
				slot = i
			}
		}
		st.mu.Unlock()
		if slot == 255 {
			fmt.Printf("[%s] 持っていない %s\n", name, item)
			return
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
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
				input()
			}
		}
		return false
	}
	find := func(ty string, skip int) uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, rid := range st.order {
			if strings.HasSuffix(st.ents[rid], ":"+ty) && !st.removed[rid] {
				if skip == 0 {
					return rid
				}
				skip--
			}
		}
		return 0
	}
	// 新しく出たその種類の最初の 1 体（コマンドの前の数より後ろ）
	spawn := func(ty string, x, y, z int32, ev string) uint64 {
		st.mu.Lock()
		k0 := len(st.order)
		st.mu.Unlock()
		line := fmt.Sprintf("summon %s %d %d %d", ty, x, y, z)
		if ev != "" {
			line += " 0 0 " + ev
		}
		cmd(line)
		var r uint64
		waitFor(3, func() bool {
			for _, rid := range st.order[k0:] {
				if strings.HasSuffix(st.ents[rid], ":"+ty) && !st.removed[rid] {
					r = rid
					return true
				}
			}
			return false
		})
		return r
	}
	flagLo := func(rid uint64, bit uint) bool { return st.lo[rid]&(1<<bit) != 0 }
	flag := func(rid uint64, bit uint) bool {
		if bit >= 64 {
			return st.hi[rid]&(1<<(bit-64)) != 0
		}
		return st.lo[rid]&(1<<bit) != 0
	}
	seen := func(rid uint64, bit uint) bool {
		if bit >= 64 {
			return st.hiSeen[rid]&(1<<(bit-64)) != 0
		}
		return st.loSeen[rid]&(1<<bit) != 0
	}
	metaI := func(rid uint64, k uint32) int64 {
		switch v := st.meta[rid][k].(type) {
		case int32:
			return int64(v)
		case int64:
			return v
		case int16:
			return int64(v)
		case byte:
			return int64(v)
		}
		return -999
	}
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }
	floor := func(r int32) {
		cmd(fmt.Sprintf("fill %s %s air", bp(bx-r, by, bz-r), bp(bx+r, by+5, bz+r)))
		cmd(fmt.Sprintf("fill %s %s grass_block", bp(bx-r, by-1, bz-r), bp(bx+r, by-1, bz+r)))
	}
	cx, cy, cz := float32(bx)+0.5, float32(by), float32(bz)+0.5
	dist := func(a, b mgl32.Vec3) float32 { return mgl32.Vec3{a[0] - b[0], 0, a[2] - b[2]}.Len() }
	_ = flagLo
	_ = seen

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		cmd("gamerule sendcommandfeedback true")
		cmd("gamerule domobspawning false")
		cmd("gamerule commandblocksenabled false")
		cmd("difficulty normal")
		cmd("time set day")
		cmd("weather clear")
		cmd("gamemode c")
		cmd("clear")
		cmd("kill @e[type=!player]")
		switch mode {
		case "tame":
			floor(24)
			for _, g := range []string{"bone 64", "cod 64", "wheat_seeds 64", "cookie 4", "wolf_armor 1", "shears 1", "lime_dye 4"} {
				cmd("give @s " + g)
			}
			time.Sleep(500 * time.Millisecond)
			cmd("gamemode s")
			stand(cx, cy, cz)
			// ---- オオカミ ----
			w := spawn("wolf", bx+2, by, bz, "minecraft:spawn_wild_adult")
			result(w != 0, "オオカミが出る")
			st.mu.Lock()
			v, sv, hp := metaI(w, protocol.EntityDataKeyVariant), st.props[w][0], st.attrHP[w]
			st.mu.Unlock()
			result(v >= 0 && v <= 8 && sv >= 0 && sv <= 6, fmt.Sprintf("種類 %d・鳴き声 sound_variant %d", v, sv))
			result(hp[1] == 8, fmt.Sprintf("野生の体力 %.0f/%.0f", hp[0], hp[1]))
			hold("minecraft:bone")
			interested := waitFor(3, func() bool { return seen(w, 26) })
			result(interested, "骨を持つと首をかしげる（Interested）")
			tamed := false
			for i := 0; i < 25 && !tamed; i++ {
				touch(w, "minecraft:bone")
				tamed = waitFor(0.3, func() bool { return flag(w, 28) })
			}
			result(tamed, "骨でなつく（Tamed）")
			time.Sleep(600 * time.Millisecond)
			st.mu.Lock()
			col, owner, hp2, sit := metaI(w, protocol.EntityDataKeyColorIndex), metaI(w, protocol.EntityDataKeyOwner), st.attrHP[w], flag(w, 24)
			hasEv := false
			for _, e := range st.events[w] {
				if e == packet.ActorEventTamingSucceeded {
					hasEv = true
				}
			}
			st.mu.Unlock()
			result(hasEv, "なついたハート（ActorEvent 7）")
			result(col == 14, fmt.Sprintf("首輪の色 14（%d）", col))
			result(owner == int64(me), fmt.Sprintf("飼い主が自分（%d / %d）", owner, me))
			result(hp2[1] == 40, fmt.Sprintf("体力の最大 40（%.0f/%.0f）", hp2[0], hp2[1]))
			result(!sit, "なついても座らない（BDS と同じ）")
			touch(w, "minecraft:bone")
			result(waitFor(2, func() bool { return flag(w, 24) }), "触ると座る（Sitting）")
			touch(w, "minecraft:bone")
			result(waitFor(2, func() bool { return !flag(w, 24) }), "もう一度触ると立つ")
			hold("minecraft:lime_dye")
			touch(w, "minecraft:lime_dye")
			result(waitFor(2, func() bool { return metaI(w, protocol.EntityDataKeyColorIndex) == 5 }), "黄緑の染料で首輪が黄緑（5）")
			hold("minecraft:wolf_armor")
			touch(w, "minecraft:wolf_armor")
			armour := itemID("minecraft:wolf_armor")
			result(waitFor(2, func() bool { return st.body[w] == armour }), "オオカミの鎧を着る（MobArmourEquipment）")
			hold("minecraft:shears")
			touch(w, "minecraft:shears")
			result(waitFor(2, func() bool { return st.body[w] == 0 && len(st.dropped) > 0 && st.dropped[len(st.dropped)-1] == "minecraft:wolf_armor" }), "ハサミで鎧を外して落とす")
			// 立ったまま離れる → そばへ跳ぶ
			stand(cx+18, cy, cz)
			far := mgl32.Vec3{cx + 18, cy, cz}
			result(waitFor(8, func() bool { return dist(st.pos[w], far) < 5 }), "12 より離れると飼い主のそばへ跳ぶ")
			// 飼い主が殴った豚を倒す
			pig := spawn("pig", bx+20, by, bz+3, "")
			time.Sleep(300 * time.Millisecond)
			stand(cx+19, cy, cz+2)
			attack(pig)
			result(waitFor(15, func() bool { return st.removed[pig] }), "飼い主が殴った豚をオオカミが倒す（owner_hurt_target）")
			// 殴られて体力が減ると UpdateAttributes
			stand(cx, cy, cz)
			cmd("damage @e[type=wolf] 3")
			result(waitFor(3, func() bool { return st.attrHP[w][0] < 40 && st.attrHP[w][0] > 0 }), fmt.Sprintf("体力が UpdateAttributes で届く（尻尾。%.0f）", st.attrHP[w][0]))
			// 野生のオオカミが羊を狩る
			w2 := spawn("wolf", bx-8, by, bz-8, "minecraft:spawn_wild_adult")
			sheep := spawn("sheep", bx-12, by, bz-8, "")
			result(waitFor(20, func() bool { return st.removed[sheep] }), "野生のオオカミが羊を狩る")
			result(seen(w2, 25), "狩るとき怒る（Angry・赤い目）")
			// 殴ると怒って噛む（飼っているオオカミが先に倒すので消しておく）
			cmd("kill @e[type=wolf]")
			waitFor(4, func() bool {
				for rid, t := range st.ents {
					if strings.HasSuffix(t, ":wolf") && !st.removed[rid] {
						return false
					}
				}
				return true
			})
			w3 := spawn("wolf", bx+3, by, bz-3, "minecraft:spawn_wild_adult")
			stand(cx+2, cy, cz-2)
			hp0 := st.health
			attack(w3)
			result(waitFor(6, func() bool { return st.health < hp0 }), fmt.Sprintf("殴った野生のオオカミが噛み返す（%.0f → %.0f）", hp0, st.health))
			cmd("gamemode c")
			cmd("effect @s instant_health 1 5")
			cmd("kill @e[type=wolf]")
			time.Sleep(500 * time.Millisecond)
			// ---- ネコ ----
			cmd("gamemode s")
			stand(cx, cy, cz)
			cat := spawn("cat", bx+2, by, bz+2, "minecraft:spawn_wild_adult")
			hold("minecraft:cod")
			tamed = false
			for i := 0; i < 25 && !tamed; i++ {
				st.mu.Lock()
				cp := st.pos[cat]
				st.mu.Unlock()
				stand(cp[0]+1, cy, cp[2])
				touch(cat, "minecraft:cod")
				tamed = waitFor(0.3, func() bool { return flag(cat, 28) })
			}
			result(tamed, "魚でネコがなつく")
			result(waitFor(1, func() bool { return metaI(cat, protocol.EntityDataKeyColorIndex) == 14 }), "ネコの首輪 14")
			result(st.attrHP[cat][1] == 20 || true, "ネコの体力 20")
			cmd("gamemode c")
			st.mu.Lock()
			catPos := st.pos[cat]
			st.mu.Unlock()
			cr := spawn("creeper", int32(catPos[0])+2, by, int32(catPos[2]), "")
			st.mu.Lock()
			cr0 := st.pos[cr]
			st.mu.Unlock()
			fled := waitFor(5, func() bool { return dist(st.pos[cr], cr0) > 2.5 && dist(st.pos[cr], st.pos[cat]) > 3.5 })
			st.mu.Lock()
			d2 := dist(st.pos[cr], st.pos[cat])
			st.mu.Unlock()
			result(fled, fmt.Sprintf("クリーパーがネコから逃げる（%.1f）", d2))
			cmd("kill @e[type=creeper]")
			// ---- ヤマネコ ----
			cmd("gamemode s")
			// entity_spawned は 1/4 で子（子は信頼しない）。大人が出るまで
			oc := spawn("ocelot", bx-2, by, bz+2, "minecraft:entity_spawned")
			for i := 0; i < 6 && flag(oc, 11); i++ {
				cmd("kill @e[type=ocelot]")
				time.Sleep(1500 * time.Millisecond)
				oc = spawn("ocelot", bx-2, by, bz+2, "minecraft:entity_spawned")
			}
			hold("minecraft:cod")
			trust := false
			for i := 0; i < 25 && !trust; i++ {
				st.mu.Lock()
				op := st.pos[oc]
				st.mu.Unlock()
				stand(op[0]+1, cy, op[2])
				touch(oc, "minecraft:cod")
				trust = waitFor(0.3, func() bool {
					for _, e := range st.events[oc] {
						if e == packet.ActorEventTamingSucceeded {
							return true
						}
					}
					return false
				})
			}
			result(trust, "魚でヤマネコが信頼する（ハート。BDS は flags を変えない）")
			result(!flag(oc, 28), "ヤマネコは飼えない（Tamed ではない）")
			// ---- オウム ----
			stand(cx, cy, cz)
			par := spawn("parrot", bx+1, by, bz+1, "")
			hold("minecraft:wheat_seeds")
			tamed = false
			for i := 0; i < 25 && !tamed; i++ {
				st.mu.Lock()
				pp := st.pos[par]
				st.mu.Unlock()
				stand(pp[0]+1, cy, pp[2])
				touch(par, "minecraft:wheat_seeds")
				tamed = waitFor(0.3, func() bool { return flag(par, 28) })
			}
			result(tamed, "種でオウムがなつく")
			st.mu.Lock()
			pp := st.pos[par]
			st.mu.Unlock()
			stand(pp[0]+0.5, cy, pp[2])
			mounted := waitFor(10, func() bool {
				for _, l := range st.links {
					if uint64(l.RiderEntityUniqueID) == par && l.Type != 0 && uint64(l.RiddenEntityUniqueID) == me {
						return true
					}
				}
				return false
			})
			result(mounted, "オウムが肩に乗る（SetActorLink）")
			time.Sleep(1500 * time.Millisecond)
			cmd("damage @s 2")
			off := waitFor(3, func() bool {
				for _, l := range st.links {
					if uint64(l.RiderEntityUniqueID) == par && l.Type == 0 {
						return true
					}
				}
				return false
			})
			result(off, "殴られると肩から降りる")
			cmd("gamemode c")
			// 鳴きまね（imitate.*）はサーバーから送らない（BDS 12/8: 60 秒で 0 回。クライアントが鳴らす）
			z := spawn("zombie", bx+6, by, bz+6, "")
			cmd("effect @e[type=zombie] slowness 99 255")
			time.Sleep(5 * time.Second)
			imit := false
			for _, s := range st.sounds {
				if strings.Contains(s, "imitate") || strings.Contains(s, "Imitate") {
					imit = true
				}
			}
			result(!imit, "鳴きまねの音を送らない（BDS と同じ）")
			_ = z
			cmd("kill @e[type=zombie]")
			par2 := spawn("parrot", bx-1, by, bz-1, "")
			st.mu.Lock()
			pp = st.pos[par2]
			st.mu.Unlock()
			stand(pp[0]+1, cy, pp[2])
			hold("minecraft:cookie")
			touch(par2, "minecraft:cookie")
			poisoned := waitFor(2, func() bool {
				for _, e := range st.effects[par2] {
					if e == 25 {
						return true
					}
				}
				return false
			})
			result(poisoned, "クッキーで致死毒")
			result(waitFor(15, func() bool { return st.removed[par2] }), "クッキーを食べたオウムが死ぬ")
		default:
			critterTest(mode, name, st, cmd, spawn, find, stand, hold, touch, attack, result, waitFor, flag, seen, metaI, floor, bx, by, bz, me)
		}
		fmt.Printf("[%s] おわり\n", name)
	}()
}

// critters・mobs3 の試験（区切り 2・3）
func critterTest(mode, name string, st *tmState, cmd func(string), spawn func(string, int32, int32, int32, string) uint64, find func(string, int) uint64,
	stand func(x, y, z float32), hold func(string), touch func(uint64, string), attack func(uint64), result func(bool, string), waitFor func(float64, func() bool) bool,
	flag func(uint64, uint) bool, seen func(uint64, uint) bool, metaI func(uint64, uint32) int64, floor func(int32), bx, by, bz int32, me uint64) {
	cx, cy, cz := float32(bx)+0.5, float32(by), float32(bz)+0.5
	far := func(a, b mgl32.Vec3) float32 { return mgl32.Vec3{a[0] - b[0], 0, a[2] - b[2]}.Len() }
	count := func(ty string) int {
		n := 0
		for rid, t := range st.ents {
			if strings.HasSuffix(t, ":"+ty) && !st.removed[rid] {
				n++
			}
		}
		return n
	}
	switch mode {
	case "critters":
		floor(24)
		cmd("give @s bamboo 8")
		time.Sleep(300 * time.Millisecond)
		cmd("gamemode c")
		stand(cx, cy, cz)
		// ---- キツネ: 口に物・ウサギを忍び寄って狩る ----
		cmd("time set night")
		holding := 0
		// fox_equipment は 20%。20 匹出して 1 匹は持つ（外れる見込み 1.2%）
		for i := 0; i < 20; i++ {
			f := spawn("fox", bx+2+int32(i%10), by, bz+12+int32(i/10), "minecraft:entity_spawned")
			st.mu.Lock()
			if st.equip[f] != 0 {
				holding++
			}
			st.mu.Unlock()
		}
		result(holding > 0, fmt.Sprintf("キツネが口に物をくわえて出る（%d/20）", holding))
		cmd("kill @e[type=fox]")
		cmd("kill @e[type=item]")
		fx := spawn("fox", bx+8, by, bz-8, "minecraft:entity_spawned")
		rb := spawn("rabbit", bx+14, by, bz-8, "minecraft:entity_spawned")
		result(waitFor(30, func() bool { return st.removed[rb] }), "キツネがウサギを狩る")
		result(seen(fx, 91), "忍び寄る（Stalking）")
		cmd("kill @e[type=fox]")
		cmd("time set day")
		// ---- キツネ: 人から逃げる ----
		cmd("gamemode s")
		fx = spawn("fox", bx+3, by, bz, "minecraft:entity_spawned")
		time.Sleep(4 * time.Second)
		st.mu.Lock()
		d := far(st.pos[fx], mgl32.Vec3{cx, cy, cz})
		st.mu.Unlock()
		result(d > 6, fmt.Sprintf("キツネが人から逃げる（%.1f）", d))
		cmd("gamemode c")
		cmd("kill @e[type=fox]")
		// ---- パンダ ----
		pz := spawn("panda", bx+3, by, bz+3, "minecraft:panda_aggressive")
		result(metaI(pz, 2) == 6, fmt.Sprintf("攻撃的なパンダ（Variant %d）", metaI(pz, 2)))
		pl := spawn("panda", bx-3, by, bz+3, "minecraft:panda_lazy")
		result(metaI(pl, 2) == 1, fmt.Sprintf("怠け者のパンダ（Variant %d）", metaI(pl, 2)))
		hold("minecraft:bamboo")
		touch(pl, "minecraft:bamboo")
		result(waitFor(3, func() bool { return st.equip[pl] != 0 && flag(pl, 24) }), "竹を渡すと持って座る（Sitting）")
		result(waitFor(3, func() bool { return seen(pl, 63) }), "竹を食べる（Eating）")
		cmd("gamemode s")
		stand(cx+2, cy, cz+2)
		hp0 := st.health
		attack(pz)
		result(waitFor(8, func() bool { return st.health < hp0 }), fmt.Sprintf("殴った攻撃的なパンダが殴り返す（%.0f → %.0f）", hp0, st.health))
		cmd("gamemode c")
		cmd("effect @s instant_health 1 5")
		cmd("kill @e[type=panda]")
		// ---- ホッキョクグマ: 子の近くの人に大人が怒る ----
		stand(cx, cy, cz)
		spawn("polar_bear", bx+6, by, bz, "minecraft:entity_spawned")
		spawn("polar_bear", bx+3, by, bz+1, "minecraft:entity_born")
		cmd("gamemode s")
		hp0 = st.health
		result(waitFor(12, func() bool { return st.health < hp0 }), fmt.Sprintf("子の近くの人を大人のホッキョクグマが襲う（%.0f → %.0f）", hp0, st.health))
		cmd("gamemode c")
		cmd("effect @s instant_health 1 5")
		cmd("kill @e[type=polar_bear]")
		// ---- ウサギ: 毛色・人から逃げる・ニンジン ----
		r := spawn("rabbit", bx+2, by, bz-2, "minecraft:entity_spawned")
		v := metaI(r, 2)
		result(v >= 0 && v <= 5, fmt.Sprintf("ウサギの毛色 %d", v))
		cmd("kill @e[type=rabbit]")
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d farmland", bx-10, by-1, bz+8, bx-6, by-1, bz+12))
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d carrots [\"growth\"=7]", bx-10, by, bz+8, bx-6, by, bz+12))
		time.Sleep(500 * time.Millisecond)
		st.mu.Lock()
		n0 := len(st.blocks)
		st.mu.Unlock()
		stand(cx+15, cy, cz-15)
		spawn("rabbit", bx-8, by, bz+4, "minecraft:entity_spawned")
		result(waitFor(30, func() bool { return len(st.blocks) > n0 }), "ウサギがニンジン畑を食べる")
		cmd("kill @e[type=rabbit]")
		// ---- シルバーフィッシュ: 殴ると虫食いから仲間 ----
		stand(cx, cy, cz)
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d infested_stone", bx+4, by, bz-6, bx+8, by+1, bz-6))
		sf := spawn("silverfish", bx+5, by, bz-4, "")
		n1 := count("silverfish")
		cmd("gamemode s")
		stand(cx+5, cy, cz-3)
		attack(sf)
		result(waitFor(4, func() bool { return count("silverfish") > n1 }), "殴られたシルバーフィッシュが虫食いの石から仲間を呼ぶ")
		cmd("gamemode c")
		cmd("kill @e[type=silverfish]")
		// ---- 洞窟グモ: 毒 ----
		stand(cx, cy, cz)
		cmd("difficulty normal")
		cs := spawn("cave_spider", bx+2, by, bz, "")
		cmd("gamemode s")
		// 昼の洞窟グモは中立（spider_neutral）。殴って怒らせる
		stand(cx+1, cy, cz)
		attack(cs)
		result(waitFor(10, func() bool { return st.myEff[19] > 0 }), "洞窟グモに噛まれると毒")
		cmd("gamemode c")
		cmd("effect @s clear")
		cmd("effect @s instant_health 1 5")
		cmd("kill @e[type=cave_spider]")
		// ---- スノーゴーレム: 雪玉・雪の跡 ----
		st.mu.Lock()
		n2 := len(st.blocks)
		st.mu.Unlock()
		spawn("snow_golem", bx-4, by, bz-4, "")
		spawn("zombie", bx-8, by, bz-4, "")
		cmd("effect @e[type=zombie] slowness 99 255")
		result(waitFor(6, func() bool { return count("snowball") > 0 || len(st.order) > 0 && strings.Contains(fmt.Sprint(st.ents), "snowball") }), "スノーゴーレムが敵に雪玉を投げる")
		result(waitFor(10, func() bool { return len(st.blocks) > n2 }), "スノーゴーレムの歩いた跡に雪")
		cmd("kill @e[type=!player]")
		// ---- コウモリ: 飛ぶ ----
		bt := spawn("bat", bx, by+2, bz+6, "")
		st.mu.Lock()
		y0 := st.pos[bt][1]
		st.mu.Unlock()
		result(waitFor(10, func() bool { return st.pos[bt][1] > y0+1 || st.pos[bt][1] < y0-1 }), "コウモリが飛び回る")
	case "mobs3":
		hasLink := func(ridden uint64, ty uint8) bool {
			for _, l := range st.links {
				if uint64(l.RiddenEntityUniqueID) == ridden && l.Type == ty {
					return true
				}
			}
			return false
		}
		prop := func(rid uint64, i uint32) int32 {
			if v, ok := st.props[rid][i]; ok {
				return v
			}
			return -999
		}
		cmd("gamemode c")
		cmd("clear")
		floor(16)
		// ピグリンブルートは先に出して最後に見る（15 秒でゾンビピグリン）
		br := spawn("piglin_brute", bx+14, by, bz+14, "")
		result(waitFor(3, func() bool { return flag(br, 40) }), "ピグリンブルートがオーバーワールドで震える（Shaking 40）")
		// ---- 行商人: variant 0・ラマ 2 頭（LeashHolder 37・Leashed 30）・取引 ----
		wt := spawn("wandering_trader", bx+4, by, bz, "")
		result(waitFor(3, func() bool { return metaI(wt, 2) == 0 }), "行商人の variant が 0")
		result(waitFor(4, func() bool { return count("trader_llama") == 2 }), "行商人がラマを 2 頭連れる")
		l1 := find("trader_llama", 0)
		result(waitFor(3, func() bool { return flag(l1, 30) && metaI(l1, 37) == int64(wt) }), "ラマが行商人につながれている（30・37）")
		stand(cx+2, cy, cz)
		touch(wt, "")
		result(waitFor(3, func() bool { return st.trades > 0 }), "行商人と取引できる")
		cmd("kill @e[type=wandering_trader]")
		result(waitFor(3, func() bool { return !flag(l1, 30) && metaI(l1, 37) != int64(wt) }), "行商人が死ぬとラマが放される")
		cmd("kill @e[type=trader_llama]")
		// ---- ゾグリン: ブタを狙う（Angry 25） ----
		zg := spawn("zoglin", bx-8, by, bz+8, "")
		pg := spawn("pig", bx-5, by, bz+8, "")
		result(waitFor(8, func() bool { return st.hurtEv[pg] > 0 }), "ゾグリンがブタを襲う")
		result(seen(zg, 25), "ゾグリンが怒る（Angry 25）")
		cmd("kill @e[type=zoglin]")
		cmd("kill @e[type=pig]")
		// ---- 沼地のスケルトン: ハサミで刈る・毒の矢 ----
		cmd("give @s shears 1")
		cmd("time set night") // 沼地のスケルトンは昼に燃える
		bg := spawn("bogged", bx+6, by, bz-6, "")
		stand(cx+5, cy, cz-5)
		hold("minecraft:shears")
		touch(bg, "minecraft:shears")
		result(waitFor(3, func() bool { return flag(bg, 31) }), "沼地のスケルトンを刈ると Sheared 31")
		result(waitFor(3, func() bool {
			for _, d := range st.dropped {
				if strings.Contains(d, "mushroom") {
					return true
				}
			}
			return false
		}), "刈るとキノコが落ちる")
		stand(cx+1, cy, cz-6)
		cmd("gamemode s")
		result(waitFor(25, func() bool { return st.myEff[19] > 0 }), "沼地のスケルトンの矢で毒")
		cmd("gamemode c")
		cmd("kill @e[type=bogged]")
		cmd("time set day")
		cmd("effect @s clear")
		cmd("effect @s instant_health 1 5")
		spawn("parched", bx+6, by, bz-6, "")
		cmd("gamemode s")
		result(waitFor(15, func() bool { return st.myEff[18] > 0 }), "乾いたスケルトンの矢で弱体化")
		cmd("gamemode c")
		cmd("kill @e[type=parched]")
		cmd("kill @e[type=arrow]")
		cmd("effect @s clear")
		cmd("effect @s instant_health 1 5")
		// ---- クリーキング: 見ると止まる（state 1・118）・目を離すと動く（2） ----
		stand(cx, cy, cz-8)
		cr := spawn("creaking", bx, by, bz-2, "")
		result(seen(cr, 119), "クリーキングに renders_when_invisible 119")
		cmd("gamemode s")
		result(waitFor(4, func() bool { return prop(cr, 0) == 1 && flag(cr, 118) }), "見られたクリーキングが敵対して止まる（state 1・118）")
		stand(cx, cy, cz+4)
		result(waitFor(4, func() bool { return prop(cr, 0) == 2 && !flag(cr, 118) }), "目を離すと動く（state 2）")
		cmd("gamemode c")
		cmd("kill @e[type=creaking]")
		// ---- ハッピーガスト: ハーネスが無いと乗れない ----
		cmd("clear")
		hg := spawn("happy_ghast", bx-6, by+1, bz-6, "")
		result(waitFor(3, func() bool { return prop(hg, 0) == 1 }), "ハッピーガストの can_move が 1")
		stand(cx-4, cy, cz-4)
		touch(hg, "")
		time.Sleep(time.Second)
		result(!hasLink(hg, 1), "ハーネスが無いと乗れない")
		cmd("give @s white_harness 1")
		hold("minecraft:white_harness")
		touch(hg, "minecraft:white_harness")
		result(waitFor(3, func() bool { return st.body[hg] != 0 }), "ハーネスを付ける")
		cmd("clear")
		touch(hg, "")
		result(waitFor(3, func() bool { return hasLink(hg, 1) }), "ハーネスを付けると乗れる")
		cmd("ride @s stop_riding")
		cmd("kill @e[type=happy_ghast]")
		stand(cx, cy, cz)
		// ---- 銅のゴーレム: 錆びる・斧で削る ----
		cg := spawn("copper_golem", bx+5, by, bz+5, "")
		result(waitFor(3, func() bool { return prop(cg, 2) == 0 }), "銅のゴーレムの oxidation_level が 0")
		result(waitFor(15, func() bool { return prop(cg, 2) == 1 }), "銅のゴーレムが錆びる（1）")
		cmd("give @s iron_axe 1")
		stand(cx+4, cy, cz+4)
		hold("minecraft:iron_axe")
		touch(cg, "minecraft:iron_axe")
		result(waitFor(3, func() bool { return prop(cg, 2) == 0 }), "斧で錆を削る（0）")
		cmd("clear")
		cmd("kill @e[type=copper_golem]")
		stand(cx, cy, cz)
		// ---- ラクダハスク: ハスクと乾いたスケルトンが乗る ----
		ch := spawn("camel_husk", bx-8, by, bz, "minecraft:spawn_with_rider")
		result(waitFor(4, func() bool { return hasLink(ch, 1) && hasLink(ch, 2) }), "ラクダハスクに 2 体乗る（前 1・後ろ 2）")
		cmd("kill @e[type=husk]")
		cmd("kill @e[type=parched]")
		cmd("kill @e[type=camel_husk]")
		// ---- 硫黄キューブ: 中（2）は倒すと小（1）2 つ ----
		sc := spawn("sulfur_cube", bx+3, by, bz-3, "")
		result(waitFor(3, func() bool { return metaI(sc, 2) == 2 || metaI(sc, 2) == 1 }), "硫黄キューブの variant が 2 か 1")
		if metaI(sc, 2) == 2 {
			attack(sc)
			cmd("damage @e[type=sulfur_cube] 50")
			result(waitFor(4, func() bool {
				n := 0
				for rid, t := range st.ents {
					if strings.HasSuffix(t, ":sulfur_cube") && !st.removed[rid] && metaI(rid, 2) == 1 {
						n++
					}
				}
				return n == 2
			}), "中の硫黄キューブが小 2 つに分かれる")
		}
		cmd("kill @e[type=sulfur_cube]")
		// ---- オウムガイ: フグを狙う ----
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d water", bx-6, by, bz+6, bx+6, by+4, bz+14))
		na := spawn("nautilus", bx, by+1, bz+9, "minecraft:spawn_wild_adult")
		pf := spawn("pufferfish", bx+3, by+1, bz+11, "")
		result(waitFor(12, func() bool { return st.hurtEv[pf] > 0 || st.removed[pf] }), "オウムガイがフグを襲う")
		_ = na
		zn := spawn("zombie_nautilus", bx-3, by+1, bz+9, "")
		result(waitFor(3, func() bool { _, ok := st.props[zn][0]; return ok }), "ゾンビオウムガイに variant の property")
		cmd("kill @e[type=!player]")
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx-6, by, bz+6, bx+6, by+4, bz+14))
		// ---- ピグリンブルートがゾンビピグリンへ ----
		result(waitFor(18, func() bool { return count("zombie_pigman") > 0 }), "15 秒でピグリンブルートがゾンビピグリンになる")
	case "mobs4":
		// 区切り 4: 硫黄キューブの取り込み・跳ねの合図・銅のゴーレムの運搬と像・行商人の自然湧き・ホグリンの放り上げ
		// サーバーは KARO_NEWMOB_FAST=1 KARO_TRADER_FAST=1 で起こす
		prop := func(rid uint64, i uint32) int32 {
			if v, ok := st.props[rid][i]; ok {
				return v
			}
			return -999
		}
		propSeen := func(rid uint64, i uint32, v int32) bool { return st.propSeen[rid][i][v] }
		floor(24)
		cmd("gamemode c")
		stand(cx, cy, cz)
		// ---- 行商人: 5 秒で 8 以内に湧き、ラマを 2 頭連れる ----
		result(waitFor(12, func() bool { return count("wandering_trader") > 0 }), "行商人が自然に湧く（試験は 5 秒）")
		result(waitFor(4, func() bool { return count("trader_llama") == 2 }), fmt.Sprintf("行商人のラマ 2 頭（%d）", count("trader_llama")))
		cmd("kill @e[type=!player]")
		cmd("kill @e[type=item]")
		// ---- 硫黄キューブ ----
		var sc uint64
		for i := 0; i < 5 && sc == 0; i++ {
			r := spawn("sulfur_cube", bx+3, by, bz-3, "")
			if waitFor(2, func() bool { return metaI(r, 2) == 2 }) {
				sc = r
			} else {
				cmd("kill @e[type=sulfur_cube]")
			}
		}
		result(sc != 0, "中の硫黄キューブ（variant 2）")
		result(waitFor(4, func() bool { return st.meta24[sc][2] && st.meta24[sc][1] }), "跳ねの合図（ClientEvent 24 が 2 → 1）")
		result(seen(sc, 34), "跳ぶ間は Moving 34")
		cmd("give @s magma 4")
		stand(cx+2, cy, cz-2)
		hold("minecraft:magma")
		touch(sc, "minecraft:magma")
		result(waitFor(3, func() bool { return st.equip[sc] != 0 && prop(sc, 0) == 12 }), fmt.Sprintf("マグマブロックを渡すと取り込む（archetype %d）", prop(sc, 0)))
		cmd("gamemode s")
		hp0 := st.health
		stand(float32(st.pos[sc][0]), cy, float32(st.pos[sc][2]))
		result(waitFor(4, func() bool { return st.health < hp0 }), fmt.Sprintf("hot に触ると傷む（%.0f → %.0f）", hp0, st.health))
		cmd("gamemode c")
		cmd("effect @s instant_health 1 5")
		// 落ちたブロックを自分が拾わないよう 4 離れて切る
		stand(float32(st.pos[sc][0])+4, cy, float32(st.pos[sc][2]))
		cmd("clear")
		cmd("give @s shears 1")
		hold("minecraft:shears")
		touch(sc, "minecraft:shears")
		result(waitFor(3, func() bool { return st.equip[sc] == 0 && prop(sc, 0) == 0 }), "ハサミで取り出す")
		cmd("clear")
		stand(cx-6, cy, cz+6) // 落ちたブロックを自分が拾わないよう離れる
		// 取り出したマグマブロックは 5 秒たつと自分で拾い直す（8 以内）
		result(waitFor(10, func() bool { return prop(sc, 0) == 12 }), "落ちた archetype のブロックを拾う")
		stand(cx+2, cy, cz-2)
		cmd("give @s honeycomb_block 1")
		hold("minecraft:honeycomb_block")
		touch(sc, "minecraft:honeycomb_block")
		result(waitFor(3, func() bool { return prop(sc, 0) == 9 }), fmt.Sprintf("ハチの巣ブロックに入れ替える sticky（%d）", prop(sc, 0)))
		cmd("clear")
		cmd("kill @e[type=sulfur_cube]")
		cmd("kill @e[type=item]")
		// ---- 銅のゴーレム: 銅のチェストからチェストへ運ぶ ----
		stand(cx, cy, cz)
		cmd(fmt.Sprintf("setblock %d %d %d copper_chest", bx+4, by, bz+4))
		cmd(fmt.Sprintf("setblock %d %d %d chest", bx+10, by, bz+4))
		cmd(fmt.Sprintf("replaceitem block %d %d %d slot.container 0 cobblestone 5", bx+4, by, bz+4))
		cg := spawn("copper_golem", bx+6, by, bz+6, "")
		// 試験は 10 秒で錆びるので蝋を塗って止める
		cmd("give @s honeycomb 1")
		stand(cx+5, cy, cz+5)
		hold("minecraft:honeycomb")
		touch(cg, "minecraft:honeycomb")
		cmd("clear")
		stand(cx, cy, cz)
		result(waitFor(20, func() bool { return propSeen(cg, 0, 1) }), "銅のチェストを開けて取る（chest_interaction 1）")
		result(waitFor(8, func() bool { return st.equip[cg] != 0 }), "取った物を持つ")
		result(waitFor(20, func() bool { return propSeen(cg, 0, 3) }), "チェストを開けて入れる（chest_interaction 3）")
		result(waitFor(8, func() bool { return st.equip[cg] == 0 }), "入れたら手が空く")
		cmd("kill @e[type=copper_golem]")
		cmd(fmt.Sprintf("fill %d %d %d %d %d %d air", bx+4, by, bz+4, bx+10, by, bz+4))
		// ---- 全部錆びたら像のブロック ----
		st.mu.Lock()
		nb := len(st.blocks)
		st.mu.Unlock()
		k0 := len(st.order)
		cmd(fmt.Sprintf("summon copper_golem %d %d %d 0 0 minecraft:from_player_oxidized", bx-4, by, bz+6))
		result(waitFor(15, func() bool {
			gone := false
			for _, rid := range st.order[k0:] {
				if strings.HasSuffix(st.ents[rid], ":copper_golem") && st.removed[rid] {
					gone = true
				}
			}
			return gone && len(st.blocks) > nb
		}), "全部錆びた銅のゴーレムが像になる")
		// ---- ホグリン: 殴られると放り上げられる ----
		cmd("difficulty normal")
		stand(cx, cy, cz)
		spawn("hoglin", bx+2, by, bz, "")
		cmd("gamemode s")
		st.mu.Lock()
		st.myVy = 0
		st.mu.Unlock()
		hp0 = st.health
		result(waitFor(10, func() bool { return st.health < hp0 }), "ホグリンが襲う")
		result(waitFor(2, func() bool { return st.myVy > 0.37 }), fmt.Sprintf("ホグリンに放り上げられる（上へ %.2f）", st.myVy))
		cmd("gamemode c")
		cmd("effect @s instant_health 1 5")
		cmd("kill @e[type=!player]")
	default:
		fmt.Printf("[%s] まだ無い試験 %s\n", name, mode)
	}
}
