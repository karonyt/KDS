package main

// lectern: BDS と karo-server で、書見台のパケットをそのまま並べて見る（比べるための道具。確認OK/NG は出さない）。
// 本と羽ペン（3 ページ書く）を置く → 空の手で触る（窓が開くか）→ LecternUpdate でめくる（比較器・powered_bit）
// → 叩く（本が落ちるか）→ 置き直して壊す（本が落ちるか）。
//   KARO_AT=x,y,z で場所（既定はいる所の 40 上）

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

func lecternProbe(conn *minecraft.Conn, gd minecraft.GameData) {
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	var mu sync.Mutex
	inv := map[int]protocol.ItemInstance{}
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	blockNames := map[uint32]string{}
	rids := map[protocol.BlockPos]uint32{}
	// 確かめる数（KARO_LEC_PHASE の 2 回目で使う）
	opens, bookDrops := 0, 0
	noisy := map[string]bool{"*packet.LevelChunk": true, "*packet.SubChunk": true, "*packet.NetworkChunkPublisherUpdate": true, "*packet.SetTime": true,
		"*packet.MoveActorDelta": true, "*packet.UpdateAttributes": true, "*packet.SetActorMotion": true, "*packet.MovePlayer": true, "*packet.CorrectPlayerMovePrediction": true,
		"*packet.PlayerList": true, "*packet.UpdateAbilities": true, "*packet.AvailableCommands": true, "*packet.CreativeContent": true, "*packet.CraftingData": true,
		"*packet.BiomeDefinitionList": true, "*packet.ItemRegistry": true, "*packet.ServerboundLoadingScreen": true, "*packet.LevelEventGeneric": true,
		"*packet.UpdateAdventureSettings": true, "*packet.SyncActorProperty": true, "*packet.SetActorData": true, "*packet.MoveActorAbsolute": true}
	_ = blockNames
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				mu.Lock()
				for i, it := range p.Content {
					inv[i] = it
				}
				mu.Unlock()
			}
			fmt.Printf("[L %6d] InventoryContent win=%d %d 個\n", ms(), p.WindowID, len(p.Content))
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				mu.Lock()
				inv[int(p.Slot)] = p.NewItem
				mu.Unlock()
			}
			fmt.Printf("[L %6d] InventorySlot win=%d slot=%d %s×%d\n", ms(), p.WindowID, p.Slot, names[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count)
		case *packet.AddItemActor:
			if names[p.Item.Stack.NetworkID] == "minecraft:writable_book" {
				mu.Lock()
				bookDrops++
				mu.Unlock()
			}
			fmt.Printf("[L %6d] AddItemActor %s×%d pos=%v vel=%v nbt=%v\n", ms(), names[p.Item.Stack.NetworkID], p.Item.Stack.Count, p.Position, p.Velocity, p.Item.Stack.NBTData)
		case *packet.UpdateBlock:
			if p.Layer == 0 {
				mu.Lock()
				rids[p.Position] = p.NewBlockRuntimeID
				mu.Unlock()
			}
			fmt.Printf("[L %6d] UpdateBlock %v rid=%d layer=%d flags=%d\n", ms(), p.Position, p.NewBlockRuntimeID, p.Layer, p.Flags)
		case *packet.ContainerOpen:
			if p.ContainerType == 25 {
				mu.Lock()
				opens++
				mu.Unlock()
			}
			fmt.Printf("[L %6d] ContainerOpen %+v\n", ms(), *p)
		default:
			n := fmt.Sprintf("%T", pk)
			if noisy[n] {
				return
			}
			s := fmt.Sprintf("%+v", pk)
			if len(s) > 900 {
				s = s[:900] + "…"
			}
			fmt.Printf("[L %6d] %s %s\n", ms(), n, s)
		}
	})
	cmd := func(line string) {
		fmt.Printf("[L %6d] > %s\n", ms(), line)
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
	// BDS は入力が途切れるとプレイヤーの tick が進まず、触っても無視する。50ms ごとに送り続ける
	var amu sync.Mutex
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
	phase := func(s string) { fmt.Printf("[L %6d] ==== %s ====\n", ms(), s) }
	hold := func(slot byte) {
		mu.Lock()
		it := inv[int(slot)]
		mu.Unlock()
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: it, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	lec := protocol.BlockPos{bx + 2, by, bz}
	target := lec
	click := func(slot int32) {
		mu.Lock()
		held := inv[int(slot)]
		lecRID := rids[target]
		mu.Unlock()
		fmt.Printf("[L %6d] ---- 書見台を触る（手 %d: %s×%d）\n", ms(), slot, names[held.Stack.NetworkID], held.Stack.Count)
		td := protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			BlockPosition: target, BlockFace: 1, HotBarSlot: slot, Position: eye, ClickedPosition: mgl32.Vec3{0.5, 0.9, 0.5},
			HeldItem: held, BlockRuntimeID: lecRID,
		}
		if os.Getenv("KARO_PROBE_FEET") != "" {
			td.Position = eye.Sub(mgl32.Vec3{0, 1.62, 0})
		}
		amu.Lock()
		defer amu.Unlock()
		tick++
		yr, pr := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
		cam := mgl32.Vec3{float32(-math.Sin(yr) * math.Cos(pr)), float32(-math.Sin(pr)), float32(math.Cos(yr) * math.Cos(pr))}
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, Pitch: pitch, Yaw: yaw, HeadYaw: yaw, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam, InteractPitch: pitch, InteractYaw: yaw}
		pk.InputData.Set(packet.InputFlagPerformItemInteraction)
		pk.ItemInteractionData = protocol.Option(td)
		_ = conn.WritePacket(pk)
		if os.Getenv("KARO_PROBE_LEGACY") != "" {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &td})
		}
	}
	turn := func(page, count byte) {
		fmt.Printf("[L %6d] ---- めくる page=%d count=%d\n", ms(), page, count)
		_ = conn.WritePacket(&packet.LecternUpdate{Page: page, PageCount: count, Position: lec})
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule domobspawning false")
	cmd("/gamerule dodaylightcycle false")
	cmd("/gamerule sendcommandfeedback true")
	cmd(fmt.Sprintf("/tp @s %d %d %d -90 20", bx, by, bz))
	amu.Lock()
	auth(nil, packet.InputFlagHandledTeleport)
	amu.Unlock()
	stay(20)
	// KARO_LEC_PHASE=1: 本を置いて 2 ページ目にして終わる。=2（再起動のあと）: 本が残っているか・壊すと本が落ちるか
	if os.Getenv("KARO_LEC_PHASE") == "2" {
		lecternPhase2(conn, cmd, hold, click, stay, phase, func() (int, int) { mu.Lock(); defer mu.Unlock(); return opens, bookDrops }, func(a []protocol.PlayerBlockAction) { amu.Lock(); auth(a); amu.Unlock() }, lec, at(2, 0, 0))
		return
	}
	cmd(fmt.Sprintf("/fill %s %s air", at(-6, 0, -6), at(6, 4, 6)))
	cmd(fmt.Sprintf("/fill %s %s stone", at(-6, -1, -6), at(6, -1, 6)))
	// 試験のワールドは deny の下にあることがある。allow を上に置くと触れる（players::denied）
	cmd(fmt.Sprintf("/fill %s %s allow", at(-6, -2, -6), at(6, -2, 6)))
	cmd("/gamemode survival")
	cmd("/clear @s")
	cmd("/give @s writable_book 1")
	stay(20)
	phase("本と羽ペンに 3 ページ書く")
	for i := 0; i < 3 && os.Getenv("KARO_NOEDIT") == ""; i++ {
		act := uint32(packet.BookActionReplacePage)
		if i > 0 {
			act = packet.BookActionAddPage
		}
		_ = conn.WritePacket(&packet.BookEdit{InventorySlot: 0, ActionType: act, PageNumber: int32(i), Text: fmt.Sprintf("page %d", i)})
		time.Sleep(200 * time.Millisecond)
	}
	stay(10)
	phase("書見台と比較器（北・南・東）")
	cmd(fmt.Sprintf("/setblock %s lectern", at(2, 0, 0)))
	for _, d := range []struct{ off, dir string }{{"2 0 1", "south"}, {"2 0 -1", "north"}, {"3 0 0", "east"}} {
		var x, y, z int32
		fmt.Sscanf(d.off, "%d %d %d", &x, &y, &z)
		cmd(fmt.Sprintf("/setblock %s unpowered_comparator [\"minecraft:cardinal_direction\"=\"%s\"]", at(x, y, z), d.dir))
	}
	stay(20)
	if os.Getenv("KARO_SANITY") != "" {
		phase("確かめ: 床に石を置く")
		cmd("/give @s stone 4")
		stay(10)
		target = protocol.BlockPos{bx + 1, by - 1, bz}
		mu.Lock()
		rids[target] = 2150698529
		mu.Unlock()
		hold(1)
		click(1)
		stay(30)
		target = lec
	}
	phase("本を置く")
	hold(0)
	click(0)
	stay(30)
	if os.Getenv("KARO_LEC_PHASE") == "1" {
		turn(2, 3)
		stay(20)
		phase("1 回目おわり（本を置いて 2 ページ目）")
		os.Exit(0)
	}
	phase("空の手で触る")
	hold(1)
	click(1)
	stay(30)
	phase("めくる 1・2・0")
	for _, pg := range []byte{1, 2, 0} {
		turn(pg, 3)
		stay(30)
	}
	phase("窓を閉じる")
	_ = conn.WritePacket(&packet.ContainerClose{WindowID: 0, ContainerType: 0, ServerSide: false})
	stay(10)
	phase("叩く（サバイバル）")
	amu.Lock()
	auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: lec, Face: 1}})
	amu.Unlock()
	stay(5)
	amu.Lock()
	auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionAbortBreak, BlockPos: lec, Face: 1}})
	amu.Unlock()
	stay(30)
	phase("落ちた本を拾って置き直し、壊す")
	cmd("/clear @s")
	cmd("/kill @e[type=item]")
	cmd("/give @s writable_book 1")
	stay(10)
	hold(0)
	click(0)
	stay(20)
	cmd(fmt.Sprintf("/setblock %s air destroy", at(2, 0, 0)))
	stay(30)
	phase("記入済みの本（署名）を置く")
	cmd("/kill @e[type=item]")
	cmd(fmt.Sprintf("/setblock %s lectern", at(2, 0, 0)))
	cmd("/clear @s")
	cmd("/give @s writable_book 1")
	stay(10)
	_ = conn.WritePacket(&packet.BookEdit{InventorySlot: 0, ActionType: packet.BookActionReplacePage, PageNumber: 0, Text: "signed"})
	time.Sleep(200 * time.Millisecond)
	_ = conn.WritePacket(&packet.BookEdit{InventorySlot: 0, ActionType: packet.BookActionSign, Title: "T", Author: "A", XUID: ""})
	stay(10)
	hold(0)
	click(0)
	stay(30)
	_ = strings.TrimSpace
	phase("おわり")
	stay(10)
	os.Exit(0)
}

