package main

// モブがブロックを壊す・持つ（karo の src/game/mobs/grief.rs）。BDS と karo の両方に同じ手順で流し、届いたパケットを時刻つきで並べて比べる。
//
//	griefdoor:  むずかしい・夜。石の箱（木の扉 1 つ）に村人を入れ、外にゾンビを KARO_N 体（既定 24。扉を壊せるのは 1 割）
//	griefvind:  ふつう。同じ箱に村人、外に襲撃の形（minecraft:spawn_for_raid）のヴィンディケーターを 3 体
//	griefrav:   ふつう。葉の壁と小麦の畑の向こうに村人、手前にラヴェジャー
//	griefender: ふつう・夜。草の原（足の高さにポピー）にエンダーマンを 6 体。持つ（手の物 MobEquipment）・置く・倒して落とす
//	griefdoor2 / griefvind2: 人をガラスの床に立たせ、ゾンビ（KARO_N 体）／襲撃のヴィンディケーターに狙わせてから、ガラスの箱（扉 1 つ）で閉じる。
//	  karo のゾンビは村人を狙わないので、karo はこちらで比べる。BDS ではこの bot の位置が高すぎて（y 32767 付近）狙われず、比べられない
//
// KARO_GRIEF=0 で mobGriefing を false にする（全部止まるはず）。人はクリエイティブで、モブの的にならない。
// 出すもの: LevelSoundEvent（足音・鳴き声を除く）・LevelEvent・UpdateBlock・AddItemActor・エンダーマンの持つブロック（actor data）を、最初の送りからのミリ秒で。

