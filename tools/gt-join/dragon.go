package main

// エンダードラゴン戦の試験（dragon モード）と、ネザーの自然湧き（nspawn モード）。
// dragon: エンドへ → ドラゴンと水晶が出る・ボスバー → 水晶を 1 つ殴って壊す（爆発）→ 残りを /kill → サバイバルで台の近くに浮いて待つ（突っ込み・体力）
//   → /damage と /kill でドラゴンを倒す → 死ぬ絵（37）・経験値・出口ゲート・卵・ゲートウェイ → ゲートウェイで外へ行って戻る → 出口ゲートで地上へ。
//   KARO_DRAGON_AGAIN=1 なら「倒したあと起こし直した」確かめ: エンドへ行ってもドラゴンが出ず、出口ゲートが開いたまま。
// nspawn: ネザーへ → サバイバルで KARO_NSPAWN_SECS 秒（既定 40）待ち、湧いたモブの種類を数える。KARO_FORTRESS=1 なら足元のまわりをネザーレンガにする。

import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type dragonState struct {
	mu      sync.Mutex
	ents    map[uint64]string
	pos     map[uint64]mgl32.Vec3
	removed map[uint64]bool
	boss    []string
	events  map[int32]int // ActorEvent の種類 → 数
	blocks  map[[3]int32]uint32
	moved   []mgl32.Vec3 // MovePlayer の位置
	beams   int
	explode int
	health  []float32
}

func dragonTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), move func(mgl32.Vec3, ...int)) {
	st := &dragonState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, removed: map[uint64]bool{}, events: map[int32]int{}, blocks: map[[3]int32]uint32{}}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.pos[p.EntityRuntimeID] = p.Position
		case *packet.MoveActorAbsolute:
			if _, ok := st.ents[p.EntityRuntimeID]; ok {
				st.pos[p.EntityRuntimeID] = p.Position
			}
		case *packet.RemoveActor:
			st.removed[uint64(p.EntityUniqueID)] = true
		case *packet.BossEvent:
			st.boss = append(st.boss, fmt.Sprintf("ev=%d %q hp=%.3f", p.EventType, p.BossBarTitle, p.HealthPercentage))
		case *packet.ActorEvent:
			st.events[int32(p.EventType)]++
		case *packet.UpdateBlock:
			st.blocks[[3]int32{p.Position.X(), p.Position.Y(), p.Position.Z()}] = p.NewBlockRuntimeID
		case *packet.MovePlayer:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				st.moved = append(st.moved, p.Position)
			}
		case *packet.SetActorData:
			if v, ok := p.EntityMetadata[47]; ok {
				_ = v
				st.beams++
			}
		case *packet.LevelEvent:
			// 爆発は LevelEvent 2025（data = 強さ）＋ LevelEventGeneric 2026（BDS 1.26.66 の TNT で撮った形。PLAN.md「TNT の見た目」）
			if p.EventType == packet.LevelEventParticlesExplosion {
				st.explode++
			}
		case *packet.UpdateAttributes:
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" && p.EntityRuntimeID == gd.EntityRuntimeID {
					st.health = append(st.health, a.Value)
				}
			}
		}
	})
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	find := func(ty string) []uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		var v []uint64
		for r, t := range st.ents {
			if strings.Contains(t, ty) && !st.removed[r] {
				v = append(v, r)
			}
		}
		sort.Slice(v, func(i, j int) bool { return v[i] < v[j] })
		return v
	}
	waitFor := func(d time.Duration, f func() bool) bool {
		end := time.Now().Add(d)
		for time.Now().Before(end) {
			if f() {
				return true
			}
			time.Sleep(100 * time.Millisecond)
		}
		return f()
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		cmd("/gamerule sendcommandfeedback true")
		cmd("/difficulty normal")
		cmd("/gamemode creative")
		cmd("/execute in the_end run tp @s 100 50 0")
		cd := waitDim(name, 6*time.Second)
		if cd == nil || cd.Dimension != 2 {
			result(false, "エンドへ行く")
			return
		}
		time.Sleep(500 * time.Millisecond)
		move(mgl32.Vec3{100.5, 50 + 1.62, 0.5})
		if os.Getenv("KARO_DRAGON_AGAIN") != "" {
			time.Sleep(6 * time.Second)
			result(len(find("ender_dragon")) == 0, "倒したあとはドラゴンが出ない")
			cmd("/testforblock 1 63 0 end_portal") // 試験のワールドの台は y=63
			cmd("/testforblock 96 75 0 end_gateway")
			time.Sleep(1 * time.Second)
			fmt.Printf("[%s] ドラゴンの試験おわり\n", name)
			return
		}
		ok := waitFor(10*time.Second, func() bool { return len(find("ender_dragon")) == 1 && len(find("ender_crystal")) >= 1 })
		crystals := find("ender_crystal")
		result(ok, fmt.Sprintf("ドラゴン %d 体・水晶 %d 個が出た", len(find("ender_dragon")), len(crystals)))
		if !ok {
			return
		}
		dr := find("ender_dragon")[0]
		ok = waitFor(3*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return len(st.boss) > 0 })
		st.mu.Lock()
		result(ok, fmt.Sprintf("ボスバー %v", st.boss))
		p0 := st.pos[dr]
		st.mu.Unlock()
		time.Sleep(2 * time.Second)
		st.mu.Lock()
		p1 := st.pos[dr]
		st.mu.Unlock()
		result(p0.Sub(p1).Len() > 1, fmt.Sprintf("ドラゴンが飛ぶ %v → %v", p0, p1))
		// 水晶をひとつ殴る（そばの柱の上へ）
		c := crystals[0]
		st.mu.Lock()
		cp := st.pos[c]
		st.mu.Unlock()
		stand := mgl32.Vec3{cp[0] + 1.5, cp[1] + 1.62, cp[2]}
		cmd(fmt.Sprintf("/tp @s %.1f %.1f %.1f", stand[0], cp[1], stand[2]))
		time.Sleep(800 * time.Millisecond)
		move(stand)
		time.Sleep(200 * time.Millisecond)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: c, ActionType: protocol.UseItemOnEntityActionAttack, Position: stand,
		}})
		ok = waitFor(2*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return st.removed[c] && st.explode > 0 })
		result(ok, fmt.Sprintf("殴った水晶 %d が壊れて爆発（爆発 %d）", c, st.explode))
		// 回復の光線（SetActorData の 47）
		st.mu.Lock()
		fmt.Printf("[%s] 光線の更新 %d 回\n", name, st.beams)
		st.mu.Unlock()
		cmd("/kill @e[type=ender_crystal]")
		ok = waitFor(3*time.Second, func() bool { return len(find("ender_crystal")) == 0 })
		result(ok, fmt.Sprintf("/kill で残りの水晶が壊れる（残り %d・爆発 %d）", len(find("ender_crystal")), st.explode))
		// サバイバルで台の近くに浮いて 20 秒（突っ込み・降りる）
		cmd("/gamemode survival")
		cmd("/effect @s resistance 60 1 true")
		hover := mgl32.Vec3{3.5, 68 + 1.62, 0.5}
		cmd(fmt.Sprintf("/tp @s %.1f 68 %.1f", hover[0], hover[2]))
		time.Sleep(500 * time.Millisecond)
		minD := float32(1e9)
		for i := 0; i < 200; i++ {
			move(hover)
			st.mu.Lock()
			d := st.pos[dr].Sub(mgl32.Vec3{hover[0], hover[1] - 1.62, hover[2]}).Len()
			if d < minD {
				minD = d
			}
			if i%40 == 0 {
				fmt.Printf("[%s] ドラゴン %v（いちばん近づいた %.1f）\n", name, st.pos[dr], minD)
			}
			// 一度当たったら離れる（死なないように）
			hit := len(st.health) > 0 && st.health[len(st.health)-1] < 20
			st.mu.Unlock()
			if hit {
				break
			}
			time.Sleep(100 * time.Millisecond)
		}
		st.mu.Lock()
		hurt := len(st.health) > 0 && st.health[len(st.health)-1] < 20
		result(hurt, fmt.Sprintf("ドラゴンに当たると傷（いちばん近づいた %.1f・体力 %v）", minD, st.health))
		st.mu.Unlock()
		cmd("/effect @s instant_health 1 5 true")
		cmd("/gamemode creative")
		// 傷 → ボスバーの体力
		cmd("/damage @e[type=ender_dragon] 50")
		time.Sleep(1200 * time.Millisecond)
		st.mu.Lock()
		result(len(st.boss) > 1, fmt.Sprintf("傷でボスバーが減る %v", st.boss[len(st.boss)-1]))
		st.mu.Unlock()
		cmd("/kill @e[type=ender_dragon]")
		ok = waitFor(2*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return st.events[37] > 0 })
		result(ok, "死ぬ絵（ActorEvent 37）")
		ok = waitFor(14*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return st.removed[dr] })
		result(ok, "10 秒でドラゴンが消える")
		time.Sleep(1 * time.Second)
		result(len(find("xp_orb")) > 0, fmt.Sprintf("経験値のオーブ %d 個", len(find("xp_orb"))))
		// 卵の高さ（x=0,z=0 の更新でいちばん上）から出口ゲートの面
		st.mu.Lock()
		eggY := int32(-1000)
		for p := range st.blocks {
			if p[0] == 0 && p[2] == 0 && p[1] > eggY {
				eggY = p[1]
			}
		}
		_, gw := st.blocks[[3]int32{96, 75, 0}]
		st.mu.Unlock()
		py := eggY - 4
		fmt.Printf("[%s] 出口ゲートの面 y=%d\n", name, py)
		result(gw, "ゲートウェイ (96,75,0) が置かれた")
		cmd(fmt.Sprintf("/testforblock 0 %d 0 dragon_egg", eggY))
		cmd(fmt.Sprintf("/testforblock 1 %d 0 end_portal", py))
		cmd("/testforblock 96 75 0 end_gateway")
		time.Sleep(600 * time.Millisecond)
		// ゲートウェイで外へ
		st.mu.Lock()
		st.moved = nil
		st.mu.Unlock()
		gwPos := mgl32.Vec3{96.5, 75 + 1.62, 0.5}
		cmd("/tp @s 96.5 75 0.5")
		ok = waitFor(4*time.Second, func() bool {
			st.mu.Lock()
			defer st.mu.Unlock()
			for _, m := range st.moved {
				if m[0] > 900 {
					return true
				}
			}
			return false
		})
		st.mu.Lock()
		result(ok, fmt.Sprintf("ゲートウェイで外の島へ %v", st.moved))
		st.mu.Unlock()
		_ = gwPos
		var outer mgl32.Vec3
		st.mu.Lock()
		if len(st.moved) > 0 {
			outer = st.moved[len(st.moved)-1]
		}
		st.moved = nil
		st.mu.Unlock()
		if ok {
			for i := 0; i < 5; i++ {
				move(outer)
				time.Sleep(100 * time.Millisecond)
			}
			cmd(fmt.Sprintf("/testforblock %d 60 %d end_stone", int(outer[0]), int(outer[2])))
			// 帰りのゲートウェイ: 着いた所から中央の反対へ 3（入ったゲートウェイ 96,75,0 の向き = +x）
			gp := [3]int32{int32(outer[0]) + 3, 62, int32(outer[2])}
			fmt.Printf("[%s] 帰りのゲートウェイ %v\n", name, gp)
			cmd(fmt.Sprintf("/tp @s %d.5 62 %d.5", gp[0], gp[2]))
			ok = waitFor(4*time.Second, func() bool {
				st.mu.Lock()
				defer st.mu.Unlock()
				for _, m := range st.moved {
					if m[0] < 200 && m[0] > 30 {
						return true
					}
				}
				return false
			})
			st.mu.Lock()
			result(ok, fmt.Sprintf("帰りのゲートウェイで中央の島へ %v", st.moved))
			st.mu.Unlock()
		}
		// 出口ゲートへ
		in := mgl32.Vec3{1.5, float32(py) + 1.62, 0.5}
		cmd(fmt.Sprintf("/tp @s 1.5 %d 0.5", py))
		got := make(chan *packet.ChangeDimension, 1)
		go func() { got <- waitDim(name, 5*time.Second) }()
		var cd2 *packet.ChangeDimension
	wait:
		for {
			select {
			case cd2 = <-got:
				break wait
			case <-time.After(100 * time.Millisecond):
				move(in)
			}
		}
		result(cd2 != nil && cd2.Dimension == 0, "出口ゲートで地上へ")
		time.Sleep(1 * time.Second)
		fmt.Printf("[%s] ドラゴンの試験おわり\n", name)
	}()
}

