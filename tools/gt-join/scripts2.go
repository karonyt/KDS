package main

// ScriptAPI の受け持ち 2 の残り（実体の部品・アイテム・ポーション・カメラ・HUD・UI・イベント）の試験。
//   scripts2: 試験用パック（tools/gt-join/script-pack/KaroScriptS2）を入れたワールドで、チャットの「!s2」「!s2b」を送り、
//             パックが返す「KT:s2 <名前> OK|NG <中身>」をそのまま確認の行にする（確かめるのはパックの側）。

import (
	"bytes"
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft/protocol"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func scriptS2Test(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
	}
	// 終わりの印（end）が来るまで待ち、その間の KT:s2 の行を確認の行にする
	collect := func(end string, secs float64) {
		done := g.wait(secs, func() bool {
			for _, t := range g.texts {
				if strings.Contains(t, "KT:s2 "+end) {
					return true
				}
			}
			return false
		})
		if !done {
			g.result(false, "KT:s2 "+end+" が来ない")
		}
		g.mu.Lock()
		lines := append([]string(nil), g.texts...)
		g.texts = nil
		g.mu.Unlock()
		for _, t := range lines {
			i := strings.Index(t, "KT:s2 ")
			if i < 0 {
				continue
			}
			f := strings.SplitN(t[i+6:], " ", 3)
			if len(f) < 2 {
				continue
			}
			detail := ""
			if len(f) == 3 {
				detail = f[2]
			}
			switch f[1] {
			case "OK":
				g.result(true, f[0]+" "+detail)
			case "NG":
				g.result(false, f[0]+" "+detail)
			}
		}
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		g.try("/gamemode creative @s")
		chat("!s2")
		collect("end", 6)
		chat("!s2b")
		collect("endb", 8)
		// 効果とゲームモードの before（パックが haste を止め、slowness を 400 tick にし、タグ s2gm の間はゲームモードを変えさせない）
		g.try("/effect @s haste 5")
		g.try("/effect @s slowness 10")
		g.try("/gamemode creative @s")
		g.sleep(0.5)
		chat("!s2c")
		collect("endc", 6)
		// エンダーチェスト: パックが中身を入れて横に置く → 開いて 3 番に ダイヤ×7 が見えるか → 閉じる
		var ender [3]int32
		var opened *packet.ContainerOpen
		var content []protocol.ItemInstance
		hooks = append(hooks, func(pk packet.Packet) {
			g.mu.Lock()
			defer g.mu.Unlock()
			switch p := pk.(type) {
			case *packet.Text:
				if i := strings.Index(p.Message, "KT:s2 ender "); i >= 0 {
					fmt.Sscanf(p.Message[i+12:], "%d,%d,%d", &ender[0], &ender[1], &ender[2])
				}
			case *packet.ContainerOpen:
				opened = p
			case *packet.InventoryContent:
				if opened != nil && p.WindowID == uint32(opened.WindowID) {
					content = p.Content
				}
			}
		})
		chat("!s2e")
		collect("ende", 6)
		g.hold(0)
		g.mu.Lock()
		ex, ey, ez := ender[0], ender[1], ender[2]
		g.mu.Unlock()
		g.clickBlock(ex, ey, ez, 1, 0)
		ok := g.wait(3, func() bool { return opened != nil && len(content) > 3 })
		g.mu.Lock()
		got := ""
		if len(content) > 3 {
			got = fmt.Sprintf("%d×%d", content[3].Stack.NetworkID, content[3].Stack.Count)
		}
		win := byte(0)
		if opened != nil {
			win = opened.WindowID
			ok = ok && opened.ContainerType == 0 && len(content) == 27 && content[3].Stack.Count == 7
		}
		g.mu.Unlock()
		g.result(ok, fmt.Sprintf("enderOpen %d,%d,%d 27 か所で 3 番に 7 個（%s・%d か所）", ex, ey, ez, got, len(content)))
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: win})
		g.sleep(0.5)
		// 押し続け: 石に PlayerInput 1 回のあと SimulationTick を 5 回（0.1 秒おき）→ 離す（itemStartUseOn 1・itemStopUseOn 1・isFirstEvent 1/5 になるはず）
		useOn := func(trig uint32) {
			g.mu.Lock()
			held := g.hot[0]
			g.mu.Unlock()
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, TriggerType: trig, ClientPrediction: protocol.ClientPredictionSuccess,
				BlockPosition: protocol.BlockPos{ex + 1, ey, ez}, BlockFace: 1, HotBarSlot: 0, Position: g.at, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, HeldItem: held,
			}})
		}
		useOn(protocol.TriggerTypePlayerInput)
		for i := 0; i < 5; i++ {
			g.sleep(0.1)
			useOn(protocol.TriggerTypeSimulationTick)
		}
		g.sleep(1.5)
		chat("!s2f")
		collect("endf", 6)
		g.done()
	}()
}

