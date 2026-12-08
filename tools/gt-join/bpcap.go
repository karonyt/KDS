package main

// bpcap: 行動パックの部品の動きを BDS と karo-server で同じ手順に流し、数とパケットの中身を「CAP 」の行に出す（12/8）。
//   KARO_RAKNET=1 gt-join <BDS> Cap 200 bpcap     … BDS（testdata/bppack を入れたワールド）
//   gt-join http://<karo> Cap 200 bpcap             … karo-server
// 場面: friction の滑り（殴ったあとの位置を 0.1 秒ごと）・会話の NpcDialogue の中身とボタン・乗り物（AddActor の属性と印・前へ押す・跳ぶ）・
//   独自モブの取引（UpdateTrade の中身）・equipment（持たせる物・拾って持ち替える・死んで落とす）・navigation（扉・水）。

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var capMu sync.Mutex

// 20 回/秒の入力（BDS はこれが無いとプレイヤーを狙わず、殴る・触るも通らない）
var (
	capInMu  sync.Mutex
	capMv    mgl32.Vec2
	capJump  bool
	capYaw   float32
	capPitch float32
	capTp    bool
)

func capLook(g *gx, target mgl32.Vec3) {
	g.mu.Lock()
	d := target.Sub(g.at)
	g.mu.Unlock()
	capInMu.Lock()
	capYaw = float32(math.Atan2(float64(-d[0]), float64(d[2])) * 180 / math.Pi)
	capPitch = float32(-math.Atan2(float64(d[1]), math.Hypot(float64(d[0]), float64(d[2]))) * 180 / math.Pi)
	capInMu.Unlock()
}

func capTicker(g *gx) {
	g.quiet = true
	// BDS は入力の tick が 1 から数えたものでないと、人を狙わない・殴るのを通さないようだった（mobcap は 1 から）
	g.mu.Lock()
	g.tick = 1
	g.mu.Unlock()
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.MovePlayer); ok && p.EntityRuntimeID == g.gd.EntityRuntimeID {
			g.mu.Lock()
			g.at = p.Position
			g.mu.Unlock()
			capInMu.Lock()
			capTp = true
			capInMu.Unlock()
		}
	})
	go func() {
		for {
			time.Sleep(50 * time.Millisecond)
			capInMu.Lock()
			fl := protocol.NewInputFlags(packet.InputFlagCount)
			if capJump {
				fl.Set(packet.InputFlagJumping)
				fl.Set(packet.InputFlagJumpDown)
			}
			if capMv[1] > 0 {
				fl.Set(packet.InputFlagUp)
			}
			if capTp {
				fl.Set(packet.InputFlagHandledTeleport)
				capTp = false
			}
			y, pi := capYaw, capPitch
			rad := float64(y) * math.Pi / 180
			pr := float64(pi) * math.Pi / 180
			cam := mgl32.Vec3{float32(-math.Sin(rad) * math.Cos(pr)), float32(-math.Sin(pr)), float32(math.Cos(rad) * math.Cos(pr))}
			mv := capMv
			capInMu.Unlock()
			g.mu.Lock()
			g.tick++
			err := g.conn.WritePacket(&packet.PlayerAuthInput{Position: g.at, Tick: g.tick, Yaw: y, HeadYaw: y, Pitch: pi, MoveVector: mv, RawMoveVector: mv, AnalogueMoveVector: mv,
				InputData: fl, InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam})
			g.mu.Unlock()
			if err != nil {
				return
			}
		}
	}()
}

func capf(format string, a ...any) {
	capMu.Lock()
	fmt.Printf("CAP "+format+"\n", a...)
	capMu.Unlock()
}

func itemName(g *gx, it protocol.ItemStack) string {
	if it.NetworkID == 0 {
		return "air"
	}
	g.mu.Lock()
	defer g.mu.Unlock()
	return fmt.Sprintf("%s:%d", strings.TrimPrefix(g.items[it.NetworkID], "minecraft:"), it.Count)
}

