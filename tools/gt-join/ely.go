package main

// エリトラ・激流・効果の試験（KARO の survival.rs・mobs/effect_fx.rs）。
//   elytra : エリトラなしで飛ぼうとして断られる → 着て高い所から滑空（耐久が減る・落下の傷なし）→ 花火 → 壁にぶつかる（傷）→ 着地で止まる。
//   riptide: 激流 III のトライデント。乾いていると飛ばない → 雨で飛ぶ（音・速さ・回転の印）→ そばのブタに当たる。
//            クライアントからの START_SPIN_ATTACK でも回る。
//   fx     : 体力増強（最大が 28）→ 消すと 20 に戻る。ブタに機織り・滲み出しを付けて倒す（クモの巣・スライム）。虫食い（シルバーフィッシュ）。

import (
	"fmt"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func elyTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string, cmd func(string), hold func(byte), useAir func(byte, int32), itemID func(string) int32) {
	me := gd.EntityRuntimeID
	// 自分の飛ぶ・回る印、胸の耐久、体力の最大を出す
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.SetActorData:
			if p.EntityRuntimeID != me {
				return
			}
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				fmt.Printf("[%s] 自分の印 滑空=%v 回転=%v\n", name, f&(1<<32) != 0, f&(1<<56) != 0)
			}
		case *packet.InventoryContent:
			if p.WindowID == 120 && len(p.Content) > 1 {
				c := p.Content[1].Stack
				fmt.Printf("[%s] 胸 id=%d 傷=%v\n", name, c.NetworkID, c.NBTData["Damage"])
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.NewItem.Stack.NetworkID == itemID("minecraft:trident") {
				fmt.Printf("[%s] トライデントの傷=%v\n", name, p.NewItem.Stack.NBTData["Damage"])
			}
		case *packet.UpdateAttributes:
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" {
					fmt.Printf("[%s] 体力の最大 %v（今 %v）\n", name, a.Max, a.Value)
				}
			}
		case *packet.UpdateBlock:
			fmt.Printf("[%s] ブロック %v -> %d\n", name, p.Position, p.NewBlockRuntimeID)
		}
	})
	tick := uint64(5000)
	send := func(p mgl32.Vec3, yaw, pitch float32, flags ...int) {
		tick++
		in := protocol.NewInputFlags(packet.InputFlagCount)
		for _, f := range flags {
			in.Set(f)
		}
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Yaw: yaw, HeadYaw: yaw, Pitch: pitch, Tick: tick, InputData: in})
		time.Sleep(50 * time.Millisecond)
	}
	setup := func() {
		time.Sleep(1500 * time.Millisecond)
		cmd("/gamerule commandblocksenabled false")
		cmd("/gamemode survival")
		cmd("/clear")
		cmd("/effect @s clear")
		cmd("/weather clear")
		cmd("/effect @s instant_health 1 5")
		time.Sleep(300 * time.Millisecond)
	}
	switch mode {
	case "elytra":
		go func() {
			setup()
			// 1) エリトラなし: 断られる
			p := mgl32.Vec3{0.5, 120, 15016.5}
			cmd("/tp @s 0.5 118.38 15016.5")
			time.Sleep(300 * time.Millisecond)
			fmt.Printf("[%s] エリトラなしで滑空\n", name)
			send(p, 0, 0, packet.InputFlagStartGliding)
			send(p, 0, 0)
			time.Sleep(300 * time.Millisecond)
			// 2) 着て滑空: 前へ 1 ブロック/tick・下へ 0.3（速く落ちていないので落下の傷は数えない）
			// 着地する所（z 15060〜15080）に石の床 y=47（上面 48）と、その上の空気
			cmd("/fill -2 47 15060 3 47 15080 stone")
			cmd("/fill -2 48 15060 3 60 15080 air")
			cmd("/replaceitem entity @s slot.armor.chest 0 elytra")
			cmd("/replaceitem entity @s slot.hotbar 0 firework_rocket 3")
			time.Sleep(400 * time.Millisecond)
			hold(0)
			fmt.Printf("[%s] 滑空はじめ\n", name)
			send(p, 0, 0, packet.InputFlagStartGliding)
			for i := 0; i < 50; i++ {
				p[2] += 1.0
				p[1] -= 0.3
				send(p, 0, 0)
				if i == 10 {
					fmt.Printf("[%s] 花火\n", name)
					useAir(0, itemID("minecraft:firework_rocket"))
				}
			}
			// 3) 速く（1.5 ブロック/tick）飛んで壁にぶつかる: 1.5×10−3 = 12 の傷
			for i := 0; i < 3; i++ {
				p[2] += 1.5
				send(p, 0, 0)
			}
			fmt.Printf("[%s] 壁にぶつかる\n", name)
			send(p, 0, 0, packet.InputFlagHorizontalCollision)
			time.Sleep(500 * time.Millisecond)
			// 4) ゆっくり降りて着地（傷なし・滑空が止まる）。地面は y=48 の上（目 49.62）付近まで探す
			for i := 0; i < 400 && p[1] > 49.7; i++ {
				p[1] -= 0.45
				if p[1] < 49.62 {
					p[1] = 49.62
				}
				send(p, 0, 0)
			}
			for i := 0; i < 10; i++ {
				send(p, 0, 0)
			}
			fmt.Printf("[%s] 着地 %v\n", name, p)
			time.Sleep(300 * time.Millisecond)
			cmd("/testfor @s[hasitem={item=elytra,location=slot.armor.chest}]")
		}()
	case "riptide":
		go func() {
			setup()
			cmd("/replaceitem entity @s slot.hotbar 0 trident")
			time.Sleep(300 * time.Millisecond)
			hold(0)
			cmd("/enchant @s riptide 3")
			p := mgl32.Vec3{-1.5, 52.62, 15016.5}
			cmd("/tp @s -1.5 51 15016.5")
			time.Sleep(400 * time.Millisecond)
			throw := func() {
				for i := 0; i < 3; i++ {
					send(p, 0, -30)
				}
				useAir(0, itemID("minecraft:trident"))
				for i := 0; i < 15; i++ {
					send(p, 0, -30)
				}
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0}})
				for i := 0; i < 10; i++ {
					send(p, 0, -30)
				}
			}
			fmt.Printf("[%s] 乾いたまま放す（飛ばない）\n", name)
			throw()
			time.Sleep(500 * time.Millisecond)
			cmd("/weather rain")
			cmd("/summon pig -1.5 51 15017.3")
			time.Sleep(800 * time.Millisecond)
			fmt.Printf("[%s] 雨の中で放す\n", name)
			throw()
			time.Sleep(1500 * time.Millisecond)
			fmt.Printf("[%s] クライアントが回り始めた合図\n", name)
			send(p, 0, -30, packet.InputFlagStartSpinAttack)
			for i := 0; i < 25; i++ {
				send(p, 0, -30)
			}
			cmd("/weather clear")
			cmd("/kill @e[type=pig]")
		}()
	case "fx":
		go func() {
			setup()
			fmt.Printf("[%s] 体力増強 II\n", name)
			cmd("/effect @s health_boost 30 1")
			time.Sleep(400 * time.Millisecond)
			cmd("/effect @s instant_health 1 1")
			time.Sleep(600 * time.Millisecond)
			fmt.Printf("[%s] 効果を消す\n", name)
			cmd("/effect @s clear")
			time.Sleep(600 * time.Millisecond)
			cmd("/effect @s breath_of_the_nautilus 5")
			cmd("/effect @s wind_charged 5")
			time.Sleep(300 * time.Millisecond)
			fmt.Printf("[%s] ブタに機織り・滲み出し・風の力を付けて倒す\n", name)
			cmd("/fill 2 49 15019 4 50 15021 air")
			cmd("/summon pig 3 49 15020")
			time.Sleep(500 * time.Millisecond)
			cmd("/effect @e[type=pig] weaving 30")
			cmd("/effect @e[type=pig] oozing 30")
			cmd("/effect @e[type=pig] wind_charged 30")
			time.Sleep(300 * time.Millisecond)
			cmd("/kill @e[type=pig]")
			time.Sleep(1500 * time.Millisecond)
			cmd("/testfor @e[type=slime]")
			cmd("/kill @e[type=slime]")
			fmt.Printf("[%s] 虫食い: 30 回痛がる\n", name)
			cmd("/effect @s infested 60")
			cmd("/effect @s regeneration 60 4")
			for i := 0; i < 30; i++ {
				cmd("/damage @s 1")
				time.Sleep(550 * time.Millisecond)
			}
			cmd("/testfor @e[type=silverfish]")
			cmd("/kill @e[type=silverfish]")
		}()
	}
}