import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func griefTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	var mu sync.Mutex
	t0 := time.Now()
	started := false
	ents := map[uint64]string{}
	uniq := map[int64]string{}
	counts := map[string]int{}
	epos := map[uint64][3]float32{}
	itemName := map[int32]string{}
	for _, it := range gd.Items {
		itemName[int32(it.RuntimeID)] = it.Name
	}
	p := gd.PlayerPosition
	near := func(v [3]float32) bool {
		dx, dz := v[0]-p[0], v[2]-p[2]
		return dx*dx+dz*dz < 24*24
	}
	logf := func(f string, a ...any) {
		fmt.Printf("[%s] %6d %s\n", name, time.Since(t0).Milliseconds(), fmt.Sprintf(f, a...))
	}
	duel := len(mode) >= 9 && mode[:9] == "griefduel"
	short := func(t string) string {
		if len(t) > 10 && t[:10] == "minecraft:" {
			return t[10:]
		}
		return t
	}
	quiet := map[string]bool{"step": true, "ambient": true, "ambient.baby": true, "breathe": true, "fly": true, "hurt": true, "swim": true, "splash": true, "heavy.step": true, "teleport": false}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch q := pk.(type) {
		case *packet.AddActor:
			ents[q.EntityRuntimeID] = q.EntityType
			uniq[q.EntityUniqueID] = q.EntityType
			if duel && started {
				logf("出た %s %d", short(q.EntityType), q.EntityRuntimeID)
			}
			if started {
				if c, ok := q.EntityMetadata[protocol.EntityDataKeyCarryBlockRuntimeID]; ok && q.EntityType == "minecraft:enderman" {
					logf("持つ(AddActor) %d %v", q.EntityRuntimeID, c)
				}
			}
		case *packet.SetActorData:
			if c, ok := q.EntityMetadata[protocol.EntityDataKeyCarryBlockRuntimeID]; ok && started {
				logf("持つ %s %d → %v", ents[q.EntityRuntimeID], q.EntityRuntimeID, c)
				counts["持つの変化"]++
			}
		case *packet.LevelSoundEvent:
			if !started || quiet[q.SoundType] || !near([3]float32(q.Position)) {
				return
			}
			logf("音 %s ent=%s data=%d @%.0f,%.0f,%.0f", q.SoundType, q.EntityType, q.ExtraData, q.Position[0]-p[0], q.Position[1], q.Position[2]-p[2])
			counts["音 "+q.SoundType+" "+q.EntityType]++
		case *packet.LevelEvent:
			if !started || !near([3]float32(q.Position)) {
				return
			}
			logf("出来事 %d data=%d @%.1f,%.1f,%.1f", q.EventType, q.EventData, q.Position[0]-p[0], q.Position[1], q.Position[2]-p[2])
			counts["出来事 "+strconv.Itoa(int(q.EventType))]++
		case *packet.UpdateBlock:
			if !started || q.Layer != 0 {
				return
			}
			pos := q.Position
			if !near([3]float32{float32(pos.X()), 0, float32(pos.Z())}) {
				return
			}
			logf("ブロック %d,%d,%d → %d", pos.X()-int32(p[0]), pos.Y(), pos.Z()-int32(p[2]), q.NewBlockRuntimeID)
			counts["ブロックの変化"]++
		case *packet.MobEquipment:
			if started && ents[q.EntityRuntimeID] == "minecraft:enderman" {
				logf("手の物 %s %d → %s（block %d）", ents[q.EntityRuntimeID], q.EntityRuntimeID, itemName[q.NewItem.Stack.NetworkID], q.NewItem.Stack.BlockRuntimeID)
				counts["エンダーマンの手の物"]++
			}
		case *packet.MoveActorAbsolute:
			epos[q.EntityRuntimeID] = [3]float32(q.Position)
			if duel && started && ents[q.EntityRuntimeID] != "" {
				v := epos[q.EntityRuntimeID]
				logf("位置 %s %d %.2f,%.2f,%.2f", short(ents[q.EntityRuntimeID]), q.EntityRuntimeID, v[0]-p[0], v[1], v[2]-p[2])
			}
		case *packet.MoveActorDelta:
			v := epos[q.EntityRuntimeID]
			if x, ok := q.PositionX.Value(); ok {
				v[0] = x
			}
			if y, ok := q.PositionY.Value(); ok {
				v[1] = y
			}
			if z, ok := q.PositionZ.Value(); ok {
				v[2] = z
			}
			epos[q.EntityRuntimeID] = v
			if duel && started && ents[q.EntityRuntimeID] != "" {
				logf("位置 %s %d %.2f,%.2f,%.2f", short(ents[q.EntityRuntimeID]), q.EntityRuntimeID, v[0]-p[0], v[1], v[2]-p[2])
			}
		case *packet.ActorEvent:
			if duel && started && ents[q.EntityRuntimeID] != "" {
				logf("ActorEvent %s %d ev=%d data=%d", short(ents[q.EntityRuntimeID]), q.EntityRuntimeID, q.EventType, q.EventData)
				counts[fmt.Sprintf("ActorEvent %d %s", q.EventType, ents[q.EntityRuntimeID])]++
			}
		case *packet.SetActorMotion:
			if duel && started && q.EntityRuntimeID == gd.EntityRuntimeID {
				logf("動き 自分 %.3f,%.3f,%.3f", q.Velocity[0], q.Velocity[1], q.Velocity[2])
				counts["自分が飛ばされた"]++
			}
			if duel && started && ents[q.EntityRuntimeID] != "" {
				logf("動き %s %d %.3f,%.3f,%.3f", short(ents[q.EntityRuntimeID]), q.EntityRuntimeID, q.Velocity[0], q.Velocity[1], q.Velocity[2])
			}
		case *packet.Animate:
			if duel && started && ents[q.EntityRuntimeID] != "" {
				logf("Animate %s %d act=%d", short(ents[q.EntityRuntimeID]), q.EntityRuntimeID, q.ActionType)
				counts[fmt.Sprintf("Animate %d %s", q.ActionType, ents[q.EntityRuntimeID])]++
			}
		case *packet.RemoveActor:
			if duel && started && uniq[q.EntityUniqueID] != "" {
				logf("消えた %s %d", short(uniq[q.EntityUniqueID]), q.EntityUniqueID)
			}
		case *packet.UpdateSubChunkBlocks:
			if !started {
				return
			}
			for _, e := range append(q.Blocks, q.Extra...) {
				if !near([3]float32{float32(e.BlockPos.X()), 0, float32(e.BlockPos.Z())}) {
					continue
				}
				logf("ブロック(まとめ) %d,%d,%d → %d", e.BlockPos.X()-int32(p[0]), e.BlockPos.Y(), e.BlockPos.Z()-int32(p[2]), e.BlockRuntimeID)
				counts["ブロックの変化"]++
			}
		case *packet.CommandOutput:
			for _, m := range q.OutputMessages {
				if !m.Success {
					fmt.Printf("[%s] コマンド失敗: %s %v\n", name, m.Message, m.Parameters)
				}
			}
		case *packet.AddItemActor:
			if !started {
				return
			}
			n := itemName[q.Item.Stack.NetworkID]
			logf("落ちた物 %s x%d", n, q.Item.Stack.Count)
			counts["落ちた物 "+n]++
		}
	})
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(150 * time.Millisecond)
	}
	tick := uint64(30000)
	keep := func(d time.Duration) {
		end := time.Now().Add(d)
		for time.Now().Before(end) {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(100 * time.Millisecond)
		}
	}
	secs := 60
	if v, err := strconv.Atoi(os.Getenv("KARO_SECS")); err == nil && v > 0 {
		secs = v
	}
	go func() {
		keep(3 * time.Second)
		cmd("/gamemode creative")
		grief := "true"
		if os.Getenv("KARO_GRIEF") == "0" {
			grief = "false"
		}
		cmd("/gamerule mobgriefing " + grief)
		cmd("/gamerule domobspawning false")
		cmd("/gamerule domobloot true") // gearstat が false にしたまま残る
		cmd("/gamerule dodaylightcycle false")
		cmd("/kill @e[type=!player]")
		// 床と空き
		cmd("/fill ~-12 ~-1 ~-12 ~12 ~-1 ~16 stone")
		cmd("/fill ~-12 ~ ~-12 ~12 ~4 ~16 air")
		box := func(wall string) {
			// 石の箱（中は 3×4・高さ 2）を ~ ~ ~8〜11 に。扉は北（人の側）の ~ ~ ~7、村人は奥の ~ ~ ~11（扉越しに殴られないように）
			cmd("/fill ~-2 ~-1 ~7 ~2 ~2 ~12 " + wall)
			cmd("/fill ~-1 ~ ~8 ~1 ~1 ~11 air")
			cmd("/setblock ~ ~ ~7 wooden_door")
			cmd(`/setblock ~ ~1 ~7 wooden_door ["upper_block_bit"=true]`)
			cmd("/summon villager ~ ~ ~11")
			// 村人が自分で扉を開けて出ないように止める
			cmd("/effect @e[type=villager] slowness 9999 255 true")
		}
		n := 40
		if v, err := strconv.Atoi(os.Getenv("KARO_N")); err == nil && v > 0 {
			n = v
		}
		dif := func(d string) {
			if v := os.Getenv("KARO_DIFF"); v != "" {
				d = v
			}
			cmd("/difficulty " + d)
		}
		switch mode {
		case "griefdoor":
			dif("hard")
			cmd("/time set 18000")
			box("stone")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			for i := 0; i < n; i++ {
				cmd(fmt.Sprintf("/summon zombie ~%d ~ ~%d 0 0 minecraft:entity_spawned", i%7-3, 2+i/7))
			}
		case "griefduel-p":
			// 人が村人を素手で 4 回殴る（1.5 秒ごと）。村人の位置で飛び方を見る（BDS は bot が高すぎて殴れないので karo だけ）
			cmd("/gamemode survival")
			cmd("/time set 6000")
			cmd("/fill ~-8 ~-1 ~-4 ~8 ~-1 ~30 stone")
			cmd("/fill ~-8 ~ ~-4 ~8 ~3 ~30 air")
			cmd("/summon villager ~ ~ ~2")
			cmd("/effect @e[type=villager] slowness 9999 255 true")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			var vr uint64
			for r, t := range ents {
				if t == "minecraft:villager_v2" {
					vr = r
				}
			}
			mu.Unlock()
			// BDS は読み込み画面を閉じた知らせが来るまで殴れない（wt-combat の cmbcap.go）
			_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
			_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
			for i := 0; i < 4; i++ {
				mu.Lock()
				w := epos[vr]
				mu.Unlock()
				cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", w[0], w[1], w[2]-1.5))
				p = [3]float32{w[0], w[1] + 1.62, w[2] - 1.5}
				keep(300 * time.Millisecond)
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{TargetEntityRuntimeID: vr, ActionType: protocol.UseItemOnEntityActionAttack, Position: p}})
				mu.Lock()
				v0 := epos[vr]
				mu.Unlock()
				logf("殴った %d（村人 %.2f,%.2f,%.2f）", vr, v0[0], v0[1], v0[2])
				keep(1500 * time.Millisecond)
				// 次も届くように前へ
				mu.Lock()
				v := epos[vr]
				mu.Unlock()
				logf("村人の位置（絶対）%.2f,%.2f,%.2f", v[0], v[1], v[2])
			}
			// 人がゾンビに殴られたときの飛ばされ方（SetActorMotion）
			cmd("/difficulty normal")
			cmd("/kill @e[type=villager]")
			cmd(fmt.Sprintf("/summon zombie %.2f %.2f %.2f 0 0 minecraft:as_adult", p[0], p[1]-1.62, p[2]+2))
			keep(6 * time.Second)
		case "griefduel", "griefduel-g", "griefduel-d", "griefduel-t":
			// 1 対 1 を tick ごとに: 石の床・夜。村人（動けない）を ~ ~ ~6、ゾンビを ~ ~ ~1。位置・ActorEvent（2 は傷）・動き・Animate・attack の音を全部出す。
			// -g: 村人の代わりにアイアンゴーレム（ゾンビが狙うか）。-d: ドラウンドと村人（夜）。-t: ゾンビと子ガメ（陸）
			dif("hard")
			cmd("/time set 18000")
			cmd("/fill ~-8 ~-1 ~-4 ~8 ~-1 ~30 stone")
			cmd("/fill ~-8 ~ ~-4 ~8 ~3 ~30 air")
			switch mode {
			case "griefduel-g":
				cmd("/summon iron_golem ~ ~ ~6")
				cmd("/effect @e[type=iron_golem] slowness 9999 255 true")
				cmd("/effect @e[type=iron_golem] weakness 9999 255 true")
			case "griefduel-t":
				cmd("/summon turtle ~ ~ ~6 0 0 minecraft:entity_born")
				cmd("/effect @e[type=turtle] slowness 9999 255 true")
			default:
				cmd("/summon villager ~ ~ ~6")
				cmd("/effect @e[type=villager] slowness 9999 255 true")
			}
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			if mode == "griefduel-d" {
				cmd("/summon drowned ~ ~ ~1 0 0 minecraft:as_adult")
			} else {
				cmd("/summon zombie ~ ~ ~1 0 0 minecraft:as_adult")
			}
		case "griefconv":
			// ゾンビが村人を狙って殺す → ゾンビ村人になる数（むずかしいは全部・ふつうは半分）。村人 KARO_N 体を ~ ~ ~10 の列に（動けない）、ゾンビは 1 体ずつ前に
			dif("hard")
			cmd("/time set 18000")
			for i := 0; i < n; i++ {
				cmd(fmt.Sprintf("/summon villager ~%d ~ ~10", i*2-n))
			}
			cmd("/effect @e[type=villager] slowness 9999 255 true")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			for i := 0; i < n; i++ {
				cmd(fmt.Sprintf("/summon zombie ~%d ~ ~6 0 0 minecraft:as_adult", i*2-n))
			}
		case "griefsnd":
			// /summon したときの音（mob.warning・spawn）をモブごとに数える（ふつう・夜）。KARO_DIFF で難易度
			dif("normal")
			cmd("/time set 18000")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			for i, ty := range []string{"zombie", "husk", "drowned", "zombie_villager", "skeleton", "stray", "creeper", "spider", "cave_spider", "enderman", "witch",
				"pillager", "vindicator", "evocation_illager", "ravager", "polar_bear", "wolf", "iron_golem", "snow_golem", "villager", "cow", "pig", "slime", "blaze",
				"piglin", "zombie_pigman", "hoglin", "phantom", "silverfish", "bogged", "breeze", "warden", "wither_skeleton", "guardian", "vex", "bee", "fox", "panda"} {
				cmd(fmt.Sprintf("/summon %s ~%d ~ ~%d", ty, (i%8)*3-10, 4+(i/8)*3))
				keep(400 * time.Millisecond)
			}
		case "griefvind2", "griefdoor2":
			// 人をガラスの箱に入れ（扉は南の ~ ~ ~2）、サバイバル・耐性で、外のモブに狙わせる（karo のゾンビは村人を狙わないので、人で比べる）
			if mode == "griefdoor2" {
				dif("hard")
				cmd("/time set 18000")
			} else {
				dif("normal")
				cmd("/time set 6000")
			}
			// 先に見える所で狙わせてから（3 秒）、箱を閉じる
			cmd("/effect @s resistance 9999 255 true")
			cmd("/gamemode survival")
			cmd("/fill ~-2 ~-1 ~-2 ~2 ~-1 ~2 glass")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			if mode == "griefdoor2" {
				for i := 0; i < n; i++ {
					cmd(fmt.Sprintf("/summon zombie ~%d ~ ~%d 0 0 minecraft:entity_spawned", i%7-3, 12+i/7))
				}
			} else {
				for i := 0; i < 3; i++ {
					cmd(fmt.Sprintf("/summon vindicator ~%d ~ ~10 0 0 minecraft:spawn_for_raid", i-1))
				}
			}
			keep(1500 * time.Millisecond)
			cmd("/fill ~-2 ~ ~-2 ~2 ~2 ~2 glass")
			cmd("/fill ~-1 ~ ~-1 ~1 ~1 ~1 air")
			cmd("/setblock ~ ~ ~2 wooden_door")
			cmd(`/setblock ~ ~1 ~2 wooden_door ["upper_block_bit"=true]`)
			logf("箱を閉じた")
		case "griefvind":
			dif("normal")
			cmd("/time set 6000")
			// ヴィンディケーターは見える（must_see）村人を狙うので、ガラスの箱
			box("glass")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			for i := 0; i < 3; i++ {
				cmd(fmt.Sprintf("/summon vindicator ~%d ~ ~3 0 0 minecraft:spawn_for_raid", i-1))
			}
		case "griefrav":
			dif("normal")
			cmd("/time set 6000")
			// 葉の壁（x -6..-1）と小麦（x 1..6）を z 5..8 に。村人は z 12
			cmd(`/fill ~-6 ~ ~5 ~-1 ~1 ~8 oak_leaves ["persistent_bit"=true]`)
			cmd("/fill ~1 ~-1 ~5 ~6 ~-1 ~8 farmland")
			cmd(`/fill ~1 ~ ~5 ~6 ~ ~8 wheat ["growth"=7]`)
			cmd("/summon villager ~ ~ ~12")
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			cmd("/summon ravager ~-3 ~ ~2")
			cmd("/summon ravager ~3 ~ ~2")
		case "griefender":
			dif("normal")
			cmd("/time set 18000")
			cmd("/fill ~-12 ~-1 ~-12 ~12 ~-1 ~16 grass_block")
			cmd("/fill ~-12 ~ ~-12 ~12 ~ ~16 poppy") // 足の高さに持てるもの（take_block の y は 0〜3）
			keep(time.Second)
			mu.Lock()
			started, t0 = true, time.Now()
			mu.Unlock()
			for i := 0; i < 6; i++ {
				cmd(fmt.Sprintf("/summon enderman ~%d ~ ~%d", i*3-8, 6+i%2*4))
			}
		}
		keep(time.Duration(secs) * time.Second)
		if mode == "griefender" {
			for r, ty := range ents {
				if v, ok := epos[r]; ok && ty == "minecraft:enderman" {
					logf("エンダーマン %d @%.0f,%.0f,%.0f", r, v[0]-p[0], v[1], v[2]-p[2])
				}
			}
			logf("倒す")
			cmd("/kill @e[type=enderman]")
			keep(6 * time.Second)
		}
		mu.Lock()
		// モブがどこにいるか（箱の ~ ~ ~8 の近く 4 ブロック以内の数）
		byType := map[string][3]int{}
		for r, ty := range ents {
			v, ok := epos[r]
			if !ok {
				continue
			}
			c := byType[ty]
			c[0]++
			dx, dz := v[0]-p[0], v[2]-p[2]-8
			if dx*dx+dz*dz < 16 {
				c[1]++
			}
			if ex, ez := v[0]-p[0], v[2]-p[2]; ex*ex+ez*ez < 16 {
				c[2]++
			}
			byType[ty] = c
		}
		for ty, c := range byType {
			fmt.Printf("[%s] 集計: 位置 %s %d 体・箱の近く %d・人の近く %d\n", name, ty, c[0], c[1], c[2])
		}
		keys := make([]string, 0, len(counts))
		for k := range counts {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			fmt.Printf("[%s] 集計: %s %d\n", name, k, counts[k])
		}
		mu.Unlock()
		cmd("/kill @e[type=!player]")
		keep(time.Second)
		fmt.Println("OK")
		os.Exit(0)
	}()
}