// s2probe: BDS（KARO_RAKNET=1）と karo-server の両方で同じ操作をして、カメラ・照準補助のパケットと、
// ブロックへの使用（押した 1 回・押し続け・別のブロックへ動かす）で出るスクリプトのイベントを並べる（比べる道具。確認OK/NG は出さない）。
func scriptS2Probe(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	var ready [3]int32
	// 石の番号（BDS は block-network-ids-are-hashes。KARO_STONE_RID で変えられる。karo は見ない）
	stoneRID := uint32(3690217760)
	if v := os.Getenv("KARO_STONE_RID"); v != "" {
		n, _ := strconv.ParseUint(v, 10, 32)
		stoneRID = uint32(n)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.CameraInstruction, *packet.CameraAimAssist, *packet.CameraAimAssistPresets:
			var b bytes.Buffer
			pk.Marshal(protocol.NewWriter(&b, 0))
			fmt.Printf("[%s] PK %T %+v\n[%s] HEX %T %x\n", name, pk, p, name, pk, b.Bytes())
		case *packet.UpdateBlock:
			// 置いた石の番号を覚える（BDS はハッシュ）
			if p.NewBlockRuntimeID != 3690217760 && os.Getenv("KARO_STONE_RID") == "" {
				g.mu.Lock()
				stoneRID = p.NewBlockRuntimeID
				g.mu.Unlock()
			}
		case *packet.Text:
			if strings.Contains(p.Message, "S2P") || strings.Contains(p.Message, "KT:s2") {
				fmt.Printf("[%s] TXT %s\n", name, p.Message)
			}
			// スクリプトが用意した足場の位置（"S2P ready x,y,z"）
			if i := strings.Index(p.Message, "S2P ready "); i >= 0 {
				var x, y, z int32
				if n, _ := fmt.Sscanf(p.Message[i+10:], "%d,%d,%d", &x, &y, &z); n == 3 {
					g.mu.Lock()
					ready = [3]int32{x, y, z}
					g.mu.Unlock()
				}
			}
		}
	})
	chat := func(msg string) {
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(800 * time.Millisecond)
	}
	go func() {
		time.Sleep(8 * time.Second)
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		g.mu.Lock()
		if ready != [3]int32{} {
			fx, fy, fz = ready[0], ready[1], ready[2]
		}
		g.mu.Unlock()
		g.stand(mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5})
		fmt.Printf("[%s] 足場 %d,%d,%d\n", name, fx, fy, fz)
		g.try("/gamemode creative @s")
		g.try("/clear @s")
		item := os.Getenv("KARO_PROBE_ITEM")
		if item == "" {
			item = "dirt"
		}
		g.try("/give @s " + item + " 64")
		g.try(fmt.Sprintf("/setblock %d %d %d air", fx+2, fy, fz))
		g.try(fmt.Sprintf("/setblock %d %d %d stone", fx+2, fy, fz))
		g.try(fmt.Sprintf("/setblock %d %d %d stone", fx+2, fy, fz+1))
		g.mu.Lock()
		fmt.Printf("[%s] 石の番号 %d\n", name, stoneRID)
		g.mu.Unlock()
		g.sleep(0.5)
		g.mu.Lock()
		held0 := g.hot[0]
		g.mu.Unlock()
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held0, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		g.sleep(0.3)
		chat("!lin")
		chat("!cat")
		chat("!aim")
		chat("!fov")
		// 向きを保ったまま入力を送り続ける（BDS は前の tick の向きで当たりを見る）
		var yaw, pitch float32
		var cam mgl32.Vec3
		look := func(x, y, z int32) {
			d := mgl32.Vec3{float32(x) + 0.5, float32(y) + 1, float32(z) + 0.5}.Sub(g.at)
			yaw = float32(math.Atan2(float64(-d[0]), float64(d[2])) * 180 / math.Pi)
			pitch = float32(-math.Atan2(float64(d[1]), math.Hypot(float64(d[0]), float64(d[2]))) * 180 / math.Pi)
			yr, pr := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
			cam = mgl32.Vec3{float32(-math.Sin(yr) * math.Cos(pr)), float32(-math.Sin(pr)), float32(math.Cos(yr) * math.Cos(pr))}
		}
		authIn := func() *packet.PlayerAuthInput {
			g.tick++
			return &packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: yaw, HeadYaw: yaw, Pitch: pitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam}
		}
		stay := func(secs float64) {
			for i := 0; i < int(secs*20); i++ {
				_ = conn.WritePacket(authIn())
				time.Sleep(50 * time.Millisecond)
			}
		}
		click := func(x, y, z int32, trig uint32) {
			look(x, y, z)
			g.mu.Lock()
			held := g.hot[0]
			rid := stoneRID
			g.mu.Unlock()
			// 本物のクライアントと同じく PlayerAuthInput の ItemInteractionData で送る（BDS はこちらしか見ない）
			pk := authIn()
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, TriggerType: trig, ClientPrediction: protocol.ClientPredictionSuccess,
				BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, HotBarSlot: 0, Position: g.at, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, HeldItem: held,
				BlockRuntimeID: rid,
			})
			_ = conn.WritePacket(pk)
		}
		look(fx+2, fy, fz)
		// その場所へ tp して、tp を受けたと返す（返すまで BDS は入力を聞かない）
		g.try(fmt.Sprintf("/tp @s %d.5 %d %d.5", fx, fy, fz))
		{
			pk := authIn()
			pk.InputData.Set(packet.InputFlagHandledTeleport)
			_ = conn.WritePacket(pk)
		}
		stay(1)
		fmt.Printf("[%s] ---- A: 1 回だけ（PlayerInput）\n", name)
		click(fx+2, fy, fz, protocol.TriggerTypePlayerInput)
		stay(2)
		fmt.Printf("[%s] ---- B: 押し続け（PlayerInput のあと SimulationTick を 5 回）\n", name)
		click(fx+2, fy, fz, protocol.TriggerTypePlayerInput)
		for i := 0; i < 5; i++ {
			stay(0.2)
			click(fx+2, fy, fz, protocol.TriggerTypeSimulationTick)
		}
		stay(2)
		fmt.Printf("[%s] ---- C: 押し続けたまま隣のブロックへ\n", name)
		click(fx+2, fy, fz, protocol.TriggerTypePlayerInput)
		stay(0.2)
		click(fx+2, fy, fz+1, protocol.TriggerTypeSimulationTick)
		stay(0.2)
		click(fx+2, fy, fz+1, protocol.TriggerTypeSimulationTick)
		stay(2)
		fmt.Printf("[%s] ---- D: PlayerInput を 2 回続けて\n", name)
		click(fx+2, fy, fz, protocol.TriggerTypePlayerInput)
		stay(0.2)
		click(fx+2, fy, fz, protocol.TriggerTypePlayerInput)
		stay(2)
		g.done()
	}()
}
