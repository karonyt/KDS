package main

// チート対策の試験（cheat）: 正当な動きは戻されず、不正（速すぎる・瞬間移動・浮く・上がり続ける・壁抜け・
// 速すぎる破壊・届かない破壊・クリエイティブの破壊・空気/壁越しの設置・届かない攻撃・自分を殴る・連打・
// キルオーラ・クリエイティブの物・アンチ X-ray・パケットの洪水）は戻される/断られる。
// サーバーのログ（不正: …）は tools/gt-join/cheat-run.sh が数える。
// このクライアントは本物のように、サーバーの MovePlayer（reset）を受け取ったらその位置へ移る。

import (
	"encoding/binary"
	"fmt"
	"math"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type cheatState struct {
	mu       sync.Mutex
	pos      mgl32.Vec3
	resets   int
	blocks   map[protocol.BlockPos][]uint32
	hurt     map[uint64]int
	pigs     []uint64
	stackBad int
	stackOK  int
	chunks   map[protocol.ChunkPos][]byte
	subCount map[protocol.ChunkPos]uint32
}

func (st *cheatState) lastBlock(p protocol.BlockPos) (uint32, int) {
	st.mu.Lock()
	defer st.mu.Unlock()
	l := st.blocks[p]
	if len(l) == 0 {
		return 0, 0
	}
	return l[len(l)-1], len(l)
}

func cheatTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), itemID func(string) int32) {
	st := &cheatState{blocks: map[protocol.BlockPos][]uint32{}, hurt: map[uint64]int{}, chunks: map[protocol.ChunkPos][]byte{}, subCount: map[protocol.ChunkPos]uint32{}}
	me := gd.EntityRuntimeID
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.MovePlayer:
			if p.EntityRuntimeID == me && (p.Mode == packet.MoveModeReset || p.Mode == packet.MoveModeTeleport) {
				st.pos = p.Position
				st.resets++
			}
		case *packet.UpdateBlock:
			st.blocks[p.Position] = append(st.blocks[p.Position], p.NewBlockRuntimeID)
		case *packet.ActorEvent:
			if p.EventType == packet.ActorEventHurt {
				st.hurt[p.EntityRuntimeID]++
			}
		case *packet.AddActor:
			if p.EntityType == "minecraft:pig" {
				st.pigs = append(st.pigs, p.EntityRuntimeID)
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				if r.Status != 0 {
					st.stackBad++
				} else {
					st.stackOK++
				}
			}
		case *packet.LevelChunk:
			st.chunks[p.Position] = append([]byte(nil), p.RawPayload...)
			st.subCount[p.Position] = p.SubChunkCount
		}
	})
	ok := func(c bool, what string, v ...any) {
		if c {
			fmt.Printf("[%s] 確認OK %s %v\n", name, what, v)
		} else {
			fmt.Printf("[%s] 確認NG %s %v\n", name, what, v)
		}
	}
	tick := uint64(5000)
	var yaw, pitch float32
	send := func(p mgl32.Vec3, acts []protocol.PlayerBlockAction) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Yaw: yaw, HeadYaw: yaw, Pitch: pitch, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if acts != nil {
			pk.InputData.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option(acts)
		}
		_ = conn.WritePacket(pk)
	}
	cur := func() mgl32.Vec3 {
		st.mu.Lock()
		defer st.mu.Unlock()
		return st.pos
	}
	setPos := func(p mgl32.Vec3) {
		st.mu.Lock()
		st.pos = p
		st.mu.Unlock()
	}
	resets := func() int {
		st.mu.Lock()
		defer st.mu.Unlock()
		return st.resets
	}
	// 1 tick 進む（サーバーが戻したら、戻った位置から）
	step := func(d mgl32.Vec3) {
		p := cur().Add(d)
		setPos(p)
		send(p, nil)
		time.Sleep(50 * time.Millisecond)
	}
	idle := func(n int) {
		for i := 0; i < n; i++ {
			send(cur(), nil)
			time.Sleep(50 * time.Millisecond)
		}
	}
	tpTo := func(feet mgl32.Vec3) {
		cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", feet[0], feet[1], feet[2]))
		time.Sleep(400 * time.Millisecond)
		setPos(feet.Add(mgl32.Vec3{0, 1.62, 0}))
		idle(10)
	}

	time.Sleep(1500 * time.Millisecond)
	setPos(gd.PlayerPosition)
	// 場所: y=70 の石の床（-20..20, 15000..15040）・上は空気・x=8 に壁
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/gamerule domobspawning false")
	cmd("/fill -20 70 15000 20 70 15040 stone")
	cmd("/fill -20 71 15000 20 76 15040 air")
	cmd("/fill 8 71 15010 8 73 15030 stone")
	// この辺りの下（y=28）に拒否ブロックがあるので、床の下に許可ブロックを敷く
	cmd("/fill -20 69 15000 20 69 15040 allow")
	time.Sleep(500 * time.Millisecond)
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	base := resets()

	// ---- 1. 正当に歩く（0.21 ブロック/tick・40 tick）・跳ぶ ----
	yaw = 90
	for i := 0; i < 30; i++ {
		step(mgl32.Vec3{-0.21, 0, 0})
	}
	for _, dy := range []float32{0.42, 0.3332, 0.2481, 0.1646, 0.0826, 0.0024, -0.0764, -0.1536, -0.2295, -0.3040} {
		step(mgl32.Vec3{-0.2, dy, 0})
	}
	// 着地（床の高さへ）
	p := cur()
	setPos(mgl32.Vec3{p[0], 72.62, p[2]})
	idle(10)
	ok(resets() == base, "正当な歩き・ジャンプは戻されない", resets()-base)

	// ---- 2. 速すぎる（1 tick に 1 ブロック、円を描く。壁の無い西側） ----
	tpTo(mgl32.Vec3{-10.5, 71, 15012.5})
	base = resets()
	for i := 0; i < 80 && resets() == base; i++ {
		a := float64(i) * 0.12
		step(mgl32.Vec3{float32(math.Cos(a)), 0, float32(math.Sin(a))})
	}
	ok(resets() > base, "速すぎる動きは戻される")

	// ---- 3. 瞬間移動（1 tick に 25 ブロック） ----
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	base = resets()
	step(mgl32.Vec3{0, 0, 25})
	idle(3)
	ok(resets() > base && cur()[2] < 15030, "瞬間移動は戻される", cur())

	// ---- 4. 浮く（跳んだ高さで止まる） ----
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	base = resets()
	for _, dy := range []float32{0.42, 0.3332, 0.2481, 0.1646, 0.0826} {
		step(mgl32.Vec3{0, dy, 0})
	}
	for i := 0; i < 50 && resets() == base; i++ {
		step(mgl32.Vec3{0.05, 0, 0})
	}
	ok(resets() > base, "空中で止まる（浮く）は戻される", cur())

	// ---- 5. 上がり続ける ----
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	base = resets()
	for i := 0; i < 60 && resets() == base; i++ {
		step(mgl32.Vec3{0, 0.3, 0})
	}
	ok(resets() > base, "上がり続ける（飛ぶ）は戻される", cur())

	// ---- 6. 壁抜け（x=8 の壁を 0.2/tick で通る） ----
	tpTo(mgl32.Vec3{6.5, 71, 15020.5})
	base = resets()
	for i := 0; i < 20 && resets() == base; i++ {
		step(mgl32.Vec3{0.2, 0, 0})
	}
	ok(resets() > base && cur()[0] < 8.5, "壁抜けは戻される", cur())

	// ---- 7. ブロック: 速すぎる破壊・届かない・クリエイティブの破壊 ----
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	cmd("/give @s diamond_pickaxe")
	cmd("/give @s stone 16")
	time.Sleep(400 * time.Millisecond)
	hold(0)
	time.Sleep(200 * time.Millisecond)
	bp := protocol.BlockPos{0, 71, 15022}
	cmd(fmt.Sprintf("/setblock %d %d %d stone", bp.X(), bp.Y(), bp.Z()))
	time.Sleep(400 * time.Millisecond)
	stoneRID, _ := st.lastBlock(bp)
	yaw, pitch = 0, 30
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: bp, Face: 2}})
	time.Sleep(50 * time.Millisecond)
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: bp, Face: 2}})
	idle(10)
	r, _ := st.lastBlock(bp)
	ok(r == stoneRID && stoneRID != 0, "速すぎる破壊は断られる（石が残る）", r, stoneRID)
	// 正当に掘る（ダイヤのツルハシで石 = 約 6 tick。待ってから 26）
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: bp, Face: 2}})
	time.Sleep(50 * time.Millisecond)
	idle(7)
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: bp, Face: 2}})
	idle(10)
	r, _ = st.lastBlock(bp)
	ok(r != stoneRID, "正当な破壊は通る（空気になる）", r)
	// 届かない（12 ブロック先）
	far := protocol.BlockPos{0, 70, 15033}
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: far, Face: 1}})
	idle(8)
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: far, Face: 1}})
	idle(6)
	r, _ = st.lastBlock(far)
	ok(r == stoneRID, "届かない破壊は断られる", r)
	// クリエイティブの破壊（サバイバルで action 13）
	cb := protocol.BlockPos{1, 70, 15021}
	send(cur(), []protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: cb, Face: 1}})
	idle(6)
	r, _ = st.lastBlock(cb)
	ok(r == stoneRID, "サバイバルのクリエイティブ破壊は断られる", r)

	// ---- 8. 置く: 空気へ・壁越し・正当 ----
	hold(1)
	time.Sleep(200 * time.Millisecond)
	stoneItem := itemID("minecraft:stone")
	place := func(p protocol.BlockPos, face int32, click mgl32.Vec3) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: p, BlockFace: face, HotBarSlot: 1, Position: cur(), ClickedPosition: click,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: stoneItem}, BlockRuntimeID: int32(stoneRID), Count: 1}},
		}})
		idle(6)
	}
	air := protocol.BlockPos{0, 74, 15023}
	place(air, 1, mgl32.Vec3{0.5, 1, 0.5})
	r, _ = st.lastBlock(protocol.BlockPos{0, 75, 15023})
	ok(r != stoneRID, "空気への設置は断られる", r)
	pitch = 60
	idle(2)
	good := protocol.BlockPos{0, 70, 15023}
	place(good, 1, mgl32.Vec3{0.5, 1, 0.5})
	r, _ = st.lastBlock(protocol.BlockPos{0, 71, 15023})
	ok(r == stoneRID, "正当な設置は通る", r)
	tpTo(mgl32.Vec3{5.5, 71, 15020.5})
	yaw, pitch = -90, 30
	idle(2)
	behind := protocol.BlockPos{9, 70, 15020}
	place(behind, 1, mgl32.Vec3{0.5, 1, 0.5})
	r, _ = st.lastBlock(protocol.BlockPos{9, 71, 15020})
	ok(r != stoneRID, "壁越しの設置は断られる", r)

	// ---- 9. 攻撃: 正当・届かない・自分・連打・キルオーラ ----
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	cmd("/summon pig 0.5 71 15023.0")
	time.Sleep(600 * time.Millisecond)
	cmd("/effect @e[type=pig] slowness 120 10 true")
	cmd("/effect @e[type=pig] resistance 120 10 true")
	cmd("/effect @e[type=pig] regeneration 120 10 true")
	time.Sleep(300 * time.Millisecond)
	st.mu.Lock()
	var pig uint64
	if len(st.pigs) > 0 {
		pig = st.pigs[len(st.pigs)-1]
	}
	st.mu.Unlock()
	hurt := func() int {
		st.mu.Lock()
		defer st.mu.Unlock()
		return st.hurt[pig]
	}
	attack := func(target uint64, swing bool) {
		if swing {
			_ = conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: me})
		}
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: target, ActionType: protocol.UseItemOnEntityActionAttack, Position: cur(),
		}})
	}
	yaw, pitch = 0, 20
	idle(2)
	h0 := hurt()
	attack(pig, true)
	idle(12)
	ok(pig != 0 && hurt() > h0, "正当な攻撃は通る", pig, hurt()-h0)
	cmd("/tp @e[type=pig] 0.5 71 15032.0")
	time.Sleep(400 * time.Millisecond)
	idle(4)
	h0 = hurt()
	attack(pig, true)
	idle(12)
	ok(hurt() == h0, "届かない攻撃は断られる", hurt()-h0)
	attack(me, true)
	idle(2)
	cmd("/tp @e[type=pig] 0.5 71 15022.5")
	time.Sleep(400 * time.Millisecond)
	idle(2)
	for i := 0; i < 60; i++ {
		attack(pig, true)
		if i%3 == 0 {
			send(cur(), nil)
		}
		time.Sleep(15 * time.Millisecond)
	}
	idle(25)
	// キルオーラ: 後ろ向きで、振らずに殴る（点が貯まる）
	yaw = 180
	idle(2)
	for i := 0; i < 8; i++ {
		cmd("/tp @e[type=pig] 0.5 71 15022.5")
		idle(10)
		attack(pig, false)
		idle(2)
	}

	// ---- 10. クリエイティブの物を生存で取り出す ----
	st.mu.Lock()
	bad0 := st.stackBad
	st.mu.Unlock()
	take := &protocol.TakeStackRequestAction{}
	take.Count = 1
	take.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: -77}
	take.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 5}
	_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -77, Actions: []protocol.StackRequestAction{
		&protocol.CraftCreativeStackRequestAction{CreativeItemNetworkID: 1, NumberOfCrafts: 1}, take,
	}}}})
	idle(6)
	st.mu.Lock()
	bad1 := st.stackBad
	st.mu.Unlock()
	ok(bad1 > bad0, "クリエイティブの物は生存で取り出せない", bad1-bad0)

	// ---- 11. アンチ X-ray: 石に埋めた鉱石は石に見え、空気に面した鉱石は見える。隣を空けると本当の姿が届く ----
	cmd("/fill -3 63 15017 7 69 15023 stone")
	time.Sleep(300 * time.Millisecond)
	cmd("/setblock 0 66 15020 diamond_ore")
	cmd("/setblock 5 66 15020 diamond_ore")
	cmd("/setblock 6 66 15020 air")
	time.Sleep(400 * time.Millisecond)
	dia, _ := st.lastBlock(protocol.BlockPos{0, 66, 15020})
	// 遠くへ行って戻る（チャンクを送り直させる）
	tpTo(mgl32.Vec3{3000.5, 120, 15020.5})
	time.Sleep(1500 * time.Millisecond)
	st.mu.Lock()
	delete(st.chunks, protocol.ChunkPos{0, 938})
	st.mu.Unlock()
	tpTo(mgl32.Vec3{0.5, 71, 15020.5})
	var hiddenV, shownV uint32
	for i := 0; i < 40; i++ {
		st.mu.Lock()
		raw, have := st.chunks[protocol.ChunkPos{0, 938}]
		n := st.subCount[protocol.ChunkPos{0, 938}]
		st.mu.Unlock()
		if have {
			hiddenV, _ = chunkBlock(raw, n, 0, 66, 15020)
			shownV, _ = chunkBlock(raw, n, 5, 66, 15020)
			break
		}
		idle(1)
	}
	st.mu.Lock()
	fmt.Printf("[%s] チャンク %d 個\n", name, len(st.chunks))
	st.mu.Unlock()
	ok(dia != 0 && hiddenV == stoneRID, "埋まった鉱石は石に見える", hiddenV, stoneRID, dia)
	ok(dia != 0 && shownV == dia, "空気に面した鉱石は見える", shownV, dia)
	_, n0 := st.lastBlock(protocol.BlockPos{0, 66, 15020})
	cmd("/setblock 1 66 15020 air")
	idle(8)
	r, n1 := st.lastBlock(protocol.BlockPos{0, 66, 15020})
	ok(n1 > n0 && r == dia, "隣が空くと本当の鉱石が届く", r)

	// ---- 12. パケットの洪水（切られる） ----
	fmt.Printf("[%s] 洪水を送る\n", name)
	for i := 0; i < 5000; i++ {
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: "x"})
	}
	_ = conn.Flush()
	idle(20)
	fmt.Printf("[%s] cheat 終わり\n", name)
}

