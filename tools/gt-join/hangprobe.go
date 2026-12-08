package main

// hangprobe: BDS と karo-server で、絵画・首ひもの結び目・エンダーアイ・シュルカーの弾・ラマの唾の
// パケットをそのまま並べて見る（比べるための道具。確認OK/NG は出さない）。
//   KARO_PROBE=paint|leash|eye|shulker|llama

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

var lastRid uint64
var probeYaw, probePitch float32 = -90, 10

func probeCam() mgl32.Vec3 {
	y := float64(probeYaw) * math.Pi / 180
	p := float64(probePitch) * math.Pi / 180
	return mgl32.Vec3{float32(-math.Sin(y) * math.Cos(p)), float32(-math.Sin(p)), float32(math.Cos(y) * math.Cos(p))}
}
var probeBlockRID uint32 = 2150698529
var probeMu sync.Mutex
var probeHot [9]protocol.ItemInstance

func hangProbe(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.AddPainting:
			lastRid = p.EntityRuntimeID
			fmt.Printf("[P %6d] AddPainting %+v\n", ms(), *p)
		case *packet.AddActor:
			if p.EntityType == "minecraft:painting" || p.EntityType == "minecraft:leash_knot" {
				lastRid = p.EntityRuntimeID
			}
			fmt.Printf("[P %6d] AddActor type=%s uid=%d rid=%d pos=%v vel=%v pitch=%v yaw=%v head=%v body=%v attrs=%v meta=%v props=%+v links=%v\n", ms(), p.EntityType, p.EntityUniqueID, p.EntityRuntimeID, p.Position, p.Velocity, p.Pitch, p.Yaw, p.HeadYaw, p.BodyYaw, p.Attributes, p.EntityMetadata, p.EntityProperties, p.EntityLinks)
		case *packet.RemoveActor:
			fmt.Printf("[P %6d] RemoveActor %d\n", ms(), p.EntityUniqueID)
		case *packet.AddItemActor:
			fmt.Printf("[P %6d] AddItemActor %s×%d pos=%v vel=%v\n", ms(), names[p.Item.Stack.NetworkID], p.Item.Stack.Count, p.Position, p.Velocity)
		case *packet.LevelEvent:
			if p.EventType != 3001 && p.EventType != 3002 {
				fmt.Printf("[P %6d] LevelEvent %d pos=%v data=%d\n", ms(), p.EventType, p.Position, p.EventData)
			}
		case *packet.LevelSoundEvent:
			fmt.Printf("[P %6d] Sound %v pos=%v data=%d type=%q\n", ms(), p.SoundType, p.Position, p.ExtraData, p.EntityType)
		case *packet.ActorEvent:
			fmt.Printf("[P %6d] ActorEvent rid=%d ev=%d data=%d\n", ms(), p.EntityRuntimeID, p.EventType, p.EventData)
		case *packet.SetActorData:
			if p.EntityRuntimeID != gd.EntityRuntimeID {
				fmt.Printf("[P %6d] SetActorData rid=%d %v\n", ms(), p.EntityRuntimeID, p.EntityMetadata)
			}
		case *packet.SetActorMotion:
			fmt.Printf("[P %6d] SetActorMotion rid=%d %v\n", ms(), p.EntityRuntimeID, p.Velocity)
		case *packet.MoveActorAbsolute:
			fmt.Printf("[P %6d] MoveAbs rid=%d %v rot=%v flags=%d\n", ms(), p.EntityRuntimeID, p.Position, p.Rotation, p.Flags)
		case *packet.MoveActorDelta:
			fmt.Printf("[P %6d] MoveDelta %+v\n", ms(), *p)
		case *packet.SetActorLink:
			fmt.Printf("[P %6d] SetActorLink %+v\n", ms(), p.EntityLink)
		case *packet.InventoryContent:
			fmt.Printf("[P %6d] content win=%d n=%d first=%s\n", ms(), p.WindowID, len(p.Content), func() string { if len(p.Content) > 0 { return names[p.Content[0].Stack.NetworkID] }; return "" }())
			if p.WindowID == 0 {
				probeMu.Lock()
				for i, it := range p.Content {
					if i < 9 {
						probeHot[i] = it
					}
				}
				probeMu.Unlock()
			}
		case *packet.InventorySlot:
			fmt.Printf("[P %6d] islot win=%d slot=%d %s\n", ms(), p.WindowID, p.Slot, names[p.NewItem.Stack.NetworkID])
			if p.WindowID == 0 && p.Slot < 9 {
				probeMu.Lock()
				probeHot[p.Slot] = p.NewItem
				probeMu.Unlock()
				fmt.Printf("[P %6d] slot %d = %s×%d\n", ms(), p.Slot, names[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count)
			}
		case *packet.UpdateBlock:
			fmt.Printf("[P %6d] UpdateBlock %v rid=%d\n", ms(), p.Position, p.NewBlockRuntimeID)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				fmt.Printf("[P %6d] cmd %v %s %v\n", ms(), m.Success, m.Message, m.Parameters)
			}
		case *packet.Text:
			fmt.Printf("[P %6d] text %s %v\n", ms(), p.Message, p.Parameters)
		}
	})
	itemID := func(n string) int32 {
		for _, it := range gd.Items {
			if it.Name == n {
				return int32(it.RuntimeID)
			}
		}
		return 0
	}
	cmd := func(line string) {
		fmt.Printf("[P %6d] > %s\n", ms(), line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(300 * time.Millisecond)
	}
	p := gd.PlayerPosition
	bx, by, bz := int32(p[0]), int32(p[1]-1.62), int32(p[2])
	if v := os.Getenv("KARO_AT"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	eye := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	tick := uint64(7000)
	stay := func(n int) {
		for i := 0; i < n; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: probeYaw, HeadYaw: probeYaw, Pitch: probePitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: probeCam()})
			time.Sleep(50 * time.Millisecond)
		}
	}
	lookAt := func(t mgl32.Vec3) {
		d := t.Sub(eye)
		probeYaw = float32(math.Atan2(float64(-d[0]), float64(d[2])) * 180 / math.Pi)
		probePitch = float32(-math.Atan2(float64(d[1]), math.Hypot(float64(d[0]), float64(d[2]))) * 180 / math.Pi)
	}
	useOn := func(item string, b protocol.BlockPos, face int32) {
		_ = itemID
		slot := byte(255)
		probeMu.Lock()
		for i := byte(0); i < 9; i++ {
			if names[probeHot[i].Stack.NetworkID] == item && probeHot[i].Stack.Count > 0 {
				slot = i
				break
			}
		}
		if slot == 255 {
			slot = 0
		}
		held := probeHot[slot]
		probeMu.Unlock()
		lookAt(mgl32.Vec3{float32(b.X()) + 0.5, float32(b.Y()) + 0.5, float32(b.Z()) + 0.5})
		stay(2)
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(100 * time.Millisecond)
		fmt.Printf("[P %6d] use %s(slot %d %+v) on %v face %d\n", ms(), item, slot, held.Stack.ItemType, b, face)
		td := protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			BlockPosition: b, BlockFace: face, HotBarSlot: int32(slot), Position: eye, ClickedPosition: mgl32.Vec3{0, 0.5, 0.5}, HeldItem: held,
			BlockRuntimeID: probeBlockRID,
		}
		if os.Getenv("KARO_PROBE_FEET") != "" {
			td.Position = eye.Sub(mgl32.Vec3{0, 1.62, 0})
		}
		if os.Getenv("KARO_PROBE_LEGACY") != "" {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &td})
			return
		}
		tick++
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: probeYaw, HeadYaw: probeYaw, Pitch: probePitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: probeCam()}
		pk.InputData.Set(packet.InputFlagPerformItemInteraction)
		pk.ItemInteractionData = protocol.Option(td)
		_ = conn.WritePacket(pk)
	}
	_ = useOn
	time.Sleep(1500 * time.Millisecond)
	cmd(fmt.Sprintf("/tp @s %d %d %d", bx, by, bz))
	tick++
	{
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: probeYaw, HeadYaw: probeYaw, Pitch: probePitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: probeCam()}
		pk.InputData.Set(packet.InputFlagHandledTeleport)
		_ = conn.WritePacket(pk)
	}
	stay(20)
	switch os.Getenv("KARO_PROBE") {
	case "struct":
		// 構造物から絵画を読む（BDS は物を使う操作を受け付けないので、置き方以外の比較に使う）
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+1, by, bz-4, bx+2, by+6, bz+4))
		stay(5)
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx, by, bz-5, bx+2, by+6, bz-5))
		cmd("/kill @e[type=painting]")
		stay(5)
		cmd(fmt.Sprintf("/structure load %s %d %d %d", probeStruct(), bx, by, bz-4))
		stay(20)
		cmd("/testfor @e[type=painting]")
		cmd(fmt.Sprintf("/summon leash_knot %d %d %d", bx-2, by, bz))
		stay(10)
		cmd("/gamemode survival")
		stay(10)
		if os.Getenv("KARO_PROBE_HIT") != "" {
			fmt.Printf("[P %6d] ---- 殴る %d\n", ms(), lastRid)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: lastRid, ActionType: protocol.UseItemOnEntityActionAttack, Position: eye,
			}})
			stay(20)
			fmt.Printf("[P %6d] ---- 支え\n", ms())
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+3, by, bz-4, bx+3, by+6, bz-1))
			stay(30)
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
			cmd(fmt.Sprintf("/structure load %s %d %d %d", probeStruct(), bx, by, bz-4))
			stay(10)
			fmt.Printf("[P %6d] ---- 爆発\n", ms())
			cmd(fmt.Sprintf("/summon tnt %d %d %d", bx+1, by+2, bz-1))
			stay(100)
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
			cmd(fmt.Sprintf("/structure load %s %d %d %d", probeStruct(), bx, by, bz-4))
			stay(10)
			fmt.Printf("[P %6d] ---- クリエイティブ\n", ms())
			cmd("/gamemode creative")
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: lastRid, ActionType: protocol.UseItemOnEntityActionAttack, Position: eye,
			}})
			stay(20)
			cmd("/gamemode survival")
			fmt.Printf("[P %6d] ---- 前の物を置き換え（同じ所に別の物）\n", ms())
			cmd(fmt.Sprintf("/setblock %d %d %d stone", bx+2, by+2, bz))
			stay(20)
		}
	case "place":
		cmd("/clear")
		cmd("/give @s stone 5")
		cmd("/give @s painting 5")
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
		stay(10)
		cmd("/tp @s ~ ~ ~")
		useOn("minecraft:stone", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		stay(10)
		cmd(fmt.Sprintf("/testforblock %d %d %d stone", bx+2, by+2, bz))
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 3, bz}, 4)
		stay(10)
		cmd("/testfor @e[type=painting]")
		cmd(fmt.Sprintf("/summon painting %d %d %d", bx+2, by+2, bz))
		stay(10)
		cmd("/testfor @e[type=painting]")
	case "paint":
		cmd("/gamemode survival")
		cmd("/clear")
		cmd("/give @s painting 20")
		// 東の x+3 に高さ 6・幅 9 の石の壁、その手前を空ける
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+1, by, bz-4, bx+2, by+6, bz+4))
		time.Sleep(500 * time.Millisecond)
		stay(5)
		// 西の面（4）
		for i := 0; i < 6; i++ {
			useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
			stay(10)
			cmd(fmt.Sprintf("/kill @e[type=painting]"))
			stay(5)
		}
		// 床・天井には置けない
		useOn("minecraft:painting", protocol.BlockPos{bx + 1, by - 1, bz}, 1)
		stay(10)
		// 小さい所（1×1 の穴）
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+2, by, bz-4, bx+2, by+6, bz+4))
		cmd(fmt.Sprintf("/setblock %d %d %d air", bx+2, by+2, bz))
		stay(5)
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		stay(10)
		// 殴る（サバイバル）
		fmt.Printf("[P %6d] ---- 殴る\n", ms())
		cmd("/testfor @e[type=painting]")
		hit := func() {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: lastRid, ActionType: protocol.UseItemOnEntityActionAttack, Position: eye,
			}})
		}
		hit()
		stay(20)
		// 支えを消す
		fmt.Printf("[P %6d] ---- 支えを消す\n", ms())
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		stay(10)
		cmd(fmt.Sprintf("/setblock %d %d %d air", bx+3, by+2, bz))
		stay(30)
		// クリエイティブで殴る
		fmt.Printf("[P %6d] ---- クリエイティブで殴る\n", ms())
		cmd(fmt.Sprintf("/setblock %d %d %d stone", bx+3, by+2, bz))
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		stay(10)
		cmd("/gamemode creative")
		hit()
		stay(20)
		cmd("/gamemode survival")
		// 爆発
		fmt.Printf("[P %6d] ---- 爆発\n", ms())
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		stay(10)
		cmd(fmt.Sprintf("/summon tnt %d %d %d", bx+1, by+2, bz-3))
		stay(100)
		// 残す（保存を見る）
		cmd("/fill ~-5 ~-1 ~-5 ~5 ~6 ~5 air 0 replace fire")
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by, bz-4, bx+3, by+6, bz+4))
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+1, by, bz-4, bx+2, by+6, bz+4))
		stay(5)
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 2, bz}, 4)
		useOn("minecraft:painting", protocol.BlockPos{bx + 3, by + 4, bz - 3}, 4)
		stay(10)
	}
	stay(40)
}

func probeStruct() string {
	if v := os.Getenv("KARO_STRUCT"); v != "" {
		return v
	}
	return "paint"
}
