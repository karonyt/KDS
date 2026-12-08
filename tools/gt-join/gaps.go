package main

// バニラとの小さな差を埋めた所の試験（KARO の blocks/dispense.rs・blocks/mod.rs の額縁・mobs/bell.rs・mobs/trade.rs）。
//
//	dispx      : ディスペンサー（東向き）の前の囲いにモブを入れて信号。
//	             ハサミ → 羊の毛が刈れて羊毛が落ち、ハサミの耐久が減る／刈った羊にもう一度 → 失敗の音 1001。
//	             鞍 → ブタに鞍（フラグ Saddled）／鞍の付いたブタにもう一度 → 鞍を落とす。
//	             馬の鎧 → 飼い慣らした馬の体（MobArmorEquipment の Body）。
//	             鉄のチェストプレート → 前に立っている自分に着せる（防具の窓 120）。
//	framemap   : 白紙の地図を使って描いた地図にし、額縁に入れる → item_frame_map_bit・ItemRotation の回り方（地図は 90 度ずつ）、
//	             ダイヤは 45 度ずつ。手に持たずに額縁の地図の番号で MapInfoRequest → 128×128 の全体が届く（額縁の地図が見える）。
//	             KARO_RAKNET=1 で BDS にも入れる（BDS の回り方を見る。確認の行の値をそのまま出す）。
//	bell       : 鐘に触る → Bell の BlockActorData（Ringing）・bell.hit の音、32 以内の村人が家（ベッド）へ逃げ込む、
//	             48 以内のピリジャーのまわりに 40 tick 後から光の粒（minecraft:glow_particle）、赤石ブロックでも鳴る、
//	             鐘とベッドのある村で不吉な予感 → 襲撃の予感（サーバーのログに「鐘 … の村」）。
//	bannertrade: 地図製作者（KARO_TRADE_EXP=150 で 4 段目まで開いている）の 4 段目に旗があり、色が村人の種類の旗だけ。旗を買える。

