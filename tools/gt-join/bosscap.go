package main

// "bosscap" モード: ウィザー（呼び出し・出てくる間・頭蓋骨・鎧・死ぬ）とガーディアン/エルダーガーディアン（レーザー・呪い）で
// サーバーが送るパケットをそのまま全部書き出す（12/7）。BDS（KARO_RAKNET=1）と karo-server の両方に入って見比べる道具。
//   KARO_BOSS_ONLY=wither,guardian,elder で場面を絞れる。KARO_BOSS_ELDER_SECS（既定 70）でエルダーを待つ秒。
// 出現地点の x+6 に石の床を作って行う。地形のパケットは省く（tntcap.go の capInstall）。

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var witherSeen bool

func bossCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	base := gd.PlayerPosition
	bx, by, bz := int32(base.X())+6, int32(base.Y()-1.62), int32(base.Z())
	if v := os.Getenv("KARO_TNT_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	capInstall(gd)
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.AddActor); ok && p.EntityType == "minecraft:wither" {
			tcap.mu.Lock()
			witherSeen = true
			tcap.mu.Unlock()
		}
	})
	only := map[string]bool{}
	if v := os.Getenv("KARO_BOSS_ONLY"); v != "" {
		for _, s := range strings.Split(v, ",") {
			only[s] = true
		}
	}
	want := func(n string) bool { return len(only) == 0 || only[n] }
	elderSecs := 70
	if v, err := strconv.Atoi(os.Getenv("KARO_BOSS_ELDER_SECS")); err == nil {
		elderSecs = v
	}
	tcap.start = time.Now()
	tick := uint64(5000)
	standing := mgl32.Vec3{float32(bx) - 5.5, float32(by) + 1.62, float32(bz) + 0.5}
	stop := make(chan struct{})
	go func() {
		for {
			select {
			case <-stop:
				return
			default:
			}
			tcap.mu.Lock()
			p := standing
			tcap.mu.Unlock()
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, Pitch: 0, Yaw: -90, HeadYaw: -90, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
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
	setStand := func(p mgl32.Vec3) {
		tcap.mu.Lock()
		standing = p
		tcap.mu.Unlock()
		cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f -90 0", p[0], p[1]-1.62, p[2]))
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamemode creative")
	cmd("/difficulty normal")
	cmd("/gamerule domobspawning false")
	cmd("/gamerule dodaylightcycle false")
	cmd("/time set noon")
	cmd(fmt.Sprintf("/fill %s %s stone", at(-12, -1, -12), at(20, -1, 12)))
	cmd(fmt.Sprintf("/fill %s %s air", at(-12, 0, -12), at(20, 12, 12)))
	cmd("/kill @e[type=!player]")
	setStand(standing)
	time.Sleep(1500 * time.Millisecond)

	if want("wither") {
		// 下の両隅が空気でないと出ないか（石を置いて手で頭を置く）
		if os.Getenv("KARO_BOSS_CORNER") != "" {
			cmd(fmt.Sprintf("/setblock %s soul_sand", at(0, 0, 0)))
			cmd(fmt.Sprintf("/fill %s %s soul_sand", at(0, 1, -1), at(0, 1, 1)))
			cmd(fmt.Sprintf("/setblock %s stone", at(0, 0, -1)))
			cmd(fmt.Sprintf("/setblock %s stone", at(0, 0, 1)))
		}
		// T 字（南北に腕）: 足 (0,0,0)・胴 (0,1,-1..1)・頭 (0,2,-1..1)
		cmd(fmt.Sprintf("/setblock %s soul_sand", at(0, 0, 0)))
		cmd(fmt.Sprintf("/fill %s %s soul_sand", at(0, 1, -1), at(0, 1, 1)))
		time.Sleep(300 * time.Millisecond)
		cmd(fmt.Sprintf("/setblock %s wither_skeleton_skull", at(0, 2, -1)))
		cmd(fmt.Sprintf("/setblock %s wither_skeleton_skull", at(0, 2, 1)))
		time.Sleep(500 * time.Millisecond)
		phase("W1 最後の頭を /setblock で置く")
		cmd(fmt.Sprintf("/setblock %s wither_skeleton_skull", at(0, 2, 0)))
		time.Sleep(2500 * time.Millisecond)
		// 出なかったら手で置く（PlayerAuthInput の PerformItemInteraction）
		cmd(fmt.Sprintf("/setblock %s air", at(0, 2, 0)))
		cmd("/clear @s")
		cmd("/give @s wither_skeleton_skull 1")
		time.Sleep(800 * time.Millisecond)
		tcap.mu.Lock()
		held := tcap.slot0
		tcap.mu.Unlock()
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		time.Sleep(200 * time.Millisecond)
		phase("W2 最後の頭を手で置く（胴の上の面をクリック）")
		tick += 3
		pk := &packet.PlayerAuthInput{Position: standing, Tick: tick, Pitch: 20, Yaw: -90, HeadYaw: -90, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		pk.InputData.Set(packet.InputFlagPerformItemInteraction)
		pk.ItemInteractionData = protocol.Option(protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0, BlockFace: 1,
			BlockPosition: protocol.BlockPos{bx, by + 1, bz}, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5},
			HeldItem: held, Position: standing, ClientPrediction: protocol.ClientPredictionSuccess,
		})
		_ = conn.WritePacket(pk)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0, BlockFace: 1,
			BlockPosition: protocol.BlockPos{bx, by + 1, bz}, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5},
			HeldItem: held, Position: standing, ClientPrediction: protocol.ClientPredictionSuccess,
		}})
		time.Sleep(3 * time.Second)
		tcap.mu.Lock()
		seen := witherSeen
		tcap.mu.Unlock()
		if !seen {
			phase("W2b 形で出なかったので /summon")
			cmd(fmt.Sprintf("/summon wither %s", at(0, 0, 0)))
		}
		time.Sleep(12 * time.Second)
		phase("W3 サバイバルで狙われる（耐性 V）")
		cmd("/effect @s resistance 120 4 true")
		cmd("/effect @s regeneration 120 4 true")
		cmd("/gamemode survival")
		time.Sleep(15 * time.Second)
		phase("W4 半分以下へ（/damage 320）")
		cmd("/damage @e[type=wither] 320")
		time.Sleep(10 * time.Second)
		phase("W5 /kill")
		cmd("/gamemode creative")
		cmd("/kill @e[type=wither]")
		time.Sleep(12 * time.Second)
		quiet()
		cmd("/kill @e[type=!player]")
		cmd(fmt.Sprintf("/fill %s %s air", at(-12, 0, -12), at(20, 12, 12)))
		time.Sleep(1000 * time.Millisecond)
	}
	if want("guardian") || want("elder") {
		// 水の箱（床の上 0〜6）。自分は水の中
		cmd(fmt.Sprintf("/fill %s %s glass", at(-12, -1, -8), at(14, 8, 8)))
		cmd(fmt.Sprintf("/fill %s %s water", at(-11, 0, -7), at(13, 7, 7)))
		time.Sleep(800 * time.Millisecond)
		setStand(mgl32.Vec3{float32(bx) - 5.5, float32(by) + 2 + 1.62, float32(bz) + 0.5})
		cmd("/effect @s water_breathing 300 0 true")
		cmd("/effect @s resistance 300 4 true")
		cmd("/gamemode survival")
		time.Sleep(500 * time.Millisecond)
	}
	if want("guardian") {
		phase("G1 ガーディアン 8 先（レーザー）")
		cmd(fmt.Sprintf("/summon guardian %s", at(3, 2, 0)))
		time.Sleep(14 * time.Second)
		phase("G2 間に石の壁（見えなくなる）")
		cmd(fmt.Sprintf("/fill %s %s stone", at(-1, 0, -3), at(-1, 7, 3)))
		time.Sleep(6 * time.Second)
		phase("G3 壁を消して近くへ")
		cmd(fmt.Sprintf("/fill %s %s water", at(-1, 0, -3), at(-1, 7, 3)))
		cmd("/tp @e[type=guardian] " + at(-4, 2, 0))
		time.Sleep(3 * time.Second)
		quiet()
		cmd("/kill @e[type=guardian]")
		time.Sleep(500 * time.Millisecond)
		phase("G4 陸のガーディアン（はねる）")
		cmd(fmt.Sprintf("/summon guardian %s", at(0, 9, 10)))
		time.Sleep(6 * time.Second)
		quiet()
		cmd("/kill @e[type=guardian]")
		time.Sleep(500 * time.Millisecond)
	}
	if want("elder") {
		phase(fmt.Sprintf("E1 エルダーガーディアン（%d 秒。呪い）", elderSecs))
		cmd(fmt.Sprintf("/summon elder_guardian %s", at(4, 2, 0)))
		time.Sleep(time.Duration(elderSecs) * time.Second)
		phase("E2 /kill")
		cmd("/gamemode creative")
		cmd("/kill @e[type=elder_guardian]")
		time.Sleep(3 * time.Second)
		quiet()
	}
	close(stop)
	tcapLog("==== 終わり ====")
}
