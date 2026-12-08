package main

// petcap: モブの見た目に関わるパケットを記録する（BDS と karo-server で同じコマンドを流して比べる。12/7 mobs3）。
//   PETCAP_CMDS="summon wolf ~2 ~ ~|#sleep 3|event entity @e[type=wolf] minecraft:on_tame|..." KARO_RAKNET=1 gt-join <BDS> Cap 60 petcap
// 記録は PETCAP_OUT（既定 petcap.log）。1 行 1 パケット: <ms> <型> <rid> <種類> <中身>。metadata は全部のキーを出す。

import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func petMeta(m protocol.EntityMetadata) string {
	keys := []int{}
	for k := range m {
		keys = append(keys, int(k))
	}
	sort.Ints(keys)
	var b strings.Builder
	for _, k := range keys {
		v := m[uint32(k)]
		switch x := v.(type) {
		case int64:
			fmt.Fprintf(&b, " %d=%#x", k, x)
		default:
			if k == 108 || k == 109 {
				fmt.Fprintf(&b, " %d=%v(%T)", k, x, x)
			} else {
				fmt.Fprintf(&b, " %d=%v", k, x)
			}
		}
	}
	return b.String()
}

func propString(p protocol.EntityProperties) string {
	var b strings.Builder
	for _, x := range p.IntegerProperties {
		fmt.Fprintf(&b, " i%d=%d", x.Index, x.Value)
	}
	for _, x := range p.FloatProperties {
		fmt.Fprintf(&b, " f%d=%.3f", x.Index, x.Value)
	}
	return b.String()
}

func petcapTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	outPath := os.Getenv("PETCAP_OUT")
	if outPath == "" {
		outPath = "petcap.log"
	}
	f, err := os.Create(outPath)
	if err != nil {
		fmt.Println("NG 記録:", err)
		return
	}
	var mu sync.Mutex
	t0 := time.Now()
	me := gd.EntityRuntimeID
	kind := map[uint64]string{}
	myPos := gd.PlayerPosition
	var held protocol.ItemInstance
	lastFlags := map[uint64]string{}
	lastPos := map[uint64]time.Time{}
	curPos := map[uint64][3]float32{}
	logf := func(format string, a ...any) {
		fmt.Fprintf(f, "%d ", time.Since(t0).Milliseconds())
		fmt.Fprintf(f, format, a...)
		fmt.Fprintln(f)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.MoveActorAbsolute:
			curPos[p.EntityRuntimeID] = [3]float32{p.Position[0], p.Position[1], p.Position[2]}
			if os.Getenv("PETCAP_POS") != "" && time.Since(lastPos[p.EntityRuntimeID]) >= 500*time.Millisecond {
				lastPos[p.EntityRuntimeID] = time.Now()
				logf("Pos %d %s %.2f,%.2f,%.2f", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Position[0], p.Position[1], p.Position[2])
			}
		case *packet.MoveActorDelta:
			c := curPos[p.EntityRuntimeID]
			for i, o := range []protocol.Optional[float32]{p.PositionX, p.PositionY, p.PositionZ} {
				if v, ok := o.Value(); ok {
					c[i] = v
				}
			}
			curPos[p.EntityRuntimeID] = c
			if os.Getenv("PETCAP_POS") != "" && time.Since(lastPos[p.EntityRuntimeID]) >= 500*time.Millisecond {
				lastPos[p.EntityRuntimeID] = time.Now()
				logf("Pos %d %s %.2f,%.2f,%.2f", p.EntityRuntimeID, kind[p.EntityRuntimeID], c[0], c[1], c[2])
			}
		case *packet.AddActor:
			kind[p.EntityRuntimeID] = p.EntityType
			curPos[p.EntityRuntimeID] = [3]float32{p.Position[0], p.Position[1], p.Position[2]}
			attrs := ""
			for _, a := range p.Attributes {
				attrs += fmt.Sprintf(" %s=%.1f/%.1f", a.Name, a.Value, a.Max)
			}
			links := ""
			for _, l := range p.EntityLinks {
				links += fmt.Sprintf(" link(%d<-%d t%d)", l.RiddenEntityUniqueID, l.RiderEntityUniqueID, l.Type)
			}
			logf("AddActor %d %s pos=%.2f,%.2f,%.2f attrs:%s meta:%s props:%s%s", p.EntityRuntimeID, p.EntityType, p.Position[0], p.Position[1], p.Position[2], attrs, petMeta(p.EntityMetadata), propString(p.EntityProperties), links)
		case *packet.RemoveActor:
			logf("RemoveActor %d %s", p.EntityUniqueID, kind[uint64(p.EntityUniqueID)])
		case *packet.SetActorData:
			s := petMeta(p.EntityMetadata) + " props:" + propString(p.EntityProperties)
			if lastFlags[p.EntityRuntimeID] == s {
				return
			}
			lastFlags[p.EntityRuntimeID] = s
			if p.EntityRuntimeID == me {
				// 自分の火（flags の bit 0）だけ記録する
				if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
					logf("MeFlags onfire=%v", f&1 != 0)
				}
				return
			}
			logf("Data %d %s%s", p.EntityRuntimeID, kind[p.EntityRuntimeID], s)
		case *packet.SetActorLink:
			logf("Link ridden=%d rider=%d type=%d imm=%v ri=%v vel=%.2f", p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID, p.EntityLink.Type, p.EntityLink.Immediate, p.EntityLink.RiderInitiated, p.EntityLink.VehicleAngularVelocity)
		case *packet.LevelSoundEvent:
			logf("Sound %s pos=%.1f,%.1f,%.1f extra=%d ent=%s", p.SoundType, p.Position[0], p.Position[1], p.Position[2], p.ExtraData, p.EntityType)
		case *packet.SetLastHurtBy:
			logf("LastHurtBy %d", p.EntityType)
		case *packet.ActorEvent:
			if p.EntityRuntimeID != me {
				logf("Event %d %s ev=%d data=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.EventType, p.EventData)
			} else {
				logf("MeEvent ev=%d data=%d", p.EventType, p.EventData)
			}
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID != me {
				s := ""
				for _, a := range p.Attributes {
					s += fmt.Sprintf(" %s=%.2f/%.2f", a.Name, a.Value, a.Max)
				}
				logf("Attr %d %s%s", p.EntityRuntimeID, kind[p.EntityRuntimeID], s)
			} else {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						logf("MeHealth %.2f", a.Value)
						if a.Value <= 0 {
							// 死んだら起き直す（Earth のモブの確かめで、1 回死んでも続けるため）
							go func() {
								time.Sleep(1500 * time.Millisecond)
								_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
							}()
						}
					}
				}
			}
		case *packet.MobArmourEquipment:
			logf("Armour %d %s body=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Body.Stack.NetworkID)
		case *packet.MobEquipment:
			if p.EntityRuntimeID != me {
				logf("Equip %d %s item=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.NewItem.Stack.NetworkID)
			}
		case *packet.AddItemActor:
			logf("Item %d net=%d n=%d pos=%.1f,%.1f,%.1f", p.EntityRuntimeID, p.Item.Stack.NetworkID, p.Item.Stack.Count, p.Position[0], p.Position[1], p.Position[2])
		case *packet.MobEffect:
			logf("Effect %d %s op=%d type=%d dur=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Operation, p.EffectType, p.Duration)
		case *packet.Animate:
			logf("Animate %d %s act=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.ActionType)
		case *packet.UpdateBlock:
			logf("Block %v rid=%d layer=%d", p.Position, p.NewBlockRuntimeID, p.Layer)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				logf("Cmd ok=%v %s %v", m.Success, m.Message, m.Parameters)
			}
		case *packet.Text:
			logf("Text %s", p.Message)
		case *packet.InventoryContent:
			if p.WindowID == 0 && len(p.Content) > 0 {
				held = p.Content[0]
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot == 0 {
				held = p.NewItem
			}
		case *packet.MovePlayer:
			if p.EntityRuntimeID == me {
				myPos = p.Position
				logf("MoveMe pos=%.2f,%.2f,%.2f mode=%d", p.Position[0], p.Position[1], p.Position[2], p.Mode)
			}
		case *packet.SetActorMotion:
			logf("Motion %d %s vel=%.3f,%.3f,%.3f", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Velocity[0], p.Velocity[1], p.Velocity[2])
		case *packet.BlockEvent:
			logf("BlockEvent %v type=%d data=%d", p.Position, p.EventType, p.EventData)
		case *packet.LevelEvent:
			logf("LevelEvent %d pos=%.1f,%.1f,%.1f data=%d", p.EventType, p.Position[0], p.Position[1], p.Position[2], p.EventData)
		case *packet.SpawnParticleEffect:
			logf("Particle %s ent=%d pos=%.1f,%.1f,%.1f", p.ParticleName, p.EntityUniqueID, p.Position[0], p.Position[1], p.Position[2])
		case *packet.LevelEventGeneric:
			logf("LevelEventGeneric %d %x", p.EventID, p.SerialisedEventData)
		case *packet.PlaySound:
			logf("PlaySound %s pos=%.1f,%.1f,%.1f", p.SoundName, p.Position[0], p.Position[1], p.Position[2])
		default:
			// ほかの型は数えるため名前だけ（PETCAP_ALL=1）
			if os.Getenv("PETCAP_ALL") != "" {
				logf("Pk %T", pk)
			}
		}
	})
	stop := false
	go func() {
		t := uint64(500000)
		for !stop {
			mu.Lock()
			at := myPos
			mu.Unlock()
			t++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: at, Tick: t, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}()
	go func() {
		defer func() { stop = true }()
		time.Sleep(1500 * time.Millisecond)
		for _, line := range strings.Split(os.Getenv("PETCAP_CMDS"), "|") {
			line = strings.TrimSpace(line)
			if line == "" {
				continue
			}
			// #touch <種類> / #hit <種類>: その種類のいちばん新しいモブを触る・殴る（持ち物はサーバーの手持ち）
			if strings.HasPrefix(line, "#touch ") || strings.HasPrefix(line, "#hit ") {
				ty := strings.Fields(line)[1]
				mu.Lock()
				var rid uint64
				for r, k := range kind {
					if strings.HasSuffix(k, ":"+ty) && r > rid {
						rid = r
					}
				}
				logf("> %s (rid %d) held=%d", line, rid, held.Stack.NetworkID)
				hi := held
				mu.Unlock()
				act := int32(protocol.UseItemOnEntityActionInteract)
				if strings.HasPrefix(line, "#hit ") {
					act = protocol.UseItemOnEntityActionAttack
				}
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{TargetEntityRuntimeID: rid, ActionType: act, Position: myPos, HeldItem: hi, HotBarSlot: 0}})
				time.Sleep(250 * time.Millisecond)
				continue
			}
			if strings.HasPrefix(line, "#sleep ") {
				n, _ := strconv.ParseFloat(line[7:], 64)
				time.Sleep(time.Duration(n * float64(time.Second)))
				continue
			}
			mu.Lock()
			logf("> %s", line)
			mu.Unlock()
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			time.Sleep(250 * time.Millisecond)
		}
		mu.Lock()
		logf("# end")
		mu.Unlock()
		fmt.Printf("[%s] petcap おわり\n", name)
	}()
}
