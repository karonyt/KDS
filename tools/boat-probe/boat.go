package main

// ボートの試験（12/18 #1574 資源1）。本物のクライアントのように、乗ったあとも自分の位置を送り続ける。
//   boatprobe: BDS と KDS で同じ手順を流し、届いた位置・つながり・入れ物・querytarget を全部出す（比べる元）。
//   本物のクライアントの約束（BDS 1.26.70.3 で測った値で置き換える）:
//     乗っている間 = PlayerAuthInput の位置を「乗り物の位置 + 席の差」にし、乗り物の MoveActorAbsolute も毎 tick 送る（KARO_BOAT_MAA=1）。
//     サーバーが乗り物の位置を送ってきたら、それに合わせる（KARO_BOAT_FOLLOW=1）。

import (
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func boatTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	var mu sync.Mutex
	ents := map[uint64]string{}
	uid2rid := map[int64]uint64{}
	var order []uint64
	pos := map[uint64]mgl32.Vec3{}
	var opens []*packet.ContainerOpen
	t0 := time.Now()
	me := gd.EntityRuntimeID
	p := gd.PlayerPosition
	health := float32(20)
	hurt := 0
	riding := uint64(0)
	var locate []string
	follow := os.Getenv("KARO_BOAT_FOLLOW") != ""
	sendMAA := os.Getenv("KARO_BOAT_MAA") != ""
	seatY := float32(0)
	if v := os.Getenv("KARO_BOAT_SEAT"); v != "" {
		f, _ := strconv.ParseFloat(v, 32)
		seatY = float32(f)
	}
	ts := func() string { return fmt.Sprintf("%6.2f", time.Since(t0).Seconds()) }
	nm := func(rid uint64) string {
		if rid == me {
			return "me"
		}
		return strings.TrimPrefix(ents[rid], "minecraft:") + fmt.Sprint(rid)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch q := pk.(type) {
		case *packet.AddActor:
			ents[q.EntityRuntimeID] = q.EntityType
			uid2rid[q.EntityUniqueID] = q.EntityRuntimeID
			order = append(order, q.EntityRuntimeID)
			pos[q.EntityRuntimeID] = q.Position
			fmt.Printf("[%s] %s 出た %s 位置 %v\n", name, ts(), nm(q.EntityRuntimeID), q.Position)
		case *packet.MoveActorAbsolute:
			if _, ok := ents[q.EntityRuntimeID]; ok || q.EntityRuntimeID == me {
				pos[q.EntityRuntimeID] = q.Position
				fmt.Printf("[%s] %s 位置(MAA) %s %.3f %.3f %.3f flags=%d\n", name, ts(), nm(q.EntityRuntimeID), q.Position[0], q.Position[1], q.Position[2], q.Flags)
			}
		case *packet.MoveActorDelta:
			if _, ok := ents[q.EntityRuntimeID]; ok {
				c := pos[q.EntityRuntimeID]
				if v, ok := q.PositionX.Value(); ok {
					c[0] = v
				}
				if v, ok := q.PositionY.Value(); ok {
					c[1] = v
				}
				if v, ok := q.PositionZ.Value(); ok {
					c[2] = v
				}
				pos[q.EntityRuntimeID] = c
				if _, ok := q.PositionY.Value(); ok {
					fmt.Printf("[%s] %s 位置(差) %s %.3f %.3f %.3f\n", name, ts(), nm(q.EntityRuntimeID), c[0], c[1], c[2])
				}
			}
		case *packet.MovePlayer:
			if q.EntityRuntimeID == me {
				p = q.Position
				fmt.Printf("[%s] %s 自分の位置(MovePlayer) %.3f %.3f %.3f mode=%d 乗り物=%d\n", name, ts(), q.Position[0], q.Position[1], q.Position[2], q.Mode, q.RiddenEntityRuntimeID)
			}
		case *packet.CorrectPlayerMovePrediction:
			p = q.Position
			fmt.Printf("[%s] %s 直し(Correct) type=%d %.3f %.3f %.3f\n", name, ts(), q.PredictionType, q.Position[0], q.Position[1], q.Position[2])
		case *packet.SetActorLink:
			l := q.EntityLink
			fmt.Printf("[%s] %s つながり type=%d 乗り物=%s 乗る=%d imm=%v ri=%v\n", name, ts(), l.Type, nm(uid2rid[l.RiddenEntityUniqueID]), l.RiderEntityUniqueID, l.Immediate, l.RiderInitiated)
			if l.RiderEntityUniqueID == gd.EntityUniqueID {
				if l.Type == 0 {
					riding = 0
				} else {
					riding = uid2rid[l.RiddenEntityUniqueID]
				}
			}
		case *packet.SetActorData:
			if q.EntityRuntimeID != me && (mode == "boatseat" || mode == "boatlead") {
				if v, ok := q.EntityMetadata[56]; ok {
					fmt.Printf("[%s] %s 席(56) %s %v 57=%v 58=%v 59=%v 60=%v\n", name, ts(), nm(q.EntityRuntimeID), v, q.EntityMetadata[57], q.EntityMetadata[58], q.EntityMetadata[59], q.EntityMetadata[60])
				}
				if v, ok := q.EntityMetadata[37]; ok {
					fmt.Printf("[%s] %s リードの持ち主(37) %s %v\n", name, ts(), nm(q.EntityRuntimeID), v)
				}
			}
			if q.EntityRuntimeID == me {
				if v, ok := q.EntityMetadata[56]; ok {
					fmt.Printf("[%s] %s 席(56) %v\n", name, ts(), v)
					if s, ok := v.(mgl32.Vec3); ok && os.Getenv("KARO_BOAT_SEAT") == "" {
						seatY = s[1]
					}
				}
			}
		case *packet.InventoryContent:
			if q.WindowID != 0 && q.WindowID < 100 {
				n := 0
				for _, it := range q.Content {
					if it.Stack.Count > 0 {
						n++
					}
				}
				fmt.Printf("[%s] %s 中身 窓=%d 場所=%d 物あり=%d\n", name, ts(), q.WindowID, len(q.Content), n)
			}
		case *packet.ContainerOpen:
			opens = append(opens, q)
			fmt.Printf("[%s] %s 入れ物を開いた 窓=%d 種類=%d エンティティ=%d\n", name, ts(), q.WindowID, q.ContainerType, q.ContainerEntityUniqueID)
		case *packet.UpdateAttributes:
			if q.EntityRuntimeID == me {
				for _, a := range q.Attributes {
					if a.Name == "minecraft:health" && a.Value != health {
						fmt.Printf("[%s] %s 体力 %.1f → %.1f\n", name, ts(), health, a.Value)
						if a.Value < health {
							hurt++
						}
						health = a.Value
					}
				}
			}
		case *packet.ActorEvent:
			if q.EntityRuntimeID == me && q.EventType == 2 {
				fmt.Printf("[%s] %s 自分が傷を受けた(ActorEvent 2)\n", name, ts())
			}
		case *packet.CommandOutput:
			for _, m := range q.OutputMessages {
				if strings.Contains(m.Message, "locate") {
					locate = m.Parameters
				}
				fmt.Printf("[%s] %s 結果 %v %s %v\n", name, ts(), m.Success, m.Message, m.Parameters)
			}
			if d, ok := q.DataSet.Value(); ok {
				fmt.Printf("[%s] %s 結果データ %s\n", name, ts(), d)
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] %s > %s\n", name, ts(), line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(250 * time.Millisecond)
	}
	// 場所は決め打ち（BDS の平らなワールドは入った直後の位置が 32768 になる）
	bx, by, bz := int32(0), int32(100), int32(0)
	_ = math.Floor
	tick := uint64(30000)
	sneaking := false
	// 1 tick: 本物のクライアントと同じく位置を送る。乗っている間は 乗り物 + 席 を自分の位置にする
	step := func(flags ...int) {
		mu.Lock()
		r := riding
		if r != 0 {
			b := pos[r]
			p = mgl32.Vec3{b[0], b[1] + seatY, b[2]}
		}
		cur := p
		mu.Unlock()
		tick++
		pk := &packet.PlayerAuthInput{Position: cur, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if sneaking {
			pk.InputData.Set(packet.InputFlagSneaking)
		}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		if r != 0 {
			pk.InputData.Set(packet.InputFlagClientPredictedVehicle)
			pk.VehicleRotation = protocol.Option(mgl32.Vec2{0, 0})
			for u, rr := range uid2rid {
				if rr == r {
					pk.ClientPredictedVehicle = protocol.Option(u)
				}
			}
		}
		_ = conn.WritePacket(pk)
		if r != 0 && sendMAA {
			mu.Lock()
			b := pos[r]
			mu.Unlock()
			_ = conn.WritePacket(&packet.MoveActorAbsolute{EntityRuntimeID: r, Flags: packet.MoveFlagOnGround, Position: b})
		}
		_ = follow
		time.Sleep(50 * time.Millisecond)
	}
	run := func(n int) {
		for i := 0; i < n; i++ {
			step()
		}
	}
	spawned := func(ty string, after int) uint64 {
		for i := 0; i < 40; i++ {
			mu.Lock()
			for _, r := range order[after:] {
				if ents[r] == "minecraft:"+ty {
					mu.Unlock()
					return r
				}
			}
			mu.Unlock()
			step()
		}
		return 0
	}
	nOrder := func() int { mu.Lock(); defer mu.Unlock(); return len(order) }
	touch := func(rid uint64) {
		mu.Lock()
		cur := p
		mu.Unlock()
		fmt.Printf("[%s] %s 触る %s（しゃがみ %v）\n", name, ts(), nm(rid), sneaking)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionInteract, Position: cur,
		}})
		run(5)
	}
	interact := func(action byte, rid uint64) {
		fmt.Printf("[%s] %s Interact action=%d 相手=%s\n", name, ts(), action, nm(rid))
		_ = conn.WritePacket(&packet.Interact{ActionType: action, TargetEntityRuntimeID: rid})
		run(5)
	}
	closeAll := func() {
		mu.Lock()
		var w []*packet.ContainerOpen
		w = append(w, opens...)
		opens = nil
		mu.Unlock()
		for _, o := range w {
			_ = conn.WritePacket(&packet.ContainerClose{WindowID: o.WindowID, ContainerType: o.ContainerType})
		}
		run(3)
	}
	nOpen := func() int { mu.Lock(); defer mu.Unlock(); return len(opens) }
	sneak := func(on bool) {
		sneaking = on
		if on {
			step(packet.InputFlagStartSneaking)
		} else {
			step(packet.InputFlagStopSneaking)
		}
		run(2)
	}
	tp := func(x, y, z float32) {
		cmd(fmt.Sprintf("tp @s %.2f %.2f %.2f", x, y, z))
		mu.Lock()
		p = mgl32.Vec3{x, y + 1.62, z}
		mu.Unlock()
		run(6)
	}
	show := func(tag string, rid uint64) {
		mu.Lock()
		b := pos[rid]
		cur := p
		mu.Unlock()
		fmt.Printf("[%s] %s 様子 %s: 自分 %.3f %.3f %.3f（床から %.3f）・%s %.3f %.3f %.3f（床から %.3f）・体力 %.1f 傷 %d 回・乗っている %v\n", name, ts(), tag,
			cur[0], cur[1], cur[2], cur[1]-float32(by), nm(rid), b[0], b[1], b[2], b[1]-float32(by), health, hurt, riding != 0)
	}
	bp := func(x, y, z int32) string { return fmt.Sprintf("%d %d %d", x, y, z) }

	if mode == "boatmine" {
		// 廃坑の生成で置かれたチェスト付きトロッコ（宝の表つき・中身は開くまで未生成）を開く（12/18 #1545）
		go func() {
			time.Sleep(1500 * time.Millisecond)
			run(2)
			cmd("gamemode c")
			cmd("locate structure mineshaft")
			run(4)
			mu.Lock()
			l := locate
			mu.Unlock()
			if len(l) < 3 {
				fmt.Printf("[%s] 廃坑が見つからない %v\n", name, l)
				fmt.Printf("[%s] ALLEND\n", name)
				return
			}
			x, _ := strconv.ParseFloat(l[1], 32)
			z, _ := strconv.ParseFloat(l[2], 32)
			n0 := nOrder()
			tp(float32(x), 30, float32(z))
			var carts []uint64
			for i := 0; i < 300 && len(carts) < 3; i++ {
				step()
				mu.Lock()
				carts = carts[:0]
				for _, r := range order[n0:] {
					if ents[r] == "minecraft:chest_minecart" {
						carts = append(carts, r)
					}
				}
				mu.Unlock()
			}
			fmt.Printf("[%s] 廃坑のチェスト付きトロッコ %d 台\n", name, len(carts))
			for _, c := range carts {
				mu.Lock()
				cp := pos[c]
				mu.Unlock()
				tp(cp[0], cp[1], cp[2]+1)
				before := nOpen()
				touch(c)
				run(5)
				mu.Lock()
				got := "開かない"
				if len(opens) > before {
					o := opens[len(opens)-1]
					got = fmt.Sprintf("開いた 種類=%d エンティティ=%s", o.ContainerType, nm(uid2rid[o.ContainerEntityUniqueID]))
				}
				mu.Unlock()
				fmt.Printf("[%s] 結果: 廃坑のトロッコ %s %v → %s\n", name, nm(c), cp, got)
				closeAll()
			}
			fmt.Printf("[%s] ALLEND\n", name)
		}()
		return
	}
	if mode == "boatseat" || mode == "boatlead" {
		for _, it := range gd.Items {
			itemIDs[it.Name] = int32(it.RuntimeID)
		}
		go func() {
			time.Sleep(1500 * time.Millisecond)
			run(2)
			cmd("gamemode s")
			cmd("clear")
			cmd("gamerule domobspawning false")
			cmd("gamerule sendcommandfeedback true")
			cmd("difficulty peaceful")
			cmd("time set 6000")
			tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
			cmd(fmt.Sprintf("fill %s %s air", bp(bx-6, by, bz-6), bp(bx+40, by+5, bz+14)))
			cmd(fmt.Sprintf("fill %s %s stone", bp(bx-6, by-6, bz-6), bp(bx+40, by-1, bz+14)))
			cmd(fmt.Sprintf("fill %s %s water", bp(bx+4, by-4, bz-3), bp(bx+10, by-1, bz+3)))
			tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
			run(4)
			if mode == "boatseat" {
				fmt.Printf("[%s] ==== CASE seat\n", name)
				n0 := nOrder()
				cmd(fmt.Sprintf("summon boat %.1f %d %.1f", float32(bx)+7.5, by, float32(bz)+0.5))
				boat := spawned("boat", n0)
				run(40)
				var pig uint64
				if os.Getenv("KARO_SEAT_MOBFIRST") != "" {
					// モブが先（ボートに触れて自分で乗る）→ 人
					n0 = nOrder()
					cmd(fmt.Sprintf("summon pig %.1f %d %.1f", float32(bx)+7.5, by, float32(bz)+0.5))
					pig = spawned("pig", n0)
					run(40)
					show("ブタが乗った?", pig)
					tp(float32(bx)+3.5, float32(by), float32(bz)+0.5)
					touch(boat)
					run(20)
					show("人も乗った", boat)
				} else {
					tp(float32(bx)+3.5, float32(by), float32(bz)+0.5)
					touch(boat)
					show("人が乗った", boat)
					run(20)
					n0 = nOrder()
					cmd(fmt.Sprintf("summon pig %.1f %d %.1f", float32(bx)+7.5, by, float32(bz)+0.5))
					pig = spawned("pig", n0)
					run(40)
				}
				show("ブタも乗った", pig)
				fmt.Printf("[%s] ---- 人が降りる\n", name)
				if os.Getenv("KARO_SEAT_SNEAK") == "" {
					interact(3, boat)
				}
				sneak(true)
				sneak(false)
				for i := 0; i < 3; i++ {
					run(20)
					show(fmt.Sprintf("人が降りて %d 秒 ブタ", i+1), pig)
					show(fmt.Sprintf("人が降りて %d 秒 ボート", i+1), boat)
				}
				cmd("querytarget @e[type=pig]")
				cmd("querytarget @e[type=boat]")
			} else {
				fmt.Printf("[%s] ==== CASE lead\n", name)
				switch os.Getenv("KARO_LEAD_COURSE") {
				case "slab":
					cmd(fmt.Sprintf("fill %s %s stone_block_slab", bp(bx+8, by, bz+10), bp(bx+40, by, bz+14)))
				case "step":
					cmd(fmt.Sprintf("fill %s %s stone", bp(bx+8, by, bz+10), bp(bx+40, by, bz+14)))
				case "water":
					cmd(fmt.Sprintf("fill %s %s water", bp(bx+6, by-1, bz+10), bp(bx+40, by-1, bz+14)))
				case "fence":
					cmd(fmt.Sprintf("fill %s %s oak_fence", bp(bx+8, by, bz+10), bp(bx+8, by, bz+11)))
					cmd(fmt.Sprintf("fill %s %s oak_fence", bp(bx+8, by, bz+13), bp(bx+8, by, bz+14)))
				}
				n0 := nOrder()
				cmd(fmt.Sprintf("summon boat %.1f %d %.1f", float32(bx)+0.5, by, float32(bz)+12.5))
				boat := spawned("boat", n0)
				run(30)
				tp(float32(bx)+2.0, float32(by), float32(bz)+12.5)
				cmd("give @s lead 1")
				run(10)
				{
					mu.Lock()
					cur := p
					mu.Unlock()
					_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: 0, HotBarSlot: 0, WindowID: 0,
						NewItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemIDOf("minecraft:lead")}, Count: 1}}})
					run(3)
					fmt.Printf("[%s] %s リードを持って触る\n", name, ts())
					_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
						TargetEntityRuntimeID: boat, ActionType: protocol.UseItemOnEntityActionInteract, Position: cur, HotBarSlot: 0,
						HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemIDOf("minecraft:lead")}, Count: 1}},
					}})
					run(5)
				}
				show("リードでつないだ", boat)
				for i := 0; i < 50; i++ {
					x := float32(bx) + 2.0 + float32(i+1)*0.5
					y := float32(by)
					if c := os.Getenv("KARO_LEAD_COURSE"); x >= float32(bx)+8 && c == "step" {
						y += 1
					} else if x >= float32(bx)+8 && c == "slab" {
						y += 0.5
					}
					tp(x, y, float32(bz)+12.5)
					if i%4 == 3 {
						show(fmt.Sprintf("引いて %d 歩", i+1), boat)
					}
				}
				run(60)
				show("止まって 3 秒", boat)
				cmd("querytarget @e[type=boat]")
			}
			fmt.Printf("[%s] ALLEND\n", name)
		}()
		return
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		run(2)
		cmd("gamemode s")
		cmd("clear")
		cmd("gamerule domobspawning false")
		cmd("gamerule sendcommandfeedback true")
		cmd("difficulty normal")
		cmd("time set 6000")
		// 場所: 床の上面 = by。池（水面のブロック by-1、深さ 4）は x = bx+4〜bx+10
		tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
		cmd(fmt.Sprintf("fill %s %s air", bp(bx-6, by, bz-6), bp(bx+14, by+5, bz+8)))
		cmd(fmt.Sprintf("fill %s %s stone", bp(bx-6, by-6, bz-6), bp(bx+14, by-1, bz+8)))
		cmd(fmt.Sprintf("fill %s %s water", bp(bx+4, by-4, bz-3), bp(bx+10, by-1, bz+3)))
		tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
		cmd("querytarget @s")
		run(4)

		var n0 int
		var boat uint64
		if os.Getenv("KARO_BOAT_SKIP_WATER") == "" {
			// ---- 1. 水に浮かべたボートに乗る ----
			fmt.Printf("[%s] ==== CASE water\n", name)
			n0 := nOrder()
			cmd(fmt.Sprintf("summon boat %.1f %d %.1f", float32(bx)+7.5, by, float32(bz)+0.5))
			boat = spawned("boat", n0)
			run(40)
			show("浮かべた", boat)
			tp(float32(bx)+3.5, float32(by), float32(bz)+0.5)
			touch(boat)
			show("乗った直後", boat)
			cmd("querytarget @s")
			cmd("querytarget @e[type=boat]")
			for i := 0; i < 8; i++ {
				run(20)
				show(fmt.Sprintf("乗って %d 秒", i+1), boat)
			}
			cmd("querytarget @s")
			cmd("querytarget @e[type=boat]")
			interact(3, boat)
			sneak(true)
			sneak(false)
			run(20)
			show("降りた", boat)
			cmd("kill @e[type=boat]")
			run(10)

		}
		// ---- 2. 床の上に置いたボートに乗って降りる ----
		fmt.Printf("[%s] ==== CASE land\n", name)
		tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
		n0 = nOrder()
		cmd(fmt.Sprintf("summon boat %.1f %d %.1f", float32(bx)+0.5, by, float32(bz)+3.5))
		boat = spawned("boat", n0)
		run(30)
		show("置いた", boat)
		touch(boat)
		show("乗った直後", boat)
		cmd("querytarget @s")
		for i := 0; i < 4; i++ {
			run(20)
			show(fmt.Sprintf("乗って %d 秒", i+1), boat)
		}
		cmd("querytarget @s")
		cmd("querytarget @e[type=boat]")
		interact(3, boat)
		sneak(true)
		sneak(false)
		for i := 0; i < 3; i++ {
			run(20)
			show(fmt.Sprintf("降りて %d 秒", i+1), boat)
		}
		cmd("querytarget @s")
		cmd("querytarget @e[type=boat]")
		cmd("kill @e[type=boat]")
		run(10)

		// ---- 3. 持ち物: チェスト付きトロッコ・ホッパー付きトロッコ・チェスト付きボート ----
		fmt.Printf("[%s] ==== CASE inv\n", name)
		tp(float32(bx)+0.5, float32(by), float32(bz)+0.5)
		cmd(fmt.Sprintf(`fill %s %s rail ["rail_direction"=1]`, bp(bx-4, by, bz-3), bp(bx+2, by, bz-3)))
		n0 = nOrder()
		cmd(fmt.Sprintf("summon chest_minecart %.1f %d %.1f", float32(bx)-1.5, by, float32(bz)-2.5))
		cart := spawned("chest_minecart", n0)
		n0 = nOrder()
		cmd(fmt.Sprintf("summon hopper_minecart %.1f %d %.1f", float32(bx)+1.5, by, float32(bz)-2.5))
		hc := spawned("hopper_minecart", n0)
		n0 = nOrder()
		cmd(fmt.Sprintf("summon chest_boat %.1f %d %.1f", float32(bx)+0.5, by, float32(bz)+3.5))
		cb := spawned("chest_boat", n0)
		run(20)
		for _, c := range []struct {
			tag string
			f   func()
		}{
			{"トロッコ: 触る", func() { touch(cart) }},
			{"トロッコ: Interact 6 相手=トロッコ", func() { interact(6, cart) }},
			{"ホッパー付き: 触る", func() { touch(hc) }},
			{"ホッパー付き: Interact 6 相手=トロッコ", func() { interact(6, hc) }},
			{"トロッコ: しゃがんで触る", func() { sneak(true); touch(cart); sneak(false) }},
			{"チェスト付きボート: しゃがんで触る", func() { sneak(true); touch(cb); sneak(false) }},
			{"チェスト付きボート: Interact 6 相手=ボート（乗らずに）", func() { interact(6, cb) }},
			{"チェスト付きボート: 触る（乗る）→ Interact 6 相手=ボート", func() { touch(cb); show("乗った", cb); interact(6, cb) }},
			{"チェスト付きボート: 乗ったまま Interact 6 相手=自分", func() { interact(6, me) }},
		} {
			fmt.Printf("[%s] ---- %s\n", name, c.tag)
			before := nOpen()
			c.f()
			mu.Lock()
			var got string
			if len(opens) > before {
				o := opens[len(opens)-1]
				got = fmt.Sprintf("開いた 種類=%d エンティティ=%s", o.ContainerType, nm(uid2rid[o.ContainerEntityUniqueID]))
			} else {
				got = "開かない"
			}
			mu.Unlock()
			fmt.Printf("[%s] 結果: %s → %s\n", name, c.tag, got)
			closeAll()
		}
		interact(3, cb)
		sneak(true)
		sneak(false)
		run(10)
		fmt.Printf("[%s] ALLEND\n", name)
	}()
}
