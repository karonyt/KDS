package main

// "projcap" モード: 投げ物（雪玉・卵・パール・スプラッシュ/残留ポーション・経験値の瓶・ウィンドチャージ）を
// ディスペンサーから撃たせて（赤石ブロック）、サーバーが送るパケットをそのまま全部書き出す。
// BDS（KARO_RAKNET=1）と karo-server の両方に入って、出力を見比べるための道具。
// 東向き（+x）は 6 先の石の壁に当てる。西向き（-x）は立っている自分に当てる（ノックバックを見る）。
// 最後に、手に持って何もない所へ使う（ClickAir）も試す（BDS は突き返すことがある）。
// KARO_PROJ_ONLY=snowball,wind_charge のように、撃つ物を絞れる。

import (
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func projCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	base := gd.PlayerPosition
	bx, by, bz := int32(base.X())+6, int32(base.Y()-1.62), int32(base.Z())
	if v := os.Getenv("KARO_TNT_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	capInstall(gd)
	// 自分への動き（ノックバック）も見る
	hooks = append(hooks, func(pk packet.Packet) {
		tcap.mu.Lock()
		on := tcap.on
		tcap.mu.Unlock()
		if !on {
			return
		}
		switch p := pk.(type) {
		case *packet.MovePlayer:
			tcapLog("MovePlayer(自分) %+v", *p)
		case *packet.CorrectPlayerMovePrediction:
			tcapLog("CorrectPlayerMovePrediction %+v", *p)
		case *packet.UpdateAttributes:
			tcapLog("UpdateAttributes rid=%d %+v", p.EntityRuntimeID, p.Attributes)
		}
	})
	only := map[string]bool{}
	if v := os.Getenv("KARO_PROJ_ONLY"); v != "" {
		for _, s := range strings.Split(v, ",") {
			only[s] = true
		}
	}
	want := func(n string) bool { return len(only) == 0 || only[n] }
	go func() {
		tcap.start = time.Now()
		tick := uint64(5000)
		standing := mgl32.Vec3{float32(bx) - 5.5, float32(by) + 1.62, float32(bz) + 0.5}
		go func() {
			for {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: standing, Tick: tick, Pitch: 0, Yaw: -90, HeadYaw: -90, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
		at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
		phase := func(name string) {
			tcap.mu.Lock()
			tcap.on = true
			tcap.mu.Unlock()
			tcapLog("==== %s ====", name)
		}
		quiet := func() {
			tcap.mu.Lock()
			tcap.on = false
			tcap.mu.Unlock()
		}
		clear := func() {
			cmd(fmt.Sprintf("/fill %s %s stone", at(-8, -1, -8), at(12, -1, 8)))
			cmd(fmt.Sprintf("/fill %s %s air", at(-8, 0, -8), at(12, 6, 8)))
			cmd("/kill @e[type=!player]")
			time.Sleep(600 * time.Millisecond)
		}
		time.Sleep(1500 * time.Millisecond)
		cmd("/gamemode creative")
		cmd("/gamerule domobspawning false")
		cmd("/gamerule dodaylightcycle false")
		cmd(fmt.Sprintf("/tp @s %.1f %.1f %.1f -90 0", standing[0], standing[1]-1.62, standing[2]))
		items := []struct{ name, give string }{
			{"snowball", "snowball 4"},
			{"egg", "egg 4"},
			{"ender_pearl", "ender_pearl 4"},
			{"splash_potion", "splash_potion 1 " + potionMeta()},
			{"lingering_potion", "lingering_potion 1 21"},
			{"experience_bottle", "experience_bottle 4"},
			{"wind_charge", "wind_charge 4"},
			{"arrow", "arrow 4"},
		}
		shoot := func(label, give string, facing int, wall bool) {
			clear()
			if wall {
				cmd(fmt.Sprintf("/fill %s %s stone", at(6, 0, -2), at(6, 4, 2)))
			}
			cmd(fmt.Sprintf("/setblock %s dispenser [\"facing_direction\"=%d]", at(0, 1, 0), facing))
			time.Sleep(300 * time.Millisecond)
			cmd("/replaceitem block " + at(0, 1, 0) + " slot.container 0 " + give)
			time.Sleep(600 * time.Millisecond)
			phase(label)
			cmd("/setblock " + at(0, 1, 1) + " redstone_block")
			time.Sleep(4000 * time.Millisecond)
			quiet()
		}
		for _, it := range items {
			if !want(it.name) {
				continue
			}
			shoot("D東 "+it.name+" ディスペンサー→壁 "+at(0, 1, 0), it.give, 5, true)
		}
		for _, it := range items {
			if !want(it.name) || (it.name != "snowball" && it.name != "wind_charge" && it.name != "egg") {
				continue
			}
			cmd("/gamemode survival")
			shoot("D西 "+it.name+" ディスペンサー→自分（サバイバル）", it.give, 4, false)
			cmd("/gamemode creative")
		}
		// /summon で 3 上に出して落とす（パールなど、ディスペンサーが撃たない物の着地を見る）
		for _, e := range []struct{ want, ent string }{{"ender_pearl", "ender_pearl"}, {"snowball", "snowball"}, {"experience_bottle", "xp_bottle"}} {
			if !want(e.want) {
				continue
			}
			clear()
			time.Sleep(300 * time.Millisecond)
			phase("S " + e.ent + " /summon で落とす")
			cmd("/summon " + e.ent + " " + at(2, 3, 0))
			time.Sleep(3000 * time.Millisecond)
			quiet()
		}
		// 足元のディスペンサーから上へ（ウィンドチャージで自分を飛ばすのと同じ形）
		if want("wind_charge") {
			for _, gm := range []string{"survival", "creative"} {
				clear()
				cmd(fmt.Sprintf("/setblock %s dispenser [\"facing_direction\"=1]", at(-6, -1, 0)))
				time.Sleep(300 * time.Millisecond)
				cmd("/replaceitem block " + at(-6, -1, 0) + " slot.container 0 wind_charge 2")
				cmd("/gamemode " + gm)
				time.Sleep(600 * time.Millisecond)
				phase("D上 wind_charge 足元から上へ " + gm)
				cmd("/setblock " + at(-6, -1, 1) + " redstone_block")
				time.Sleep(4000 * time.Millisecond)
				quiet()
			}
			cmd("/gamemode creative")
		}
		// 手に持って使う（InventoryTransaction の ClickAir）。BDS は突き返す。KARO_PROJ_LEGACY=1 のときだけ
		for _, it := range items {
			if !want(it.name) || os.Getenv("KARO_PROJ_LEGACY") == "" {
				continue
			}
			clear()
			cmd(fmt.Sprintf("/fill %s %s stone", at(6, 0, -2), at(6, 4, 2)))
			cmd("/clear @s")
			cmd("/give @s " + it.give)
			time.Sleep(800 * time.Millisecond)
			tcap.mu.Lock()
			held := tcap.slot0
			tcap.mu.Unlock()
			_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
			time.Sleep(200 * time.Millisecond)
			phase("U " + it.name + " 手で使う（ClickAir）")
			tcapLog("held=%+v", held.Stack.ItemType)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0,
				HeldItem: held, Position: standing, ClientPrediction: protocol.ClientPredictionSuccess,
			}})
			time.Sleep(3500 * time.Millisecond)
			quiet()
		}
		// 今の実機と同じく PlayerAuthInput の PerformItemInteraction で使う（pitch 90 = 足元へ）
		useAuth := func(held protocol.ItemInstance, pitch float32) {
			tick += 3
			pk := &packet.PlayerAuthInput{Position: standing, Tick: tick, Pitch: pitch, Yaw: -90, HeadYaw: -90, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0,
				HeldItem: held, Position: standing, ClientPrediction: protocol.ClientPredictionSuccess,
			})
			_ = conn.WritePacket(pk)
		}
		for _, it := range items {
			if !want(it.name) {
				continue
			}
			pitches := []float32{0}
			if it.name == "wind_charge" || it.name == "ender_pearl" {
				pitches = append(pitches, 90)
			}
			for _, pitch := range pitches {
				clear()
				cmd(fmt.Sprintf("/fill %s %s stone", at(6, 0, -2), at(6, 4, 2)))
				cmd("/clear @s")
				cmd("/give @s " + it.give)
				// 持ち物が届くまで待つ（重いサーバーでは /give が遅れる）
				var held protocol.ItemInstance
				for i := 0; i < 100; i++ {
					time.Sleep(100 * time.Millisecond)
					tcap.mu.Lock()
					held = tcap.slot0
					tcap.mu.Unlock()
					if held.Stack.NetworkID != 0 && i >= 7 {
						break
					}
				}
				_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
				time.Sleep(200 * time.Millisecond)
				phase(fmt.Sprintf("A %s 手で使う（PlayerAuthInput）pitch=%v", it.name, pitch))
				useAuth(held, pitch)
				time.Sleep(3500 * time.Millisecond)
				quiet()
			}
		}
		tcapLog("==== おわり ====")
	}()
}

// KARO_PROJ_POTION: 撃つスプラッシュポーションの種類（既定 21 = 瞬時回復）
func potionMeta() string {
	if v := os.Getenv("KARO_PROJ_POTION"); v != "" {
		return v
	}
	return "21"
}
