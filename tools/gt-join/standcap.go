package main

// "standcap" モード: 防具立てを殴る・撃つ・燃やす・爆破するときに、サーバーが送るパケットをそのまま全部書き出す。
// BDS（KARO_RAKNET=1）と karo-server の両方に入って、出力を見比べるための道具（tntcap.go と同じ書き出し）。
// 足元（KARO_STAND_BASE=x,y,z で変えられる）に石の床を作り、場合ごとに /summon armor_stand して次を行う:
//   素手 1 回 / 素手 すぐ 2 回 / 間 0.25・0.5・0.75・1・2 秒で 2 回 / 剣ですぐ 2 回 / クリエイティブ 1 回 /
//   着せて（頭・胴・手）サバイバル 2 回・クリエイティブ 1 回 / 弓・クロスボウ・トライデント / TNT / 火 / 溶岩 / /kill

import (
	"fmt"
	"math"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func standCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	base := gd.PlayerPosition
	bx, by, bz := int32(base.X()), int32(base.Y()-1.62), int32(base.Z())
	if base.X() < 0 {
		bx--
	}
	if base.Z() < 0 {
		bz--
	}
	if v := os.Getenv("KARO_STAND_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	capInstall(gd)
	// KARO_STAND_TYPE: 防具立ての代わりに出すもの（殴りが届くかを豚で確かめる）
	stype := "armor_stand"
	if v := os.Getenv("KARO_STAND_TYPE"); v != "" {
		stype = v
	}
	var mu sync.Mutex
	var last uint64 // 最後に出た防具立て
	slots := map[int]protocol.ItemInstance{}
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			if strings.HasSuffix(p.EntityType, stype) {
				last = p.EntityRuntimeID
			}
		case *packet.CorrectPlayerMovePrediction:
			if os.Getenv("KARO_STAND_PROBE") != "" {
				tcapLog("Correct %+v", *p)
			}
		case *packet.MovePlayer:
			if os.Getenv("KARO_STAND_PROBE") != "" {
				tcapLog("MovePlayer %+v", *p)
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					slots[i] = it
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				slots[int(p.Slot)] = p.NewItem
			}
		}
	})
	slotOf := func(n string) (int, protocol.ItemInstance) {
		mu.Lock()
		defer mu.Unlock()
		for i := 0; i < 9; i++ {
			if names[slots[i].Stack.NetworkID] == n && slots[i].Stack.Count > 0 {
				return i, slots[i]
			}
		}
		return 0, protocol.ItemInstance{}
	}
	standing := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	var imu sync.Mutex
	pitch := float32(0)
	if v := os.Getenv("KARO_STAND_PITCH"); v != "" {
		fmt.Sscanf(v, "%f", &pitch)
	}
	tick := uint64(5000)
	if v := os.Getenv("KARO_STAND_TICK0"); v != "" {
		fmt.Sscanf(v, "%d", &tick)
	}
	go func() {
		for {
			imu.Lock()
			tick++
			// BDS は向き（InteractPitch/Yaw・CameraOrientation）で当たりを確かめる。0 のままだと殴っても触っても無視される
			rad := float64(pitch) * math.Pi / 180
			in := protocol.NewInputFlags(packet.InputFlagCount)
			if os.Getenv("KARO_STAND_ACK") != "" {
				in.Set(packet.InputFlagClientAckServerData)
			}
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: standing, Pitch: pitch, Yaw: 0, HeadYaw: 0, Tick: tick, InputData: in,
				InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, InteractPitch: pitch, InteractYaw: 0,
				CameraOrientation: mgl32.Vec3{0, float32(-math.Sin(rad)), float32(math.Cos(rad))}})
			imu.Unlock()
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
		cmd("/kill @e[type=armor_stand]")
		cmd("/kill @e[type=item]")
		cmd("/kill @e[type=arrow]")
		cmd("/kill @e[type=thrown_trident]")
		cmd(fmt.Sprintf("/fill %s %s stone", at(-3, -1, -3), at(3, -1, 12)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -3), at(3, 4, 12)))
		time.Sleep(800 * time.Millisecond)
	}
	summon := func(dz int32) uint64 {
		mu.Lock()
		before := last
		mu.Unlock()
		// 向き 180 = プレイヤーの方（-z）を向く
		cmd(fmt.Sprintf("/summon %s %d.5 %d %d.5 180 0", stype, bx, by, bz+dz))
		for i := 0; i < 30; i++ {
			time.Sleep(100 * time.Millisecond)
			mu.Lock()
			l := last
			mu.Unlock()
			if l != before {
				return l
			}
		}
		tcapLog("防具立てが出ない")
		return 0
	}
	hold := func(item string) (int, protocol.ItemInstance) {
		s, it := slotOf(item)
		if item == "" {
			s, it = 8, protocol.ItemInstance{}
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: it, InventorySlot: byte(s), HotBarSlot: byte(s), WindowID: 0})
		time.Sleep(200 * time.Millisecond)
		return s, it
	}
	// KARO_STAND_CMD=1: 殴る代わりに /damage（entity_attack・殴った者 = 自分）。
	// BDS 1.26.66 は gophertunnel から送った InventoryTransaction（殴る・触る・弓）をみな突き返す（持ち物を送り直してくる）ため。
	cmdHit := os.Getenv("KARO_STAND_CMD") != ""
	hit := func(rid uint64, s int, it protocol.ItemInstance) {
		tcapLog("→ 殴る rid=%d", rid)
		if cmdHit {
			dmg := 1
			if it.Stack.NetworkID != 0 {
				dmg = 7
			}
			cmd(fmt.Sprintf("/damage @e[type=armor_stand,c=1] %d entity_attack entity @s", dmg))
			return
		}
		_ = conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: gd.EntityRuntimeID})
		if err := conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, HotBarSlot: int32(s), HeldItem: it,
			Position: standing, ClickedPosition: mgl32.Vec3{0, 1, 0},
		}}); err != nil {
			tcapLog("送れない: %v", err)
		}
	}
	useAir := func(s int, it protocol.ItemInstance) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: int32(s), HeldItem: it, Position: standing,
			ClientPrediction: protocol.ClientPredictionSuccess,
		}})
	}
	release := func(s int, it protocol.ItemInstance) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: int32(s), HeldItem: it, HeadPosition: standing}})
	}
	melee := func(title string, creative bool, item string, gaps ...int) {
		clear()
		if creative {
			cmd("/gamemode creative")
		} else {
			cmd("/gamemode survival")
		}
		rid := summon(2)
		time.Sleep(600 * time.Millisecond)
		s, it := hold(item)
		phase(title)
		if os.Getenv("KARO_STAND_PROBE") != "" {
			cmd(fmt.Sprintf("/testfor @a[x=%d,y=%d,z=%d,r=2]", bx, by, bz))
			cmd("/testfor @a[r=3000]")
			time.Sleep(300 * time.Millisecond)
		}
		hit(rid, s, it)
		for _, g := range gaps {
			time.Sleep(time.Duration(g) * time.Millisecond)
			hit(rid, s, it)
		}
		time.Sleep(3000 * time.Millisecond)
		quiet()
	}
	dress := func() {
		cmd("/replaceitem entity @e[type=armor_stand] slot.armor.head 0 diamond_helmet")
		cmd("/replaceitem entity @e[type=armor_stand] slot.armor.chest 0 iron_chestplate")
		cmd("/replaceitem entity @e[type=armor_stand] slot.weapon.mainhand 0 iron_sword")
		time.Sleep(500 * time.Millisecond)
	}
	go func() {
		tcap.start = time.Now()
		time.Sleep(1500 * time.Millisecond)
		cmd("/difficulty peaceful")
		cmd("/gamerule domobspawning false")
		cmd("/kill @e[type=!player]")
		cmd("/gamerule domobloot true")
		cmd("/gamerule mobgriefing true")
		cmd("/gamerule dofiretick false")
		cmd("/gamerule tntexplodes true")
		cmd("/gamemode survival")
		cmd("/clear @s")
		cmd("/effect @s resistance 600 255 true")
		cmd("/effect @s fire_resistance 600 0 true")
		cmd("/give @s iron_sword")
		cmd("/give @s bow")
		cmd("/give @s crossbow")
		cmd("/give @s trident")
		cmd("/give @s arrow 32")
		time.Sleep(1000 * time.Millisecond)
		only := os.Getenv("KARO_STAND_ONLY")
		want := func(k string) bool { return only == "" || strings.Contains(","+only+",", ","+k+",") }
		if want("m") {
			melee("H1: サバイバル 素手 1 回", false, "")
			melee("H2: サバイバル 素手 すぐ 2 回（0.1 秒）", false, "", 100)
			melee("H2-250: 間 0.25 秒で 2 回", false, "", 250)
			melee("H2-500: 間 0.5 秒で 2 回", false, "", 500)
			melee("H2-750: 間 0.75 秒で 2 回", false, "", 750)
			melee("H2-1000: 間 1 秒で 2 回", false, "", 1000)
			melee("H2-2000: 間 2 秒で 2 回", false, "", 2000)
			melee("H3: 0.1 秒ごとに 3 回", false, "", 100, 100)
			melee("SW: 鉄の剣で すぐ 2 回", false, "minecraft:iron_sword", 100)
			melee("C1: クリエイティブ 素手 1 回", true, "")
		}
		if only == "v" {
			// 殴りが BDS に通る送り方を探す
			cmd("/gamemode survival")
			for v := 0; v < 6; v++ {
				clear()
				rid := summon(2)
				time.Sleep(600 * time.Millisecond)
				s, it := 0, protocol.ItemInstance{}
				_, it = slotOf("minecraft:iron_sword")
				pos := standing
				hand := byte(0)
				click := mgl32.Vec3{0, 1, 0}
				if v%2 == 1 {
					// 当たった所を世界の座標で（実機はこう送るらしい）
					click = mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.08, float32(bz) + 2.25}
				}
				if v >= 3 {
					s, it = hold("")
				}
				_ = pos
				phase(fmt.Sprintf("V%d click=%v", v, click))
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
					TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, HotBarSlot: int32(s), HeldItem: it, Hand: hand,
					Position: pos, ClickedPosition: click,
				}})
				time.Sleep(1500 * time.Millisecond)
				quiet()
			}
		}
		if only == "i" {
			// 触るのが届くか（剣を持たせる）
			clear()
			rid := summon(2)
			time.Sleep(600 * time.Millisecond)
			s, it := hold("minecraft:iron_sword")
			phase("I: 剣を持って触る")
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, HotBarSlot: int32(s), HeldItem: it,
				Position: standing, ClickedPosition: mgl32.Vec3{0, 1, 0},
			}})
			time.Sleep(2000 * time.Millisecond)
			quiet()
		}
		if want("a") {
			clear()
			cmd("/gamemode survival")
			rid := summon(2)
			dress()
			s, it := hold("")
			phase("AR: 着せて（頭・胴・剣）サバイバル すぐ 2 回")
			hit(rid, s, it)
			time.Sleep(100 * time.Millisecond)
			hit(rid, s, it)
			time.Sleep(3000 * time.Millisecond)
			quiet()
			clear()
			cmd("/gamemode creative")
			rid = summon(2)
			dress()
			s, it = hold("")
			phase("AC: 着せて クリエイティブ 1 回")
			hit(rid, s, it)
			time.Sleep(3000 * time.Millisecond)
			quiet()
		}
		shoot := func(title, item string, charge int, xbow bool) {
			clear()
			cmd("/gamemode survival")
			rid := summon(7)
			_ = rid
			imu.Lock()
			pitch = 6
			imu.Unlock()
			time.Sleep(600 * time.Millisecond)
			s, it := hold(item)
			phase(title)
			for shot := 0; shot < 3; shot++ {
				tcapLog("→ %s %d 回目", item, shot+1)
				_, it = slotOf(item)
				useAir(s, it)
				time.Sleep(time.Duration(charge) * time.Millisecond)
				_, it = slotOf(item)
				release(s, it)
				if xbow {
					time.Sleep(300 * time.Millisecond)
					_, it = slotOf(item)
					tcapLog("→ クロスボウを撃つ")
					useAir(s, it)
				}
				time.Sleep(3500 * time.Millisecond)
			}
			quiet()
			imu.Lock()
			pitch = 0
			imu.Unlock()
		}
		if want("p") {
			// 撃った者のいない飛び道具: 真上から落とす・ディスペンサー
			for _, ty := range []string{"arrow", "thrown_trident", "snowball"} {
				clear()
				cmd("/gamemode creative")
				summon(7)
				phase("PF: 真上 3 ブロックから " + ty + " を落とす")
				cmd(fmt.Sprintf("/summon %s %d.5 %d %d.5", ty, bx, by+3, bz+7))
				time.Sleep(4000 * time.Millisecond)
				quiet()
			}
			clear()
			summon(7)
			cmd("/setblock " + at(0, 0, 2) + " dispenser 3")
			time.Sleep(300 * time.Millisecond)
			cmd("/replaceitem block " + at(0, 0, 2) + " slot.container 0 arrow 8")
			time.Sleep(500 * time.Millisecond)
			phase("PD: ディスペンサーの矢 3 回（2 秒おき）")
			for i := 0; i < 3; i++ {
				cmd("/setblock " + at(0, 1, 2) + " redstone_block")
				time.Sleep(1000 * time.Millisecond)
				cmd("/setblock " + at(0, 1, 2) + " air")
				time.Sleep(1500 * time.Millisecond)
			}
			time.Sleep(1500 * time.Millisecond)
			quiet()
			clear()
			summon(2)
			phase("DP: /damage 1 projectile entity @s を 2 回")
			cmd("/damage @e[type=armor_stand,c=1] 1 projectile entity @s")
			time.Sleep(200 * time.Millisecond)
			cmd("/damage @e[type=armor_stand,c=1] 1 projectile entity @s")
			time.Sleep(2000 * time.Millisecond)
			quiet()
		}
		if want("z") {
			clear()
			cmd("/gamemode survival")
			phase("SUM: /summon armor_stand（出たときの中身）")
			rid := summon(2)
			time.Sleep(1000 * time.Millisecond)
			quiet()
			s, it := hold("")
			phase("H4: 0.7 秒おきに 4 回（揺れの向き）")
			for i := 0; i < 4; i++ {
				hit(rid, s, it)
				time.Sleep(700 * time.Millisecond)
			}
			time.Sleep(1000 * time.Millisecond)
			quiet()
			clear()
			summon(2)
			dress()
			phase("DPS: サバイバルで /damage 1 projectile entity @s")
			cmd("/damage @e[type=armor_stand,c=1] 1 projectile entity @s")
			time.Sleep(2000 * time.Millisecond)
			quiet()
			clear()
			summon(2)
			phase("DF: /damage 1 fire・lava・fall・void")
			for _, c := range []string{"fire", "fire_tick", "lava", "fall", "void"} {
				cmd("/damage @e[type=armor_stand,c=1] 5 " + c)
				time.Sleep(600 * time.Millisecond)
			}
			time.Sleep(1500 * time.Millisecond)
			quiet()
		}
		if want("b") {
			shoot("BOW: 弓（いっぱいに引いて）6 ブロック先へ 3 回", "minecraft:bow", 1200, false)
		}
		if want("x") {
			shoot("XB: クロスボウ 6 ブロック先へ 3 回", "minecraft:crossbow", 1500, true)
		}
		if want("t") {
			shoot("TR: トライデント 6 ブロック先へ", "minecraft:trident", 900, false)
		}
		if want("e") {
			clear()
			cmd("/gamemode creative")
			summon(7)
			dress()
			phase("TNT: 2 ブロック横で /summon tnt")
			cmd(fmt.Sprintf("/summon tnt %d.5 %d %d.5", bx+2, by, bz+7))
			time.Sleep(6000 * time.Millisecond)
			quiet()
			clear()
			summon(7)
			phase("FIRE: 足元に火（/setblock fire）")
			cmd("/setblock " + at(0, 0, 7) + " fire")
			time.Sleep(10000 * time.Millisecond)
			quiet()
			cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -3), at(3, 4, 12)))
			clear()
			summon(7)
			phase("LAVA: 足元に溶岩")
			cmd("/setblock " + at(0, 0, 7) + " lava")
			time.Sleep(8000 * time.Millisecond)
			quiet()
			cmd(fmt.Sprintf("/fill %s %s air", at(-3, 0, -3), at(3, 4, 12)))
			clear()
			summon(2)
			dress()
			phase("KILL: /kill @e[type=armor_stand]")
			cmd("/kill @e[type=armor_stand]")
			time.Sleep(2000 * time.Millisecond)
			quiet()
			clear()
			summon(2)
			phase("DMG: /damage 1 を 3 回")
			cmd("/damage @e[type=armor_stand] 1")
			time.Sleep(700 * time.Millisecond)
			cmd("/damage @e[type=armor_stand] 1")
			time.Sleep(700 * time.Millisecond)
			cmd("/damage @e[type=armor_stand] 1")
			time.Sleep(2000 * time.Millisecond)
			quiet()
		}
		tcapLog("==== おわり ====")
	}()
}
