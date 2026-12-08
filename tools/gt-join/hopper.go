package main

// ホッパー・ドロッパー・ディスペンサー・コンパレーター・クラフターの試験（KARO の blocks/hopper.rs・dispense.rs・crafter.rs）。
//   hopper: 中身は /replaceitem block … slot.container で入れ、チェストを開いて（InventoryContent）数える。
//     A チェスト（鉄の原石 3）→ ホッパー（下）→ ホッパー（東）→ ホッパー（下）→ 溶鉱炉の上（材料）、横のホッパー（西）← チェスト（石炭 2）→ 溶鉱炉の横（燃料）、
//       溶鉱炉の下のホッパー → チェスト（鉄インゴット 3）。そのチェストを読むコンパレーター → ランプが点く。
//     B ドロッパー（下向き・土 2）を 2 回動かす → 落ちた土をホッパーが吸う → 下のチェストに土 2。
//     C 赤石ブロックの隣のホッパーは止まる（上のチェストの石 5 が減らない）→ 赤石ブロックを外すと動く。
//     D ドロッパー（東向き）→ 前のチェストへ 1 個。
//     E ディスペンサー: 矢・雪玉・水バケツ（置く → 汲む）・TNT・鉄のヘルメット（防具立てに着せる）・骨粉（小麦が育つ）・火打石（火）・
//       シュルカーボックス（置く）・トロッコ（レールに置く）・土（落とす）・空（カチッの失敗 1001）。
//     F クラフター: 鉄インゴット 1 → 信号 → 前のチェストに鉄塊 9（形なしのレシピ）。