func bpCapHook(g *gx) {
	hooks = append(hooks, func(pk packet.Packet) {
		g.mu.Lock()
		ty := func(r uint64) string { return g.ents[r] }
		g.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			if !strings.HasPrefix(p.EntityType, "t:") {
				return
			}
			attrs := []string{}
			for _, a := range p.Attributes {
				attrs = append(attrs, fmt.Sprintf("%s=%.3f[%.3f..%.3f]", strings.TrimPrefix(a.Name, "minecraft:"), a.Value, a.Min, a.Max))
			}
			sort.Strings(attrs)
			capf("add %s attrs %s", p.EntityType, strings.Join(attrs, " "))
			capf("add %s meta %s", p.EntityType, metaStr(p.EntityMetadata))
		case *packet.SetActorData:
			if t := ty(p.EntityRuntimeID); strings.HasPrefix(t, "t:mount") || strings.HasPrefix(t, "t:steed") || strings.HasPrefix(t, "t:knight") || strings.HasPrefix(t, "t:trader") || strings.HasPrefix(t, "t:etrader") {
				capf("data %s %s", t, metaStr(p.EntityMetadata))
			}
		case *packet.UpdateAttributes:
			if t := ty(p.EntityRuntimeID); strings.HasPrefix(t, "t:") {
				attrs := []string{}
				for _, a := range p.Attributes {
					attrs = append(attrs, fmt.Sprintf("%s=%.3f", strings.TrimPrefix(a.Name, "minecraft:"), a.Value))
				}
				sort.Strings(attrs)
				capf("attrs %s %s", t, strings.Join(attrs, " "))
			}
		case *packet.SetActorLink:
			capf("link type=%d ridden=%s rider=%d immediate=%v driver=%v", p.EntityLink.Type, ty(uint64(p.EntityLink.RiddenEntityUniqueID)), p.EntityLink.RiderEntityUniqueID, p.EntityLink.Immediate, p.EntityLink.RiderInitiated)
		case *packet.NPCDialogue:
			capf("dialogue action=%d scene=%q name=%q text=%q json=%s", p.ActionType, p.SceneName, p.NPCName, p.Dialogue, p.ActionJSON)
		case *packet.MobEquipment:
			if t := ty(p.EntityRuntimeID); strings.HasPrefix(t, "t:") {
				capf("equip %s slot=%d inv=%d win=%d %s", t, p.HotBarSlot, p.InventorySlot, p.WindowID, itemName(g, p.NewItem.Stack))
			}
		case *packet.MobArmourEquipment:
			if t := ty(p.EntityRuntimeID); strings.HasPrefix(t, "t:") {
				capf("armor %s head=%s chest=%s legs=%s feet=%s body=%s", t, itemName(g, p.Helmet.Stack), itemName(g, p.Chestplate.Stack), itemName(g, p.Leggings.Stack), itemName(g, p.Boots.Stack), itemName(g, p.Body.Stack))
			}
		case *packet.AddItemActor:
			capf("item %s at %.1f %.1f %.1f", itemName(g, p.Item.Stack), p.Position[0], p.Position[1], p.Position[2])
		case *packet.TakeItemActor:
			capf("take item=%d by %s", p.ItemEntityRuntimeID, ty(p.TakerEntityRuntimeID))
		case *packet.UpdateTrade:
			var offers map[string]any
			_ = nbt.UnmarshalEncoding(p.SerialisedOffers, &offers, nbt.NetworkLittleEndian)
			b, _ := json.Marshal(offers)
			capf("trade win=%d type=%d size=%d tier=%d name=%q new=%v demand=%v trader=%s", p.WindowID, p.WindowType, p.Size, p.TradeTier, p.DisplayName, p.NewTradeUI, p.DemandBasedPrices, ty(uint64(p.VillagerUniqueID)))
			capf("trade offers %s", b)
		case *packet.UpdateBlock:
			capf("block %d %d %d -> %d", p.Position.X(), p.Position.Y(), p.Position.Z(), p.NewBlockRuntimeID)
		}
	})
}

