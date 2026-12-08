package main

// 次元ごとのレッドストーン・ホッパーと、光・バイオームの自然湧きの試験（KARO の redstone/mod.rs・blocks/hopper.rs・mobs/light.rs）。
//   rsnether: ネザー（8,70,8）とエンド（100,80,0）で、それぞれ
//     赤石ブロックの隣のランプが点く → 外すと消える。
//     チェスト（鉄 3）→ ホッパー（下向き）→ チェスト: 上が空になり、下に入る（/replaceitem … keep が通るか断られるかで見る）。
//     地上の同じ位置にランプを置いておき、点かないこと（次元が混ざらない）。
//   light: 夜・晴れ・ふつうの難しさで、空中（y 200）に 91×91 の石の床を作る。プレイヤーの西半分（x < px - 4）は
//     床にグロウストーンを 10 マスおきに埋めて明るく、東半分は暗いまま。40 秒立って、湧いた敵（AddActor）の位置を数える。
//     明るい側 0・暗い側 1 以上で OK。KARO_LIGHT_SECS で秒数を変える。
//     KARO_LIGHT_AT="x,z" があれば、その場所（砂漠など）でも同じ床を作って湧いた種類を出す（ハスクが出るか）。

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
)

type dimTestState struct {
	mu      sync.Mutex
	outputs []bool
	msgs    []string
	ents    map[uint64]string
	pos     map[uint64]mgl32.Vec3
}

func dimLightTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string, move func(mgl32.Vec3, ...int)) {
	st := &dimTestState{ents: map[uint64]string{}, pos: map[uint64]mgl32.Vec3{}}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, m.Success)
				st.msgs = append(st.msgs, m.Message+" "+strings.Join(m.Parameters, ","))
			}
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.pos[p.EntityRuntimeID] = p.Position
		}
	})
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(120 * time.Millisecond)
	}
	cmdOK := func(line string) (bool, string) {
		st.mu.Lock()
		n := len(st.outputs)
		st.mu.Unlock()
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		for i := 0; i < 30; i++ {
			time.Sleep(100 * time.Millisecond)
			st.mu.Lock()
			if len(st.outputs) > n {
				ok, msg := st.outputs[n], st.msgs[n]
				st.mu.Unlock()
				return ok, msg
			}
			st.mu.Unlock()
		}
		return false, "返事なし"
	}
	nOK, nNG := 0, 0
	result := func(ok bool, what string) {
		if ok {
			nOK++
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			nNG++
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	// 待つ間も立っている（移動を送り続ける）
	stand := func(p mgl32.Vec3, d time.Duration) {
		end := time.Now().Add(d)
		for time.Now().Before(end) {
			move(p)
			time.Sleep(100 * time.Millisecond)
		}
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule sendcommandfeedback true")
	cmd("/gamemode creative")
	if mode == "rsnether" {
		// 地上の同じ位置（ネザーの 8,70,8 の東 2）にランプ。ネザーの赤石で点いたらおかしい
		cmd("/setblock 10 70 8 redstone_lamp")
		for _, d := range []struct {
			dim  int32
			name string
			x    int32
			y    int32
			z    int32
		}{{1, "nether", 8, 70, 8}, {2, "the_end", 100, 80, 0}} {
			cmd(fmt.Sprintf("/execute in %s run tp @s %d %d %d", d.name, d.x, d.y+1, d.z))
			cd := waitDim(name, 6*time.Second)
			if cd == nil || cd.Dimension != d.dim {
				result(false, d.name+" へ行く")
				continue
			}
			p := mgl32.Vec3{float32(d.x) + 0.5, float32(d.y) + 1.62, float32(d.z) + 0.5}
			stand(p, 1500*time.Millisecond)
			x, y, z := d.x, d.y, d.z
			at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", x+dx, y+dy, z+dz) }
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-4, y-1, z-4, x+4, y+4, z+4))
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d glass", x-4, y-1, z-4, x+4, y-1, z+4))
			// ランプ
			cmd("/setblock " + at(2, 0, 0) + " redstone_lamp")
			stand(p, 300*time.Millisecond)
			cmd("/setblock " + at(2, 0, 1) + " redstone_block")
			stand(p, 1000*time.Millisecond)
			ok, msg := cmdOK("/testforblock " + at(2, 0, 0) + " lit_redstone_lamp")
			result(ok, d.name+": 赤石ブロックでランプが点く "+msg)
			cmd("/setblock " + at(2, 0, 1) + " air")
			stand(p, 1000*time.Millisecond)
			ok, msg = cmdOK("/testforblock " + at(2, 0, 0) + " redstone_lamp")
			result(ok, d.name+": 外すとランプが消える "+msg)
			// 赤石の粉の線: レバー代わりの赤石ブロック → 粉 3 → ランプ
			cmd(fmt.Sprintf("/fill %d %d %d %d %d %d redstone_wire", x-1, y, z+3, x+1, y, z+3))
			cmd("/setblock " + at(2, 0, 3) + " redstone_lamp")
			stand(p, 300*time.Millisecond)
			cmd("/setblock " + at(-2, 0, 3) + " redstone_block")
			stand(p, 1000*time.Millisecond)
			ok, msg = cmdOK("/testforblock " + at(2, 0, 3) + " lit_redstone_lamp")
			result(ok, d.name+": 赤石の粉 3 マスでランプが点く "+msg)
			// ホッパー: 上のチェスト → ホッパー（下向き）→ 下のチェスト
			cmd("/setblock " + at(-2, 2, 0) + " chest")
			cmd("/setblock " + at(-2, 1, 0) + " hopper")
			cmd("/setblock " + at(-2, 0, 0) + " chest")
			stand(p, 300*time.Millisecond)
			cmd("/replaceitem block " + at(-2, 2, 0) + " slot.container 0 iron_ingot 3")
			stand(p, 3000*time.Millisecond)
			ok, msg = cmdOK("/replaceitem block " + at(-2, 2, 0) + " slot.container 0 keep dirt 1")
			result(ok, d.name+": ホッパーが上のチェストから全部取った（空き） "+msg)
			ok, msg = cmdOK("/replaceitem block " + at(-2, 0, 0) + " slot.container 0 keep dirt 1")
			result(!ok, d.name+": 下のチェストに入った（keep が断られる） "+msg)
			// 赤石ブロックで止まる: 上のチェストを空けて鉄を入れ直し、ホッパーの隣に赤石ブロック
			cmd("/replaceitem block " + at(-2, 2, 0) + " slot.container 0 air")
			cmd("/setblock " + at(-3, 1, 0) + " redstone_block")
			stand(p, 300*time.Millisecond)
			cmd("/replaceitem block " + at(-2, 2, 0) + " slot.container 1 gold_ingot 2")
			stand(p, 2000*time.Millisecond)
			ok, msg = cmdOK("/replaceitem block " + at(-2, 2, 0) + " slot.container 1 keep dirt 1")
			result(!ok, d.name+": 信号の来たホッパーは止まる（金が残る） "+msg)
		}
		cmd("/execute in overworld run tp @s 8 72 8")
		cd := waitDim(name, 6*time.Second)
		if cd == nil || cd.Dimension != 0 {
			result(false, "地上へ戻る")
		} else {
			stand(mgl32.Vec3{8.5, 73.62, 8.5}, 1000*time.Millisecond)
			ok, msg := cmdOK("/testforblock 10 70 8 redstone_lamp")
			result(ok, "地上の同じ位置のランプは消えたまま（次元が混ざらない） "+msg)
		}
	}
	if mode == "light" {
		secs := 40
		if v := os.Getenv("KARO_LIGHT_SECS"); v != "" {
			secs, _ = strconv.Atoi(v)
		}
		cmd("/difficulty normal")
		cmd("/weather clear")
		cmd("/gamerule dodaylightcycle false")
		cmd("/gamerule domobspawning true")
		cmd("/time set 18000")
		cmd("/kill @e[type=!player]")
		// 場所: 出現地点の上空（KARO_LIGHT_AT があればそこも）
		px, pz := int32(gd.PlayerPosition[0]), int32(gd.PlayerPosition[2])
		places := [][2]int32{{px, pz}}
		if v := os.Getenv("KARO_LIGHT_AT"); v != "" {
			a := strings.Split(v, ",")
			x, _ := strconv.Atoi(a[0])
			z, _ := strconv.Atoi(a[1])
			places = append(places, [2]int32{int32(x), int32(z)})
		}
		for i, c := range places {
			x, z := c[0], c[1]
			const y = 200
			if i == 0 {
				fmt.Printf("[%s] 空中の床 %d,%d,%d（西は明るい・東は暗い）\n", name, x, y, z)
			} else {
				fmt.Printf("[%s] 2 か所目（バイオーム）の床 %d,%d,%d（全部暗い）\n", name, x, y, z)
			}
			cmd(fmt.Sprintf("/tp @s %d %d %d", x, y+2, z))
			p := mgl32.Vec3{float32(x) + 0.5, y + 1 + 1.62, float32(z) + 0.5}
			stand(p, 1500*time.Millisecond)
			cmd("/kill @e[type=!player]")
			// 床（91×91）と上の空気（4 段）。/fill は 32768 個までなので分ける
			for dx := int32(-45); dx <= 45; dx += 15 {
				cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x+dx, y, z-45, x+dx+14, y, z+45))
				cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x+dx, y+1, z-45, x+dx+14, y+4, z+45))
			}
			if i == 0 {
				// 西半分（x < px-4）にグロウストーンを 10 マスおき（いちばん遠い所でも距離 10 → 光 5）
				for gx := x - 45; gx < x-4; gx += 10 {
					for gz := z - 45; gz <= z+45; gz += 10 {
						cmd(fmt.Sprintf("/setblock %d %d %d glowstone", gx, y, gz))
					}
				}
			}
			// ワールドに保存されていたモブ（近くのチャンクを読むと出てくる）を消してから数える（上限 8 に当たらないように）
			stand(p, 3000*time.Millisecond)
			cmd("/kill @e[type=!player]")
			stand(p, 500*time.Millisecond)
			st.mu.Lock()
			st.ents = map[uint64]string{}
			st.pos = map[uint64]mgl32.Vec3{}
			st.mu.Unlock()
			stand(p, time.Duration(secs)*time.Second)
			st.mu.Lock()
			lit, dark := 0, 0
			kinds := map[string]int{}
			for id, t := range st.ents {
				if t == "minecraft:item" || t == "minecraft:xp_orb" {
					continue
				}
				q := st.pos[id]
				// 床の上（y 200〜203）に湧いたものだけ
				if q[1] < y || q[1] > y+4 {
					continue
				}
				kinds[t]++
				if float32(q[0]) < float32(x-4) {
					lit++
				} else {
					dark++
				}
			}
			st.mu.Unlock()
			fmt.Printf("[%s] 湧いたモブ %v（明るい側 %d・暗い側 %d）\n", name, kinds, lit, dark)
			if i == 0 {
				result(lit == 0, fmt.Sprintf("明るい側（グロウストーン）には湧かない %d", lit))
				result(dark > 0, fmt.Sprintf("暗い側には湧く %d", dark))
			} else {
				fmt.Printf("[%s] 2 か所目で湧いた種類 %v\n", name, kinds)
			}
		}
	}
	fmt.Printf("[%s] %s おわり OK %d NG %d\n", name, mode, nOK, nNG)
}
