package main

// ワイヤー機動装置（Earth の karoearth/src/wire-gear.ts・mc:wire_gear）の試験（mode=wire）。
// Earth のパックを入れた karo に入り、持たせて右クリック（何もない所へ使う）を送る。
// 返ってくる文字（アクションバー wire.no_target など）・音・速さ（SetActorMotion）を出す。サーバーのログの [WireGear] と合わせて見る。

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func wireTest(conn *minecraft.Conn, gd minecraft.GameData, name string, give func(string, byte, byte)) {
	var mu sync.Mutex
	slot0 := protocol.ItemInstance{}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.InventoryContent:
			if p.WindowID == 0 && len(p.Content) > 0 {
				mu.Lock()
				slot0 = p.Content[0]
				mu.Unlock()
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot == 0 {
				mu.Lock()
				slot0 = p.NewItem
				mu.Unlock()
			}
		case *packet.Text:
			fmt.Printf("[%s] W 文字 %d: %s %v\n", name, p.TextType, trunc(p.Message, 200), p.Parameters)
		case *packet.SetTitle:
			fmt.Printf("[%s] W タイトル %d: %s\n", name, p.ActionType, trunc(p.Text, 200))
		case *packet.PlaySound:
			fmt.Printf("[%s] W 音 %s\n", name, p.SoundName)
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				fmt.Printf("[%s] W 速さ %v\n", name, p.Velocity)
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				fmt.Printf("[%s] W 返事 ok=%v %s %v\n", name, m.Success, m.Message, m.Parameters)
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(500 * time.Millisecond)
	}
	tick := uint64(5000)
	look := func(pitch float32) {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: gd.PlayerPosition, Pitch: pitch, HeadYaw: 0, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	use := func(what string) {
		mu.Lock()
		held := slot0
		mu.Unlock()
		fmt.Printf("[%s] > 右クリック（%s）手の物 network=%d count=%d\n", name, what, held.Stack.NetworkID, held.Stack.Count)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			HotBarSlot: 0, Position: gd.PlayerPosition, HeldItem: held,
		}})
	}
	go func() {
		time.Sleep(12 * time.Second)
		cmd("/tag @s list")
		cmd("/gamemode survival")
		cmd("/give @s mc:wire_gear")
		// 偽の Core では読み込み中の印が外れない（Earth の transfer.login.checking）。本番と同じく外してから
		if os.Getenv("WIRE_KEEPTAGS") == "" {
			cmd("/tag @s remove status:loading")
			cmd("/tag @s remove checking")
		} else {
			fmt.Printf("[%s] W 読み込み中の印は外さない（Core 無しの実験サーバーと同じ）\n", name)
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		time.Sleep(1500 * time.Millisecond)
		look(89)
		time.Sleep(300 * time.Millisecond)
		use("足もと")
		time.Sleep(3 * time.Second)
		look(-89)
		time.Sleep(300 * time.Millisecond)
		use("真上")
		time.Sleep(3 * time.Second)
		cmd("/tag @s list")
		// クリエイティブでも同じか（運営: クリエイティブだと使えない）
		cmd("/gamemode creative")
		time.Sleep(time.Second)
		look(89)
		time.Sleep(300 * time.Millisecond)
		use("クリエイティブ 足もと")
		time.Sleep(3 * time.Second)
		look(-89)
		time.Sleep(300 * time.Millisecond)
		use("クリエイティブ 真上")
		time.Sleep(3 * time.Second)
		// クリエイティブの一覧から取った装置（本物のクリエイティブの人の取り方。Earth の大きな一覧で番号がずれないか）
		cmd("/clear @s")
		time.Sleep(800 * time.Millisecond)
		give("mc:wire_gear", 0, 1)
		time.Sleep(2 * time.Second)
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		time.Sleep(500 * time.Millisecond)
		look(89)
		time.Sleep(300 * time.Millisecond)
		use("一覧から クリエイティブ 足もと")
		time.Sleep(3 * time.Second)
		fmt.Printf("[%s] W 終わり %s\n", name, strings.Repeat("-", 3))
	}()
	_ = mgl32.Vec3{}
}
