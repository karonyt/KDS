package main

// flowerpot: 植木鉢（FlowerPot の BE・PlantBlock）。BDS と karo-server の両方で流して並べる。
//  1. /setblock flower_pot → ポピーで触る（植わる・ポピーが 1 減る・BlockActorData に PlantBlock）
//  2. サボテンで触る（植わっているときは何も起きない？）
//  3. 空の手で触る（取り出す・ポピーが戻る）
//  4. 土で触る（植えられない物）
//  5. 植え直して /setblock air destroy（植木鉢とポピーが落ちる）
//  KARO_AT=x,y,z で場所（既定はいる所の 40 上）

import (
	"fmt"
	"math"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func flowerpotProbe(conn *minecraft.Conn, gd minecraft.GameData) {
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	var mu sync.Mutex
	inv := map[int]protocol.ItemInstance{}
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	rids := map[protocol.BlockPos]uint32{}
	plant := ""
	drops := map[string]int{}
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
				fmt.Printf("[P %6d] InventorySlot slot=%d %s×%d\n", ms(), p.Slot, names[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count)
			}
		case *packet.UpdateBlock:
			if p.Layer == 0 {
				rids[p.Position] = p.NewBlockRuntimeID
			}
			fmt.Printf("[P %6d] UpdateBlock %v rid=%d layer=%d flags=%d\n", ms(), p.Position, p.NewBlockRuntimeID, p.Layer, p.Flags)
		case *packet.BlockActorData:
			if id, _ := p.NBTData["id"].(string); id == "FlowerPot" {
				plant = ""
				if pb, ok := p.NBTData["PlantBlock"].(map[string]any); ok {
					plant, _ = pb["name"].(string)
				}
			}
			fmt.Printf("[P %6d] BlockActorData %v %v\n", ms(), p.Position, p.NBTData)
		case *packet.AddItemActor:
			drops[names[p.Item.Stack.NetworkID]] += int(p.Item.Stack.Count)
			fmt.Printf("[P %6d] AddItemActor %s×%d\n", ms(), names[p.Item.Stack.NetworkID], p.Item.Stack.Count)
		case *packet.LevelSoundEvent:
			fmt.Printf("[P %6d] LevelSoundEvent %d %v %q\n", ms(), p.SoundType, p.Position, p.EntityType)
		case *packet.Text:
			fmt.Printf("[P %6d] Text %q %v\n", ms(), p.Message, p.Parameters)
		default:
			if os.Getenv("KARO_POT_ALL") != "" {
				n := fmt.Sprintf("%T", pk)
				if !strings.Contains("LevelChunk SubChunk NetworkChunkPublisherUpdate SetTime SyncWorldClocks CreativeContent CraftingData ItemRegistry BiomeDefinitionList AvailableCommands JigsawStructureData", strings.TrimPrefix(n, "*packet.")) {
					v := fmt.Sprintf("%+v", pk)
					if len(v) > 400 {
						v = v[:400]
					}
					fmt.Printf("[P %6d] %s %s\n", ms(), n, v)
				}
			}
		}
	})
	count := func(n string) int {
		mu.Lock()
		defer mu.Unlock()
		c := 0
		for _, it := range inv {
			if names[it.Stack.NetworkID] == n {
				c += int(it.Stack.Count)
			}
		}
		return c
	}
	slotOf := func(n string) int32 {
		mu.Lock()
		defer mu.Unlock()
		for i := 0; i < 9; i++ {
			if names[inv[i].Stack.NetworkID] == n && inv[i].Stack.Count > 0 {
				return int32(i)
			}
		}
		for i := 0; i < 9; i++ {
			if inv[i].Stack.Count == 0 && n == "" {
				return int32(i)
			}
		}
		return -1
	}
	cmd := func(line string) {
		fmt.Printf("[P %6d] > %s\n", ms(), line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(300 * time.Millisecond)
	}
	p0 := gd.PlayerPosition
	bx, by, bz := int32(p0[0]), int32(p0[1]-1.62)+40, int32(p0[2])
	if v := os.Getenv("KARO_AT"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	eye := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	// 植木鉢は小さい（高さ 0.375）。BDS は目線が当たるかを確かめるので、鉢の上の真ん中を見る
	yaw, pitch := float32(-90), float32(math.Atan2(1.62-0.3, 2)*180/math.Pi)
	tick := uint64(9000)
	var amu sync.Mutex
	auth := func(td *protocol.UseItemTransactionData, flags ...int) {
		tick++
		y, pt := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
		cam := mgl32.Vec3{float32(-math.Sin(y) * math.Cos(pt)), float32(-math.Sin(pt)), float32(math.Cos(y) * math.Cos(pt))}
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: yaw, HeadYaw: yaw, Pitch: pitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam, InteractPitch: pitch, InteractYaw: yaw}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		if td != nil {
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(*td)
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
	phase := func(s string) { fmt.Printf("[P %6d] ==== %s ====\n", ms(), s) }
	pot := protocol.BlockPos{bx + 2, by, bz}
	use := func(item string) {
		slot := slotOf(item)
		if slot < 0 {
			fmt.Printf("[P %6d] 手に %q が無い\n", ms(), item)
			return
		}
		mu.Lock()
		held := inv[int(slot)]
		rid := rids[pot]
		mu.Unlock()
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
		time.Sleep(150 * time.Millisecond)
		fmt.Printf("[P %6d] ---- 植木鉢を触る（手 %d: %s×%d）\n", ms(), slot, names[held.Stack.NetworkID], held.Stack.Count)
		td := protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			BlockPosition: pot, BlockFace: 1, HotBarSlot: slot, Position: eye, ClickedPosition: mgl32.Vec3{0.5, 0.375, 0.5},
			HeldItem: held, BlockRuntimeID: rid,
		}
		if os.Getenv("KARO_PROBE_FEET") != "" {
			td.Position = eye.Sub(mgl32.Vec3{0, 1.62, 0})
		}
		amu.Lock()
		if os.Getenv("KARO_PROBE_LEGACY") != "" {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &td})
		} else {
			auth(&td)
		}
		amu.Unlock()
	}
	check := func(ok bool, s string) {
		if ok {
			fmt.Println("確認OK 植木鉢: " + s)
		} else {
			fmt.Println("確認NG 植木鉢: " + s)
		}
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule domobspawning false")
	cmd("/gamerule sendcommandfeedback true")
	cmd(fmt.Sprintf("/tp @s %d %d %d -90 %.1f", bx, by, bz, pitch))
	amu.Lock()
	auth(nil, packet.InputFlagHandledTeleport)
	amu.Unlock()
	stay(20)
	cmd(fmt.Sprintf("/fill %s %s air", at(-4, 0, -4), at(4, 3, 4)))
	cmd(fmt.Sprintf("/fill %s %s stone", at(-4, -1, -4), at(4, -1, 4)))
	cmd(fmt.Sprintf("/fill %s %s allow", at(-4, -2, -4), at(4, -2, 4)))
	cmd("/gamemode survival")
	cmd("/clear @s")
	cmd(fmt.Sprintf("/setblock %s flower_pot", at(2, 0, 0)))
	cmd("/give @s poppy 2")
	cmd("/give @s cactus 1")
	cmd("/give @s dirt 1")
	stay(20)
	phase("ポピーで触る")
	use("minecraft:poppy")
	stay(20)
	mu.Lock()
	p1 := plant
	mu.Unlock()
	check(p1 == "minecraft:poppy", fmt.Sprintf("ポピーが植わった（PlantBlock %q）", p1))
	check(count("minecraft:poppy") == 1, fmt.Sprintf("ポピーが 1 つ減った（%d）", count("minecraft:poppy")))
	phase("植わっている所をサボテンで触る")
	use("minecraft:cactus")
	stay(20)
	fmt.Printf("[P %6d] サボテン %d・ポピー %d・植わっている %q\n", ms(), count("minecraft:cactus"), count("minecraft:poppy"), plant)
	phase("空の手で触る")
	use("")
	stay(20)
	mu.Lock()
	p2 := plant
	mu.Unlock()
	check(p2 == "", fmt.Sprintf("空の手で取り出した（PlantBlock %q）", p2))
	check(count("minecraft:poppy") == 2, fmt.Sprintf("ポピーが手に戻った（%d）", count("minecraft:poppy")))
	phase("土で触る")
	use("minecraft:dirt")
	stay(20)
	fmt.Printf("[P %6d] 土 %d・植わっている %q\n", ms(), count("minecraft:dirt"), plant)
	phase("サボテンを植えて /setblock destroy")
	use("minecraft:cactus")
	stay(20)
	mu.Lock()
	p3 := plant
	mu.Unlock()
	check(p3 == "minecraft:cactus", fmt.Sprintf("サボテンが植わった（%q）", p3))
	cmd(fmt.Sprintf("/setblock %s air destroy", at(2, 0, 0)))
	stay(30)
	mu.Lock()
	d := fmt.Sprint(drops)
	dp, dc := drops["minecraft:flower_pot"], drops["minecraft:cactus"]
	mu.Unlock()
	check(dp == 1 && dc == 1, "壊すと植木鉢と中身が落ちる "+d)
	phase("おわり")
	stay(10)
	os.Exit(0)
}
