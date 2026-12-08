package main

// ブロックへ右クリック（UseItem の ClickBlock）で itemUse が出るか（mode=useblk。tools/addon-run/use-probe と組む）。
// ワイヤー機動装置（Earth の mc:wire_gear）がクリエイティブで使えない件の調べ。BDS と karo で同じ手順を送り、パックの「UP 」の行を比べる。

import (
	"fmt"
	"math"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func useBlkTest(conn *minecraft.Conn, gd minecraft.GameData, name string, give func(string, byte, byte)) {
	var mu sync.Mutex
	sneaking := false
	slots := map[uint32]protocol.ItemInstance{}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				mu.Lock()
				for i, it := range p.Content {
					slots[uint32(i)] = it
				}
				mu.Unlock()
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				mu.Lock()
				slots[p.Slot] = p.NewItem
				mu.Unlock()
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(600 * time.Millisecond)
	}
	chat := func(msg string) { cmd("/scriptevent up:step " + msg[6:]) }
	// 決まった所（0.5 100 0.5 の石の上）に立ち、両わきの 99 の高さに土と作業台（BDS と karo で同じ座標）
	p := mgl32.Vec3{0.5, 101.62, 0.5}
	dirt := protocol.BlockPos{2, 99, 0}
	table := protocol.BlockPos{-2, 99, 0}
	_ = math.Floor
	tick := uint64(7000)
	input := func(flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Pitch: 30, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
		time.Sleep(200 * time.Millisecond)
	}
	use := func(step string, slot byte, at *protocol.BlockPos) {
		chat("!step " + step)
		hold(slot)
		mu.Lock()
		held := slots[uint32(slot)]
		mu.Unlock()
		d := &protocol.UseItemTransactionData{TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			HotBarSlot: int32(slot), HeldItem: held, Position: p}
		if at == nil {
			d.ActionType = protocol.UseItemActionClickAir
		} else {
			d.ActionType = protocol.UseItemActionClickBlock
			d.BlockPosition = *at
			d.BlockFace = 1
			d.ClickedPosition = mgl32.Vec3{0.5, 1, 0.5}
		}
		fmt.Printf("[%s] > %s（slot %d network=%d）\n", name, step, slot, held.Stack.NetworkID)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: d})
		time.Sleep(2000 * time.Millisecond)
	}
	go func() {
		time.Sleep(3 * time.Second)
		// 読み込み画面の知らせは main.go の sendLoadingScreenEnd が送る（2 度送ると BDS に切られる）
		time.Sleep(3 * time.Second)
		cmd("/gamemode creative")
		cmd("/setblock 0 99 0 stone")
		cmd("/tp @s 0.5 100 0.5")
		// tp のあとは本物と同じく毎 tick 位置を送る（送らないと BDS は前の位置のままで、ブロックへの使用を断る）
		go func() {
			for i := 0; i < 4000; i++ {
				mu.Lock()
				sn := sneaking
				mu.Unlock()
				if sn {
					input(packet.InputFlagSneakDown, packet.InputFlagSneaking)
				} else {
					input()
				}
				time.Sleep(50 * time.Millisecond)
			}
		}()
		time.Sleep(time.Second)
		cmd(fmt.Sprintf("/setblock %d %d %d dirt", dirt[0], dirt[1], dirt[2]))
		cmd(fmt.Sprintf("/setblock %d %d %d crafting_table", table[0], table[1], table[2]))
		cmd("/clear @s")
		cmd("/give @s t:gear")
		cmd("/give @s t:flat")
		cmd("/give @s snowball 4")
		cmd("/give @s stick")
		time.Sleep(time.Second)
		for _, gm := range []string{"creative", "survival"} {
			cmd("/gamemode " + gm)
			use(gm+" gear→dirt", 0, &dirt)
			use(gm+" gear→table", 0, &table)
			input(packet.InputFlagSneakDown, packet.InputFlagStartSneaking, packet.InputFlagSneaking)
			mu.Lock()
			sneaking = true
			mu.Unlock()
			time.Sleep(300 * time.Millisecond)
			use(gm+" sneak gear→table", 0, &table)
			mu.Lock()
			sneaking = false
			mu.Unlock()
			input(packet.InputFlagStopSneaking)
			time.Sleep(300 * time.Millisecond)
			use(gm+" flat→dirt", 1, &dirt)
			use(gm+" snowball→dirt", 2, &dirt)
			use(gm+" stick→dirt", 3, &dirt)
			use(gm+" gear→air", 0, nil)
			// ブロックへ使ってすぐ何もない所へも（本物のクライアントが両方送る場合の形）
			use(gm+" gear→dirt+air (dirt)", 0, &dirt)
			use(gm+" gear→dirt+air (air)", 0, nil)
		}
		// クリエイティブの一覧から取った装置（本物のクリエイティブの人と同じ取り方。/give とサーバーの持ち物が違わないか）
		cmd("/gamemode creative")
		cmd("/clear @s")
		time.Sleep(500 * time.Millisecond)
		give("t:gear", 0, 1)
		time.Sleep(1500 * time.Millisecond)
		use("creative-menu gear→air", 0, nil)
		use("creative-menu gear→dirt", 0, &dirt)
		// PlayerAuthInput の中の使用（PerformItemInteraction）だけで送る形
		authUse := func(step string, at *protocol.BlockPos) {
			chat("!step " + step)
			mu.Lock()
			held := slots[0]
			tick++
			tk := tick
			mu.Unlock()
			d := protocol.UseItemTransactionData{TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess, HotBarSlot: 0, HeldItem: held, Position: p}
			if at == nil {
				d.ActionType = protocol.UseItemActionClickAir
			} else {
				d.ActionType = protocol.UseItemActionClickBlock
				d.BlockPosition = *at
				d.BlockFace = 1
				d.ClickedPosition = mgl32.Vec3{0.5, 1, 0.5}
			}
			pk := &packet.PlayerAuthInput{Position: p, Pitch: 30, Tick: tk, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(d)
			fmt.Printf("[%s] > %s（PlayerAuthInput）\n", name, step)
			_ = conn.WritePacket(pk)
			time.Sleep(2 * time.Second)
		}
		authUse("creative-menu auth gear→air", nil)
		authUse("creative-menu auth gear→dirt", &dirt)
		chat("!step end")
		fmt.Printf("[%s] UB 終わり\n", name)
	}()
}
