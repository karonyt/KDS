package main

// "tnt" モード: TNT の試験。高さ 59 に石の床を作り、
//   A: 浮いた TNT (-10,63) に火打石 → 落ちて床 (y=60) で止まり、4 秒で今いる所で爆発するか
//   B: 床の上の TNT 3 つ (16〜18,60) の横に赤石ブロック → 1 つ目が爆発 → 残り 2 つが短い導火線で連鎖するか
//   C: (21,60) の TNT に火打ちの代わりにファイヤーチャージ → B の爆発で押されて横へ動くか（チャージが 1 減るか）
//   E: フレイムの弓の火の矢で (0,60,15020) の TNT を撃つ → 火がつくか
//   D: tntexplodes を false にして (0,60) の TNT に赤石・(2,60) の TNT に火打石 → どちらも火がつかないか（BDS と同じ）
// を、AddActor・MoveActorAbsolute・RemoveActor・爆発・ブロックの変化で見る。
// あわせて、BDS 1.26.66 と同じパケットが来るかを確かめる（gt-join tntcap で BDS を撮った形。12/7）:
//   AddActor は火なし（フラグ 10 なし・導火線 55 = -1・大きさ 38 = 1・幅 53 = 0.98）→ すぐ SetActorData で火あり＋導火線、
//   そのあと毎 tick SetActorData で導火線だけ・火をつけた音 LevelEvent 1005・
//   爆発は LevelEvent 2025（data 4）＋ LevelEventGeneric 2026（NBT の originX〜・radius 4・size = pos の数）＋ LevelSoundEvent explode（actor なし）。
//   古い形（LevelEvent 2026）が来たら NG。

