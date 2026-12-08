package main

// "pickcap" モード: 落ちた物を拾う範囲・待ち時間と、/replaceitem entity で防具立てに着せるときのパケットを書き出す。
// BDS（KARO_RAKNET=1）と karo-server の両方に入って見比べるための道具（standcap.go と同じ書き出し）。
//   待ち時間: 足元に物を落として（真上のブロックを destroy）出てから拾うまでの時間。防具立てを壊したときの物も。
//   範囲: 遠くに落として止まるのを待ち、0.05 ずつ近づいて、拾われたときの自分と物の位置の差を書く（横・上・下）。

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

func pickCapture(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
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
	var mu sync.Mutex
	itemPos := map[uint64]mgl32.Vec3{}
	born := map[uint64]time.Time{}
	taken := map[uint64]time.Time{}
	var lastItem uint64
	home := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	standing := home
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddItemActor:
			itemPos[p.EntityRuntimeID] = p.Position
			born[p.EntityRuntimeID] = time.Now()
			lastItem = p.EntityRuntimeID
		case *packet.MoveActorAbsolute:
			if _, ok := itemPos[p.EntityRuntimeID]; ok {
				itemPos[p.EntityRuntimeID] = p.Position
			}
		case *packet.MoveActorDelta:
			if q, ok := itemPos[p.EntityRuntimeID]; ok {
				if v, ok := p.PositionX.Value(); ok {
					q[0] = v
				}
				if v, ok := p.PositionY.Value(); ok {
					q[1] = v
				}
				if v, ok := p.PositionZ.Value(); ok {
					q[2] = v
				}
				itemPos[p.EntityRuntimeID] = q
			}
		case *packet.TakeItemActor:
			if _, ok := taken[p.ItemEntityRuntimeID]; !ok {
				taken[p.ItemEntityRuntimeID] = time.Now()
				q := itemPos[p.ItemEntityRuntimeID]
				feet := standing.Sub(mgl32.Vec3{0, 1.62, 0})
				d := q.Sub(feet)
				tcapLog("拾った item=%d 出てから %dms 物-足 = (%.3f, %.3f, %.3f) 足=%v 物=%v", p.ItemEntityRuntimeID,
					time.Since(born[p.ItemEntityRuntimeID]).Milliseconds(), d[0], d[1], d[2], feet, q)
			}
		case *packet.MovePlayer:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				standing = p.Position
			}
		}
	})
	tick := uint64(5000)
	go func() {
		for {
			mu.Lock()
			tick++
			pos := standing
			mu.Unlock()
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount),
				InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: mgl32.Vec3{0, 0, 1}})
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
	setPos := func(p mgl32.Vec3) {
		mu.Lock()
		standing = p
		mu.Unlock()
	}
	clear := func() {
		setPos(home)
		cmd(fmt.Sprintf("/tp @s %.3f %.3f %.3f", home[0], home[1]-1.62, home[2]))
		cmd("/kill @e[type=armor_stand]")
		cmd("/kill @e[type=item]")
		cmd(fmt.Sprintf("/fill %s %s stone", at(-4, -2, -4), at(10, -1, 10)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-4, 0, -4), at(10, 5, 10)))
		cmd("/clear @s")
		time.Sleep(1000 * time.Millisecond)
	}
	newest := func() uint64 {
		mu.Lock()
		defer mu.Unlock()
		return lastItem
	}
	wasTaken := func(r uint64) bool {
		mu.Lock()
		defer mu.Unlock()
		_, ok := taken[r]
		return ok
	}
	// 物を (dx,dy,dz) のブロックを壊して落とす。出た物の rid を返す
	drop := func(dx, dy, dz int32) uint64 {
		before := newest()
		cmd("/setblock " + at(dx, dy, dz) + " dirt")
		time.Sleep(150 * time.Millisecond)
		cmd("/setblock " + at(dx, dy, dz) + " air destroy")
		for i := 0; i < 30; i++ {
			time.Sleep(50 * time.Millisecond)
			if r := newest(); r != before {
				return r
			}
		}
		tcapLog("物が出ない")
		return 0
	}
	go pickRun(cmd, drop, clear, phase, quiet, wasTaken, newest, setPos, &mu, itemPos, born, taken, &standing, home, bx, by, bz)
}

