package main

// "fishev" モード: karo だけの釣りイベント（karo.beforeEvents.fishCatch・karo.afterEvents.fishCatch / fishCast / fishBite）の試験。
// 試験用パック script-pack/KaroScriptFish を入れたワールドで、fish.go と同じ池で釣り、パックが「KF:…」で返す文字と、飛んでくる物・経験値を見る。
//
//	N: そのまま → cast・bite・catchB・catch が出て、物と経験値が来る
//	C: /scriptevent kf:mode cancel → catchB は出るが catch は出ず、物も経験値も来ない
//	R: /scriptevent kf:mode rewrite → ダイヤ×3 が来て、経験値は来ない（catch も diamond×3 xp=0）
//
// 最後に「釣りイベント試験: …」を出す。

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

func fishEvTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), useAir func(byte, int32), itemID func(string) int32) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	var hookRID uint64
	bites := map[uint64]bool{}
	var caught, msgs []string
	orbs := 0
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
			case "minecraft:xp_orb":
				orbs++
			}
		case *packet.ActorEvent:
			if p.EntityRuntimeID == hookRID && p.EventType == 13 {
				bites[hookRID] = true
			}
		case *packet.AddItemActor:
			n := names[p.Item.Stack.NetworkID]
			caught = append(caught, fmt.Sprintf("%s×%d", strings.TrimPrefix(n, "minecraft:"), p.Item.Stack.Count))
			fmt.Printf("[%s] [FE %6d] 物 %s×%d\n", name, ms(), n, p.Item.Stack.Count)
		case *packet.Text:
			if i := strings.Index(p.Message, "KF:"); i >= 0 {
				m := p.Message[i+3:]
				msgs = append(msgs, m)
				fmt.Printf("[%s] [FE %6d] %s\n", name, ms(), m)
			}
		}
	})
	tick := uint64(3000)
	at := func(pos mgl32.Vec3, n int) {
		for i := 0; i < n; i++ {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Pitch: 35, Yaw: 0, HeadYaw: 0, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}
	rod := itemID("minecraft:fishing_rod")
	cur := func() uint64 { mu.Lock(); defer mu.Unlock(); return hookRID }
	bit := func(r uint64) bool { mu.Lock(); defer mu.Unlock(); return bites[r] }
	snap := func() (int, int, int) { mu.Lock(); defer mu.Unlock(); return len(caught), orbs, len(msgs) }
	since := func(i int) []string { mu.Lock(); defer mu.Unlock(); return append([]string(nil), msgs[i:]...) }
	items := func(i int) []string { mu.Lock(); defer mu.Unlock(); return append([]string(nil), caught[i:]...) }
	has := func(l []string, pre string) string {
		for _, m := range l {
			if strings.HasPrefix(m, pre) {
				return m
			}
		}
		return ""
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule domobspawning false")
	cmd("/gamemode survival")
	cmd("/clear")
	cmd("/time set day")
	cmd("/weather clear")
	cmd("/fill 36 59 15004 60 59 15026 stone")
	cmd("/fill 36 60 15004 60 66 15026 air")
	cmd("/fill 45 60 15013 55 61 15023 stone")
	cmd("/fill 46 60 15014 54 61 15022 air")
	cmd("/fill 46 60 15014 54 60 15022 water")
	time.Sleep(1000 * time.Millisecond)
	cmd("/give @s fishing_rod")
	time.Sleep(400 * time.Millisecond)
	hold(0)
	cmd("/enchant @s lure 3")
	time.Sleep(300 * time.Millisecond)
	cmd("/tp @s 50.5 62 15013.5 0 35")
	time.Sleep(1500 * time.Millisecond)
	stand := mgl32.Vec3{50.5, 62 + 1.62, 15013.5}
	at(stand, 20)
	// 1 回釣る: 投げて、かかったら巻き、そのあいだに来た物・経験値・KF の文字を返す
	fish := func(label string) (bool, []string, []string, int) {
		before := cur()
		_, _, m0 := snap()
		useAir(0, rod)
		at(stand, 4)
		for i := 0; i < 60 && cur() == before; i++ {
			at(stand, 1)
		}
		r := cur()
		if r == before {
			fmt.Printf("[%s] [FE %6d] %s: 浮きが出ない\n", name, ms(), label)
			return false, nil, nil, 0
		}
		dl := time.Now().Add(25 * time.Second)
		for time.Now().Before(dl) && !bit(r) {
			at(stand, 1)
		}
		if !bit(r) {
			useAir(0, rod)
			at(stand, 4)
			fmt.Printf("[%s] [FE %6d] %s: かからなかった\n", name, ms(), label)
			return false, nil, nil, 0
		}
		n0, o0, _ := snap()
		useAir(0, rod)
		at(stand, 20)
		_, o1, _ := snap()
		return true, items(n0), since(m0), o1 - o0
	}
	ok := map[string]bool{}
	var line []string
	// N: そのまま
	{
		got, it, m, xo := fish("N")
		fmt.Printf("[%s] [FE %6d] N: 物 %v 経験値の玉 %d 文字 %q\n", name, ms(), it, xo, m)
		ok["N cast・bite・catchB・catch と物・経験値"] = got && has(m, "cast "+name+" minecraft:fishing_hook") != "" && has(m, "bite ") != "" && has(m, "catchB ") != "" && has(m, "catch ") != "" && len(it) == 1 && xo > 0
		if c := has(m, "catch "); c != "" && len(it) == 1 {
			ok["N catch の物が届いた物と同じ"] = strings.Contains(c, "minecraft:"+strings.Replace(it[0], "×", "x", 1))
		}
	}
	// C: 取り消し
	cmd("/scriptevent kf:mode cancel")
	at(stand, 6)
	{
		got, it, m, xo := fish("C")
		fmt.Printf("[%s] [FE %6d] C: 物 %v 経験値の玉 %d 文字 %q\n", name, ms(), it, xo, m)
		ok["C 取り消すと何も来ない"] = got && has(m, "catchB ") != "" && has(m, "catch ") == "" && len(it) == 0 && xo == 0
	}
	// R: 書き換え
	cmd("/scriptevent kf:mode rewrite")
	at(stand, 6)
	{
		got, it, m, xo := fish("R")
		fmt.Printf("[%s] [FE %6d] R: 物 %v 経験値の玉 %d 文字 %q\n", name, ms(), it, xo, m)
		ok["R ダイヤ×3・経験値 0"] = got && len(it) == 1 && it[0] == "diamond×3" && xo == 0 && strings.Contains(has(m, "catch "), "minecraft:diamondx3 xp=0")
	}
	cmd("/scriptevent kf:mode none")
	all := true
	for k, v := range ok {
		line = append(line, fmt.Sprintf("%s=%v", k, v))
		all = all && v
	}
	fmt.Printf("[%s] 釣りイベント試験: %s → %s\n", name, strings.Join(line, " "), map[bool]string{true: "OK", false: "NG"}[all])
}
