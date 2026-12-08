package main

// spawner: モンスタースポナー（MobSpawner）を確かめる。BDS と karo-server の両方で流せる（BDS では右クリックが通らないので、
// スポーンエッグの所は karo-server だけで意味がある）。
//  1. /setblock mob_spawner → BlockActorData の中身（既定の値）
//  2. クリエイティブでゾンビのスポーンエッグを当てる → EntityIdentifier が変わるか（確認）
//  3. 近くにいる間にゾンビが湧くか・数の上限（6）を超えないか（確認）
//  4. 遠く（16 より外）にいる間は湧かないか（確認）
//  5. サバイバルで壊す → 経験値オーブが出るか（確認）
//  KARO_AT=x,y,z で場所（既定はいる所の 40 上）

import (
	"fmt"
	"math"
	"os"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func spawnerProbe(conn *minecraft.Conn, gd minecraft.GameData) {
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	var mu sync.Mutex
	inv := map[int]protocol.ItemInstance{}
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	rids := map[protocol.BlockPos]uint32{}
	mobs := map[string]int{}
	orbs := 0
	items := 0
	shows := 0
	lastIdent := ""
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					inv[i] = it
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				inv[int(p.Slot)] = p.NewItem
			}
		case *packet.UpdateBlock:
			if p.Layer == 0 {
				rids[p.Position] = p.NewBlockRuntimeID
			}
		case *packet.BlockActorData:
			if di, ok := p.NBTData["display_item"].(map[string]any); ok && di["Name"] != "" {
				shows++
			}
			if id, _ := p.NBTData["id"].(string); id == "MobSpawner" {
				lastIdent, _ = p.NBTData["EntityIdentifier"].(string)
			}
			fmt.Printf("[S %6d] BlockActorData %v %v\n", ms(), p.Position, p.NBTData)
		case *packet.AddActor:
			mobs[p.EntityType]++
			fmt.Printf("[S %6d] AddActor %s pos=%v\n", ms(), p.EntityType, p.Position)
		case *packet.AddItemActor:
			items++
			fmt.Printf("[S %6d] AddItemActor %s×%d\n", ms(), names[p.Item.Stack.NetworkID], p.Item.Stack.Count)
		case *packet.LevelEvent:
			fmt.Printf("[S %6d] LevelEvent %d %v %d\n", ms(), p.EventType, p.Position, p.EventData)
		case *packet.Text:
			fmt.Printf("[S %6d] Text %q %v\n", ms(), p.Message, p.Parameters)
		}
		if a, ok := pk.(*packet.AddActor); ok && a.EntityType == "minecraft:xp_orb" {
			orbs++
		}
	})
	cmd := func(line string) {
		fmt.Printf("[S %6d] > %s\n", ms(), line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(300 * time.Millisecond)
	}
	p0 := gd.PlayerPosition
	bx, by, bz := int32(p0[0]), int32(p0[1]-1.62)+40, int32(p0[2])
	if v := os.Getenv("KARO_AT"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	eye := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	yaw, pitch := float32(-90), float32(20)
	tick := uint64(9000)
	var amu sync.Mutex
	auth := func(acts []protocol.PlayerBlockAction, flags ...int) {
		tick++
		y, pt := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
		cam := mgl32.Vec3{float32(-math.Sin(y) * math.Cos(pt)), float32(-math.Sin(pt)), float32(math.Cos(y) * math.Cos(pt))}
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: yaw, HeadYaw: yaw, Pitch: pitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam, InteractPitch: pitch, InteractYaw: yaw}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		if len(acts) > 0 {
			pk.InputData.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option(acts)
		}
		_ = conn.WritePacket(pk)
	}
	go func() {
		for {
			amu.Lock()
			auth(nil)
			amu.Unlock()
			time.Sleep(50 * time.Millisecond)
		}
	}()
	stay := func(n int) { time.Sleep(time.Duration(n) * 50 * time.Millisecond) }
	at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
	phase := func(s string) { fmt.Printf("[S %6d] ==== %s ====\n", ms(), s) }
	ok := func(c bool, yes, no string) {
		if c {
			fmt.Println("確認OK スポナー: " + yes)
		} else {
			fmt.Println("確認NG スポナー: " + no)
		}
	}
	sp := protocol.BlockPos{bx + 3, by, bz}
	tp := func(x, y, z int32) {
		cmd(fmt.Sprintf("/tp @s %d %d %d -90 20", x, y, z))
		amu.Lock()
		eye = mgl32.Vec3{float32(x) + 0.5, float32(y) + 1.62, float32(z) + 0.5}
		auth(nil, packet.InputFlagHandledTeleport)
		amu.Unlock()
	}
	count := func() int { mu.Lock(); defer mu.Unlock(); return mobs["minecraft:zombie"] }
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule domobspawning false")
	cmd("/gamerule dodaylightcycle false")
	cmd("/gamerule sendcommandfeedback true")
	cmd("/difficulty normal")
	cmd("/time set midnight")
	tp(bx, by, bz)
	stay(20)
	cmd(fmt.Sprintf("/fill %s %s air", at(-8, 0, -8), at(8, 5, 8)))
	cmd(fmt.Sprintf("/fill %s %s stone", at(-8, -1, -8), at(8, -1, 8)))
	cmd(fmt.Sprintf("/fill %s %s allow", at(-8, -2, -8), at(8, -2, 8)))
	cmd("/kill @e[type=zombie]")
	cmd("/gamemode creative")
	cmd("/clear @s")
	cmd("/give @s zombie_spawn_egg 1")
	stay(10)
	// KARO_FORTRESS=x,y,z: ネザー要塞の生成されたスポナー（ブレイズ）の上に立って、ブレイズが湧くか
	if v := os.Getenv("KARO_FORTRESS"); v != "" {
		var fx, fy, fz int32
		fmt.Sscanf(v, "%d,%d,%d", &fx, &fy, &fz)
		phase("ネザー要塞のスポナー")
		cmd(fmt.Sprintf("/execute in nether run tp @s %d %d %d", fx, fy+1, fz))
		amu.Lock()
		eye = mgl32.Vec3{float32(fx) + 0.5, float32(fy+1) + 1.62, float32(fz) + 0.5}
		auth(nil, packet.InputFlagHandledTeleport)
		amu.Unlock()
		cmd("/gamemode survival")
		cmd("/effect @s resistance 200 255 true")
		cmd("/effect @s fire_resistance 200 0 true")
		blazes := func() int { mu.Lock(); defer mu.Unlock(); return mobs["minecraft:blaze"] }
		for i := 0; i < 400 && blazes() == 0; i++ {
			if i%40 == 5 {
				cmd(fmt.Sprintf("/execute in nether run testforblock %d %d %d mob_spawner", fx, fy, fz))
			}
			stay(10)
		}
		ok(blazes() > 0, fmt.Sprintf("ネザー要塞のスポナーからブレイズが湧く（%d 体）", blazes()), "ネザー要塞のスポナーからブレイズが湧かない")
		os.Exit(0)
	}
	if os.Getenv("KARO_TRIAL") != "" {
		trialPhase(conn, gd, cmd, stay, phase, ok, at, count, func() int { mu.Lock(); defer mu.Unlock(); return items }, func() int { mu.Lock(); defer mu.Unlock(); return shows }, func(slot int32, pos protocol.BlockPos) {
			mu.Lock()
			held := inv[int(slot)]
			rid := rids[pos]
			mu.Unlock()
			_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
			stay(3)
			td := protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
				BlockPosition: pos, BlockFace: 4, HotBarSlot: slot, Position: eye, ClickedPosition: mgl32.Vec3{0, 0.5, 0.5}, HeldItem: held, BlockRuntimeID: rid,
			}
			amu.Lock()
			tick++
			pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, Pitch: pitch, Yaw: yaw, HeadYaw: yaw, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, InteractPitch: pitch, InteractYaw: yaw}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(td)
			_ = conn.WritePacket(pk)
			amu.Unlock()
		}, protocol.BlockPos{bx + 3, by, bz})
		return
	}
	phase("スポナーを置く（/setblock）")
	cmd(fmt.Sprintf("/setblock %s mob_spawner", at(3, 0, 0)))
	stay(60)
	ok(count() == 0, "中身の無いスポナーは何も出さない", "中身が無いのに湧いた")
	phase("スポーンエッグを当てる（クリエイティブ）")
	mu.Lock()
	held := inv[0]
	rid := rids[sp]
	mu.Unlock()
	td := protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
		BlockPosition: sp, BlockFace: 4, HotBarSlot: 0, Position: eye, ClickedPosition: mgl32.Vec3{0, 0.5, 0.5}, HeldItem: held, BlockRuntimeID: rid,
	}
	_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
	stay(3)
	amu.Lock()
	tick++
	pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, Pitch: pitch, Yaw: yaw, HeadYaw: yaw, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, InteractPitch: pitch, InteractYaw: yaw}
	pk.InputData.Set(packet.InputFlagPerformItemInteraction)
	pk.ItemInteractionData = protocol.Option(td)
	_ = conn.WritePacket(pk)
	amu.Unlock()
	stay(10)
	mu.Lock()
	id := lastIdent
	mu.Unlock()
	ok(id == "minecraft:zombie", "スポーンエッグで中のモブがゾンビになった", "スポーンエッグで中身が変わらない（"+id+"）")
	phase("近くで待つ（湧くか）")
	n0 := count()
	for i := 0; i < 40 && count()-n0 == 0; i++ {
		stay(5)
	}
	ok(count()-n0 > 0, fmt.Sprintf("近くにいる間にゾンビが湧く（%d 体）", count()-n0), "近くにいてもゾンビが湧かない")
	stay(20)
	ok(count()-n0 <= 4, "1 回に 4 体まで", fmt.Sprintf("1 回に %d 体（4 より多い）", count()-n0))
	phase("遠くへ（30 ブロック）")
	cmd("/kill @e[type=zombie]")
	tp(bx-30, by, bz)
	stay(20)
	n1 := count()
	stay(500)
	ok(count() == n1, "16 より遠いと湧かない", fmt.Sprintf("遠くでも %d 体湧いた", count()-n1))
	phase("戻ってサバイバルで壊す")
	tp(bx, by, bz)
	cmd("/gamemode survival")
	cmd("/kill @e[type=zombie]")
	// 速すぎる破壊にならないよう、効率 V のネザライトのツルハシで時間をかけて壊す
	cmd("/clear @s")
	cmd("/give @s netherite_pickaxe 1")
	stay(10)
	cmd("/enchant @s efficiency 5")
	cmd("/effect @s haste 60 50 true")
	mu.Lock()
	pick := inv[0]
	mu.Unlock()
	_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: pick, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
	stay(10)
	mu.Lock()
	o0 := orbs
	mu.Unlock()
	amu.Lock()
	auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: sp, Face: 4}})
	amu.Unlock()
	for i := 0; i < 40; i++ {
		amu.Lock()
		auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCrackBreak, BlockPos: sp, Face: 4}})
		amu.Unlock()
		stay(1)
	}
	amu.Lock()
	auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: sp, Face: 4}})
	amu.Unlock()
	stay(20)
	mu.Lock()
	o := orbs - o0
	mu.Unlock()
	ok(o > 0, fmt.Sprintf("壊すと経験値オーブが出る（%d 個）", o), "壊しても経験値オーブが出ない")
	phase("おわり")
	cmd("/kill @e[type=zombie]")
	stay(10)
	os.Exit(0)
}

