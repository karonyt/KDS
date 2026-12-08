package main

// "tntcap" モード: TNT に火をつけてから爆発するまでに、サーバーが送るパケットをそのまま全部書き出す。
// BDS（KARO_RAKNET=1）と karo-server の両方に入って、出力を見比べるための道具。
// 出現地点の近く（x+6）に石の床を作り、次を順に行う:
//   R: 赤石ブロックで火をつける / S: /summon tnt / F: 火打石 / C: 2 つ並べて連鎖
//   G: mobgriefing false で赤石 / X: tntexplodes false で赤石 / XF: tntexplodes false で火打石
// 地形のパケット（チャンク）や時刻などは省く。

import (
	"bytes"
	"fmt"
	"os"
	"reflect"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var tcap = struct {
	mu    sync.Mutex
	start time.Time
	on    bool
	slot0 protocol.ItemInstance
}{}

func tcapLog(format string, a ...any) {
	fmt.Printf("[cap %6d] "+format+"\n", append([]any{time.Since(tcap.start).Milliseconds()}, a...)...)
}

func metaString(m protocol.EntityMetadata) string {
	keys := make([]int, 0, len(m))
	for k := range m {
		keys = append(keys, int(k))
	}
	sort.Ints(keys)
	var b strings.Builder
	for _, k := range keys {
		v := m[uint32(k)]
		if k == 0 || k == 92 {
			if f, ok := v.(int64); ok {
				var bits []int
				for i := 0; i < 64; i++ {
					if f&(1<<i) != 0 {
						bits = append(bits, i+64*(k/92))
					}
				}
				fmt.Fprintf(&b, " %d=%T%v", k, v, bits)
				continue
			}
		}
		fmt.Fprintf(&b, " %d=%T(%v)", k, v, v)
	}
	return b.String()
}

func tntCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	base := gd.PlayerPosition
	bx, by, bz := int32(base.X())+6, int32(base.Y()-1.62), int32(base.Z())
	if v := os.Getenv("KARO_TNT_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	capInstall(gd)
	go func() {
		tcap.start = time.Now()
		tick := uint64(5000)
		standing := mgl32.Vec3{float32(bx) - 5.5, float32(by) + 1.62, float32(bz) + 0.5}
		stand := func() {
			for i := 0; i < 3; i++ {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: standing, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}
		// 立っている間ずっと入力を送る（BDS は入力が来ないと進めないことがある）
		go func() {
			for {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: standing, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
		at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
		phase := func(name string) {
			tcap.mu.Lock()
			tcap.on = true
			tcap.mu.Unlock()
			tcapLog("==== %s ====", name)
		}
		quiet := func() {
			tcap.mu.Lock()
			tcap.on = false
			tcap.mu.Unlock()
		}
		flint := func(dx, dy, dz int32) {
			cmd("/clear @s")
			cmd("/give @s flint_and_steel")
			time.Sleep(700 * time.Millisecond)
			tcap.mu.Lock()
			held := tcap.slot0
			tcap.mu.Unlock()
			tcapLog("火打石 held=%+v", held.Stack.ItemType)
			_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
			time.Sleep(200 * time.Millisecond)
			bp := protocol.BlockPos{bx + dx, by + dy, bz + dz}
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, BlockPosition: bp, BlockFace: 1, HotBarSlot: 0,
				HeldItem: held, Position: standing, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, BlockRuntimeID: 0, ClientPrediction: protocol.ClientPredictionSuccess,
			}})
		}
		time.Sleep(1500 * time.Millisecond)
		stand()
		if os.Getenv("KARO_TNT_X2") != "" {
			tntCaptureX2(cmd, at, phase, quiet)
			return
		}
		cmd("/gamerule tntexplodes true")
		cmd("/gamerule mobgriefing true")
		cmd("/gamemode creative")
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		time.Sleep(1500 * time.Millisecond)
		cmd("/setblock " + at(0, 0, 0) + " tnt")
		time.Sleep(500 * time.Millisecond)
		phase("R: 赤石ブロックで点火 " + at(0, 0, 0))
		cmd("/setblock " + at(0, 0, 1) + " redstone_block")
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		time.Sleep(800 * time.Millisecond)
		phase("S: /summon tnt " + at(4, 0, 0))
		cmd("/summon tnt " + at(4, 0, 0))
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		cmd("/setblock " + at(0, 0, 0) + " tnt")
		time.Sleep(800 * time.Millisecond)
		phase("F: 火打石で点火 " + at(0, 0, 0))
		flint(0, 0, 0)
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		cmd("/setblock " + at(8, 0, 0) + " tnt")
		cmd("/setblock " + at(10, 0, 0) + " tnt")
		time.Sleep(800 * time.Millisecond)
		phase("C: 連鎖 " + at(8, 0, 0) + " → " + at(10, 0, 0))
		cmd("/setblock " + at(8, 0, 1) + " redstone_block")
		time.Sleep(7000 * time.Millisecond)
		quiet()
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		cmd("/gamerule mobgriefing false")
		cmd("/setblock " + at(0, 0, 0) + " tnt")
		time.Sleep(800 * time.Millisecond)
		phase("G: mobgriefing false で赤石")
		cmd("/setblock " + at(0, 0, 1) + " redstone_block")
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd("/gamerule mobgriefing true")
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		cmd("/gamerule tntexplodes false")
		cmd("/setblock " + at(0, 0, 0) + " tnt")
		time.Sleep(800 * time.Millisecond)
		phase("X: tntexplodes false で赤石")
		cmd("/setblock " + at(0, 0, 1) + " redstone_block")
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd("/setblock " + at(0, 0, 1) + " air")
		cmd("/setblock " + at(0, 0, 0) + " tnt")
		time.Sleep(800 * time.Millisecond)
		phase("XF: tntexplodes false で火打石")
		flint(0, 0, 0)
		time.Sleep(5500 * time.Millisecond)
		quiet()
		phase("XS: tntexplodes false で /summon tnt")
		cmd("/summon tnt " + at(4, 0, 0))
		time.Sleep(5500 * time.Millisecond)
		quiet()
		cmd("/gamerule tntexplodes true")
		if os.Getenv("KARO_TNT_CREEPER") != "" {
			cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
			cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
			time.Sleep(800 * time.Millisecond)
			phase("K: クリーパー（start_exploding_forced）")
			cmd("/summon creeper " + at(4, 0, 0) + " 0 0 minecraft:start_exploding_forced")
			time.Sleep(4000 * time.Millisecond)
			quiet()
		}
		tcapLog("==== おわり ====")
	}()
}

// capInstall: tcap.on の間、サーバーから来たパケットを（地形などを除いて）全部書き出す。standcap.go でも使う。
func capInstall(gd minecraft.GameData) {
	hooks = append(hooks, func(pk packet.Packet) {
		tcap.mu.Lock()
		defer tcap.mu.Unlock()
		if p, ok := pk.(*packet.InventoryContent); ok && p.WindowID == 0 && len(p.Content) > 0 {
			tcap.slot0 = p.Content[0]
		}
		if p, ok := pk.(*packet.InventorySlot); ok && p.WindowID == 0 && p.Slot == 0 {
			tcap.slot0 = p.NewItem
		}
		if !tcap.on {
			return
		}
		switch p := pk.(type) {
		case *packet.LevelChunk, *packet.SubChunk, *packet.NetworkChunkPublisherUpdate, *packet.SetTime, *packet.CreativeContent,
			*packet.CraftingData, *packet.AvailableCommands, *packet.PlayerList, *packet.BiomeDefinitionList, *packet.ItemRegistry:
		case *packet.AddActor:
			tcapLog("AddActor %s rid=%d uid=%d pos=%v vel=%v pitch=%v yaw=%v head=%v body=%v attrs=%v props=%+v links=%v meta:%s",
				p.EntityType, p.EntityRuntimeID, p.EntityUniqueID, p.Position, p.Velocity, p.Pitch, p.Yaw, p.HeadYaw, p.BodyYaw, p.Attributes, p.EntityProperties, p.EntityLinks, metaString(p.EntityMetadata))
		case *packet.SetActorData:
			tcapLog("SetActorData rid=%d tick=%d props=%+v meta:%s", p.EntityRuntimeID, p.Tick, p.EntityProperties, metaString(p.EntityMetadata))
		case *packet.UpdateBlock:
			tcapLog("UpdateBlock %v rid=%d flags=%d layer=%d", p.Position, p.NewBlockRuntimeID, p.Flags, p.Layer)
		case *packet.MoveActorDelta:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				return
			}
			tcapLog("MoveActorDelta %+v", *p)
		case *packet.LevelEventGeneric:
			var m map[string]any
			err := nbt.NewDecoderWithEncoding(bytes.NewReader(append([]byte{10, 0}, p.SerialisedEventData...)), nbt.NetworkLittleEndian).Decode(&m)
			keys := make([]string, 0, len(m))
			for k := range m {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			var b strings.Builder
			for _, k := range keys {
				fmt.Fprintf(&b, " %s=%T(%v)", k, m[k], m[k])
			}
			tcapLog("LevelEventGeneric id=%d err=%v len=%d%s", p.EventID, err, len(p.SerialisedEventData), b.String())
		case *packet.UpdateSubChunkBlocks:
			var b strings.Builder
			for _, e := range p.Blocks {
				fmt.Fprintf(&b, " %v=%d/%d", e.BlockPos, e.BlockRuntimeID, e.Flags)
			}
			b.WriteString(" | extra")
			for _, e := range p.Extra {
				fmt.Fprintf(&b, " %v=%d/%d", e.BlockPos, e.BlockRuntimeID, e.Flags)
			}
			tcapLog("UpdateSubChunkBlocks %v n=%d extra=%d%s", p.Position, len(p.Blocks), len(p.Extra), b.String())
		case *packet.AddItemActor:
			tcapLog("AddItemActor rid=%d item=%d x%d pos=%v vel=%v", p.EntityRuntimeID, p.Item.Stack.NetworkID, p.Item.Stack.Count, p.Position, p.Velocity)
		case *packet.MovePlayer, *packet.UpdateAttributes, *packet.PlayerAuthInput, *packet.CorrectPlayerMovePrediction:
		default:
			s := fmt.Sprintf("%+v", pk)
			if len(s) > 600 {
				s = s[:600] + "…"
			}
			tcapLog("%s %s", reflect.TypeOf(pk).Elem().Name(), s)
		}
	})
}

// tntexplodes false のときの残り（爆発に巻き込まれる・火が燃え移る・ディスペンサー）を BDS で見る
func tntCaptureX2(cmd func(string), at func(dx, dy, dz int32) string, phase func(string), quiet func()) {
	clear := func() {
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -8), at(16, -1, 8)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -8), at(16, 6, 8)))
		time.Sleep(800 * time.Millisecond)
	}
	cmd("/gamerule tntexplodes false")
	cmd("/gamerule mobgriefing true")
	cmd("/gamerule dofiretick true")
	clear()
	cmd("/setblock " + at(8, 0, 0) + " tnt")
	time.Sleep(500 * time.Millisecond)
	phase("XK: tntexplodes false でクリーパーの爆発に TNT を巻き込む")
	cmd("/summon creeper " + at(6, 0, 0) + " 0 0 minecraft:start_exploding_forced")
	time.Sleep(4000 * time.Millisecond)
	cmd("/testforblock " + at(8, 0, 0) + " tnt")
	time.Sleep(500 * time.Millisecond)
	quiet()
	clear()
	cmd("/setblock " + at(0, -1, 1) + " netherrack")
	cmd("/setblock " + at(0, 0, 0) + " tnt")
	cmd("/setblock " + at(1, 0, 0) + " tnt")
	cmd("/setblock " + at(-1, 0, 0) + " tnt")
	cmd("/setblock " + at(0, 1, 0) + " tnt")
	time.Sleep(500 * time.Millisecond)
	phase("XB: tntexplodes false で TNT の横に火")
	cmd("/setblock " + at(0, 0, 1) + " fire")
	time.Sleep(20000 * time.Millisecond)
	cmd("/testforblock " + at(0, 0, 0) + " tnt")
	cmd("/testforblock " + at(1, 0, 0) + " tnt")
	cmd("/testforblock " + at(-1, 0, 0) + " tnt")
	cmd("/testforblock " + at(0, 1, 0) + " tnt")
	time.Sleep(500 * time.Millisecond)
	quiet()
	clear()
	cmd("/setblock " + at(0, 0, 0) + " dispenser 5")
	time.Sleep(300 * time.Millisecond)
	cmd("/replaceitem block " + at(0, 0, 0) + " slot.container 0 tnt 3")
	time.Sleep(500 * time.Millisecond)
	phase("XD: tntexplodes false でディスペンサーの TNT")
	cmd("/setblock " + at(0, 0, 1) + " redstone_block")
	time.Sleep(5000 * time.Millisecond)
	quiet()
	cmd("/gamerule tntexplodes true")
	clear()
	cmd("/setblock " + at(0, 0, 0) + " dispenser 5")
	time.Sleep(300 * time.Millisecond)
	cmd("/replaceitem block " + at(0, 0, 0) + " slot.container 0 tnt 3")
	time.Sleep(500 * time.Millisecond)
	phase("D: tntexplodes true でディスペンサーの TNT")
	cmd("/setblock " + at(0, 0, 1) + " redstone_block")
	time.Sleep(5000 * time.Millisecond)
	quiet()
	tcapLog("==== おわり ====")
}
