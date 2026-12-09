package main

// "swapoh" モード（26.70）: PlayerAuthInput の SwapOffhand（65）を押したときにサーバーが何をするかを書き出す。
// BDS 26.70.3 と karo-server に同じ手順を流して見比べる。
//   1. 手に石の剣・左手に盾 → 押す   2. 手に石の剣・左手は空 → 押す   3. 手は空・左手にトーテム → 押す   4. 手に土 64・左手は空 → 押す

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

func swapOffhandTest(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	st := func(s protocol.ItemStack) string {
		if s.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d", strings.TrimPrefix(names[s.NetworkID], "minecraft:"), s.Count)
	}
	phase := "準備"
	var spawnAt mgl32.Vec3
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.InventorySlot:
			fmt.Printf("SW %s InventorySlot 窓 %d 場所 %d %s\n", phase, p.WindowID, p.Slot, st(p.NewItem.Stack))
		case *packet.InventoryContent:
			if p.WindowID == 119 {
				fmt.Printf("SW %s InventoryContent 窓 119（左手） %s\n", phase, st(p.Content[0].Stack))
			} else if p.WindowID == 0 {
				fmt.Printf("SW %s InventoryContent 窓 0 場所0 %s\n", phase, st(p.Content[0].Stack))
			}
		case *packet.MobEquipment:
			fmt.Printf("SW %s MobEquipment 窓 %d 場所 %d %s\n", phase, p.WindowID, p.InventorySlot, st(p.NewItem.Stack))
		case *packet.LevelSoundEvent:
			fmt.Printf("SW %s 音 %d %s\n", phase, p.SoundType, p.EntityType)
		case *packet.Respawn:
			if p.State == 1 {
				spawnAt = p.Position
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				fmt.Printf("SW %s 返事 %s %v\n", phase, m.Message, m.Parameters)
			}
		case *packet.Animate:
			fmt.Printf("SW %s Animate %d\n", phase, p.ActionType)
		}
	})
	go func() {
		time.Sleep(10 * time.Second)
		mu.Lock()
		pos := spawnAt
		mu.Unlock()
		if pos == (mgl32.Vec3{}) {
			pos = gd.PlayerPosition
		}
		tick := uint64(100)
		press := func(label string) {
			mu.Lock()
			phase = label
			mu.Unlock()
			time.Sleep(300 * time.Millisecond)
			fmt.Printf("SW %s 押す\n", label)
			pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagSwapOffhand)
			_ = conn.WritePacket(pk)
			tick++
			for i := 0; i < 10; i++ {
				time.Sleep(50 * time.Millisecond)
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				tick++
			}
			time.Sleep(800 * time.Millisecond)
		}
		setup := func(main, off string) {
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 " + main)
			cmd("/replaceitem entity @s slot.weapon.offhand 0 " + off)
			time.Sleep(700 * time.Millisecond)
		}
		cmd("/gamemode survival")
		setup("stone_sword", "shield")
		press("1剣と盾")
		setup("stone_sword", "air")
		press("2剣と空")
		setup("air", "totem_of_undying")
		press("3空とトーテム")
		setup("dirt 64", "air")
		press("4土と空")
		fmt.Println("SW DONE")
	}()
}
