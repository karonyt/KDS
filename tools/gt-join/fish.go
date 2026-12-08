package main

// "fish" モード: 釣りの試験（src/game/mobs/fishing.rs）。サバイバルで、石の枠に水を張った池（x 46〜54・z 15014〜15022・y 60）を作り、
//
//	A: 入れ食い III の竿を池へ投げ、ActorEvent 13（かかった）が来たらすぐ巻く → 物が飛んでくる・経験値・耐久 1（3 回）
//	B: かかる前に巻く → 何も出ない・耐久そのまま
//	C: 投げてから持ち替える → 浮きが消える
//	D: 投げて 40 ブロック離れる → 浮きが消える
//	E: 池の外の床でブタへ投げて付け、巻く → ブタが引き寄せられる（SetActorMotion）・耐久 5
//
// 最後に「釣り試験: …」を出す。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func fishTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), useAir func(byte, int32), itemID func(string) int32) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	var hookRID uint64
	hookGone := map[uint64]bool{}
	bites := map[uint64]bool{}
	var caught []string
	orbs := 0
	pigRID := uint64(0)
	pigPulled := false
	var lastDamage int32 = 0
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			switch p.EntityType {
			case "minecraft:fishing_hook":
				hookRID = p.EntityRuntimeID
				fmt.Printf("[%s] [F %6d] 浮きが出た rid=%d 位置 %v 速さ %v 持ち主 %v\n", name, ms(), p.EntityRuntimeID, p.Position, p.Velocity, p.EntityMetadata[protocol.EntityDataKeyOwner])
			case "minecraft:xp_orb":
				orbs++
			case "minecraft:pig":
				pigRID = p.EntityRuntimeID
			}
		case *packet.ActorEvent:
			if p.EntityRuntimeID == hookRID && p.EventType == 13 {
				bites[hookRID] = true
				fmt.Printf("[%s] [F %6d] かかった（ActorEvent 13）\n", name, ms())
			}
		case *packet.RemoveActor:
			if uint64(p.EntityUniqueID) == hookRID {
				hookGone[hookRID] = true
				fmt.Printf("[%s] [F %6d] 浮きが消えた\n", name, ms())
			}
		case *packet.AddItemActor:
			n := names[p.Item.Stack.NetworkID]
			caught = append(caught, fmt.Sprintf("%s×%d", strings.TrimPrefix(n, "minecraft:"), p.Item.Stack.Count))
			fmt.Printf("[%s] [F %6d] 釣れた物 %s×%d nbt=%v 速さ %v\n", name, ms(), n, p.Item.Stack.Count, p.Item.Stack.NBTData, p.Velocity)
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == pigRID && pigRID != 0 {
				pigPulled = true
				fmt.Printf("[%s] [F %6d] ブタが引かれた %v\n", name, ms(), p.Velocity)
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.Slot == 0 && names[p.NewItem.Stack.NetworkID] == "minecraft:fishing_rod" {
				d, _ := p.NewItem.Stack.NBTData["Damage"].(int32)
				lastDamage = d
				fmt.Printf("[%s] [F %6d] 竿の耐久 Damage=%d\n", name, ms(), d)
			}
		}
	})
	tick := uint64(3000)
	at := func(pos mgl32.Vec3, pitch, yaw float32, n int) {
		for i := 0; i < n; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Pitch: pitch, Yaw: yaw, HeadYaw: yaw, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}
	rod := itemID("minecraft:fishing_rod")
	cur := func() uint64 { mu.Lock(); defer mu.Unlock(); return hookRID }
	gone := func(r uint64) bool { mu.Lock(); defer mu.Unlock(); return hookGone[r] }
	bit := func(r uint64) bool { mu.Lock(); defer mu.Unlock(); return bites[r] }
	dmg := func() int32 { mu.Lock(); defer mu.Unlock(); return lastDamage }
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule commandblocksenabled false")
	cmd("/gamerule domobspawning false")
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/time set day")
	cmd("/weather clear")
	cmd("/fill 36 58 15004 60 58 15026 allow")
	cmd("/fill 36 59 15004 60 59 15026 stone")
	cmd("/fill 36 60 15004 60 66 15026 air")
	cmd("/fill 45 60 15013 55 61 15023 stone")
	cmd("/fill 46 60 15014 54 61 15022 air")
	cmd("/fill 46 60 15014 54 60 15022 water")
	time.Sleep(1000 * time.Millisecond)
	cmd("/give @s fishing_rod")
	cmd("/give @s stick")
	time.Sleep(400 * time.Millisecond)
	hold(0)
	cmd("/enchant @s lure 3")
	time.Sleep(300 * time.Millisecond)
	stand := mgl32.Vec3{50.5, 62 + 1.62, 15013.5}
	at(stand, 35, 0, 4)
	ok := map[string]bool{}
	// A: かかったら巻く（3 回）
	got := 0
	for try := 0; try < 3; try++ {
		before := cur()
		useAir(0, rod)
		at(stand, 35, 0, 4)
		r := cur()
		if r == before {
			fmt.Printf("[%s] [F %6d] A: 浮きが出ない\n", name, ms())
			continue
		}
		dl := time.Now().Add(25 * time.Second)
		for time.Now().Before(dl) && !bit(r) && !gone(r) {
			at(stand, 35, 0, 1)
		}
		if !bit(r) {
			fmt.Printf("[%s] [F %6d] A: 25 秒かからなかった\n", name, ms())
			useAir(0, rod)
			at(stand, 35, 0, 4)
			continue
		}
		mu.Lock()
		n0, o0 := len(caught), orbs
		mu.Unlock()
		d0 := dmg()
		useAir(0, rod)
		at(stand, 35, 0, 10)
		mu.Lock()
		n1, o1 := len(caught), orbs
		mu.Unlock()
		fmt.Printf("[%s] [F %6d] A%d: 物 %d→%d 経験値 %d→%d 耐久 %d→%d 消えた %v\n", name, ms(), try+1, n0, n1, o0, o1, d0, dmg(), gone(r))
		if n1 > n0 && o1 > o0 && gone(r) && dmg() == d0+1 {
			got++
		}
	}
	ok["A かかって釣れる"] = got == 3
	// B: すぐ巻く → 何も出ない・耐久そのまま
	{
		mu.Lock()
		n0 := len(caught)
		mu.Unlock()
		d0 := dmg()
		useAir(0, rod)
		at(stand, 35, 0, 30)
		r := cur()
		useAir(0, rod)
		at(stand, 35, 0, 6)
		mu.Lock()
		n1 := len(caught)
		mu.Unlock()
		fmt.Printf("[%s] [F %6d] B: 物 %d→%d 耐久 %d→%d 消えた %v\n", name, ms(), n0, n1, d0, dmg(), gone(r))
		ok["B かかる前は何も無し"] = n1 == n0 && dmg() == d0 && gone(r) && !bit(r)
	}
	// C: 持ち替え
	{
		useAir(0, rod)
		at(stand, 35, 0, 10)
		r := cur()
		hold(1)
		at(stand, 35, 0, 6)
		fmt.Printf("[%s] [F %6d] C: 持ち替えて消えた %v\n", name, ms(), gone(r))
		ok["C 持ち替えで消える"] = gone(r)
		hold(0)
		at(stand, 35, 0, 3)
	}
	// D: 離れる
	{
		useAir(0, rod)
		at(stand, 35, 0, 10)
		r := cur()
		far := mgl32.Vec3{50.5, 62 + 1.62, 15013.5 - 40}
		cmd("/tp @s 50.5 62 14973.5")
		at(far, 35, 0, 8)
		fmt.Printf("[%s] [F %6d] D: 40 離れて消えた %v\n", name, ms(), gone(r))
		ok["D 32 より離れると消える"] = gone(r)
	}
	// E: ブタに付けて引く
	{
		cmd("/tp @s 40.5 60 15006.5")
		cmd("/summon pig 40.5 60 15009.5")
		p := mgl32.Vec3{40.5, 60 + 1.62, 15006.5}
		at(p, 15, 0, 10)
		d0 := dmg()
		useAir(0, rod)
		at(p, 15, 0, 12)
		r := cur()
		useAir(0, rod)
		at(p, 15, 0, 6)
		mu.Lock()
		pulled := pigPulled
		mu.Unlock()
		fmt.Printf("[%s] [F %6d] E: ブタが引かれた %v 耐久 %d→%d 消えた %v\n", name, ms(), pulled, d0, dmg(), gone(r))
		ok["E ブタを引く・耐久 5"] = pulled && dmg() == d0+5
	}
	mu.Lock()
	fmt.Printf("[%s] 釣れた物: %s\n", name, strings.Join(caught, " "))
	mu.Unlock()
	pass := 0
	for k, v := range ok {
		fmt.Printf("[%s] 釣り試験: %s → %v\n", name, k, v)
		if v {
			pass++
		}
	}
	fmt.Printf("[%s] 釣り試験: %d/%d OK\n", name, pass, len(ok))
}
