package main

// ベッド・リスポーンアンカー・ヤギの角笛の試験（bed モード）と、襲撃・パトロールの試験（raid モード）。KARO の sleep.rs・mobs/raid.rs。
//   bed : 台を作ってベッド（赤 = 14）を置く（2 マス・色のブロックエンティティ）→ 昼に触る（出現地点・夜にしか眠れない）
//         → 夜にゾンビの近くで触る（敵がいる）→ 片付けて眠る（PlayerFlags 26 = 2・BedPosition 28）→ 5 秒で朝（SetTime・起きる Animate 3）
//         → もう一度夜に眠って StopSleeping で起きる → 死ぬとベッドの横で生き返る → ベッドを壊して死ぬと世界の出現地点（tile.bed.notValid）
//         → ネザーでベッドを触ると爆発 → アンカーをグロウストーンで充填・出現地点・死ぬとアンカーの横で生き返る（充填が 1 減る）
//         → 地上で充填したアンカーを触ると爆発 → ヤギの角笛（horn_call5・待ち）→ 不吉な瓶を飲む（不吉な予感 強さ 2）。
//         KARO_BED_WATCH=1 なら見るだけ（もう一人のプレイヤーが眠った姿を見る: SetActorData の 26/28 と Animate 3）。
//   raid: 村（ベッドと堆肥箱）と村人 2 人を作る → 不吉な予感 → 襲撃の予感（36）→ 30 秒で襲撃（ボスバー）→ 波ごとに /kill → 勝ち（村の英雄 29）。
//         KARO_RAID_DEFEAT=1 なら 1 波目で村人を倒して負け。KARO_PATROL_TICKS を付けて起こしたサーバーならパトロールの隊長を倒して不吉な瓶。
//         ウィッチ・エヴォーカーを出してポーション・牙/ヴェックスを見る。