import (
	"fmt"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type hopState struct {
	mu       sync.Mutex
	ents     map[uint64]string
	order    []uint64
	opens    []*packet.ContainerOpen
	content  map[uint32][]protocol.ItemInstance
	outputs  []bool
	dropped  []string
	events   map[int32]int
	armor    map[uint64]int32
	itemName map[int32]string
}

func hopperTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	st := &hopState{ents: map[uint64]string{}, content: map[uint32][]protocol.ItemInstance{}, events: map[int32]int{}, armor: map[uint64]int32{}, itemName: map[int32]string{}}
	for _, it := range gd.Items {
		st.itemName[int32(it.RuntimeID)] = it.Name
	}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
		case *packet.AddItemActor:
			st.dropped = append(st.dropped, st.itemName[p.Item.Stack.NetworkID])
		case *packet.ContainerOpen:
			st.opens = append(st.opens, p)
		case *packet.InventoryContent:
			if p.WindowID != 0 {
				st.content[p.WindowID] = p.Content
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, m.Success)
				if !m.Success {
					fmt.Printf("[%s]   返事 NG %s %v\n", name, m.Message, m.Parameters)
				}
			}
		case *packet.LevelEvent:
			st.events[p.EventType]++
		case *packet.MobArmourEquipment:
			st.armor[p.EntityRuntimeID] = p.Helmet.Stack.NetworkID
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(150 * time.Millisecond)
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
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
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
	nOK, nNG := 0, 0
	result := func(ok bool, what string) {
		if ok {
			nOK++
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			nNG++
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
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
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }
	// 入れ物を開いて、その名前の物の数を数える（閉じる）
	count := func(x, y, z int32, item string) int {
		st.mu.Lock()
		n0 := len(st.opens)
		st.mu.Unlock()
		// 本物の人と同じく、入れ物の上に立って上の面を開く（チート対策で、遠く・裏の面からは開けない）
		at := mgl32.Vec3{float32(x) + 0.5, float32(y) + 1 + 1.62, float32(z) + 0.5}
		cmd(fmt.Sprintf("tp @s %.2f %d %.2f", at[0], y+1, at[2]))
		time.Sleep(450 * time.Millisecond) // サーバーが重いとき、テレポートが済む前に新しい位置を送らない
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: at, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		time.Sleep(100 * time.Millisecond)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, Position: at,
		}})
		// 待つ間の入力も、いま立っている所を送る（元の位置を送ると瞬間移動になる）
		home := p
		p = at
		defer func() {
			p = home
			cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", p[0], p[1]-1.62, p[2]))
			time.Sleep(450 * time.Millisecond)
			input()
		}()
		var op *packet.ContainerOpen
		waitFor(2, func() bool {
			if len(st.opens) > n0 {
				op = st.opens[len(st.opens)-1]
				return len(st.content[uint32(op.WindowID)]) > 0
			}
			return false
		})
		if op == nil {
			fmt.Printf("[%s]   %d %d %d が開かない\n", name, x, y, z)
			return -1
		}
		st.mu.Lock()
		n := 0
		for _, it := range st.content[uint32(op.WindowID)] {
			if st.itemName[it.Stack.NetworkID] == item {
				n += int(it.Stack.Count)
			}
		}
		delete(st.content, uint32(op.WindowID))
		st.mu.Unlock()
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: op.ContainerType})
		time.Sleep(200 * time.Millisecond)
		return n
	}
	// 信号を 1 回（隣に赤石ブロックを置いて外す）
	pulse := func(x, y, z int32) {
		cmd(fmt.Sprintf("setblock %s redstone_block", bp(x, y, z)))
		time.Sleep(300 * time.Millisecond)
		cmd(fmt.Sprintf("setblock %s air", bp(x, y, z)))
		time.Sleep(300 * time.Millisecond)
	}
	spawnedAfter := func(ty string, after int) bool {
		for _, rid := range st.order[after:] {
			if st.ents[rid] == "minecraft:"+ty {
				return true
			}
		}
		return false
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		cmd("gamemode s")
		cmd("gamerule domobspawning false")
		cmd("gamerule sendcommandfeedback true")
		cmd("gamerule tntexplodes false")
		cmd(fmt.Sprintf("fill %s %s air", bp(bx-2, by, bz-12), bp(bx+14, by+8, bz+12)))
		cmd(fmt.Sprintf("fill %s %s stone", bp(bx-2, by-1, bz-12), bp(bx+14, by-1, bz+12)))

		// ---- A: 溶鉱炉の流れ ----
		x0, y0, z0 := bx+3, by, bz-6
		cmd(fmt.Sprintf("setblock %s chest", bp(x0+1, y0, z0)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=0]`, bp(x0+1, y0+1, z0)))
		cmd(fmt.Sprintf("setblock %s blast_furnace", bp(x0+1, y0+2, z0)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=0]`, bp(x0+1, y0+3, z0)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=5]`, bp(x0, y0+3, z0)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=0]`, bp(x0, y0+4, z0)))
		cmd(fmt.Sprintf("setblock %s chest", bp(x0, y0+5, z0)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=4]`, bp(x0+2, y0+2, z0)))
		cmd(fmt.Sprintf("setblock %s chest", bp(x0+2, y0+3, z0)))
		// 出口のチェストを読むコンパレーター → ランプ
		cmd(fmt.Sprintf(`setblock %s unpowered_comparator ["minecraft:cardinal_direction"="west"]`, bp(x0+2, y0, z0)))
		cmd(fmt.Sprintf("setblock %s redstone_lamp", bp(x0+3, y0, z0)))
		time.Sleep(500 * time.Millisecond)
		result(cmdOK(fmt.Sprintf("testforblock %s redstone_lamp", bp(x0+3, y0, z0))), "A: 出口のチェストが空 → ランプは消えている")
		result(cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 coal 2", bp(x0+2, y0+3, z0))), "A: /replaceitem block で燃料のチェストに石炭 2")
		result(cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 raw_iron 3", bp(x0, y0+5, z0))), "A: 上のチェストに鉄の原石 3")
		t0 := time.Now()
		got := 0
		for time.Since(t0) < 40*time.Second {
			time.Sleep(3 * time.Second)
			got = count(x0+1, y0, z0, "minecraft:iron_ingot")
			if got >= 3 {
				break
			}
		}
		result(got == 3, fmt.Sprintf("A: チェスト → ホッパー 3 段 → 溶鉱炉（上=材料・横=燃料）→ ホッパー → チェストに鉄インゴット %d 個（%.0f 秒）", got, time.Since(t0).Seconds()))
		result(count(x0, y0+5, z0, "minecraft:raw_iron") == 0, "A: 上のチェストは空になった")
		result(count(x0+2, y0+3, z0, "minecraft:coal") == 0, "A: 燃料のチェストの石炭は横から溶鉱炉の燃料へ（残り 0）")
		result(cmdOK(fmt.Sprintf("testforblock %s lit_redstone_lamp", bp(x0+3, y0, z0))), "A: コンパレーターが出口のチェストを読んでランプが点いた")

		// ---- B: ドロッパーが落とした物をホッパーが吸う ----
		x1, z1 := bx+3, bz-2
		cmd(fmt.Sprintf("setblock %s chest", bp(x1, by, z1)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=0]`, bp(x1, by+1, z1)))
		cmd(fmt.Sprintf(`setblock %s dropper ["facing_direction"=0]`, bp(x1, by+3, z1)))
		cmdOK(fmt.Sprintf("replaceitem block %s slot.container 4 dirt 2", bp(x1, by+3, z1)))
		st.mu.Lock()
		nd := len(st.dropped)
		st.mu.Unlock()
		pulse(x1, by+4, z1)
		pulse(x1, by+4, z1)
		dropped := waitFor(3, func() bool { return len(st.dropped) >= nd+2 })
		result(dropped, "B: ドロッパー（前に入れ物なし）→ 土を 2 回落とす")
		time.Sleep(2 * time.Second)
		result(count(x1, by, z1, "minecraft:dirt") == 2, "B: 落ちた土をホッパーが吸って下のチェストへ（2 個）")

		// ---- C: 信号で止まる ----
		x2, z2 := bx+6, bz-2
		cmd(fmt.Sprintf("setblock %s chest", bp(x2, by, z2)))
		cmd(fmt.Sprintf(`setblock %s hopper ["facing_direction"=0]`, bp(x2, by+1, z2)))
		cmd(fmt.Sprintf("setblock %s chest", bp(x2, by+2, z2)))
		cmd(fmt.Sprintf("setblock %s redstone_block", bp(x2+1, by+1, z2)))
		time.Sleep(300 * time.Millisecond)
		result(cmdOK(fmt.Sprintf(`testforblock %s hopper ["toggle_bit"=true]`, bp(x2, by+1, z2))), "C: 赤石ブロックの隣のホッパーは toggle_bit")
		cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 stone 5", bp(x2, by+2, z2)))
		time.Sleep(2 * time.Second)
		result(count(x2, by+2, z2, "minecraft:stone") == 5 && count(x2, by, z2, "minecraft:stone") == 0, "C: 止まっている間は動かない（上 5・下 0）")
		cmd(fmt.Sprintf("setblock %s air", bp(x2+1, by+1, z2)))
		time.Sleep(3500 * time.Millisecond)
		nb := count(x2, by, z2, "minecraft:stone")
		result(nb == 5, fmt.Sprintf("C: 赤石ブロックを外すと動く（下に %d 個）", nb))

		// ---- D: ドロッパー → 前のチェスト ----
		x3, z3 := bx+9, bz-2
		cmd(fmt.Sprintf(`setblock %s dropper ["facing_direction"=5]`, bp(x3, by+1, z3)))
		cmd(fmt.Sprintf("setblock %s chest", bp(x3+1, by+1, z3)))
		cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 dirt 3", bp(x3, by+1, z3)))
		pulse(x3, by+2, z3)
		result(count(x3+1, by+1, z3, "minecraft:dirt") == 1, "D: ドロッパー → 前のチェストに 1 個")
		result(count(x3, by+1, z3, "minecraft:dirt") == 2, "D: ドロッパーの中は 2 個")

		// ---- E: ディスペンサー（東向き、z を変えて並べる）----
		di := 0
		disp := func(item string, n int, front string) (int32, int32) {
			ex, z := bx+3+int32(di/5)*3, bz+2+int32(di%5)*2
			di++
			cmd(fmt.Sprintf(`setblock %s dispenser ["facing_direction"=5]`, bp(ex, by, z)))
			if front != "" {
				cmd(fmt.Sprintf("setblock %s %s", bp(ex+1, by, z), front))
			}
			if item != "" {
				cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 %s %d", bp(ex, by, z), item, n))
			}
			return ex, z
		}
		fire := func(x, z int32) { pulse(x, by+1, z) }
		snap := func() int {
			st.mu.Lock()
			defer st.mu.Unlock()
			return len(st.order)
		}
		// 矢
		x, z := disp("arrow", 2, "")
		n0 := snap()
		fire(x, z)
		result(waitFor(2, func() bool { return spawnedAfter("arrow", n0) }), "E: 矢を撃つ")
		// 雪玉
		x, z = disp("snowball", 2, "")
		n0 = snap()
		fire(x, z)
		result(waitFor(2, func() bool { return spawnedAfter("snowball", n0) }), "E: 雪玉を投げる")
		// 水バケツ → 置く → 空のバケツで汲む
		x, z = disp("water_bucket", 1, "")
		fire(x, z)
		time.Sleep(300 * time.Millisecond)
		result(cmdOK(fmt.Sprintf(`testforblock %s flowing_water ["liquid_depth"=0]`, bp(x+1, by, z))) || cmdOK(fmt.Sprintf("testforblock %s water", bp(x+1, by, z))), "E: 水バケツ → 前に水源")
		result(count(x, by, z, "minecraft:bucket") == 1, "E: ディスペンサーの中はバケツに")
		fire(x, z)
		time.Sleep(300 * time.Millisecond)
		result(count(x, by, z, "minecraft:water_bucket") == 1, "E: 空のバケツ → 水を汲む（水バケツに戻る）")
		// 汲んだ所へは、まわりへ流れ出ていた水（支えを失って引いていく途中）がいったん流れ込むことがある。
		// 前は 300 ms 後に 1 回だけ空気かを見ていたので、流れ込みの tick と重なるとまれに落ちた。引ききるまで待つ。
		drained, waited := false, 0
		for ; waited < 40 && !drained; waited++ {
			drained = cmdOK(fmt.Sprintf("testforblock %s air", bp(x+1, by, z)))
			if !drained {
				time.Sleep(100 * time.Millisecond)
			}
		}
		result(drained, fmt.Sprintf("E: 汲んだあと前の水が引いて空気になる（%d 回目で）", waited))
		// TNT（この試験は tntexplodes false。false では火のついた TNT を出さず、ディスペンサーに残る）
		x, z = disp("tnt", 1, "")
		n0 = snap()
		fire(x, z)
		result(!waitFor(2, func() bool { return spawnedAfter("tnt", n0) }), "E: tntexplodes false では TNT を出さない")
		result(count(x, by, z, "minecraft:tnt") == 1, "E: tntexplodes false で出さなかった TNT はディスペンサーに残る")
		// 防具立てにヘルメット
		x, z = disp("iron_helmet", 1, "")
		n0 = snap()
		cmd(fmt.Sprintf("summon armor_stand %d %d %d", x+1, by, z))
		var stand uint64
		waitFor(2, func() bool {
			for _, rid := range st.order[n0:] {
				if st.ents[rid] == "minecraft:armor_stand" {
					stand = rid
					return true
				}
			}
			return false
		})
		fire(x, z)
		result(waitFor(2, func() bool { return stand != 0 && st.itemName[st.armor[stand]] == "minecraft:iron_helmet" }), "E: 鉄のヘルメット → 前の防具立てに着せる")
		// 骨粉 → 小麦
		x, z = disp("bone_meal", 3, "")
		cmd(fmt.Sprintf("setblock %s farmland", bp(x+1, by-1, z)))
		cmd(fmt.Sprintf(`setblock %s wheat ["growth"=0]`, bp(x+1, by, z)))
		fire(x, z)
		time.Sleep(300 * time.Millisecond)
		result(!cmdOK(fmt.Sprintf(`testforblock %s wheat ["growth"=0]`, bp(x+1, by, z))) && cmdOK(fmt.Sprintf("testforblock %s wheat", bp(x+1, by, z))), "E: 骨粉 → 前の小麦が育つ")
		result(count(x, by, z, "minecraft:bone_meal") == 2, "E: 骨粉を 1 つ使った")
		// 火打石
		x, z = disp("flint_and_steel", 1, "")
		fire(x, z)
		time.Sleep(300 * time.Millisecond)
		result(cmdOK(fmt.Sprintf("testforblock %s fire", bp(x+1, by, z))), "E: 火打石 → 前に火")
		cmd(fmt.Sprintf("setblock %s air", bp(x+1, by, z)))
		// シュルカーボックス
		x, z = disp("white_shulker_box", 1, "")
		fire(x, z)
		time.Sleep(300 * time.Millisecond)
		result(cmdOK(fmt.Sprintf("testforblock %s white_shulker_box", bp(x+1, by, z))), "E: シュルカーボックス → 前に置く")
		// トロッコ → レール
		x, z = disp("minecart", 1, `rail ["rail_direction"=1]`)
		n0 = snap()
		fire(x, z)
		result(waitFor(2, func() bool { return spawnedAfter("minecart", n0) }), "E: トロッコ → 前のレールに置く")
		// 土 → 落とす
		x, z = disp("dirt", 1, "")
		st.mu.Lock()
		nd = len(st.dropped)
		st.mu.Unlock()
		fire(x, z)
		result(waitFor(2, func() bool { return len(st.dropped) > nd && st.dropped[len(st.dropped)-1] == "minecraft:dirt" }), "E: 土 → 前へ落とす")
		// 空
		x, z = disp("", 0, "")
		st.mu.Lock()
		f0 := st.events[1001]
		st.mu.Unlock()
		fire(x, z)
		result(waitFor(2, func() bool { return st.events[1001] > f0 }), "E: 空のディスペンサー → 失敗の音（LevelEvent 1001）")

		// ---- F: クラフター ----
		fx, fz := bx+12, bz+2
		cmd(fmt.Sprintf(`setblock %s crafter ["orientation"="east_up"]`, bp(fx, by, fz)))
		cmd(fmt.Sprintf("setblock %s chest", bp(fx+1, by, fz)))
		result(cmdOK(fmt.Sprintf("replaceitem block %s slot.container 4 iron_ingot 1", bp(fx, by, fz))), "F: クラフターに鉄インゴット 1")
		pulse(fx, by+1, fz)
		time.Sleep(300 * time.Millisecond)
		result(count(fx+1, by, fz, "minecraft:iron_nugget") == 9, "F: 信号 → 前のチェストに鉄塊 9")

		fmt.Printf("[%s] hopper 試験 OK %d / NG %d\n", name, nOK, nNG)
	}()
}