import (
	"bytes"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type gapState struct {
	mu        sync.Mutex
	ents      map[uint64]string
	order     []uint64
	flags     map[uint64]int64
	meta      map[uint64]protocol.EntityMetadata
	pos       map[uint64]mgl32.Vec3
	body      map[uint64]int32
	be        map[protocol.BlockPos]map[string]any
	beLog     []map[string]any
	dropped   []string
	events    map[int32]int
	sounds    []string
	particles []packet.SpawnParticleEffect
	mapFull   map[int64]int
	mapAny    map[int64]int
	opens     []*packet.ContainerOpen
	content   map[uint32][]protocol.ItemInstance
	hot       map[uint32]protocol.ItemInstance
	effects   map[int32]bool
	outputs   []bool
	trades    []map[string]any
	tradeWin  byte
	respOK    int
	respNG    int
	itemName  map[int32]string
}

func gapsTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &gapState{ents: map[uint64]string{}, flags: map[uint64]int64{}, meta: map[uint64]protocol.EntityMetadata{}, pos: map[uint64]mgl32.Vec3{}, body: map[uint64]int32{},
		be: map[protocol.BlockPos]map[string]any{}, events: map[int32]int{}, mapFull: map[int64]int{}, mapAny: map[int64]int{}, content: map[uint32][]protocol.ItemInstance{},
		hot: map[uint32]protocol.ItemInstance{}, effects: map[int32]bool{}, itemName: map[int32]string{}}
	for _, it := range gd.Items {
		st.itemName[int32(it.RuntimeID)] = it.Name
	}
	start := time.Now()
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
			st.pos[p.EntityRuntimeID] = p.Position
			st.meta[p.EntityRuntimeID] = p.EntityMetadata
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.SetActorData:
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.MoveActorAbsolute:
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.MobArmourEquipment:
			st.body[p.EntityRuntimeID] = p.Body.Stack.NetworkID
		case *packet.BlockActorData:
			st.be[p.Position] = p.NBTData
			st.beLog = append(st.beLog, p.NBTData)
		case *packet.AddItemActor:
			st.dropped = append(st.dropped, st.itemName[p.Item.Stack.NetworkID])
		case *packet.LevelEvent:
			st.events[p.EventType]++
		case *packet.LevelSoundEvent:
			st.sounds = append(st.sounds, p.SoundType)
		case *packet.SpawnParticleEffect:
			st.particles = append(st.particles, *p)
		case *packet.ClientBoundMapItemData:
			st.mapAny[p.MapID]++
			if w, ok := p.Width.Value(); ok && w == 128 {
				st.mapFull[p.MapID]++
			}
		case *packet.ContainerOpen:
			st.opens = append(st.opens, p)
		case *packet.InventoryContent:
			if os.Getenv("KARO_GAPS_DEBUG") != "" && p.WindowID == 0 {
				var xs []string
				for i, it := range p.Content {
					if it.Stack.NetworkID != 0 {
						xs = append(xs, fmt.Sprintf("%d:%s×%d#%d%v", i, st.itemName[it.Stack.NetworkID], it.Stack.Count, it.StackNetworkID, it.Stack.NBTData))
					}
				}
				fmt.Printf("[%s] InventoryContent 窓 %d %v\n", name, p.WindowID, xs)
			}
			st.content[p.WindowID] = p.Content
			if p.WindowID == 0 {
				for i, it := range p.Content {
					st.hot[uint32(i)] = it
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				st.hot[p.Slot] = p.NewItem
			}
			if os.Getenv("KARO_GAPS_DEBUG") != "" {
				fmt.Printf("[%s] InventorySlot 窓 %d 場所 %d %s×%d id=%d tag=%v\n", name, p.WindowID, p.Slot, st.itemName[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count, p.NewItem.StackNetworkID, p.NewItem.Stack.NBTData)
			}
		case *packet.InventoryTransaction:
			if os.Getenv("KARO_GAPS_DEBUG") != "" {
				fmt.Printf("[%s] InventoryTransaction %T %+v\n", name, p.TransactionData, p.Actions)
			}
		case *packet.MobEffect:
			if p.EntityRuntimeID == gd.EntityRuntimeID && p.Operation == packet.MobEffectAdd {
				st.effects[p.EffectType] = true
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, m.Success)
			}
		case *packet.UpdateTrade:
			var m map[string]any
			if err := nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m); err != nil {
				return
			}
			st.tradeWin = p.WindowID
			st.trades = nil
			rs, _ := m["Recipes"].([]any)
			for _, r := range rs {
				if x, ok := r.(map[string]any); ok {
					st.trades = append(st.trades, x)
				}
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				if r.Status == 0 {
					st.respOK++
				} else {
					st.respNG++
				}
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(150 * time.Millisecond)
	}
	p := gd.PlayerPosition
	// KARO_AT="x,y,z"（足の位置）: そこへ /tp してから始める（BDS の平らな世界など、出現地点の高さが決まっていないとき）
	var at mgl32.Vec3
	if n, _ := fmt.Sscanf(os.Getenv("KARO_AT"), "%f,%f,%f", &at[0], &at[1], &at[2]); n == 3 {
		p = mgl32.Vec3{at[0], at[1] + 1.62, at[2]}
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("tp @s %v %v %v", at[0], at[1], at[2]), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
	}
	feet := mgl32.Vec3{p[0], p[1] - 1.62, p[2]}
	fl := func(v float32) int32 {
		if v < 0 {
			return int32(v) - 1
		}
		return int32(v)
	}
	bx, by, bz := fl(feet[0]), fl(feet[1]+0.01), fl(feet[2])
	tick := uint64(70000)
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
			if i%2 == 0 {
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
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(150 * time.Millisecond)
	}
	// 物を使う。KARO_AUTHUSE=1 なら PlayerAuthInput の ItemInteractionData で（BDS はこちらを使う）
	useTx := func(td protocol.UseItemTransactionData) {
		if os.Getenv("KARO_AUTHUSE") != "" {
			tick++
			pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(td)
			_ = conn.WritePacket(pk)
			return
		}
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &td})
	}
	heldItem := func(slot byte) protocol.ItemInstance {
		st.mu.Lock()
		defer st.mu.Unlock()
		return st.hot[uint32(slot)]
	}
	clickBlock := func(pos protocol.BlockPos, face int32, slot byte) {
		useTx(protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			BlockPosition: pos, BlockFace: face, HotBarSlot: int32(slot), Position: p,
			ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, HeldItem: heldItem(slot),
		})
		time.Sleep(350 * time.Millisecond)
		input()
	}
	touch := func(rid uint64) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: p,
		}})
		time.Sleep(300 * time.Millisecond)
	}
	// 入れ物を開いて、その名前の物（数, 最後に見つけた物の NBT）
	look := func(x, y, z int32, item string) (int, map[string]any) {
		st.mu.Lock()
		n0 := len(st.opens)
		st.mu.Unlock()
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, Position: p,
		}})
		var op *packet.ContainerOpen
		waitFor(2, func() bool {
			if len(st.opens) > n0 {
				op = st.opens[len(st.opens)-1]
				return len(st.content[uint32(op.WindowID)]) > 0
			}
			return false
		})
		if op == nil {
			return -1, nil
		}
		st.mu.Lock()
		n := 0
		var tag map[string]any
		for _, it := range st.content[uint32(op.WindowID)] {
			if st.itemName[it.Stack.NetworkID] == item {
				n += int(it.Stack.Count)
				tag = it.Stack.NBTData
			}
		}
		delete(st.content, uint32(op.WindowID))
		st.mu.Unlock()
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: op.WindowID, ContainerType: op.ContainerType})
		time.Sleep(200 * time.Millisecond)
		return n, tag
	}
	pulse := func(x, y, z int32) {
		cmd(fmt.Sprintf("setblock %s redstone_block", bp(x, y, z)))
		time.Sleep(300 * time.Millisecond)
		cmd(fmt.Sprintf("setblock %s air", bp(x, y, z)))
		time.Sleep(300 * time.Millisecond)
	}
	snap := func() int { st.mu.Lock(); defer st.mu.Unlock(); return len(st.order) }
	findAfter := func(ty string, after int) uint64 {
		for _, rid := range st.order[after:] {
			if strings.HasSuffix(st.ents[rid], ty) {
				return rid
			}
		}
		return 0
	}
	spawned := func(ty string, after int) uint64 {
		var rid uint64
		waitFor(3, func() bool { rid = findAfter(ty, after); return rid != 0 })
		return rid
	}
	flag := func(rid uint64, bit int) bool { return st.flags[rid]&(1<<bit) != 0 }
	ms := func() string { return fmt.Sprintf("%.1fs", time.Since(start).Seconds()) }

	go func() {
		time.Sleep(1500 * time.Millisecond)
		input()
		cmd("gamerule sendcommandfeedback true")
		cmd("gamerule domobspawning false")
		cmd("gamerule commandblocksenabled false")
		switch mode {
		case "dispx":
			cmd("gamemode s")
			cmd("clear")
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-3, by, bz-12), bp(bx+12, by+5, bz+12)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-3, by-1, bz-12), bp(bx+12, by-1, bz+12)))
			// 囲い: ディスペンサー (x,by,z) 東向き、前 (x+1,by,z) を石で囲む（上も）
			pen := func(x, z int32, item string, n int, wide bool) {
				cmd(fmt.Sprintf(`setblock %s dispenser ["facing_direction"=5]`, bp(x, by, z)))
				cmd(fmt.Sprintf("setblock %s stone", bp(x, by+1, z)))
				if wide {
					cmd(fmt.Sprintf("fill %s %s glass", bp(x+1, by, z-2), bp(x+4, by+2, z+2)))
					cmd(fmt.Sprintf("fill %s %s air", bp(x+1, by, z-1), bp(x+3, by+1, z+1)))
				} else {
					cmd(fmt.Sprintf("fill %s %s glass", bp(x+1, by, z-1), bp(x+2, by+2, z+1)))
					cmd(fmt.Sprintf("fill %s %s air", bp(x+1, by, z), bp(x+1, by+1, z)))
				}
				if item != "" {
					cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 %s %d", bp(x, by, z), item, n))
				}
			}
			fire := func(x, z int32) { pulse(x-1, by, z) }
			// ハサミ → 羊
			x, z := bx+3, bz-8
			pen(x, z, "shears", 1, false)
			n0 := snap()
			cmd(fmt.Sprintf("summon sheep %d %d %d", x+1, by, z))
			sheep := spawned("sheep", n0)
			st.mu.Lock()
			nd := len(st.dropped)
			st.mu.Unlock()
			fire(x, z)
			ok := waitFor(3, func() bool { return flag(sheep, protocol.EntityDataFlagSheared) })
			result(sheep != 0 && ok, "ハサミ: 前の羊の毛を刈る（フラグ Sheared）")
			result(waitFor(2, func() bool {
				for _, d := range st.dropped[nd:] {
					if strings.HasSuffix(d, "wool") {
						return true
					}
				}
				return false
			}), "ハサミ: 羊毛が落ちる")
			n, tag := look(x, by, z, "minecraft:shears")
			result(n == 1 && fmt.Sprint(tag["Damage"]) == "1", fmt.Sprintf("ハサミ: 中に残り、耐久が 1 減る（%d 個 tag=%v）", n, tag))
			st.mu.Lock()
			f0 := st.events[1001]
			st.mu.Unlock()
			fire(x, z)
			result(waitFor(2, func() bool { return st.events[1001] > f0 }), "ハサミ: 刈った羊にもう一度 → 失敗の音（1001）")
			n, tag = look(x, by, z, "minecraft:shears")
			result(n == 1 && fmt.Sprint(tag["Damage"]) == "1", fmt.Sprintf("ハサミ: 刈れないときは耐久が減らない（tag=%v）", tag))

			// 鞍 → ブタ
			x, z = bx+3, bz-4
			pen(x, z, "saddle", 2, false)
			n0 = snap()
			cmd(fmt.Sprintf("summon pig %d %d %d", x+1, by, z))
			pig := spawned("pig", n0)
			fire(x, z)
			result(pig != 0 && waitFor(3, func() bool { return flag(pig, protocol.EntityDataFlagSaddled) }), "鞍: 前のブタに付ける（フラグ Saddled）")
			n, _ = look(x, by, z, "minecraft:saddle")
			result(n == 1, fmt.Sprintf("鞍: 1 つ使った（残り %d）", n))
			st.mu.Lock()
			nd = len(st.dropped)
			st.mu.Unlock()
			fire(x, z)
			result(waitFor(2, func() bool { return len(st.dropped) > nd && st.dropped[len(st.dropped)-1] == "minecraft:saddle" }), "鞍: 鞍の付いたブタしかいなければ落とす")

			// 馬の鎧 → 飼い慣らした馬
			x, z = bx+3, bz+1
			pen(x, z, "iron_horse_armor", 1, true)
			n0 = snap()
			cmd(fmt.Sprintf("summon horse %d %d %d 0 0 minecraft:on_tame", x+1, by, z))
			horse := spawned("horse", n0)
			time.Sleep(300 * time.Millisecond)
			fire(x, z)
			result(horse != 0 && waitFor(3, func() bool { return st.itemName[st.body[horse]] == "minecraft:iron_horse_armor" }), "馬の鎧: 前の飼い慣らした馬に着せる（MobArmorEquipment の Body）")
			n, _ = look(x, by, z, "minecraft:iron_horse_armor")
			result(n == 0, fmt.Sprintf("馬の鎧: 使った（残り %d）", n))
			// 野生の馬には着せない → 落とす
			x, z = bx+3, bz+7
			pen(x, z, "iron_horse_armor", 1, true)
			n0 = snap()
			cmd(fmt.Sprintf("summon horse %d %d %d", x+1, by, z))
			wild := spawned("horse", n0)
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			nd = len(st.dropped)
			st.mu.Unlock()
			fire(x, z)
			result(wild != 0 && waitFor(2, func() bool { return len(st.dropped) > nd && st.dropped[len(st.dropped)-1] == "minecraft:iron_horse_armor" }) && st.body[wild] == 0, "馬の鎧: 野生の馬には着せず落とす")

			// 防具 → 前に立っている自分
			cmd(fmt.Sprintf(`setblock %s dispenser ["facing_direction"=5]`, bp(bx-1, by, bz)))
			cmdOK(fmt.Sprintf("replaceitem block %s slot.container 0 iron_chestplate 1", bp(bx-1, by, bz)))
			pulse(bx-2, by, bz)
			result(waitFor(2, func() bool {
				for _, it := range st.content[120] {
					if st.itemName[it.Stack.NetworkID] == "minecraft:iron_chestplate" {
						return true
					}
				}
				return false
			}), "防具: 前に立っている人に鉄のチェストプレートを着せる（防具の窓 120）")

		case "framemap":
			cmd("gamemode s")
			cmd("clear")
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-2, by, bz-3), bp(bx+6, by+4, bz+3)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-2, by-1, bz-3), bp(bx+6, by-1, bz+3)))
			// 試験のワールドは下に拒否ブロック（deny）があり、人が置けない。許可ブロックで上書きする
			cmd(fmt.Sprintf("fill %s %s allow", bp(bx-2, by-2, bz-3), bp(bx+6, by-2, bz+3)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx+4, by, bz-2), bp(bx+4, by+2, bz+2)))
			cmd("give @s empty_map 1")
			cmd("give @s frame 2")
			cmd("give @s diamond 1")
			time.Sleep(600 * time.Millisecond)
			hold(0)
			useTx(protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
				HotBarSlot: 0, Position: p, HeldItem: heldItem(0),
			})
			var uuid int64
			waitFor(3, func() bool {
				it := st.hot[0]
				if st.itemName[it.Stack.NetworkID] != "minecraft:filled_map" {
					return false
				}
				switch v := it.Stack.NBTData["map_uuid"].(type) {
				case int64:
					uuid = v
				}
				return uuid != 0
			})
			result(uuid != 0, fmt.Sprintf("白紙の地図 → 描いた地図（map_uuid %d）", uuid))
			// 額縁を石の西の面に（x+3）
			hold(1)
			fp := protocol.BlockPos{bx + 3, by + 1, bz}
			clickBlock(protocol.BlockPos{bx + 4, by + 1, bz}, 4, 1)
			fp2 := protocol.BlockPos{bx + 3, by + 1, bz + 2}
			clickBlock(protocol.BlockPos{bx + 4, by + 1, bz + 2}, 4, 1)
			result(cmdOK(fmt.Sprintf("testforblock %s frame", bp(fp.X(), fp.Y(), fp.Z()))), "額縁を置いた")
			hold(0)
			st.mu.Lock()
			before := st.mapAny[uuid]
			st.mu.Unlock()
			clickBlock(fp, 4, 0)
			time.Sleep(300 * time.Millisecond)
			st.mu.Lock()
			b := st.be[fp]
			st.mu.Unlock()
			it, _ := b["Item"].(map[string]any)
			tag, _ := it["tag"].(map[string]any)
			inFrame := fmt.Sprint(tag["map_uuid"])
			result(it != nil && it["Name"] == "minecraft:filled_map" && inFrame == fmt.Sprint(uuid), fmt.Sprintf("額縁に地図（Item %v・map_uuid %v）", it["Name"], inFrame))
			result(cmdOK(fmt.Sprintf(`testforblock %s frame ["item_frame_map_bit"=true]`, bp(fp.X(), fp.Y(), fp.Z()))), "地図の入った額縁は item_frame_map_bit")
			rots := []string{fmt.Sprint(b["ItemRotation"])}
			for i := 0; i < 4; i++ {
				clickBlock(fp, 4, 0)
				time.Sleep(200 * time.Millisecond)
				st.mu.Lock()
				rots = append(rots, fmt.Sprint(st.be[fp]["ItemRotation"]))
				st.mu.Unlock()
			}
			want := os.Getenv("KARO_MAP_ROT")
			if want == "" {
				want = "0 90 180 270 0"
			}
			result(strings.Join(rots, " ") == want, fmt.Sprintf("額縁の地図を回す: %s（期待 %s）", strings.Join(rots, " "), want))
			// ダイヤは 45 度ずつ
			hold(2)
			clickBlock(fp2, 4, 2)
			drots := []string{}
			for i := 0; i < 3; i++ {
				st.mu.Lock()
				drots = append(drots, fmt.Sprint(st.be[fp2]["ItemRotation"]))
				st.mu.Unlock()
				clickBlock(fp2, 4, 2)
				time.Sleep(200 * time.Millisecond)
			}
			result(strings.Join(drots, " ") == "0 45 90", fmt.Sprintf("額縁のダイヤを回す: %s（期待 0 45 90）", strings.Join(drots, " ")))
			// 額縁の地図が見える: 手に持たずに MapInfoRequest
			st.mu.Lock()
			after := st.mapAny[uuid]
			full0 := st.mapFull[uuid]
			st.mu.Unlock()
			fmt.Printf("[%s] 額縁に入れたあと頼む前に届いた地図 %d 件（入れる前 %d）\n", name, after-before, before)
			_ = conn.WritePacket(&packet.MapInfoRequest{MapID: uuid})
			result(waitFor(3, func() bool { return st.mapFull[uuid] > full0 }), "手に地図を持たずに額縁の地図の番号を頼む → 128×128 の全体が届く")

		case "bell":
			cmd("gamemode c")
			cmd("clear")
			cmd("difficulty normal")
			cmd("time set 1000")
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-4, by, bz-12), bp(bx+16, by+5, bz+12)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-4, by-1, bz-12), bp(bx+16, by-1, bz+12)))
			bell := protocol.BlockPos{bx + 4, by, bz + 3}
			cmd(fmt.Sprintf("setblock %s bell", bp(bell.X(), bell.Y(), bell.Z())))
			bed := protocol.BlockPos{bx - 2, by, bz - 4}
			cmd(fmt.Sprintf(`setblock %s bed ["head_piece_bit"=true,"direction"=0]`, bp(bed.X(), bed.Y(), bed.Z())))
			cmd(fmt.Sprintf(`setblock %s bed ["head_piece_bit"=false,"direction"=0]`, bp(bed.X(), bed.Y(), bed.Z()-1)))
			time.Sleep(1500 * time.Millisecond) // POI の一覧に入るまで
			n0 := snap()
			cmd(fmt.Sprintf("summon villager %d %d %d 0 0 minecraft:spawn_farmer", bx+2, by, bz+8))
			vil := spawned("villager_v2", n0)
			n0 = snap()
			cmd(fmt.Sprintf("summon pillager %d %d %d", bx+14, by, bz-10))
			pil := spawned("pillager", n0)
			time.Sleep(1500 * time.Millisecond)
			bedC := mgl32.Vec3{float32(bed.X()) + 0.5, float32(by), float32(bed.Z()) + 0.5}
			st.mu.Lock()
			d0 := st.pos[vil].Sub(bedC).Len()
			np0 := len(st.particles)
			ns0 := len(st.sounds)
			nb0 := len(st.beLog)
			st.mu.Unlock()
			glowNear := func(after int) bool {
				pp := st.pos[pil]
				for _, x := range st.particles[after:] {
					if x.ParticleName == "minecraft:glow_particle" && x.Position.Sub(pp).Len() < 3 {
						return true
					}
				}
				return false
			}
			result(!glowNear(np0), "鳴らす前は光の粒が無い")
			// 触る
			clickBlock(bell, 2, 0)
			result(waitFor(2, func() bool {
				for _, b := range st.beLog[nb0:] {
					if b["id"] == "Bell" && fmt.Sprint(b["Ringing"]) == "1" {
						return true
					}
				}
				return false
			}), "鐘に触る → Bell の BlockActorData（Ringing 1）")
			result(waitFor(2, func() bool {
				for _, s := range st.sounds[ns0:] {
					if s == "bell.hit" {
						return true
					}
				}
				return false
			}), "鐘の音 bell.hit")
			st.mu.Lock()
			early := glowNear(np0)
			st.mu.Unlock()
			result(!early, "鳴ってすぐは光らない（40 tick 後）")
			result(pil != 0 && waitFor(5, func() bool { return glowNear(np0) }), "48 以内のピリジャーのまわりに光の粒（minecraft:glow_particle）")
			ok := waitFor(15, func() bool { return st.pos[vil].Sub(bedC).Len() < 2.5 })
			st.mu.Lock()
			d1 := st.pos[vil].Sub(bedC).Len()
			st.mu.Unlock()
			result(vil != 0 && d0 > 5 && ok, fmt.Sprintf("32 以内の村人が家のベッドへ逃げ込む（ベッドまで %.1f → %.1f）", d0, d1))
			// 赤石ブロックでも鳴る
			st.mu.Lock()
			nb0 = len(st.beLog)
			st.mu.Unlock()
			cmd(fmt.Sprintf("setblock %s redstone_block", bp(bell.X()+1, bell.Y(), bell.Z())))
			result(waitFor(2, func() bool {
				for _, b := range st.beLog[nb0:] {
					if b["id"] == "Bell" {
						return true
					}
				}
				return false
			}), "赤石ブロックの信号で鳴る")
			// 鐘の村で不吉な予感 → 襲撃の予感
			cmd("gamemode s")
			cmd("effect @s bad_omen 600 0")
			result(waitFor(4, func() bool { return st.effects[36] }), "鐘とベッドのある村で不吉な予感 → 襲撃の予感（効果 36）")
			cmd("effect @s clear")
			cmd("gamemode c")

		case "bannertrade":
			cmd("gamemode s")
			cmd("clear")
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-3, by, bz-3), bp(bx+6, by+3, bz+3)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-3, by-1, bz-3), bp(bx+6, by-1, bz+3)))
			allowed := map[int][]int{0: {15, 11, 3, 9}, 1: {2, 10, 6, 14, 8}, 2: {2, 11, 3}, 3: {1, 2, 14, 13}, 4: {4, 15, 1, 6, 12}, 5: {5, 12, 0}, 6: {4, 10, 5, 9}}
			var bannerOffer map[string]any
			var mark int
			for try := 0; try < 8 && bannerOffer == nil; try++ {
				n0 := snap()
				cmd(fmt.Sprintf("summon villager %d %d %d 0 0 minecraft:become_cartographer", bx+2, by, bz))
				v := spawned("villager_v2", n0)
				if v == 0 {
					continue
				}
				st.mu.Lock()
				switch mv := st.meta[v][protocol.EntityDataKeyMarkVariant].(type) {
				case int32:
					mark = int(mv)
				}
				st.trades = nil
				st.mu.Unlock()
				hold(0)
				touch(v)
				waitFor(2, func() bool { return len(st.trades) > 0 })
				st.mu.Lock()
				tier3 := 0
				for _, x := range st.trades {
					if fmt.Sprint(x["tier"]) == "3" {
						tier3++
						s, _ := x["sell"].(map[string]any)
						if s["Name"] == "minecraft:banner" {
							bannerOffer = x
						}
					}
				}
				win := st.tradeWin
				st.mu.Unlock()
				fmt.Printf("[%s] 地図製作者 %d（種類 %d）: 取引 %d 件・4 段目 %d 件・旗 %v\n", name, v, mark, len(st.trades), tier3, bannerOffer != nil)
				if try == 0 {
					result(tier3 == 2, fmt.Sprintf("4 段目（経験 150）の取引が 2 つそろう（%d）", tier3))
				}
				if bannerOffer == nil {
					_ = conn.WritePacket(&packet.ContainerClose{WindowID: win, ContainerType: 15})
					cmd(fmt.Sprintf("kill @e[type=villager_v2,x=%d,y=%d,z=%d,r=3]", bx+2, by, bz))
					time.Sleep(300 * time.Millisecond)
				}
			}
			result(bannerOffer != nil, "地図製作者の 4 段目に旗の取引がある")
			if bannerOffer == nil {
				break
			}
			s, _ := bannerOffer["sell"].(map[string]any)
			meta := toInt(s["Damage"])
			okColor := false
			for _, c := range allowed[mark] {
				okColor = okColor || c == meta
			}
			result(okColor, fmt.Sprintf("旗の色 %d は種類 %d の村人の色 %v", meta, mark, allowed[mark]))
			a, _ := bannerOffer["buyA"].(map[string]any)
			ac := byte(toInt(bannerOffer["buyCountA"]))
			result(a["Name"] == "minecraft:emerald", fmt.Sprintf("値段はエメラルド %d", ac))
			// 買う
			cmd(fmt.Sprintf("give @s emerald %d", ac))
			time.Sleep(500 * time.Millisecond)
			st.mu.Lock()
			slot, sid := byte(255), int32(0)
			for i := byte(0); i < 9; i++ {
				if st.itemName[st.hot[uint32(i)].Stack.NetworkID] == "minecraft:emerald" && slot == 255 {
					slot, sid = i, st.hot[uint32(i)].StackNetworkID
				}
			}
			nOK0 := st.respOK
			st.mu.Unlock()
			if slot == 255 {
				result(false, "エメラルドが持ち物に来ない")
				break
			}
			place := &protocol.PlaceStackRequestAction{}
			place.Count = ac
			place.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: sid}
			place.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: 0}
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -20, Actions: []protocol.StackRequestAction{place}}}})
			time.Sleep(300 * time.Millisecond)
			consume := &protocol.ConsumeStackRequestAction{}
			consume.Count = ac
			consume.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerTradeTwoIngredientOne}, Slot: 4, StackNetworkID: -20}
			take := &protocol.TakeStackRequestAction{}
			take.Count = 1
			take.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: -22}
			take.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 8, StackNetworkID: 0}
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -22, Actions: []protocol.StackRequestAction{
				&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: uint32(toInt(bannerOffer["netId"])), NumberOfCrafts: 1}, consume, take,
			}}}})
			ok := waitFor(2, func() bool { return st.respOK >= nOK0+2 && st.respNG == 0 })
			result(ok, fmt.Sprintf("旗を買う（成功 %d・失敗 %d）", st.respOK-nOK0, st.respNG))
		case "mapimport":
			// BDS から来たワールドの地図（globals の map_<id>）を、手に持たずに番号で頼む → 写してから全体が届く
			var id int64
			fmt.Sscanf(os.Getenv("KARO_MAP_ID"), "%d", &id)
			_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id})
			ok := waitFor(15, func() bool { return st.mapFull[id] > 0 })
			result(ok, fmt.Sprintf("ワールドの globals にだけある地図 %d を頼む → 全体が届く（%s）", id, ms()))
		default:
			fmt.Printf("[%s] 知らないモード %s\n", name, mode)
		}
		fmt.Printf("[%s] %s 試験 OK %d / NG %d（%s）\n", name, mode, nOK, nNG, ms())
	}()
}