import (
	"fmt"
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

type bedState struct {
	mu       sync.Mutex
	texts    []string
	outs     map[string][]string // RequestID → 返事のキー
	selfMeta []string           // 自分の 26/28
	other    []string           // ほかの人の 26/28
	animate  map[int32]int
	times    []int32
	respawn  []mgl32.Vec3
	bossLog  []string
	effects  []string
	sounds   []string
	ents     map[uint64]string
	items    []int32
	cooldown []string
	bes      int
	explode  int
	dims     []int32
}

func bedTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string, move func(mgl32.Vec3, ...int), itemID func(string) int32) {
	st := &bedState{outs: map[string][]string{}, animate: map[int32]int{}, ents: map[uint64]string{}}
	me := gd.EntityRuntimeID
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.Text:
			st.texts = append(st.texts, p.Message+" "+strings.Join(p.Parameters, ","))
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outs[p.CommandOrigin.RequestID] = append(st.outs[p.CommandOrigin.RequestID], fmt.Sprintf("%v:%s", m.Success, m.Message))
			}
		case *packet.SetActorData:
			f, ok1 := p.EntityMetadata[26]
			b, ok2 := p.EntityMetadata[28]
			if ok1 || ok2 {
				s := fmt.Sprintf("%v@%v", f, b)
				if p.EntityRuntimeID == me {
					if len(st.selfMeta) == 0 || st.selfMeta[len(st.selfMeta)-1] != s {
						st.selfMeta = append(st.selfMeta, s)
					}
				} else if len(st.other) == 0 || st.other[len(st.other)-1] != s {
					st.other = append(st.other, s)
					fmt.Printf("[%s] ほかの人の状態 rid=%d 眠る=%v ベッド=%v\n", name, p.EntityRuntimeID, f, b)
				}
			}
		case *packet.Animate:
			st.animate[int32(p.ActionType)]++
		case *packet.SetTime:
			st.times = append(st.times, p.Time)
		case *packet.Respawn:
			st.respawn = append(st.respawn, p.Position)
		case *packet.BossEvent:
			st.bossLog = append(st.bossLog, fmt.Sprintf("%d:%s:%.2f", p.EventType, p.BossBarTitle, p.HealthPercentage))
		case *packet.MobEffect:
			if p.EntityRuntimeID == me {
				st.effects = append(st.effects, fmt.Sprintf("%d:%d:%d", p.Operation, p.EffectType, p.Amplifier))
			}
		case *packet.LevelSoundEvent:
			st.sounds = append(st.sounds, p.SoundType)
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
		case *packet.AddItemActor:
			st.items = append(st.items, p.Item.Stack.NetworkID)
		case *packet.ClientStartItemCooldown:
			st.cooldown = append(st.cooldown, fmt.Sprintf("%s:%d", p.Category, p.Duration))
		case *packet.BlockActorData:
			if c, ok := p.NBTData["color"]; ok && fmt.Sprint(c) == "14" {
				st.bes++
			}
		case *packet.LevelEvent:
			if p.EventType == 2026 {
				st.explode++
			}
		case *packet.ChangeDimension:
			st.dims = append(st.dims, p.Dimension)
		}
	})
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	req := 0
	// コマンドを送って返事を待つ（返事のキーを返す）
	ask := func(line string) string {
		req++
		id := "b" + strconv.Itoa(req)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: id}, Version: "latest"})
		for i := 0; i < 30; i++ {
			time.Sleep(50 * time.Millisecond)
			st.mu.Lock()
			o := st.outs[id]
			st.mu.Unlock()
			if len(o) > 0 {
				return strings.Join(o, ";")
			}
		}
		return ""
	}
	run := func(line string) {
		r := ask(line)
		if !strings.HasPrefix(r, "true") {
			fmt.Printf("[%s] > %s → %s\n", name, line, r)
		}
	}
	textSince := func(n int, key string) bool {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, t := range st.texts[n:] {
			if strings.Contains(t, key) {
				return true
			}
		}
		return false
	}
	nTexts := func() int { st.mu.Lock(); defer st.mu.Unlock(); return len(st.texts) }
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
	tick := uint64(5000)
	pos := mgl32.Vec3{}
	stand := func(p mgl32.Vec3, yaw float32) {
		tick++
		pos = p
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Yaw: yaw, HeadYaw: yaw, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
		time.Sleep(100 * time.Millisecond)
	}
	click := func(b protocol.BlockPos, face int32, item string, slot int32) {
		var nid int32
		if item != "" {
			nid = itemID("minecraft:" + item)
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: b, BlockFace: face, HotBarSlot: slot,
			ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, Position: pos,
			TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: nid}, Count: 1}},
		}})
		time.Sleep(400 * time.Millisecond)
	}
	useAir := func(item string, slot int32) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: me, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: slot, HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:" + item)}, Count: 1}},
		}})
	}
	dist := func(a, b mgl32.Vec3) float32 { return a.Sub(b).Len() }

	if mode == "raid" {
		go raidTest(conn, name, st, ask, run, result, waitFor, stand, useAir, dist)
		return
	}
	if os.Getenv("KARO_BED_WATCH") != "" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			stand(mgl32.Vec3{-1.5, 61.62, 15014.5}, 0)
			ok := waitFor(40*time.Second, func() bool {
				st.mu.Lock()
				defer st.mu.Unlock()
				return len(st.other) >= 2 && st.animate[3] > 0
			})
			st.mu.Lock()
			result(ok, fmt.Sprintf("ほかの人が眠る姿と起きる動きが見える %v Animate3=%d", st.other, st.animate[3]))
			st.mu.Unlock()
		}()
		return
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		for _, c := range []string{"/gamerule sendcommandfeedback true", "/gamemode creative", "/difficulty peaceful", "/time set 1000", "/weather clear",
			"/gamerule playerssleepingpercentage 50", "/gamerule respawnblocksexplode true", "/gamerule keepinventory false", "/fill -3 59 15011 8 59 15021 stone", "/fill -3 60 15011 8 66 15021 air", "/clear", "/give @s bed 1 14"} {
			run(c)
		}
		stand(mgl32.Vec3{0.5, 61.62, 15016.5}, -90)
		// ベッドを置く（東向き: 足 (2,60,15016)・頭 (3,60,15016)）
		click(protocol.BlockPos{2, 59, 15016}, 1, "bed", 0)
		foot := strings.HasPrefix(ask("/testforblock 2 60 15016 bed [\"head_piece_bit\"=false]"), "true")
		head := strings.HasPrefix(ask("/testforblock 3 60 15016 bed [\"head_piece_bit\"=true]"), "true")
		st.mu.Lock()
		bes := st.bes
		st.mu.Unlock()
		result(foot && head && bes >= 2, fmt.Sprintf("ベッドが 2 マスで置けた（足 %v・頭 %v・色 14 のブロックエンティティ %d）", foot, head, bes))
		// 昼: 出現地点だけ
		n := nTexts()
		click(protocol.BlockPos{2, 60, 15016}, 1, "", 1)
		result(textSince(n, "tile.bed.respawnSet") && textSince(n, "tile.bed.noSleep"), "昼に触る: 出現地点を設定・夜にしか眠れない")
		// 夜・ゾンビの近く
		run("/difficulty normal")
		run("/time set 18000")
		run("/summon zombie 6 60 15018")
		time.Sleep(300 * time.Millisecond)
		n = nTexts()
		click(protocol.BlockPos{2, 60, 15016}, 1, "", 1)
		result(textSince(n, "tile.bed.notSafe"), "近くに敵がいると眠れない")
		run("/kill @e[type=zombie]")
		run("/difficulty peaceful")
		time.Sleep(1200 * time.Millisecond)
		// 眠る → 朝
		st.mu.Lock()
		nMeta, nTimes := len(st.selfMeta), len(st.times)
		st.mu.Unlock()
		click(protocol.BlockPos{2, 60, 15016}, 1, "", 1)
		ok := waitFor(3*time.Second, func() bool {
			st.mu.Lock()
			defer st.mu.Unlock()
			for _, s := range st.selfMeta[nMeta:] {
				if strings.HasPrefix(s, "2@") && strings.Contains(s, "3 60 15016") {
					return true
				}
			}
			return false
		})
		st.mu.Lock()
		result(ok, fmt.Sprintf("眠る: PlayerFlags=2・BedPosition が頭 %v", st.selfMeta[nMeta:]))
		st.mu.Unlock()
		occ := strings.HasPrefix(ask("/testforblock 3 60 15016 bed [\"occupied_bit\"=true]"), "true")
		result(occ, "眠っている間ベッドは occupied_bit")
		ok = waitFor(8*time.Second, func() bool {
			st.mu.Lock()
			defer st.mu.Unlock()
			for _, t := range st.times[nTimes:] {
				if t%24000 == 0 && t > 0 {
					return st.animate[3] > 0
				}
			}
			return false
		})
		st.mu.Lock()
		result(ok, fmt.Sprintf("5 秒で朝になり起きる 時刻 %v Animate3=%d 状態 %v", st.times[nTimes:], st.animate[3], st.selfMeta[nMeta:]))
		st.mu.Unlock()
		free := strings.HasPrefix(ask("/testforblock 3 60 15016 bed [\"occupied_bit\"=false]"), "true")
		result(free, "起きたらベッドは空く")
		// もう一度眠って自分で起きる
		run("/time set 18000")
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		a3 := st.animate[3]
		st.mu.Unlock()
		click(protocol.BlockPos{3, 60, 15016}, 1, "", 1)
		time.Sleep(500 * time.Millisecond)
		_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: me, ActionType: protocol.PlayerActionStopSleeping})
		ok = waitFor(2*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return st.animate[3] > a3 })
		result(ok, "StopSleeping で起きる（Animate 3）")
		// 死ぬとベッドの横
		run("/gamemode survival")
		stand(mgl32.Vec3{-2.5, 61.62, 15012.5}, 0)
		st.mu.Lock()
		nr := len(st.respawn)
		st.mu.Unlock()
		run("/kill @s")
		time.Sleep(700 * time.Millisecond)
		_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
		time.Sleep(700 * time.Millisecond)
		st.mu.Lock()
		rs := append([]mgl32.Vec3{}, st.respawn[nr:]...)
		st.mu.Unlock()
		bedC := mgl32.Vec3{3, 61.62, 15016.5}
		ok = len(rs) > 0 && dist(rs[len(rs)-1], bedC) < 3
		result(ok, fmt.Sprintf("死ぬとベッドの横で生き返る %v", rs))
		if len(rs) > 0 {
			stand(rs[len(rs)-1], 0)
		}
		// ベッドを壊して死ぬ → 世界の出現地点
		run("/gamemode creative")
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: tick + 1, InputData: protocol.NewInputFlags(packet.InputFlagCount),
			BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: protocol.BlockPos{2, 60, 15016}, Face: 1}})})
		tick++
		time.Sleep(500 * time.Millisecond)
		gone := strings.HasPrefix(ask("/testforblock 3 60 15016 air"), "true") && strings.HasPrefix(ask("/testforblock 2 60 15016 air"), "true")
		result(gone, "足を壊すと頭も消える")
		run("/gamemode survival")
		n = nTexts()
		st.mu.Lock()
		nr = len(st.respawn)
		st.mu.Unlock()
		run("/kill @s")
		time.Sleep(700 * time.Millisecond)
		_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
		time.Sleep(700 * time.Millisecond)
		st.mu.Lock()
		rs = append([]mgl32.Vec3{}, st.respawn[nr:]...)
		st.mu.Unlock()
		result(textSince(n, "tile.bed.notValid") && len(rs) > 0 && dist(rs[len(rs)-1], bedC) > 3, fmt.Sprintf("ベッドが無いと世界の出現地点・tile.bed.notValid %v", rs))
		run("/gamemode creative")
		// ネザー: ベッドは爆発・アンカー
		run("/execute in nether run tp @s 0.5 81 0.5")
		time.Sleep(2500 * time.Millisecond)
		stand(mgl32.Vec3{0.5, 81.62, 0.5}, -90)
		for _, c := range []string{"/fill -3 79 -3 6 79 3 obsidian", "/fill -3 80 -3 6 85 3 air", "/clear", "/give @s bed 1 14", "/setblock 0 80 2 respawn_anchor"} {
			run(c)
		}
		stand(mgl32.Vec3{0.5, 81.62, 0.5}, -90)
		click(protocol.BlockPos{2, 79, 0}, 1, "bed", 0)
		placed := strings.HasPrefix(ask("/testforblock 2 80 0 bed"), "true")
		st.mu.Lock()
		ex := st.explode
		st.mu.Unlock()
		click(protocol.BlockPos{2, 80, 0}, 1, "", 1)
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		boomed := st.explode > ex
		st.mu.Unlock()
		result(placed && boomed && strings.HasPrefix(ask("/testforblock 3 80 0 bed"), "false"), fmt.Sprintf("ネザーでベッドを触ると爆発（置けた %v）", placed))
		run("/gamemode survival")
		run("/clear")
		run("/give @s glowstone 2")
		stand(mgl32.Vec3{0.5, 81.62, 0.5}, 0)
		click(protocol.BlockPos{0, 80, 2}, 1, "glowstone", 0)
		click(protocol.BlockPos{0, 80, 2}, 1, "glowstone", 0)
		ch2 := strings.HasPrefix(ask("/testforblock 0 80 2 respawn_anchor [\"respawn_anchor_charge\"=2]"), "true")
		clr := ask("/clear @s glowstone 0 0")
		result(ch2, fmt.Sprintf("グロウストーンで充填 2（残りのグロウストーン %s）", clr))
		n = nTexts()
		click(protocol.BlockPos{0, 80, 2}, 1, "", 1)
		result(textSince(n, "tile.respawn_anchor.respawnSet"), "ネザーでアンカーを触ると出現地点")
		stand(mgl32.Vec3{4.5, 81.62, -2.5}, 0)
		st.mu.Lock()
		nr = len(st.respawn)
		st.mu.Unlock()
		run("/kill @s")
		time.Sleep(700 * time.Millisecond)
		_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
		time.Sleep(900 * time.Millisecond)
		st.mu.Lock()
		rs = append([]mgl32.Vec3{}, st.respawn[nr:]...)
		st.mu.Unlock()
		ch1 := strings.HasPrefix(ask("/testforblock 0 80 2 respawn_anchor [\"respawn_anchor_charge\"=1]"), "true")
		result(len(rs) > 0 && dist(rs[len(rs)-1], mgl32.Vec3{0.5, 81.62, 2.5}) < 3 && ch1, fmt.Sprintf("死ぬとアンカーの横で生き返り充填が 1 減る %v 充填1=%v", rs, ch1))
		if len(rs) > 0 {
			stand(rs[len(rs)-1], 0)
		}
		// 地上で充填したアンカーは爆発
		run("/gamemode creative")
		run("/execute in overworld run tp @s 0.5 61 15016.5")
		time.Sleep(2500 * time.Millisecond)
		stand(mgl32.Vec3{0.5, 61.62, 15016.5}, 0)
		run("/setblock 0 60 15019 respawn_anchor [\"respawn_anchor_charge\"=3]")
		st.mu.Lock()
		ex = st.explode
		st.mu.Unlock()
		click(protocol.BlockPos{0, 60, 15019}, 1, "", 1)
		time.Sleep(300 * time.Millisecond)
		st.mu.Lock()
		boomed = st.explode > ex
		st.mu.Unlock()
		result(boomed && strings.HasPrefix(ask("/testforblock 0 60 15019 respawn_anchor"), "false"), "地上で充填したアンカーを触ると爆発")
		// ヤギの角笛（meta 5 = call）
		run("/clear")
		run("/give @s goat_horn 1 5")
		st.mu.Lock()
		ns, nc := len(st.sounds), len(st.cooldown)
		st.mu.Unlock()
		useAir("goat_horn", 0)
		time.Sleep(300 * time.Millisecond)
		useAir("goat_horn", 0)
		time.Sleep(500 * time.Millisecond)
		st.mu.Lock()
		horns := 0
		for _, s := range st.sounds[ns:] {
			if s == "horn_call5" {
				horns++
			}
		}
		result(horns == 1 && len(st.cooldown) > nc, fmt.Sprintf("角笛: horn_call5 が 1 回（待ちの間は鳴らない）・待ち %v", st.cooldown[nc:]))
		st.mu.Unlock()
		// 不吉な瓶（meta 2）を飲む → 不吉な予感 強さ 2
		run("/gamemode survival")
		run("/clear")
		run("/give @s ominous_bottle 1 2")
		st.mu.Lock()
		ne := len(st.effects)
		st.mu.Unlock()
		useAir("ominous_bottle", 0)
		time.Sleep(1700 * time.Millisecond)
		useAir("ominous_bottle", 0)
		time.Sleep(500 * time.Millisecond)
		st.mu.Lock()
		got := false
		for _, e := range st.effects[ne:] {
			if strings.HasSuffix(e, ":28:2") {
				got = true
			}
		}
		result(got, fmt.Sprintf("不吉な瓶で不吉な予感 強さ 2 %v", st.effects[ne:]))
		st.mu.Unlock()
		run("/effect @s clear")
		fmt.Printf("[%s] ベッドの試験おわり\n", name)
	}()
}