func metaStr(m protocol.EntityMetadata) string {
	keys := []int{}
	for k := range m {
		keys = append(keys, int(k))
	}
	sort.Ints(keys)
	var b bytes.Buffer
	for _, k := range keys {
		v := m[uint32(k)]
		switch k {
		case 4, 81, 39, 41: // 名前・スコア・NPC の文字
		}
		fmt.Fprintf(&b, "%d=%v ", k, v)
	}
	return b.String()
}

func bpCap(g *gx) {
	// 入力の送り手を初めから 1 本に（tick は 1 から。途中で戻すと BDS は入力を受け付けなくなるようだった）
	capTicker(g)
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamerule domobspawning false")
	g.cmd("/gamerule dodaylightcycle false")
	g.cmd("/time set noon")
	g.cmd("/weather clear")
	g.cmd("/gamemode creative")
	g.cmd("/difficulty normal")
	// BDS の初めの位置は y=32768（まだ決まっていない）ことがあるので、決まった高い所に台を作る
	// BDS は入った所（x, z）のまわりしか動かさないことがあった（0,0 に移るとモブが動かない）ので、x, z は入った所のまま
	x, y, z := int(g.at[0]), 150, int(g.at[2])
	g.cmd(fmt.Sprintf("/tp @s %d %d %d", x, y, z))
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
	g.sleep(3)
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x-20, y-1, z-20, x+20, y-1, z+20))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-20, y, z-20, x+20, y+5, z+20))
	g.sleep(2)
	g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
	g.sleep(1)
	bpCapHook(g)
	// 比べ: バニラのゾンビが人を追うか（入力が足りているか）
	g.cmd("/gamemode survival")
	g.cmd(fmt.Sprintf("/summon zombie %d %d %d", x+6, y, z))
	g.sleep(6)
	if zs := g.find("zombie"); len(zs) == 1 {
		p := g.posOf(zs[0])
		capf("zombie at %.1f %.1f", p[0]-float32(x), p[2]-float32(z))
	}
	g.cmd("/kill @e[type=zombie]")
	g.cmd("/gamemode creative")
	capf("start %d %d %d", x, y, z)

	// 1. friction
	slide := func(floor string, ox int) {
		g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d %s", x+ox-1, y-1, z-10, x+ox+1, y-1, z+10, floor))
		g.cmd(fmt.Sprintf("/summon t:sled %d %d %d", x+ox, y, z))
		var r uint64
		g.wait(3, func() bool {
			for _, id := range g.findL("t:sled") {
				r = id
			}
			return r != 0
		})
		if r == 0 {
			capf("slide %s none", floor)
			return
		}
		g.sleep(1.5)
		p0 := g.posOf(r)
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x+ox)+0.5, y, float32(z)-2))
		g.stand(mgl32.Vec3{float32(x+ox) + 0.5, float32(y), float32(z) - 2})
		g.sleep(0.5)
		// 殴る代わりに /damage（BDS は試験のクライアントの殴りを通さなかった。karo も同じ手で比べる）
		g.cmd(fmt.Sprintf("/damage @e[type=t:sled] 1 entity_attack entity %s", g.name))
		tr := []string{}
		for i := 0; i < 40; i++ {
			g.sleep(0.1)
			p := g.posOf(r).Sub(p0)
			tr = append(tr, fmt.Sprintf("%.2f/%.2f", mgl32.Vec2{p[0], p[2]}.Len(), p[1]))
		}
		capf("slide %s %s", floor, strings.Join(tr, " "))
		g.cmd("/kill @e[type=t:sled]")
		g.wait(3, func() bool { return len(g.findL("t:sled")) == 0 })
	}
	g.cmd("/gamemode survival")
	slide("stone", -9)
	slide("t:slick", 9)
	slide("ice", 13)
	g.cmd("/gamemode creative")
	home := func() {
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(x)+0.5, y, float32(z)+0.5))
		g.stand(mgl32.Vec3{float32(x) + 0.5, float32(y), float32(z) + 0.5})
		g.sleep(0.5)
	}
	home()

	// 2. 会話
	g.cmd(fmt.Sprintf("/summon t:npc %d %d %d", x+2, y, z+2))
	g.wait(3, func() bool { return len(g.findL("t:npc")) == 1 })
	if ns := g.find("t:npc"); len(ns) == 1 {
		g.cmd("/dialogue change @e[type=t:npc] t_hello")
		g.sleep(0.5)
		capLook(g, g.posOf(ns[0]).Add(mgl32.Vec3{0, 1, 0}))
		g.sleep(0.3)
		g.interact(ns[0], 0)
		g.sleep(1.5)
		_ = g.conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: ns[0], RequestType: packet.NPCRequestActionExecuteOpeningCommands, SceneName: "t_hello"})
		g.sleep(0.5)
		_ = g.conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: ns[0], RequestType: packet.NPCRequestActionExecuteAction, ActionType: 0, SceneName: "t_hello"})
		g.sleep(1)
		_ = g.conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: ns[0], RequestType: packet.NPCRequestActionExecuteClosingCommands, SceneName: "t_hello"})
		g.sleep(1)
		g.cmd("/dialogue open @e[type=t:npc] @s t_hello")
		g.sleep(1)
		g.mu.Lock()
		for _, t := range g.texts {
			if strings.Contains(t, "npc-") || strings.Contains(t, "btn-") {
				capf("said %s", t)
			}
		}
		g.mu.Unlock()
		g.cmd("/kill @e[type=t:npc]")
	} else {
		capf("npc none")
	}

	// 3. 乗り物
	g.cmd("/gamemode survival")
	for _, ty := range []string{"t:mount", "t:steed"} {
		mx, mz := x+3, z-8
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(mx)+0.5, y, float32(mz)-1.5))
		g.stand(mgl32.Vec3{float32(mx) + 0.5, float32(y), float32(mz) - 1.5})
		g.sleep(0.5)
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", ty, mx, y, mz))
		g.wait(3, func() bool { return len(g.findL(ty)) == 1 })
		ms := g.find(ty)
		if len(ms) != 1 {
			capf("ride %s none", ty)
			continue
		}
		g.sleep(1)
		capLook(g, g.posOf(ms[0]).Add(mgl32.Vec3{0, 0.8, 0}))
		g.sleep(0.3)
		g.interact(ms[0], 0)
		g.sleep(1)
		linked := false
		g.mu.Lock()
		for _, l := range g.links {
			if l.RiddenEntityUniqueID == int64(ms[0]) {
				linked = true
			}
		}
		g.mu.Unlock()
		capf("ride %s interact-linked=%v", ty, linked)
		if !linked {
			g.cmd(fmt.Sprintf("/ride @s start_riding @e[type=%s,c=1]", ty))
			g.sleep(1)
		}
		p0 := g.posOf(ms[0])
		push := func(n int, mv mgl32.Vec2, jump bool) {
			capInMu.Lock()
			capMv, capJump, capYaw, capPitch = mv, jump, 0, 0
			capInMu.Unlock()
			time.Sleep(time.Duration(n) * 50 * time.Millisecond)
			capInMu.Lock()
			capMv, capJump = mgl32.Vec2{}, false
			capInMu.Unlock()
		}
		push(40, mgl32.Vec2{0, 1}, false)
		p1 := g.posOf(ms[0])
		capf("ride %s forward 2s %.2f %.2f %.2f", ty, p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2])
		push(10, mgl32.Vec2{0, 0}, true)
		push(1, mgl32.Vec2{0, 0}, false)
		ys := []string{}
		for i := 0; i < 15; i++ {
			push(1, mgl32.Vec2{0, 0}, false)
			ys = append(ys, fmt.Sprintf("%.2f", g.posOf(ms[0])[1]-p1[1]))
		}
		capf("ride %s jump %s", ty, strings.Join(ys, " "))
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", ty))
		g.sleep(1)
	}
	g.cmd("/gamemode creative")
	home()

	// 4. 取引
	for _, ty := range []string{"t:trader", "t:etrader"} {
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", ty, x+2, y, z-2))
		g.wait(3, func() bool { return len(g.findL(ty)) == 1 })
		if ts := g.find(ty); len(ts) == 1 {
			g.sleep(0.5)
			capLook(g, g.posOf(ts[0]).Add(mgl32.Vec3{0, 1, 0}))
			g.sleep(0.3)
			g.interact(ts[0], 0)
			g.sleep(1.5)
			_ = g.conn.WritePacket(&packet.ContainerClose{WindowID: 0})
		} else {
			capf("trade %s none", ty)
		}
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", ty))
		g.sleep(0.5)
	}

	// 5. equipment・拾って持ち替える
	g.cmd(fmt.Sprintf("/summon t:knight %d %d %d", x-4, y, z+4))
	g.wait(3, func() bool { return len(g.findL("t:knight")) == 1 })
	g.sleep(2)
	if ks := g.find("t:knight"); len(ks) == 1 {
		for _, it := range []string{"t_dsword", "t_bread", "t_stick"} {
			g.cmd(fmt.Sprintf("/loot spawn %d %d %d loot \"%s\"", x-4, y, z+6, it))
			g.sleep(4)
			p := g.posOf(ks[0])
			capf("knight after %s at %.1f %.1f", it, p[0]-float32(x), p[2]-float32(z))
		}
		g.cmd("/kill @e[type=t:knight]")
		g.sleep(2)
		g.cmd("/kill @e[type=item]")
	}

	// 6. navigation: 扉
	g.cmd("/gamemode creative")
	rx, rz := x+10, z+10
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", rx-2, y, rz-2, rx+2, y+2, rz+2))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", rx-1, y, rz-1, rx+1, y+1, rz+1))
	g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=false]", rx, y, rz-2))
	g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=true]", rx, y+1, rz-2))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", rx-2, y+3, rz-2, rx+2, y+3, rz+2))
	for _, ty := range []string{"t:opener", "t:blind"} {
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(rx)+0.5, y, float32(rz)+0.5))
		g.stand(mgl32.Vec3{float32(rx) + 0.5, float32(y), float32(rz) + 0.5})
		g.cmd("/gamemode survival")
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", ty, rx, y, rz-8))
		g.wait(3, func() bool { return len(g.findL(ty)) == 1 })
		ms := g.find(ty)
		h0 := len(g.health)
		g.sleep(15)
		if len(ms) == 1 {
			p := g.posOf(ms[0])
			g.mu.Lock()
			hurt := len(g.health) - h0
			g.mu.Unlock()
			capf("door %s at %.1f %.1f %.1f hurt=%d", ty, p[0]-float32(rx), p[1]-float32(y), p[2]-float32(rz), hurt)
		}
		g.cmd("/gamemode creative")
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", ty))
		g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=false]", rx, y, rz-2))
		g.cmd(fmt.Sprintf("/setblock %d %d %d wooden_door [\"minecraft:cardinal_direction\"=\"east\",\"upper_block_bit\"=true]", rx, y+1, rz-2))
		g.cmd("/effect @s instant_health 1 10 true")
		g.sleep(1)
	}

	// 7. navigation: 水の帯（3 幅・深さ 2）
	wx, wz := x-10, z-10
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d water", wx-8, y-2, wz-1, wx+8, y-1, wz+1))
	for _, ty := range []string{"t:wader", "t:dry"} {
		g.cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", float32(wx)+0.5, y, float32(wz)+5.5))
		g.stand(mgl32.Vec3{float32(wx) + 0.5, float32(y), float32(wz) + 5.5})
		g.cmd("/gamemode survival")
		g.cmd(fmt.Sprintf("/summon %s %d %d %d", ty, wx, y, wz-5))
		g.wait(3, func() bool { return len(g.findL(ty)) == 1 })
		ms := g.find(ty)
		g.sleep(12)
		if len(ms) == 1 {
			p := g.posOf(ms[0])
			capf("water %s at %.1f %.1f %.1f", ty, p[0]-float32(wx), p[1]-float32(y), p[2]-float32(wz))
		}
		g.cmd("/gamemode creative")
		g.cmd(fmt.Sprintf("/kill @e[type=%s]", ty))
		g.cmd("/effect @s instant_health 1 10 true")
		g.sleep(1)
	}
	capf("end")
}