func netherSpawnTest(name string, cmd func(string), move func(mgl32.Vec3, ...int)) {
	st := &dragonState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}, removed: map[uint64]bool{}}
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.AddActor); ok {
			st.mu.Lock()
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.mu.Unlock()
		}
	})
	go func() {
		time.Sleep(1500 * time.Millisecond)
		secs := 40
		if v := os.Getenv("KARO_NSPAWN_SECS"); v != "" {
			secs, _ = strconv.Atoi(v)
		}
		cmd("/gamerule sendcommandfeedback true")
		cmd("/difficulty normal")
		cmd("/gamerule domobspawning true")
		cmd("/gamemode creative")
		cmd("/execute in nether run tp @s 8 70 8")
		cd := waitDim(name, 6*time.Second)
		if cd == nil || cd.Dimension != 1 {
			fmt.Printf("[%s] 確認NG: ネザーへ行く\n", name)
			return
		}
		time.Sleep(500 * time.Millisecond)
		// 足場（ガラス）に立つ
		p := mgl32.Vec3{8.5, 71 + 1.62, 8.5}
		cmd("/fill 6 70 6 10 70 10 glass")
		if os.Getenv("KARO_FORTRESS") != "" {
			// 要塞の代わり: まわり 40〜44 ブロックの輪をネザーレンガの床（上 3 段は空気）にする
			for _, o := range [][2]int{{40, 0}, {-40, 0}, {0, 40}, {0, -40}} {
				x, z := 8+o[0], 8+o[1]
				cmd(fmt.Sprintf("/fill %d 60 %d %d 60 %d nether_brick", x-6, z-6, x+6, z+6))
				cmd(fmt.Sprintf("/fill %d 61 %d %d 64 %d air", x-6, z-6, x+6, z+6))
			}
		}
		cmd("/gamemode survival")
		cmd("/effect @s resistance 600 4 true")
		cmd("/effect @s fire_resistance 600 0 true")
		end := time.Now().Add(time.Duration(secs) * time.Second)
		for time.Now().Before(end) {
			move(p)
			time.Sleep(100 * time.Millisecond)
		}
		st.mu.Lock()
		n := map[string]int{}
		for _, t := range st.ents {
			n[t]++
		}
		st.mu.Unlock()
		fmt.Printf("[%s] ネザーで見えたエンティティ %v\n", name, n)
		mobs := 0
		for t, c := range n {
			if t != "minecraft:xp_orb" && t != "minecraft:item" {
				mobs += c
			}
		}
		if mobs > 0 {
			fmt.Printf("[%s] 確認OK: ネザーで %d 体湧いた\n", name, mobs)
		} else {
			fmt.Printf("[%s] 確認NG: ネザーで湧かない\n", name)
		}
	}()
}
