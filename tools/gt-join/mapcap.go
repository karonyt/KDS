package main

// "mapcap" モード: 位置の印つきの地図を持ったときに、サーバーが送る ClientBoundMapItemData（67）を
// 画素以外すべて書き出す（BDS と karo-server の形を一字一句比べるため）。
// KARO_MAPCAP_GIVE（既定 "filled_map 1 2"）を /give して持ち、map_uuid が付いたら MapInfoRequest を送り、
// 立ったまま・歩いて・向きを変えて、印の変わり方を見る。もう 1 人（別の gt-join）を近くに立たせると、人の印も見える。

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

func mapCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	start := time.Now()
	logf := func(format string, a ...any) {
		fmt.Printf("[map %6d] "+format+"\n", append([]any{time.Since(start).Milliseconds()}, a...)...)
	}
	var mu sync.Mutex
	var slot0 protocol.ItemInstance
	var origin protocol.BlockPos
	var haveOrigin bool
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
				logf("InventorySlot 0: id=%d meta=%d nbt=%v", p.NewItem.Stack.NetworkID, p.NewItem.Stack.MetadataValue, p.NewItem.Stack.NBTData)
			}
		case *packet.ClientBoundMapItemData:
			mu.Lock()
			if !haveOrigin {
				origin, haveOrigin = p.Origin, true
			}
			mu.Unlock()
			var b strings.Builder
			fmt.Fprintf(&b, "MapItemData id=%d dim=%d locked=%v origin=%v", p.MapID, p.Dimension, p.LockedMap, p.Origin)
			opt := func(name string, set bool, v any) {
				if set {
					fmt.Fprintf(&b, " %s=%v", name, v)
				} else {
					fmt.Fprintf(&b, " %s=-", name)
				}
			}
			v1, ok1 := p.MapsIncludedIn.Value()
			opt("included", ok1, v1)
			v2, ok2 := p.Scale.Value()
			opt("scale", ok2, v2)
			v3, ok3 := p.TrackedObjects.Value()
			opt("tracked", ok3, fmt.Sprintf("%+v", v3))
			v4, ok4 := p.Decorations.Value()
			opt("decos", ok4, fmt.Sprintf("%+v", v4))
			w, okw := p.Width.Value()
			opt("w", okw, w)
			h, okh := p.Height.Value()
			opt("h", okh, h)
			x, okx := p.XOffset.Value()
			opt("x", okx, x)
			y, oky := p.YOffset.Value()
			opt("y", oky, y)
			px, okp := p.Pixels.Value()
			opt("pixels", okp, len(px))
			logf("%s", b.String())
		}
	})
	go func() {
		base := gd.PlayerPosition
		stand := mgl32.Vec3{base.X(), base.Y(), base.Z()}
		if v := os.Getenv("KARO_MAPCAP_AT"); v != "" {
			fmt.Sscanf(v, "%f,%f,%f", &stand[0], &stand[1], &stand[2])
		}
		tick := uint64(7000)
		yaw := float32(0)
		var smu sync.Mutex
		go func() {
			for {
				smu.Lock()
				p, yw := stand, yaw
				smu.Unlock()
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, Yaw: yw, HeadYaw: yw, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
		time.Sleep(1500 * time.Millisecond)
		cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", stand[0], stand[1]-1.62, stand[2]))
		cmd("/gamemode survival")
		cmd("/clear @s")
		give := os.Getenv("KARO_MAPCAP_GIVE")
		if give == "" {
			give = "filled_map 1 2"
		}
		time.Sleep(500 * time.Millisecond)
		logf("==== give %s ====", give)
		cmd("/give @s " + give)
		var held protocol.ItemInstance
		for i := 0; i < 50; i++ {
			time.Sleep(100 * time.Millisecond)
			mu.Lock()
			held = slot0
			mu.Unlock()
			if held.Stack.NetworkID != 0 {
				break
			}
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		logf("==== 持つ（自分 uid=%d rid=%d）====", gd.EntityUniqueID, gd.EntityRuntimeID)
		// 空の地図を渡したときは手で使う（karo は /give filled_map では地図を作らない。BDS は作る）
		if strings.HasPrefix(give, "empty_map") {
			time.Sleep(300 * time.Millisecond)
			smu.Lock()
			p := stand
			smu.Unlock()
			tick += 3
			pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0,
				HeldItem: held, Position: p, ClientPrediction: protocol.ClientPredictionSuccess,
			})
			_ = conn.WritePacket(pk)
			logf("==== 空の地図を使う ====")
		}
		var id int64
		for i := 0; i < 60 && id == 0; i++ {
			time.Sleep(100 * time.Millisecond)
			mu.Lock()
			if v, ok := slot0.Stack.NBTData["map_uuid"].(int64); ok {
				id = v
			}
			mu.Unlock()
		}
		logf("==== map_uuid=%d → MapInfoRequest ====", id)
		if id != 0 {
			_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id})
		}
		time.Sleep(3 * time.Second)
		// BDS は gt-join の入力で向き・位置を変えないので /tp で変える
		for _, y := range []float32{90, 180, -90, 45} {
			logf("==== 向き %v ====", y)
			cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f %v 0", stand[0], stand[1]-1.62, stand[2], y))
			time.Sleep(1500 * time.Millisecond)
		}
		for _, d := range [][2]float32{{63.4, 0.5}, {63.5, 0.5}, {-63.5, 0.5}, {305, 0.5}, {309.5, 0.5}, {310.5, 0.5}, {315, 0.5}, {318, 0.5}, {-305, 0.5}, {-310.5, 0.5}, {2.5, 300}, {2.5, 0.5}} {
			// 地図の中心からの相対（BDS の試しは中心 0,0）
			mu.Lock()
			o := origin
			mu.Unlock()
			smu.Lock()
			stand[0] = float32(o.X()) + d[0]
			stand[2] = float32(o.Z()) + d[1]
			p := stand
			smu.Unlock()
			logf("==== 位置 %.2f %.2f ====", p[0], p[2])
			cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f 30 0", p[0], p[1]-1.62, p[2]))
			time.Sleep(1500 * time.Millisecond)
		}
		logf("==== おわり ====")
	}()
}