// hopperf: 重さを測る。ホッパー 2000 個（20×10×10、下向き）を /fill → 12 秒待って /tps（何も無い）→
// 上の 100 か所にチェスト（丸石 64）を置き、列を流れる間（15 秒）に /tps。サーバーは KARO_HOP_STATS=1 で 200 tick ごとの平均を出す。
func hopperPerf(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.CommandOutput); ok {
			for _, m := range p.OutputMessages {
				if len(m.Message) > 3 && m.Message[:4] == "TPS:" {
					fmt.Printf("[%s] %s\n", name, m.Message)
				}
			}
		}
	})
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(100 * time.Millisecond)
	}
	p := gd.PlayerPosition
	bx, by, bz := int32(p[0]), int32(p[1]-1.62), int32(p[2])
	if p[0] < 0 {
		bx--
	}
	if p[2] < 0 {
		bz--
	}
	tick := uint64(40000)
	input := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	wait := func(secs int) {
		for i := 0; i < secs*2; i++ {
			time.Sleep(500 * time.Millisecond)
			input()
		}
	}
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }
	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		cmd("gamerule domobspawning false")
		cmd(fmt.Sprintf("fill %s %s air", bp(bx+2, by, bz-5), bp(bx+21, by+12, bz+4)))
		wait(3)
		cmd("tps")
		cmd(fmt.Sprintf("fill %s %s hopper", bp(bx+2, by, bz-5), bp(bx+21, by+9, bz+4)))
		fmt.Printf("[%s] ホッパー 2000 個を置いた\n", name)
		wait(12)
		fmt.Printf("[%s] 何も無い 2000 個:\n", name)
		cmd("tps")
		wait(1)
		cmd(fmt.Sprintf("fill %s %s chest", bp(bx+2, by+10, bz-5), bp(bx+11, by+10, bz+4)))
		for x := bx + 2; x <= bx+11; x++ {
			for z := bz - 5; z <= bz+4; z++ {
				cmd(fmt.Sprintf("replaceitem block %s slot.container 0 cobblestone 64", bp(x, by+10, z)))
			}
		}
		wait(15)
		fmt.Printf("[%s] 100 列（1000 個）が流れている間:\n", name)
		cmd("tps")
		wait(1)
	}()
}