// LevelChunk の中身から 1 つのブロック（ハッシュ）を読む（サブチャンク v9・1 層目）
func chunkBlock(raw []byte, subCount uint32, x, y, z int) (uint32, bool) {
	r := raw
	readVar := func() (int32, bool) {
		var u uint32
		for s := 0; s < 35; s += 7 {
			if len(r) == 0 {
				return 0, false
			}
			b := r[0]
			r = r[1:]
			u |= uint32(b&0x7f) << s
			if b&0x80 == 0 {
				break
			}
		}
		return int32(u>>1) ^ -int32(u&1), true
	}
	for i := uint32(0); i < subCount; i++ {
		if len(r) < 3 {
			return 0, false
		}
		layers, sy := int(r[1]), int(int8(r[2]))
		r = r[3:]
		for l := 0; l < layers; l++ {
			if len(r) < 1 {
				return 0, false
			}
			bits := int(r[0] >> 1)
			r = r[1:]
			var words []uint32
			if bits > 0 {
				per := 32 / bits
				n := (4096 + per - 1) / per
				if len(r) < n*4 {
					return 0, false
				}
				words = make([]uint32, n)
				for j := range words {
					words[j] = binary.LittleEndian.Uint32(r[j*4:])
				}
				r = r[n*4:]
			}
			np := int32(1)
			if bits > 0 {
				np, _ = readVar()
			}
			pal := make([]uint32, np)
			for j := range pal {
				v, _ := readVar()
				pal[j] = uint32(v)
			}
			if l == 0 && sy == y>>4 {
				i := ((x & 15) << 8) | ((z & 15) << 4) | (y & 15)
				idx := 0
				if bits > 0 {
					per := 32 / bits
					idx = int((words[i/per] >> ((i % per) * bits)) & ((1 << bits) - 1))
				}
				if idx < len(pal) {
					return pal[idx], true
				}
				return 0, false
			}
		}
	}
	return 0, false
}