import (
	"bytes"
	"fmt"
	"math"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type tntState struct {
	mu    sync.Mutex
	start time.Time
	ids   map[uint64]string // runtime id → 名前（A・B1 など）
	first map[uint64]mgl32.Vec3
	last  map[uint64]mgl32.Vec3
	moves map[uint64]int
	born  map[uint64]time.Time
	n     int
	// BDS と同じか
	fuseN   map[uint64]int   // 導火線だけの SetActorData の数
	lastF   map[uint64]int32 // 最後の導火線
	ignited map[uint64]bool  // 火ありの SetActorData が来た
	ok      map[string]bool  // 1 度だけ出す確認
	dStart  time.Time        // D（tntexplodes false）を始めた時刻
	dAdds   int              // D のあとに出た TNT
}

func (s *tntState) check(cond bool, what string) {
	if s.ok[what] {
		return
	}
	s.ok[what] = true
	if cond {
		fmt.Printf("[tnt] 確認OK: %s\n", what)
	} else {
		fmt.Printf("[tnt] 確認NG: %s\n", what)
	}
}

var tnt = &tntState{ids: map[uint64]string{}, first: map[uint64]mgl32.Vec3{}, last: map[uint64]mgl32.Vec3{}, moves: map[uint64]int{}, born: map[uint64]time.Time{},
	fuseN: map[uint64]int{}, lastF: map[uint64]int32{}, ignited: map[uint64]bool{}, ok: map[string]bool{}}

func tntTest(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string), hold func(byte), itemID func(string) int32) {
	tnt.start = time.Now()
	use := func(bp protocol.BlockPos, item string) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: 1, HotBarSlot: 0,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
	}
	tick := uint64(2000)
	stand := func(x, z float32) {
		for i := 0; i < 3; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: mgl32.Vec3{x, 61.62, z}, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule tntexplodes true")
	cmd("/gamerule commandblocksenabled false")
	cmd("/gamemode survival")
	cmd("/clear")
	// 見える所に立つ（床の端、爆発から 8 ブロックより遠く）
	stand(4.5, 15004.5)
	// この辺りは下に deny がある（Earth の出現地点）。床の下に allow を敷いてサバイバルで触れるようにする
	cmd("/fill -16 58 15008 28 58 15024 allow")
	cmd("/fill -16 59 15008 28 59 15024 stone")
	cmd("/fill -16 60 15008 28 66 15024 air")
	time.Sleep(800 * time.Millisecond)
	// A: 浮いた TNT に火打石
	cmd("/setblock -10 63 15016 tnt")
	cmd("/give @s flint_and_steel")
	time.Sleep(500 * time.Millisecond)
	hold(0)
	stand(-6.5, 15012.5)
	time.Sleep(200 * time.Millisecond)
	fmt.Printf("[tnt %6d] A: 火打石で (-10,63,15016) に火をつける\n", time.Since(tnt.start).Milliseconds())
	use(protocol.BlockPos{-10, 63, 15016}, "minecraft:flint_and_steel")
	time.Sleep(100 * time.Millisecond)
	stand(4.5, 15004.5)
	time.Sleep(1400 * time.Millisecond)
	// B: 赤石で連鎖
	cmd("/setblock 16 60 15016 tnt")
	cmd("/setblock 17 60 15016 tnt")
	cmd("/setblock 18 60 15016 tnt")
	cmd("/setblock 21 60 15016 tnt")
	cmd("/clear")
	cmd("/give @s fire_charge 2")
	time.Sleep(500 * time.Millisecond)
	fmt.Printf("[tnt %6d] B: 赤石ブロックを (15,60,15016) に置く\n", time.Since(tnt.start).Milliseconds())
	cmd("/setblock 15 60 15016 redstone_block")
	time.Sleep(1000 * time.Millisecond)
	hold(0)
	stand(24.5, 15012.5)
	time.Sleep(200 * time.Millisecond)
	fmt.Printf("[tnt %6d] C: ファイヤーチャージで (21,60,15016) に火をつける\n", time.Since(tnt.start).Milliseconds())
	use(protocol.BlockPos{21, 60, 15016}, "minecraft:fire_charge")
	time.Sleep(100 * time.Millisecond)
	stand(4.5, 15004.5)
	// E: 火の矢（フレイム付きの弓）で (0,60,15020) の TNT を撃つ
	time.Sleep(6000 * time.Millisecond)
	cmd("/setblock 0 60 15020 tnt")
	cmd("/clear")
	cmd("/give @s bow")
	cmd("/give @s arrow 2")
	time.Sleep(300 * time.Millisecond)
	hold(0)
	cmd("/enchant @s flame 1")
	shoot := mgl32.Vec3{0.5, 61.62, 15013.5}
	for i := 0; i < 3; i++ {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: shoot, Pitch: 6, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		time.Sleep(50 * time.Millisecond)
	}
	fmt.Printf("[tnt %6d] E: 火の矢で (0,60,15020) を撃つ\n", time.Since(tnt.start).Milliseconds())
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickAir, HotBarSlot: 0, HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:bow")}, Count: 1}},
	}})
	for i := 0; i < 24; i++ {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: shoot, Pitch: 6, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		time.Sleep(50 * time.Millisecond)
	}
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0}})
	time.Sleep(300 * time.Millisecond)
	stand(4.5, 15004.5)
	// D: tntexplodes が false なら、火はつくが爆発せずに消える
	time.Sleep(6000 * time.Millisecond)
	cmd("/gamerule tntexplodes false")
	cmd("/setblock 0 60 15016 tnt")
	time.Sleep(300 * time.Millisecond)
	tnt.mu.Lock()
	tnt.dStart = time.Now()
	tnt.mu.Unlock()
	fmt.Printf("[tnt %6d] D: tntexplodes false で (0,60,15016) に赤石\n", time.Since(tnt.start).Milliseconds())
	cmd("/setblock 1 60 15016 redstone_block")
	time.Sleep(500 * time.Millisecond)
	cmd("/setblock 3 60 15016 tnt")
	cmd("/clear")
	cmd("/give @s flint_and_steel")
	time.Sleep(500 * time.Millisecond)
	hold(0)
	stand(-0.5, 15012.5)
	fmt.Printf("[tnt %6d] D: tntexplodes false で (3,60,15016) に火打石\n", time.Since(tnt.start).Milliseconds())
	use(protocol.BlockPos{3, 60, 15016}, "minecraft:flint_and_steel")
	time.Sleep(100 * time.Millisecond)
	stand(4.5, 15004.5)
	time.Sleep(5000 * time.Millisecond)
	cmd("/gamerule tntexplodes true")
	tnt.mu.Lock()
	tnt.check(tnt.dAdds == 0, "D: tntexplodes false では赤石でも火打石でも TNT に火がつかない")
	tnt.check(tnt.ok["fuse-ok"], "毎 tick 導火線（SetActorData 55）を送る")
	for _, w := range []string{"AddActor は BDS と同じ（火なし・導火線 -1・大きさ 1・幅 0.98）", "AddActor のすぐあと SetActorData で火あり＋導火線",
		"火をつけた音 LevelEvent 1005", "爆発の煙 LevelEvent 2025（data 4）", "爆発の LevelEventGeneric 2026（radius 4・size が pos の数）", "爆発の音 LevelSoundEvent explode（actor なし）"} {
		tnt.check(false, w) // まだ出ていなければ NG（出ていれば何もしない）
	}
	tnt.mu.Unlock()
	fmt.Printf("[tnt %6d] おわり\n", time.Since(tnt.start).Milliseconds())
}