func raidTest(conn *minecraft.Conn, name string, st *bedState, ask func(string) string, run func(string), result func(bool, string), waitFor func(time.Duration, func() bool) bool,
	stand func(mgl32.Vec3, float32), useAir func(string, int32), dist func(a, b mgl32.Vec3) float32) {
	count := func(types ...string) int {
		st.mu.Lock()
		defer st.mu.Unlock()
		n := 0
		for _, t := range st.ents {
			for _, x := range types {
				if t == x {
					n++
				}
			}
		}
		return n
	}
	bossHas := func(s string) bool {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, b := range st.bossLog {
			if strings.Contains(b, s) {
				return true
			}
		}
		return false
	}
	time.Sleep(1500 * time.Millisecond)
	for _, c := range []string{"/gamerule sendcommandfeedback true", "/gamemode creative", "/difficulty easy", "/time set 1000", "/weather clear", "/gamerule domobspawning false",
		"/fill -12 59 15004 14 59 15028 stone", "/fill -12 60 15004 14 64 15028 air", "/setblock 4 60 15016 bed", "/setblock 6 60 15016 composter", "/clear"} {
		run(c)
	}
	stand(mgl32.Vec3{0.5, 61.62, 15016.5}, 0)
	run("/summon villager 2 60 15020")
	run("/summon villager -2 60 15020")
	// パトロール（KARO_PATROL_TICKS のサーバー）: 隊長を倒して不吉な瓶
	if os.Getenv("KARO_PATROL_TICKS") != "" {
		run("/gamerule domobspawning true")
		run("/gamemode survival")
		// パトロールは村（ベッドと仕事場が 5×5 チャンク内）には湧かない。試験の村のすぐそば（24〜48 先）に出すので
		// 半分ほどは村の中になって見送られる。100 tick ごとの試しが 15 秒（3 回）だと、まれに全部見送られて落ちていた → 30 秒待つ
		ok := waitFor(30*time.Second, func() bool { return count("minecraft:pillager") >= 2 })
		result(ok, fmt.Sprintf("パトロールのピリジャー %d 体", count("minecraft:pillager")))
		run("/gamemode creative")
		run("/gamerule domobspawning false")
		st.mu.Lock()
		ni := len(st.items)
		st.mu.Unlock()
		// 隊長がどれか分からないので全員をプレイヤーの攻撃で倒す（遠くても /damage の entity @s）
		run("/damage @e[type=pillager] 100 entity_attack entity @s")
		ok = waitFor(3*time.Second, func() bool { st.mu.Lock(); defer st.mu.Unlock(); return len(st.items) > ni })
		bottle := false
		st.mu.Lock()
		for _, id := range st.items[ni:] {
			if id == itemIDOf("minecraft:ominous_bottle") {
				bottle = true
			}
		}
		st.mu.Unlock()
		result(ok && bottle, "隊長を倒すと不吉な瓶を落とす")
	}
	// ウィッチとエヴォーカー（サバイバルの人を狙う）
	if os.Getenv("KARO_RAID_CASTERS") != "" {
		run("/difficulty normal")
		run("/gamemode survival")
		// 9 秒の間にウィッチの毒・負傷とエヴォーカーの牙・ヴェックスで死ぬことがあり、死ぬとあとの /effect bad_omen が効かず
		// 襲撃の確認がすべて落ちていた（12/7 に 3 回中 2 回）。耐性 IV で受けるダメージを 2 割にして生き残らせる
		run("/effect @s resistance 15 3 true")
		st.mu.Lock()
		ns := len(st.sounds)
		st.mu.Unlock()
		run("/summon witch 6 60 15012")
		run("/summon evocation_illager -5 60 15012")
		time.Sleep(9 * time.Second)
		st.mu.Lock()
		var potion, fang, vex bool
		for _, t := range st.ents {
			potion = potion || t == "minecraft:splash_potion"
			fang = fang || t == "minecraft:evocation_fang"
			vex = vex || t == "minecraft:vex"
		}
		snd := strings.Join(st.sounds[ns:], ",")
		st.mu.Unlock()
		result(potion, "ウィッチがポーションを投げる")
		result(fang || vex, fmt.Sprintf("エヴォーカーの魔法（牙 %v・ヴェックス %v）音 %s", fang, vex, snd))
		run("/kill @e[type=witch]")
		run("/kill @e[type=evocation_illager]")
		run("/kill @e[type=vex]")
		run("/gamemode creative")
		run("/difficulty easy")
		run("/effect @s clear")
	}
	st.mu.Lock()
	ne := len(st.effects)
	st.mu.Unlock()
	run("/effect @s bad_omen 600 0")
	stand(mgl32.Vec3{1.5, 61.62, 15017.5}, 0)
	ok := waitFor(4*time.Second, func() bool {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, e := range st.effects[ne:] {
			if strings.HasPrefix(e, "1:36:") {
				return true
			}
		}
		return false
	})
	st.mu.Lock()
	result(ok, fmt.Sprintf("村に入ると不吉な予感 → 襲撃の予感 %v", st.effects[ne:]))
	st.mu.Unlock()
	ok = waitFor(36*time.Second, func() bool { return bossHas("0:Raid") })
	result(ok, "30 秒で襲撃が始まりボスバーが出る")
	raiders := []string{"minecraft:pillager", "minecraft:vindicator", "minecraft:evocation_illager", "minecraft:witch", "minecraft:ravager"}
	for wave := 1; wave <= 3; wave++ {
		before := count(raiders...)
		ok = waitFor(20*time.Second, func() bool { return count(raiders...) > before })
		st.mu.Lock()
		horn := 0
		for _, s := range st.sounds {
			if s == "raid.horn" {
				horn++
			}
		}
		st.mu.Unlock()
		result(ok && horn >= wave, fmt.Sprintf("波 %d が来た（襲撃者 %d 体・角笛 %d）", wave, count(raiders...)-before, horn))
		if os.Getenv("KARO_RAID_DEFEAT") != "" {
			time.Sleep(2 * time.Second)
			run("/kill @e[type=villager_v2]")
			ok = waitFor(5*time.Second, func() bool { return bossHas("Raid - Defeat") })
			result(ok, "村人が全員死ぬと負け")
			return
		}
		time.Sleep(1500 * time.Millisecond)
		for _, t := range raiders {
			run("/kill @e[type=" + strings.TrimPrefix(t, "minecraft:") + "]")
		}
	}
	ok = waitFor(5*time.Second, func() bool { return bossHas("Raid - Victory") })
	st.mu.Lock()
	hero := false
	for _, e := range st.effects {
		if strings.HasPrefix(e, "1:29:") {
			hero = true
		}
	}
	result(ok && hero, fmt.Sprintf("3 波（かんたん）を倒すと勝ち・村の英雄 %v", st.bossLog[max(0, len(st.bossLog)-3):]))
	st.mu.Unlock()
	fw0 := count("minecraft:fireworks_rocket")
	ok = waitFor(12*time.Second, func() bool { return bossHas("2:Raid - Victory") })
	result(ok, "10 秒でボスバーが消える")
	result(count("minecraft:fireworks_rocket") > fw0, fmt.Sprintf("勝ったあと村人がお祝いの花火を上げる（%d 発）", count("minecraft:fireworks_rocket")-fw0))
	fmt.Printf("[%s] 襲撃の試験おわり\n", name)
}

var itemIDs = map[string]int32{}

func itemIDOf(n string) int32 { return itemIDs[n] }