func pickRun(cmd func(string), drop func(dx, dy, dz int32) uint64, clear func(), phase func(string), quiet func(), wasTaken func(uint64) bool,
	newest func() uint64, setPos func(mgl32.Vec3), mu *sync.Mutex, itemPos map[uint64]mgl32.Vec3, born, taken map[uint64]time.Time,
	standing *mgl32.Vec3, home mgl32.Vec3, bx, by, bz int32) {
	at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
	tcap.start = time.Now()
	time.Sleep(1500 * time.Millisecond)
	cmd("/difficulty peaceful")
	cmd("/gamerule domobspawning false")
	cmd("/kill @e[type=!player]")
	cmd("/effect @s resistance 600 255 true")
	// KARO_PICK_ONLY: w=待ち時間 s=防具立ての物 r=範囲 i=replaceitem（無ければ全部）
	only := os.Getenv("KARO_PICK_ONLY")
	want := func(k string) bool { return only == "" || strings.Contains(only, k) }
	// 待ち時間
	cmd("/gamemode survival")
	cmd("/gamerule dotiledrops true")
	cmd("/gamerule doentitydrops true")
	for _, c := range [][3]int32{{0, 2, 0}, {0, 0, 1}, {1, 0, 0}, {0, 0, 2}} {
		if !want("w") {
			break
		}
		clear()
		phase(fmt.Sprintf("待ち: ブロック %v を壊して落とす", c))
		r := drop(c[0], c[1], c[2])
		time.Sleep(4000 * time.Millisecond)
		if !wasTaken(r) {
			mu.Lock()
			tcapLog("4 秒拾わない item=%d 位置 %v", r, itemPos[r])
			mu.Unlock()
		}
		quiet()
	}
	// 防具立てを壊したときの物
	for _, dz := range []int32{1, 2} {
		if !want("s") {
			break
		}
		clear()
		phase(fmt.Sprintf("待ち: 防具立て %d 先を壊す", dz))
		before := newest()
		cmd(fmt.Sprintf("/summon armor_stand %d.5 %d %d.5 180 0", bx, by, bz+dz))
		time.Sleep(700 * time.Millisecond)
		cmd("/damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
		time.Sleep(100 * time.Millisecond)
		cmd("/damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
		time.Sleep(5000 * time.Millisecond)
		mu.Lock()
		for r, b := range born {
			if r > before {
				_, ok := taken[r]
				tcapLog("防具立ての物 item=%d 拾った=%v 位置 %v（出て %dms）", r, ok, itemPos[r], time.Since(b).Milliseconds())
			}
		}
		mu.Unlock()
		quiet()
	}
	// 範囲: 物を止めてから近づく。dir = 近づく向き、dy = 物を置く高さ（柱の上・穴の中）
	approach := func(title string, dirX, dirZ float32, pillar int32) {
		clear()
		// 6 先に落とす（物の下を柱か穴にする）
		tx, tz := int32(dirX*6), int32(dirZ*6)
		if pillar > 0 {
			// 3x3 の台（物が転がり落ちないように）
			cmd(fmt.Sprintf("/fill %s %s stone", at(tx-1, 0, tz-1), at(tx+1, pillar-1, tz+1)))
		} else if pillar < 0 {
			cmd(fmt.Sprintf("/fill %s %s air", at(tx-1, pillar, tz-1), at(tx+1, -1, tz+1)))
		}
		time.Sleep(300 * time.Millisecond)
		phase("範囲: " + title)
		r := drop(tx, pillar+1, tz)
		time.Sleep(3000 * time.Millisecond)
		mu.Lock()
		q := itemPos[r]
		mu.Unlock()
		tcapLog("止まった物 %v", q)
		p := home
		for i := 0; i < 160 && !wasTaken(r); i++ {
			p = p.Add(mgl32.Vec3{dirX * 0.05, 0, dirZ * 0.05})
			// 柱にぶつからないよう、柱の手前 0.31 で止まる
			if pillar > 0 && (dirZ != 0 && p[2]+0.31 > float32(bz+tz-1) || dirX != 0 && p[0]+0.31 > float32(bx+tx-1)) {
				break
			}
			setPos(p)
			// 自分で動くと BDS が受け付けないので /tp で寄る（MovePlayer で返ってくる）
			cmd(fmt.Sprintf("/tp @s %.3f %.3f %.3f", p[0], p[1]-1.62, p[2]))
			time.Sleep(150 * time.Millisecond)
		}
		time.Sleep(500 * time.Millisecond)
		if !wasTaken(r) {
			mu.Lock()
			tcapLog("拾えなかった 物 %v 足 %v", itemPos[r], (*standing).Sub(mgl32.Vec3{0, 1.62, 0}))
			mu.Unlock()
		}
		quiet()
	}
	if want("r") {
		approach("+z へ平らに", 0, 1, 0)
		approach("+x へ平らに", 1, 0, 0)
		approach("+z 物は 1 段上", 0, 1, 1)
		approach("+z 物は 2 段上", 0, 1, 2)
		approach("+z 物は 3 段上", 0, 1, 3)
		approach("+z 物は 1 段下の穴", 0, 1, -1)
		approach("+z 物は 2 段下の穴", 0, 1, -2)
	}
	// 高さ: 物を厚みのあるブロックの上に置き、自分は 2 段の穴の底（上）か床（下: 物は 1 段の穴の中）から 1 マス横で待つ
	vert := func(title, block string, up bool) {
		clear()
		if up {
			cmd(fmt.Sprintf("/fill %s %s %s", at(-2, 0, 1), at(2, 0, 5), block))
		} else {
			cmd(fmt.Sprintf("/fill %s %s %s", at(-2, -1, 1), at(2, -1, 5), block))
		}
		time.Sleep(300 * time.Millisecond)
		phase("高さ: " + title)
		r := drop(0, 2, 3)
		time.Sleep(3000 * time.Millisecond)
		mu.Lock()
		q := itemPos[r]
		mu.Unlock()
		cx, cz := int32(math.Floor(float64(q[0])))-bx, int32(math.Floor(float64(q[2])))-bz
		px := float32(math.Max(math.Min(float64(q[0]), float64(bx+cx)+0.7), float64(bx+cx)+0.3))
		pz := float32(bz+cz-1) + 0.7
		var feet float32
		if up {
			cmd(fmt.Sprintf("/setblock %s stone", at(cx, -3, cz-1)))
			cmd(fmt.Sprintf("/fill %s %s air", at(cx, -2, cz-1), at(cx, 1, cz-1)))
			feet = float32(by - 2)
		} else {
			cmd(fmt.Sprintf("/setblock %s stone", at(cx, -1, cz-1)))
			cmd(fmt.Sprintf("/fill %s %s air", at(cx, 0, cz-1), at(cx, 1, cz-1)))
			feet = float32(by)
		}
		time.Sleep(300 * time.Millisecond)
		tcapLog("止まった物 %v → 自分 (%.2f, %.2f, %.2f) 物-足 = (%.3f, %.3f, %.3f)", q, px, feet, pz, q[0]-px, q[1]-feet, q[2]-pz)
		setPos(mgl32.Vec3{px, feet + 1.62, pz})
		cmd(fmt.Sprintf("/tp @s %.3f %.3f %.3f", px, feet, pz))
		time.Sleep(2000 * time.Millisecond)
		if !wasTaken(r) {
			tcapLog("拾えなかった")
		}
		quiet()
	}
	if want("v") {
		vert("上 カーペット(0.0625)", "white_carpet", true)
		vert("上 トラップドア(0.1875)", "spruce_trapdoor", true)
		vert("上 日照センサー(0.375)", "daylight_detector", true)
		vert("上 ハーフ(0.5)", "smooth_stone_slab", true)
		vert("下 ハーフ(0.5)", "smooth_stone_slab", false)
		vert("下 日照センサー(0.375)", "daylight_detector", false)
		vert("下 トラップドア(0.1875)", "spruce_trapdoor", false)
		vert("下 カーペット(0.0625)", "white_carpet", false)
	}
	if !want("i") {
		quiet()
		tcapLog("おわり")
		time.Sleep(500 * time.Millisecond)
		os.Exit(0)
	}
	// /replaceitem entity で防具立てに着せる
	clear()
	phase("replaceitem entity 防具立て")
	cmd(fmt.Sprintf("/summon armor_stand %d.5 %d %d.5 180 0", bx, by, bz+2))
	time.Sleep(700 * time.Millisecond)
	for _, c := range []string{
		"slot.armor.head 0 diamond_helmet",
		"slot.armor.chest 0 iron_chestplate",
		"slot.armor.legs 0 golden_leggings",
		"slot.armor.feet 0 leather_boots",
		"slot.weapon.mainhand 0 diamond_sword",
		"slot.weapon.offhand 0 shield",
		"slot.armor.head 1 diamond_helmet",
		"slot.armor 2 chainmail_leggings",
		"slot.armor 4 chainmail_leggings",
		"slot.hotbar 0 stone",
		"slot.armor.head 0 keep stone",
		"slot.armor.head 0 dirt 5",
		"slot.armor.chest 0 air",
	} {
		tcapLog("→ /replaceitem entity @e[type=armor_stand] %s", c)
		cmd("/replaceitem entity @e[type=armor_stand] " + c)
		time.Sleep(500 * time.Millisecond)
	}
	tcapLog("→ /replaceitem entity @e[type=pig] (豚の手)")
	cmd(fmt.Sprintf("/summon pig %d.5 %d %d.5", bx+2, by, bz+2))
	time.Sleep(500 * time.Millisecond)
	cmd("/replaceitem entity @e[type=pig] slot.weapon.mainhand 0 diamond_sword")
	time.Sleep(300 * time.Millisecond)
	cmd("/replaceitem entity @e[type=pig] slot.armor.head 0 diamond_helmet")
	time.Sleep(500 * time.Millisecond)
	tcapLog("→ 壊して落ちる物")
	cmd("/damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
	time.Sleep(100 * time.Millisecond)
	cmd("/damage @e[type=armor_stand,c=1] 1 entity_attack entity @s")
	time.Sleep(1500 * time.Millisecond)
	quiet()
	clear()
	cmd("/kill @e[type=pig]")
	tcapLog("おわり")
	time.Sleep(500 * time.Millisecond)
	os.Exit(0)
}
