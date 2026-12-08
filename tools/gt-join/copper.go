package main

// "copper" モード: 銅の錆び・斧・ハニカム・雷の試験（src/game/ticking/copper.rs）。サバイバルで、
//
//	A: randomtickspeed 4096 で 銅ブロック・切り込みの階段・ドア（上下）・蝋の銅 を置いて 20 秒待つ
//	   → 銅は exposed 以上に進む・蝋の銅は変わらない・ドアは上下とも同じ段
//	B: randomtickspeed 0 にして、oxidized_copper に鉄の斧 → weathered_copper（LevelEvent 2032・斧の耐久 1）
//	C: waxed_exposed_copper に斧 → exposed_copper（2031）
//	D: copper_block にハニカム → waxed_copper（2030・ハニカムが 1 減る）
//	E: exposed_copper_door（上下）の下に斧 → 上下とも copper_door
//	F: 上が空の oxidized_copper に雷 → copper_block
//
// 最後に「銅試験: …」を出す。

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

func copperTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), itemID func(string) int32) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	var events []int32
	hot := map[uint32]string{}
	cmdOK := []bool{}
	updates := map[protocol.BlockPos]int{}
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.LevelEvent:
			if p.EventType >= 2030 && p.EventType <= 2032 {
				events = append(events, p.EventType)
				fmt.Printf("[%s] [CU %6d] LevelEvent %d %v\n", name, ms(), p.EventType, p.Position)
			}
		case *packet.UpdateBlock:
			updates[p.Position]++
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot < 9 {
				d, _ := p.NewItem.Stack.NBTData["Damage"].(int32)
				hot[p.Slot] = fmt.Sprintf("%s×%d/%d", strings.TrimPrefix(names[p.NewItem.Stack.NetworkID], "minecraft:"), p.NewItem.Stack.Count, d)
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				if strings.Contains(m.Message, "testforblock") {
					cmdOK = append(cmdOK, m.Success)
				}
			}
		}
	})
	tick := uint64(5000)
	stand := mgl32.Vec3{70.5, 60 + 1.62, 15005.5}
	at := func(n int) {
		for i := 0; i < n; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}
	click := func(bp protocol.BlockPos, item string, slot int32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: 1, HotBarSlot: slot, Position: stand,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(item)}, Count: 1}},
		}})
		at(4)
	}
	test := func(x, y, z int32, b string) bool {
		mu.Lock()
		n := len(cmdOK)
		mu.Unlock()
		cmd(fmt.Sprintf("/testforblock %d %d %d %s", x, y, z, b))
		at(6)
		mu.Lock()
		defer mu.Unlock()
		return len(cmdOK) > n && cmdOK[len(cmdOK)-1]
	}
	// 段の名前のどれか（変わっていれば true）
	stageOf := func(x, y, z int32, base string) string {
		for _, pre := range []string{"", "exposed_", "weathered_", "oxidized_"} {
			n := pre + base
			if base == "copper" && pre == "" {
				n = "copper_block"
			}
			if test(x, y, z, n) {
				return n
			}
		}
		return "?"
	}
	ok := map[string]bool{}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule commandblocksenabled false")
	cmd("/gamerule sendcommandfeedback true")
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/fill 64 58 15004 80 58 15016 allow")
	cmd("/fill 64 59 15004 80 59 15016 stone")
	cmd("/fill 64 60 15004 80 64 15016 air")
	at(10)
	// A: 錆びる
	cmd("/setblock 66 60 15010 copper_block")
	cmd("/setblock 70 60 15010 cut_copper_stairs")
	cmd(`/setblock 74 60 15010 copper_door ["upper_block_bit"=false]`)
	cmd(`/setblock 74 61 15010 copper_door ["upper_block_bit"=true]`)
	cmd("/setblock 78 60 15010 waxed_copper")
	at(4)
	doorLo, doorHi := stageOf(74, 60, 15010, "copper_door"), stageOf(74, 61, 15010, "copper_door")
	fmt.Printf("[%s] [CU %6d] 置いたドア 下 %s 上 %s\n", name, ms(), doorLo, doorHi)
	cmd("/gamerule randomtickspeed 4096")
	for i := 0; i < 20; i++ {
		at(20)
	}
	cmd("/gamerule randomtickspeed 0")
	at(4)
	a1 := stageOf(66, 60, 15010, "copper")
	a2 := stageOf(70, 60, 15010, "cut_copper_stairs")
	d1, d2 := stageOf(74, 60, 15010, "copper_door"), stageOf(74, 61, 15010, "copper_door")
	w := test(78, 60, 15010, "waxed_copper")
	fmt.Printf("[%s] [CU %6d] A: 銅 %s・階段 %s・ドア 下 %s 上 %s・蝋 そのまま %v\n", name, ms(), a1, a2, d1, d2, w)
	ok["A 錆びる（蝋は錆びない・ドアは上下同じ）"] = a1 != "copper_block" && a1 != "?" && a2 != "cut_copper_stairs" && a2 != "?" && d1 == d2 && d1 != "?" && w
	// B〜E: 斧・ハニカム
	cmd("/setblock 66 60 15006 oxidized_copper")
	cmd("/setblock 68 60 15006 waxed_exposed_copper")
	cmd("/setblock 70 60 15006 copper_block")
	cmd(`/setblock 72 60 15006 exposed_copper_door ["upper_block_bit"=false]`)
	cmd(`/setblock 72 61 15006 exposed_copper_door ["upper_block_bit"=true]`)
	cmd("/give @s iron_axe")
	cmd("/give @s honeycomb 3")
	at(10)
	hold(0)
	at(2)
	click(protocol.BlockPos{66, 60, 15006}, "minecraft:iron_axe", 0)
	mu.Lock()
	axe := hot[0]
	mu.Unlock()
	ok["B 斧で錆を削る（耐久 1）"] = test(66, 60, 15006, "weathered_copper") && strings.HasSuffix(axe, "/1")
	click(protocol.BlockPos{68, 60, 15006}, "minecraft:iron_axe", 0)
	ok["C 斧で蝋を取る"] = test(68, 60, 15006, "exposed_copper")
	hold(1)
	at(2)
	click(protocol.BlockPos{70, 60, 15006}, "minecraft:honeycomb", 1)
	mu.Lock()
	hc := hot[1]
	mu.Unlock()
	ok["D ハニカムで蝋（1 減る）"] = test(70, 60, 15006, "waxed_copper") && strings.HasPrefix(hc, "honeycomb×2")
	hold(0)
	at(2)
	click(protocol.BlockPos{72, 60, 15006}, "minecraft:iron_axe", 0)
	ok["E ドアは上下とも削れる"] = test(72, 60, 15006, "copper_door") && test(72, 61, 15006, "copper_door")
	// F: 雷
	cmd("/setblock 78 60 15006 oxidized_copper")
	at(4)
	cmd("/summon lightning_bolt 78.5 61 15006.5")
	at(10)
	ok["F 雷で錆が落ちる"] = test(78, 60, 15006, "copper_block")
	mu.Lock()
	fmt.Printf("[%s] 銅の LevelEvent %v\n", name, events)
	mu.Unlock()
	pass := 0
	for k, v := range ok {
		fmt.Printf("[%s] 銅試験: %s → %v\n", name, k, v)
		if v {
			pass++
		}
	}
	fmt.Printf("[%s] 銅試験: %d/%d OK\n", name, pass, len(ok))
}