func tntName(id uint64) string {
	if n, ok := tnt.ids[id]; ok {
		return n
	}
	return fmt.Sprint(id)
}

func tntSeen(pk packet.Packet) bool {
	tnt.mu.Lock()
	defer tnt.mu.Unlock()
	if tnt.start.IsZero() {
		return false
	}
	ms := time.Since(tnt.start).Milliseconds()
	switch p := pk.(type) {
	case *packet.AddActor:
		if p.EntityType != "minecraft:tnt" {
			return false
		}
		tnt.n++
		name := fmt.Sprintf("T%d", tnt.n)
		tnt.ids[p.EntityRuntimeID] = name
		tnt.first[p.EntityRuntimeID] = p.Position
		tnt.last[p.EntityRuntimeID] = p.Position
		tnt.born[p.EntityRuntimeID] = time.Now()
		fuse := p.EntityMetadata[protocol.EntityDataKeyFuseTime]
		flags, _ := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64)
		f32 := func(k uint32) float32 { v, _ := p.EntityMetadata[k].(float32); return v }
		fi, _ := fuse.(int32)
		tnt.check(flags&(1<<protocol.EntityDataFlagIgnited) == 0 && flags&(1<<protocol.EntityDataFlagHasGravity) != 0 && fi == -1 && f32(protocol.EntityDataKeyScale) == 1 && f32(protocol.EntityDataKeyWidth) == 0.98 && f32(protocol.EntityDataKeyHeight) == 0.98,
			"AddActor は BDS と同じ（火なし・導火線 -1・大きさ 1・幅 0.98）")
		if !tnt.dStart.IsZero() {
			tnt.dAdds++
		}
		fmt.Printf("[tnt %6d] 火のついた TNT %s 位置 %v 速さ %v 導火線 %v 火 %v 重力 %v\n", ms, name, p.Position, p.Velocity, fuse, flags&(1<<protocol.EntityDataFlagIgnited) != 0, flags&(1<<protocol.EntityDataFlagHasGravity) != 0)
	case *packet.SetActorData:
		if _, ok := tnt.ids[p.EntityRuntimeID]; !ok {
			return false
		}
		id := p.EntityRuntimeID
		fuse, ok := p.EntityMetadata[protocol.EntityDataKeyFuseTime].(int32)
		if flags, has := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); has {
			if !tnt.ignited[id] {
				tnt.ignited[id] = true
				tnt.check(flags&(1<<protocol.EntityDataFlagIgnited) != 0 && ok && fuse > 0 && tnt.fuseN[id] == 0, "AddActor のすぐあと SetActorData で火あり＋導火線")
			}
		} else if ok && len(p.EntityMetadata) == 1 {
			if last, seen := tnt.lastF[id]; seen && fuse != last-1 {
				fmt.Printf("[tnt %6d] 導火線がとぶ %s %d → %d\n", ms, tntName(id), last, fuse)
			}
			tnt.fuseN[id]++
		}
		if ok {
			tnt.lastF[id] = fuse
		}
		return true
	case *packet.MoveActorAbsolute:
		if _, ok := tnt.ids[p.EntityRuntimeID]; !ok {
			return false
		}
		tnt.moves[p.EntityRuntimeID]++
		prev := tnt.last[p.EntityRuntimeID]
		tnt.last[p.EntityRuntimeID] = p.Position
		// 大きく動いたときと、はじめの数回だけ出す
		d := p.Position.Sub(prev).Len()
		if tnt.moves[p.EntityRuntimeID] <= 3 || d > 0.15 {
			fmt.Printf("[tnt %6d] 動く %s %v（%.2f）\n", ms, tntName(p.EntityRuntimeID), p.Position, d)
		}
	case *packet.RemoveActor:
		id := uint64(p.EntityUniqueID)
		if _, ok := tnt.ids[id]; !ok {
			return false
		}
		f, l := tnt.first[id], tnt.last[id]
		if life := time.Since(tnt.born[id]); life > 3*time.Second {
			// 3 秒より長く生きた TNT は、導火線を 50 回以上（毎 tick）受け取っているはず
			if tnt.fuseN[id] >= 50 {
				tnt.ok["fuse-ok"] = true
			} else {
				fmt.Printf("[tnt %6d] 導火線の SetActorData が少ない %s %d 回（%dms）\n", ms, tntName(id), tnt.fuseN[id], life.Milliseconds())
			}
		}
		fmt.Printf("[tnt %6d] 消える %s 生きていた %dms 動いた回数 %d はじめ %v → 最後 %v（横 %.2f・縦 %.2f）\n", ms, tntName(id), time.Since(tnt.born[id]).Milliseconds(), tnt.moves[id], f, l, math.Hypot(float64(l[0]-f[0]), float64(l[2]-f[2])), l[1]-f[1])
	case *packet.LevelEvent:
		switch p.EventType {
		case 1005:
			tnt.check(true, "火をつけた音 LevelEvent 1005")
			fmt.Printf("[tnt %6d] 導火線の音 %v\n", ms, p.Position)
		case 2025:
			tnt.check(p.EventData == 4, "爆発の煙 LevelEvent 2025（data 4）")
			fmt.Printf("[tnt %6d] 爆発 %v\n", ms, p.Position)
		case 2026:
			tnt.check(false, "古い形の LevelEvent 2026 を送らない")
		default:
			return false
		}
	case *packet.LevelEventGeneric:
		if p.EventID != 2026 {
			return false
		}
		var m map[string]any
		err := nbt.NewDecoderWithEncoding(bytes.NewReader(append([]byte{10, 0}, p.SerialisedEventData...)), nbt.NetworkLittleEndian).Decode(&m)
		size, _ := m["size"].(int32)
		radius, _ := m["radius"].(float32)
		_, hasOrigin := m["originX"].(float32)
		_, lastPos := m[fmt.Sprintf("pos%dz", size-1)].(float32)
		tnt.check(err == nil && radius == 4 && hasOrigin && (size == 0 || lastPos) && len(m) == 5+3*int(size), "爆発の LevelEventGeneric 2026（radius 4・size が pos の数）")
		fmt.Printf("[tnt %6d] 爆発のブロックの粒 %d 個 err=%v\n", ms, size, err)
	case *packet.LevelSoundEvent:
		if p.SoundType != packet.SoundEventExplode {
			return false
		}
		tnt.check(p.EntityType == "" && p.EntityUniqueID == -1, "爆発の音 LevelSoundEvent explode（actor なし）")
	case *packet.UpdateSubChunkBlocks:
		for _, b := range p.Blocks {
			if b.BlockPos.Y() >= 58 && b.BlockPos.Y() <= 66 && b.BlockPos.Z() >= 15006 && b.BlockPos.Z() <= 15026 {
				fmt.Printf("[tnt %6d] ブロック（まとめて） %v -> %d\n", ms, b.BlockPos, b.BlockRuntimeID)
			}
		}
	case *packet.UpdateBlock:
		if p.Position.Y() < 58 || p.Position.Y() > 66 || p.Position.Z() < 15006 || p.Position.Z() > 15026 {
			return false
		}
		fmt.Printf("[tnt %6d] ブロック %v -> %d\n", ms, p.Position, p.NewBlockRuntimeID)
	case *packet.InventorySlot:
		if p.WindowID == 0 && p.Slot == 0 {
			fmt.Printf("[tnt %6d] 持ち物 0: %d 個 id=%d nbt=%v\n", ms, p.NewItem.Stack.Count, p.NewItem.Stack.NetworkID, p.NewItem.Stack.NBTData)
		}
		return false
	case *packet.Text:
		if strings.TrimSpace(p.Message) != "" {
			fmt.Printf("[tnt %6d] 文字 %q %v\n", ms, p.Message, p.Parameters)
		}
	case *packet.CommandOutput:
		for _, m := range p.OutputMessages {
			if !m.Success {
				fmt.Printf("[tnt %6d] コマンド失敗 %s %v\n", ms, m.Message, m.Parameters)
			}
		}
	default:
		return false
	}
	return true
}