// 再起動のあと: 空の手で触って窓が開けば本が残っている。クリエイティブで壊すと本が落ちる。置き直して /setblock destroy でも落ちる
func lecternPhase2(conn *minecraft.Conn, cmd func(string), hold func(byte), click func(int32), stay func(int), phase func(string), counts func() (int, int), auth func([]protocol.PlayerBlockAction), lec protocol.BlockPos, at string) {
	_ = conn
	phase("再起動のあと: 空の手で触る")
	cmd("/gamemode survival")
	cmd("/clear @s")
	stay(10)
	hold(1)
	click(1)
	stay(30)
	if o, _ := counts(); o > 0 {
		fmt.Println("確認OK 書見台: 再起動のあとも本が載っている（触ると窓が開いた）")
	} else {
		fmt.Println("確認NG 書見台: 再起動のあと本が無い（窓が開かない）")
	}
	phase("クリエイティブで壊す")
	cmd("/gamemode creative")
	stay(10)
	auth([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: lec, Face: 1}})
	stay(30)
	if _, d := counts(); d > 0 {
		fmt.Println("確認OK 書見台: 壊すと本が落ちる")
	} else {
		fmt.Println("確認NG 書見台: 壊しても本が落ちない")
	}
	phase("置き直して /setblock destroy")
	_, d0 := counts()
	cmd("/gamemode survival")
	cmd(fmt.Sprintf("/setblock %s lectern", at))
	cmd("/give @s writable_book 1")
	stay(10)
	hold(0)
	click(0)
	stay(20)
	cmd(fmt.Sprintf("/setblock %s air destroy", at))
	stay(30)
	if _, d := counts(); d > d0 {
		fmt.Println("確認OK 書見台: /setblock destroy で本が落ちる")
	} else {
		fmt.Println("確認NG 書見台: /setblock destroy で本が落ちない")
	}
	phase("おわり")
	os.Exit(0)
}
