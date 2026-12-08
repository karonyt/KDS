package main

// ウィザー・ガーディアンの試験（KARO の mobs/wither.rs・guardian.rs。12/7）。サーバーは KARO_NEWMOB_FAST=1 で起こす（エルダーの呪いを 5 秒おきに）。
//   wither  : ソウルサンドの T 字に頭 2 つ（/setblock）→ 3 つ目を手で置く → 形が消えてウィザーが出る（InvulnerableTicks > 0・ボスバー）
//             → 出終わり（48 = 0・爆発）→ サバイバルで頭が自分を向く（49 = 自分）・頭蓋骨が飛んできてウィザーの効果
//             → 近くの牛が頭蓋骨で死ぬとウィザーローズ → 半分以下で AerialAttack 0・ウィザースケルトン 3 体・投げ物が効かない
//             → /kill で 10 秒倒れてからネザースター・ボスバーが消える（BDS で撮った流れ）。
//   guardian: 水の箱でガーディアンが自分を狙う（actor data 6 = 自分）→ 80 tick で当たる（体力が減る・6 が 0 へ）
//             → 間に壁で外れる → 陸ではねる → 止まっているのを殴るとトゲ → エルダーの呪い（採掘速度低下 III・LevelEvent 2006）
//             → プレイヤーが倒したエルダーはぬれたスポンジを落とす。

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type bossState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	pos      map[uint64]mgl32.Vec3
	meta     map[uint64]map[uint32]any
	seen     map[uint64]map[uint32]map[string]bool // 一度でも来た値
	flags    map[uint64]int64
	bars     []string
	barHP    float32
	blocks   map[[3]int32]string
	effects  map[int32]int32 // 効果 → 強さ
	events   map[int32]int   // LevelEvent
	sounds   map[string]int
	dropped  []string
	removed  map[uint64]bool
	health   float32
	hurtLog  []float32
	itemName map[int32]string
	blockRID map[uint32]string
	raw      map[[3]int32]uint32
}

func bossTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &bossState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, meta: map[uint64]map[uint32]any{}, seen: map[uint64]map[uint32]map[string]bool{}, flags: map[uint64]int64{},
		blocks: map[[3]int32]string{}, effects: map[int32]int32{}, events: map[int32]int{}, sounds: map[string]int{}, removed: map[uint64]bool{}, health: 20, itemName: map[int32]string{}, blockRID: map[uint32]string{}, raw: map[[3]int32]uint32{}}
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
	myUID := gd.EntityUniqueID
	putMeta := func(rid uint64, m protocol.EntityMetadata) {
		if st.meta[rid] == nil {
			st.meta[rid] = map[uint32]any{}
			st.seen[rid] = map[uint32]map[string]bool{}
		}
		for k, v := range m {
			st.meta[rid][k] = v
			if st.seen[rid][k] == nil {
				st.seen[rid][k] = map[string]bool{}
			}
			st.seen[rid][k][fmt.Sprint(v)] = true
		}
		if f, ok := m[protocol.EntityDataKeyFlags].(int64); ok {
			st.flags[rid] = f
		}
	}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.pos[p.EntityRuntimeID] = p.Position
			putMeta(p.EntityRuntimeID, p.EntityMetadata)
			if !strings.Contains(p.EntityType, "skull") {
				fmt.Printf("[%s] 出た %s rid=%d 位置 %.1f,%.1f,%.1f\n", name, p.EntityType, p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2])
			}
		case *packet.SetActorData:
			putMeta(p.EntityRuntimeID, p.EntityMetadata)
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.BossEvent:
			st.bars = append(st.bars, fmt.Sprintf("%d:%s:%.2f", p.EventType, p.BossBarTitle, p.HealthPercentage))
			if p.EventType == packet.BossEventShow || p.EventType == packet.BossEventHealthPercentage {
				st.barHP = p.HealthPercentage
			}
		case *packet.UpdateBlock:
			q := [3]int32{p.Position.X(), p.Position.Y(), p.Position.Z()}
			st.raw[q] = p.NewBlockRuntimeID
			st.blocks[q] = st.blockRID[p.NewBlockRuntimeID]
		case *packet.MobEffect:
			if p.EntityRuntimeID == me && p.Operation != packet.MobEffectRemove {
				st.effects[p.EffectType] = p.Amplifier
				fmt.Printf("[%s] 効果 %d 強さ %d（%d tick）\n", name, p.EffectType, p.Amplifier, p.Duration)
			}
		case *packet.LevelEvent:
			st.events[p.EventType]++
		case *packet.LevelSoundEvent:
			st.sounds[p.EntityType+"/"+fmt.Sprint(p.SoundType)]++
		case *packet.AddItemActor:
			n := st.itemName[p.Item.Stack.NetworkID]
			st.dropped = append(st.dropped, n)
			fmt.Printf("[%s] 物が出た %s×%d\n", name, n, p.Item.Stack.Count)
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == me {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						if a.Value < st.health {
							st.hurtLog = append(st.hurtLog, st.health-a.Value)
						}
						st.health = a.Value
					}
				}
			}
		}
	})
	ok, ng := 0, 0
	check := func(cond bool, what string) {
		if cond {
			ok++
			fmt.Printf("[%s] OK %s\n", name, what)
		} else {
			ng++
			fmt.Printf("[%s] NG %s\n", name, what)
		}
	}
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(200 * time.Millisecond)
	}
	waitFor := func(secs float64, f func() bool) bool {
		end := time.Now().Add(time.Duration(secs * float64(time.Second)))
		for time.Now().Before(end) {
			st.mu.Lock()
			r := f()
			st.mu.Unlock()
			if r {
				return true
			}
			time.Sleep(100 * time.Millisecond)
		}
		return false
	}
	find := func(ty string) uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		var best uint64
		for r, t := range st.ents {
			if t == ty && !st.removed[r] && r > best {
				best = r
			}
		}
		return best
	}
	p := gd.PlayerPosition
	feet := mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
	bx, by, bz := int32(feet[0])+6, int32(feet[1]), int32(feet[2])
	if v := os.Getenv("KARO_TNT_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
	tick := uint64(40000)
	stand := mgl32.Vec3{float32(bx) - 5.5, float32(by) + 1.62, float32(bz) + 0.5}
	var smu sync.Mutex
	stop := make(chan struct{})
	go func() {
		for {
			select {
			case <-stop:
				return
			default:
			}
			smu.Lock()
			q := stand
			smu.Unlock()
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: q, Tick: tick, Yaw: -90, HeadYaw: -90, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}()
	setStand := func(q mgl32.Vec3) {
		smu.Lock()
		stand = q
		smu.Unlock()
		cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", q[0], q[1]-1.62, q[2]))
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamemode creative")
	cmd("/difficulty normal")
	cmd("/gamerule domobspawning false")
	cmd("/gamerule mobgriefing true")
	cmd(fmt.Sprintf("/fill %s %s stone", at(-14, -1, -12), at(20, -1, 12)))
	cmd(fmt.Sprintf("/fill %s %s air", at(-14, 0, -12), at(20, 14, 12)))
	cmd("/kill @e[type=!player]")
	setStand(stand)
	time.Sleep(800 * time.Millisecond)

	// ブロックの番号を覚える（離れた所に置いて UpdateBlock の番号を見る）
	learn := func(block string) {
		q := [3]int32{bx - 12, by, bz - 10}
		if block == "air" {
			// 空気の所に空気は noChange で届かないので、先に石を置く
			cmd(fmt.Sprintf("/setblock %d %d %d stone", q[0], q[1], q[2]))
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			delete(st.raw, q)
			st.mu.Unlock()
		}
		cmd(fmt.Sprintf("/setblock %d %d %d %s", q[0], q[1], q[2], block))
		var rid uint32
		waitFor(2, func() bool {
			r, ok := st.raw[q]
			rid = r
			return ok
		})
		st.mu.Lock()
		st.blockRID[rid] = "minecraft:" + block
		delete(st.raw, q)
		st.mu.Unlock()
	}
	learn("wither_rose")
	learn("air")
	if mode == "wither" {
		cmd(fmt.Sprintf("/setblock %s soul_sand", at(0, 0, 0)))
		cmd(fmt.Sprintf("/fill %s %s soul_soil", at(0, 1, -1), at(0, 1, 1)))
		cmd(fmt.Sprintf("/setblock %s wither_skeleton_skull", at(0, 2, -1)))
		cmd(fmt.Sprintf("/setblock %s wither_skeleton_skull", at(0, 2, 1)))
		time.Sleep(400 * time.Millisecond)
		check(find("minecraft:wither") == 0, "頭 2 つではまだ出ない")
		// 3 つ目を手で置く（胴の上の面をクリック）
		cmd("/clear @s")
		cmd("/give @s wither_skeleton_skull 1")
		time.Sleep(500 * time.Millisecond)
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{bx, by + 1, bz}, BlockFace: 1, Position: stand, HotBarSlot: 0,
			ClickedPosition: mgl32.Vec3{0.5, 1, 0.5},
			HeldItem:        protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:wither_skeleton_skull")}, Count: 1}},
		}})
		check(waitFor(3, func() bool {
			for _, t := range st.ents {
				if t == "minecraft:wither" {
					return true
				}
			}
			return false
		}), "3 つ目の頭でウィザーが出た")
		w := find("minecraft:wither")
		inv := func() int32 {
			st.mu.Lock()
			defer st.mu.Unlock()
			v, _ := st.meta[w][48].(int32)
			return v
		}
		check(inv() > 100, fmt.Sprintf("出てくる間（InvulnerableTicks %d）", inv()))
		check(waitFor(2, func() bool { return len(st.bars) > 0 && strings.HasPrefix(st.bars[0], "0:") }), "ボスバーが出た "+strings.Join(st.bars, " "))
		st.mu.Lock()
		cleared := 0
		for _, q := range [][3]int32{{bx, by, bz}, {bx, by + 1, bz - 1}, {bx, by + 1, bz}, {bx, by + 2, bz + 1}} {
			if n, ok := st.blocks[q]; ok && n == "minecraft:air" {
				cleared++
			}
		}
		st.mu.Unlock()
		check(cleared >= 3, fmt.Sprintf("形のブロックが消えた（%d/4）", cleared))
		// 動かない（出てくる間）
		p0 := st.pos[w]
		time.Sleep(2 * time.Second)
		st.mu.Lock()
		p1 := st.pos[w]
		st.mu.Unlock()
		check(p0.Sub(p1).Len() < 0.2, "出てくる間は動かない")
		cmd(fmt.Sprintf("/summon cow %s", at(4, 0, 6)))
		check(waitFor(12, func() bool { v, _ := st.meta[w][48].(int32); return v == 0 && st.events[2025] > 0 }), "出終わり（48 = 0）と爆発")
		check(st.barHP > 0.9, fmt.Sprintf("出終わりのボスバーはほぼ満タン %.2f", st.barHP))
		// サバイバルで狙われる
		cmd("/effect @s resistance 200 4 true")
		cmd("/effect @s instant_health 1 10 true")
		cmd("/gamemode survival")
		uidStr := fmt.Sprint(myUID)
		check(waitFor(8, func() bool { return st.seen[w][49][uidStr] || st.seen[w][50][uidStr] || st.seen[w][51][uidStr] }), "頭が自分を向く（49〜51 = 自分）")
		check(waitFor(8, func() bool {
			for _, t := range st.ents {
				if t == "minecraft:wither_skull" {
					return true
				}
			}
			return false
		}), "黒い頭蓋骨を撃つ")
		check(waitFor(10, func() bool { _, ok := st.effects[20]; return ok }), "頭蓋骨が当たってウィザーの効果")
		check(waitFor(15, func() bool {
			for _, n := range st.blocks {
				if n == "minecraft:wither_rose" {
					return true
				}
			}
			for _, n := range st.dropped {
				if n == "minecraft:wither_rose" {
					return true
				}
			}
			return false
		}), "ウィザーで死んだ牛の所にウィザーローズ")
		cmd("/gamemode creative")
		// 半分以下で鎧
		cmd("/damage @e[type=wither] 400")
		check(waitFor(3, func() bool { return st.seen[w][52]["0"] }), "半分以下で AerialAttack（52）が 0")
		check(waitFor(3, func() bool {
			n := 0
			for _, t := range st.ents {
				if t == "minecraft:wither_skeleton" {
					n++
				}
			}
			return n >= 3
		}), "半分以下でウィザースケルトン 3 体")
		hp := st.barHP
		cmd("/damage @e[type=wither] 20 projectile")
		time.Sleep(1200 * time.Millisecond)
		st.mu.Lock()
		hp2 := st.barHP
		st.mu.Unlock()
		check(hp2 >= hp-0.005, fmt.Sprintf("鎧の間は投げ物が効かない（%.3f → %.3f）", hp, hp2))
		cmd("/kill @e[type=wither]")
		check(waitFor(3, func() bool { v, _ := st.meta[w][48].(int32); return v > 150 }), "倒れる間（48 をもう一度数える）")
		st.mu.Lock()
		early := false
		for _, n := range st.dropped {
			early = early || n == "minecraft:nether_star"
		}
		st.mu.Unlock()
		check(!early, "倒れ始めではまだ落とさない")
		check(waitFor(14, func() bool {
			for _, n := range st.dropped {
				if n == "minecraft:nether_star" {
					return true
				}
			}
			return false
		}), "ネザースターを落とす")
		check(waitFor(3, func() bool { return len(st.bars) > 0 && strings.HasPrefix(st.bars[len(st.bars)-1], "2:") }), "ボスバーが消えた")
	}

	if mode == "guardian" {
		cmd(fmt.Sprintf("/fill %s %s glass", at(-14, -1, -8), at(14, 8, 8)))
		cmd(fmt.Sprintf("/fill %s %s water", at(-13, 0, -7), at(13, 7, 7)))
		time.Sleep(600 * time.Millisecond)
		setStand(mgl32.Vec3{float32(bx) - 5.5, float32(by) + 2 + 1.62, float32(bz) + 0.5})
		cmd("/effect @s water_breathing 300 0 true")
		cmd("/gamemode survival")
		time.Sleep(300 * time.Millisecond)
		cmd(fmt.Sprintf("/summon guardian %s", at(3, 2, 0)))
		g := uint64(0)
		waitFor(3, func() bool {
			for r, t := range st.ents {
				if t == "minecraft:guardian" {
					g = r
				}
			}
			return g != 0
		})
		uidStr := fmt.Sprint(myUID)
		t0 := time.Now()
		check(waitFor(4, func() bool { return st.seen[g][6][uidStr] }), "ガーディアンが自分を狙う（actor data 6 = 自分）")
		t1 := time.Now()
		h0 := st.health
		check(waitFor(6, func() bool { return len(st.hurtLog) > 0 }), "溜めのあとレーザーが当たる")
		el := time.Since(t1)
		check(el > 3*time.Second && el < 5*time.Second, fmt.Sprintf("溜めは約 4 秒（%.1f 秒・狙うまで %.1f 秒）", el.Seconds(), t1.Sub(t0).Seconds()))
		st.mu.Lock()
		dealt := h0 - st.health
		st.mu.Unlock()
		check(dealt >= 4.5 && dealt <= 6.5, fmt.Sprintf("レーザーの傷 %.1f（魔法 1 のあと攻撃 5。Java と同じく後の傷は差だけ入るので 5）", dealt))
		check(waitFor(2, func() bool { v, _ := st.meta[g][6].(int64); return v == 0 }), "当てたら 6 を 0 に戻す")
		// 間に壁 → 外れる
		check(waitFor(6, func() bool { v, _ := st.meta[g][6].(int64); return v != 0 }), "もう一度狙う")
		n := len(st.hurtLog)
		cmd(fmt.Sprintf("/fill %s %s stone", at(-1, 0, -7), at(-1, 7, 7)))
		check(waitFor(3, func() bool { v, _ := st.meta[g][6].(int64); return v == 0 }), "壁で見えなくなると外れる（6 = 0）")
		time.Sleep(4 * time.Second)
		check(len(st.hurtLog) == n, "外れたら当たらない")
		cmd("/kill @e[type=guardian]")
		// 陸ではねる
		cmd(fmt.Sprintf("/summon guardian %s", at(0, 9, 10)))
		var lg uint64
		waitFor(3, func() bool {
			for r, t := range st.ents {
				if t == "minecraft:guardian" && r != g && !st.removed[r] {
					lg = r
				}
			}
			return lg != 0
		})
		// 落ちて地面に着いたあと、上へはねる（いちばん低い所からの上がり）
		minY, bounce := float32(1e9), float32(0)
		waitFor(8, func() bool {
			y := st.pos[lg].Y()
			if y < minY {
				minY = y
			}
			if y-minY > bounce {
				bounce = y - minY
			}
			return false
		})
		check(bounce > 0.3, fmt.Sprintf("陸のガーディアンがはねる（いちばん低い所 %.2f から %.2f 上がった）", minY, bounce))
		cmd("/kill @e[type=guardian]")
		// トゲ: 近くに出して止まっているのを殴る（クリエイティブでは傷を受けないのでサバイバル）
		cmd(fmt.Sprintf("/fill %s %s water", at(-1, 0, -7), at(-1, 7, 7)))
		cmd(fmt.Sprintf("/summon guardian %s", stringsF(stand[0]+1.5, stand[1]-1.62, stand[2])))
		var tg uint64
		waitFor(3, func() bool {
			for r, t := range st.ents {
				if t == "minecraft:guardian" && !st.removed[r] && r != g && r != lg {
					tg = r
				}
			}
			return tg != 0
		})
		// 泳いでいる間はトゲを引っ込めるので、止まっている時に当たるまで何度か殴る（1 秒おき・8 回まで）
		spiked := false
		n = len(st.hurtLog)
		for i := 0; i < 8 && !spiked; i++ {
			cmd("/effect @s instant_health 1 10 true")
			time.Sleep(600 * time.Millisecond)
			cmd(fmt.Sprintf("/tp @e[type=guardian] %s", stringsF(stand[0]+1.5, stand[1]-1.62, stand[2])))
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{TargetEntityRuntimeID: tg, ActionType: protocol.UseItemOnEntityActionAttack, Position: stand}})
			spiked = waitFor(1, func() bool { return len(st.hurtLog) > n })
		}
		check(spiked, "止まっているガーディアンを殴るとトゲ")
		cmd("/kill @e[type=guardian]")
		// エルダー
		cmd("/effect @s clear")
		cmd("/effect @s water_breathing 300 0 true")
		cmd(fmt.Sprintf("/summon elder_guardian %s", at(4, 2, 0)))
		check(waitFor(12, func() bool { return st.effects[4] == 2 && st.events[2006] > 0 }), "エルダーの呪い（採掘速度低下 III・LevelEvent 2006）")
		cmd("/gamemode creative")
		cmd("/damage @e[type=elder_guardian] 200 entity_attack entity @s")
		check(waitFor(4, func() bool {
			for _, n := range st.dropped {
				if n == "minecraft:wet_sponge" || n == "minecraft:sponge" {
					return true
				}
			}
			return false
		}), "プレイヤーが倒したエルダーはぬれたスポンジ "+strings.Join(st.dropped, ","))
	}
	close(stop)
	fmt.Printf("[%s] 結果 OK %d NG %d\n", name, ok, ng)
	if ng > 0 {
		fmt.Printf("[%s] NG あり\n", name)
	}
	os.Exit(0)
}

func stringsF(x, y, z float32) string { return fmt.Sprintf("%.2f %.2f %.2f", x, y, z) }