// KARO_TRIAL: トライアルスポナー（サバイバルで近づくと湧くか・倒すと報酬が出るか）と保管庫（トライアルの鍵で開くか）
func trialPhase(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string), stay func(int), phase func(string), ok func(bool, string, string), at func(int32, int32, int32) string, zombies func() int, items func() int, shows func() int, click func(int32, protocol.BlockPos), pos protocol.BlockPos) {
	_ = conn
	_ = gd
	phase("トライアルスポナー（サバイバルで近く）")
	cmd(fmt.Sprintf("/setblock %s trial_spawner", at(3, 0, 0)))
	// karo-server: 中身の無いトライアルスポナーは動かない（BDS と同じ）ので、クリエイティブでゾンビのスポーンエッグを当てる
	if os.Getenv("KARO_TRIAL_EGG") != "" {
		cmd("/gamemode creative")
		cmd("/clear @s")
		cmd("/give @s zombie_spawn_egg 1")
		stay(20)
		click(0, pos)
		stay(10)
	}
	cmd("/gamemode survival")
	cmd("/clear @s")
	cmd("/effect @s resistance 120 255 true")
	n0 := zombies()
	for i := 0; i < 60 && zombies()-n0 == 0; i++ {
		stay(5)
	}
	ok(zombies()-n0 > 0, fmt.Sprintf("トライアルスポナーが近づくと湧かせる（%d 体）", zombies()-n0), "トライアルスポナーが近づいても湧かない")
	phase("湧いたのを倒し続ける（/kill）")
	i0 := items()
	for i := 0; i < 30 && items() == i0; i++ {
		cmd("/kill @e[type=zombie]")
		stay(20)
	}
	ok(items() > i0, fmt.Sprintf("トライアルスポナーが片付くと報酬を出す（%d 個）", items()-i0), "トライアルスポナーが片付いても報酬が出ない")
	phase("保管庫")
	cmd(fmt.Sprintf("/setblock %s vault", at(3, 0, 2)))
	cmd("/kill @e[type=item]")
	cmd("/clear @s")
	cmd("/give @s trial_key 1")
	stay(30)
	i1 := items()
	click(0, protocol.BlockPos{pos[0], pos[1], pos[2] + 2})
	stay(140)
	ok(items() > i1, fmt.Sprintf("保管庫がトライアルの鍵で開いて中身を出す（%d 個）", items()-i1), "保管庫がトライアルの鍵で開かない")
	ok(shows() > 1, fmt.Sprintf("保管庫の中に物が浮かぶ（display_item %d 回）", shows()), "保管庫の中に物が浮かばない（display_item が来ない）")
	phase("おわり")
	cmd("/kill @e[type=zombie]")
	stay(10)
	os.Exit(0)
}
