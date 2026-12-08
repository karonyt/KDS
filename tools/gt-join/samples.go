package main

// samples: どのアドオンにも当てる「ふつうの遊び方」。Mojang の見本や Earth のパックを流して、
// スクリプトの例外・未実装の呼び出しを起こすための操作（確かめるのはサーバーのログの側）。
//   KARO_SAMPLE_ITEMS / KARO_SAMPLE_BLOCKS / KARO_SAMPLE_ENTITIES / KARO_SAMPLE_CMDS: カンマ区切り（独自のもの。無ければバニラだけ）

import (
	"fmt"
	"math"
	"os"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func sampleList(env string, n int) []string {
	var out []string
	for _, x := range strings.Split(os.Getenv(env), ",") {
		if x = strings.TrimSpace(x); x != "" && len(out) < n {
			out = append(out, x)
		}
	}
	return out
}

func samplesPlay(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	// フォームが出たら 0.5 秒で閉じる（人が閉じたのと同じ。開いたまま抜けると PlayerLeft になる）
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.ModalFormRequest); ok {
			id := p.FormID
			fmt.Printf("[%s] フォーム %d を閉じる\n", name, id)
			go func() {
				time.Sleep(500 * time.Millisecond)
				_ = conn.WritePacket(&packet.ModalFormResponse{FormID: id, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
			}()
		}
	})
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		g.sleep(0.4)
	}
	go func() {
		g.sleep(3)
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		g.stand(mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5})
		g.try("/gamemode creative @s")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-3, fy-1, fz-3, fx+3, fy-1, fz+3))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-3, fy, fz-3, fx+3, fy+3, fz+3))
		chat("hello")
		chat("!help")
		useAir := func() {
			g.mu.Lock()
			held := g.hot[0]
			g.mu.Unlock()
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0, HeldItem: held, Position: g.at, ClientPrediction: protocol.ClientPredictionSuccess,
			}})
			g.sleep(0.3)
		}
		breakAt := func(x, y, z int32) {
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionBreakBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: 1, Position: g.at,
			}})
			g.sleep(0.3)
		}
		// 物: 持って空へ使う・床に使う（置ける物は置かれる）
		items := append([]string{"minecraft:stick", "minecraft:apple"}, sampleList("KARO_SAMPLE_ITEMS", 12)...)
		for _, it := range items {
			g.try("/clear @s")
			g.try("/give @s " + it)
			g.hold(0)
			useAir()
			g.clickBlock(fx+1, fy-1, fz, 1, 0)
			g.sleep(0.3)
		}
		// ブロック: 置いて、触って、壊す
		for i, b := range append([]string{"minecraft:chest"}, sampleList("KARO_SAMPLE_BLOCKS", 12)...) {
			x := fx + 2
			z := fz - 3 + int32(i%7)
			g.try(fmt.Sprintf("/setblock %d %d %d %s", x, fy, z, b))
			g.try("/clear @s")
			g.clickBlock(x, fy, z, 1, 0)
			g.sleep(0.3)
			breakAt(x, fy, z)
		}
		// 実体: 呼んで、触って、叩く
		for _, e := range append([]string{"minecraft:pig"}, sampleList("KARO_SAMPLE_ENTITIES", 8)...) {
			g.try(fmt.Sprintf("/summon %s %d %d %d", e, fx-2, fy, fz))
			g.sleep(0.5)
			for _, r := range g.find(strings.TrimPrefix(e, "minecraft:")) {
				g.interact(r, 0)
				g.attack(r, mgl32.Vec3{0, 1, 0})
			}
		}
		for _, c := range sampleList("KARO_SAMPLE_CMDS", 20) {
			g.try("/" + c)
		}
		g.try("/scriptevent karo:sample hello")
		chat("!sample")
		// あとは時間まで歩き回る（tick の処理を回す）
		for i := 0; ; i++ {
			a := float64(i) / 10
			g.stand(mgl32.Vec3{float32(fx) + 0.5 + float32(math.Cos(a)), float32(fy), float32(fz) + 0.5 + float32(math.Sin(a))})
			time.Sleep(200 * time.Millisecond)
		}
	}()
}