// 地面に立つ（チート対策のため）: 届いたチャンクを覚え、足の下でいちばん近い空気でないブロックの上の目の高さを返す。
// 試験の世界の出現地点は空中にあり、そこに浮いたままだと「飛ぶ」と見なされる（本物のクライアントは落ちる）。
var groundMu sync.Mutex
var groundChunks = map[protocol.ChunkPos][]byte{}
var groundCounts = map[protocol.ChunkPos]uint32{}

func init() {
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.LevelChunk); ok {
			groundMu.Lock()
			groundChunks[p.Position] = append([]byte(nil), p.RawPayload...)
			groundCounts[p.Position] = p.SubChunkCount
			groundMu.Unlock()
		}
	})
}

const airHash = 3690217760

// groundEye: 目の高さ p から下を見て、立てる高さの目の位置（チャンクがまだ無ければ待つ。見つからなければ p のまま）
func groundEye(p mgl32.Vec3) mgl32.Vec3 {
	x, z := int(math.Floor(float64(p[0]))), int(math.Floor(float64(p[2])))
	cp := protocol.ChunkPos{int32(x >> 4), int32(z >> 4)}
	for i := 0; i < 300; i++ {
		groundMu.Lock()
		raw, ok := groundChunks[cp]
		n := groundCounts[cp]
		groundMu.Unlock()
		if ok {
			for y := int(math.Floor(float64(p[1] - 1.62 - 0.01))); y > -64; y-- {
				v, found := chunkBlock(raw, n, x, y, z)
				if found && v != airHash {
					return mgl32.Vec3{p[0], float32(y+1) + 1.62, p[2]}
				}
			}
			return p
		}
		time.Sleep(100 * time.Millisecond)
	}
	fmt.Printf("地面が見つからない（チャンクが来ない）%v\n", p)
	return p
}
