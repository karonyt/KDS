package main

// "frame" モード: 額縁の試験（src/game/blocks の frame_*）。サバイバルで、
//
//	A: 石 (40,60,15010) の北の面に額縁を置く → ブロックエンティティ ItemFrame（物なし）
//	B: ダイヤを持って右クリック → Item がダイヤ・ItemRotation 0・ダイヤが 1 減る
//	C: もう 2 回右クリック → ItemRotation 45 → 90
//	D: 叩く（壊し始め 0）→ ダイヤが落ちる・額縁は残る（Item なし）
//	E: 壊す（26）→ 額縁が壊れて額縁が落ちる
//	F: 輝く額縁にリンゴを入れ、裏の石を消す → 輝く額縁とリンゴが落ちる
//	G: クリエイティブで額縁に物を入れて壊す（13）→ 物だけ消えて額縁は残る
//	H: (44,60,15009) の額縁にダイヤを入れて 1 回回したまま残す（止めたあと保存を確かめる）
//
// 最後に「額縁試験: …」を出す。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func frameTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), itemID func(string) int32) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	be := map[protocol.BlockPos]map[string]any{}
	var drops []string
	var events []int32
	hot := map[uint32]string{}
	cmdOK := []bool{}
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.BlockActorData:
			be[p.Position] = p.NBTData
			fmt.Printf("[%s] [FR %6d] ブロックエンティティ %v %v\n", name, ms(), p.Position, p.NBTData)
		case *packet.AddItemActor:
			n := strings.TrimPrefix(names[p.Item.Stack.NetworkID], "minecraft:")
			drops = append(drops, n)
			fmt.Printf("[%s] [FR %6d] 落ちた %s×%d\n", name, ms(), n, p.Item.Stack.Count)
		case *packet.LevelEvent:
			if p.EventType >= 1040 && p.EventType <= 1044 {
				events = append(events, p.EventType)
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				hot[p.Slot] = fmt.Sprintf("%s×%d", strings.TrimPrefix(names[p.NewItem.Stack.NetworkID], "minecraft:"), p.NewItem.Stack.Count)
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				if strings.Contains(m.Message, "testforblock") {
					cmdOK = append(cmdOK, m.Success)
				}
			}
		}
	})
	tick := uint64(4000)
	stand := mgl32.Vec3{40.5, 60 + 1.62, 15007.5}
	at := func(n int) {
		for i := 0; i < n; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}
	act := func(a int32, bp protocol.BlockPos) {
		tick++
		pk := &packet.PlayerAuthInput{Position: stand, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		pk.InputData.Set(packet.InputFlagPerformBlockActions)
		pk.BlockActions = protocol.Option([]protocol.PlayerBlockAction{{Action: a, BlockPos: bp, Face: 2}})
		_ = conn.WritePacket(pk)
		time.Sleep(50 * time.Millisecond)
	}
	click := func(bp protocol.BlockPos, face int32, item string, slot int32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: face, HotBarSlot: slot, Position: stand,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		at(3)
	}
	test := func(bp protocol.BlockPos, b string) bool {
		mu.Lock()
		n := len(cmdOK)
		mu.Unlock()
		cmd(fmt.Sprintf("/testforblock %d %d %d %s", bp.X(), bp.Y(), bp.Z(), b))
		at(6)
		mu.Lock()
		defer mu.Unlock()
		return len(cmdOK) > n && cmdOK[len(cmdOK)-1]
	}
	beAt := func(bp protocol.BlockPos) map[string]any {
		mu.Lock()
		defer mu.Unlock()
		return be[bp]
	}
	itemName := func(m map[string]any) string {
		if it, ok := m["Item"].(map[string]any); ok {
			n, _ := it["Name"].(string)
			return n
		}
		return ""
	}
	nDrops := func() int { mu.Lock(); defer mu.Unlock(); return len(drops) }
	lastDrops := func(n int) string { mu.Lock(); defer mu.Unlock(); return strings.Join(drops[n:], ",") }
	ok := map[string]bool{}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule commandblocksenabled false")
	cmd("/gamerule sendcommandfeedback true")
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/fill 36 58 15004 46 58 15014 allow")
	cmd("/fill 36 59 15004 46 59 15014 stone")
	cmd("/fill 36 60 15004 46 64 15014 air")
	cmd("/setblock 40 60 15010 stone")
	cmd("/setblock 42 60 15010 stone")
	time.Sleep(800 * time.Millisecond)
	cmd("/give @s frame 2")
	cmd("/give @s diamond 3")
	cmd("/give @s glow_frame")
	cmd("/give @s apple 2")
	at(10)
	// A: 置く（石の北の面 = 2 → (40,60,15009)）
	hold(0)
	at(2)
	fp := protocol.BlockPos{40, 60, 15009}
	click(protocol.BlockPos{40, 60, 15010}, 2, "minecraft:frame", 0)
	at(4)
	a := beAt(fp)
	ok["A 置くと ItemFrame"] = test(fp, "frame") && a != nil && a["id"] == "ItemFrame"
	// B: ダイヤを入れる
	hold(1)
	at(2)
	click(fp, 2, "minecraft:diamond", 1)
	b := beAt(fp)
	mu.Lock()
	h1 := hot[1]
	mu.Unlock()
	ok["B 入れる（ダイヤ 1 減る）"] = itemName(b) == "minecraft:diamond" && b["ItemRotation"] == float32(0) && h1 == "diamond×2"
	// C: 回す
	click(fp, 2, "minecraft:diamond", 1)
	r1 := beAt(fp)["ItemRotation"]
	click(fp, 2, "minecraft:diamond", 1)
	r2 := beAt(fp)["ItemRotation"]
	fmt.Printf("[%s] [FR %6d] 回した %v → %v\n", name, ms(), r1, r2)
	ok["C 回す 45→90"] = r1 == float32(45) && r2 == float32(90)
	// D: 叩く
	n0 := nDrops()
	act(protocol.PlayerActionStartBreak, fp)
	at(1)
	act(protocol.PlayerActionAbortBreak, fp)
	at(8)
	d := beAt(fp)
	ok["D 叩くと物が落ちて額縁は残る"] = lastDrops(n0) == "diamond" && itemName(d) == "" && test(fp, "frame")
	// E: 壊す
	n0 = nDrops()
	act(protocol.PlayerActionStartBreak, fp)
	at(12)
	act(protocol.PlayerActionPredictDestroyBlock, fp)
	at(6)
	ok["E 壊すと額縁が落ちる"] = strings.Contains(lastDrops(n0), "frame") && test(fp, "air")
	// F: 輝く額縁にリンゴ → 裏の石を消す
	gp := protocol.BlockPos{42, 60, 15009}
	hold(2)
	at(2)
	click(protocol.BlockPos{42, 60, 15010}, 2, "minecraft:glow_frame", 2)
	hold(3)
	at(2)
	click(gp, 2, "minecraft:apple", 3)
	g := beAt(gp)
	n0 = nDrops()
	cmd("/setblock 42 60 15010 air")
	at(10)
	fd := lastDrops(n0)
	fmt.Printf("[%s] [FR %6d] F: %v 落ちた %s\n", name, ms(), g, fd)
	ok["F 輝く額縁: 支えが消えると額縁とリンゴ"] = g["id"] == "GlowItemFrame" && itemName(g) == "minecraft:apple" && strings.Contains(fd, "glow_frame") && strings.Contains(fd, "apple") && test(gp, "air")
	// G: クリエイティブ
	cmd("/gamemode creative")
	at(4)
	hold(0)
	click(protocol.BlockPos{40, 60, 15010}, 2, "minecraft:frame", 0)
	click(fp, 2, "minecraft:apple", 3)
	n0 = nDrops()
	act(protocol.PlayerActionStartBreak, fp)
	act(protocol.PlayerActionCreativePlayerDestroyBlock, fp)
	at(6)
	gg := beAt(fp)
	ok["G クリエイティブで叩くと物だけ消える"] = itemName(gg) == "" && nDrops() == n0 && test(fp, "frame")
	// H: 保存の確かめ用に、(44,60,15009) の額縁にダイヤを入れたまま残す（止めたあとワールドのファイルを見る）
	cmd("/setblock 44 60 15010 stone")
	at(4)
	click(protocol.BlockPos{44, 60, 15010}, 2, "minecraft:frame", 0)
	click(protocol.BlockPos{44, 60, 15009}, 2, "minecraft:diamond", 1)
	click(protocol.BlockPos{44, 60, 15009}, 2, "minecraft:diamond", 1)
	h := beAt(protocol.BlockPos{44, 60, 15009})
	ok["H 残す額縁（ダイヤ・45 度）"] = itemName(h) == "minecraft:diamond" && h["ItemRotation"] == float32(45)
	mu.Lock()
	fmt.Printf("[%s] 額縁の音 %v\n", name, events)
	mu.Unlock()
	pass := 0
	for k, v := range ok {
		fmt.Printf("[%s] 額縁試験: %s → %v\n", name, k, v)
		if v {
			pass++
		}
	}
	fmt.Printf("[%s] 額縁試験: %d/%d OK\n", name, pass, len(ok))
}
