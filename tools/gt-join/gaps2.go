package main

// バニラとの差を埋めた残り（12/7）の試験。共通の道具 gx と、各モードの中身。
//
//	dragon2  : KARO_DRAGON_PERCH=1 で。エンドへ → 水晶を /kill → 台の上に石を積む → ドラゴンが降りて石を壊す（mobgriefing）
//	           → 止まったドラゴンを剣で頭（ClickedPosition が前）と体で殴り、減り方が違う（頭 8・体 3）
//	           → サバイバルで近くにいると息の雲（area_effect_cloud・粒 63=47）→ /kill で倒す → 出口ゲートの縁 4 か所にクリスタルを置く
//	           → ゲートが閉じ、13 秒ほどで 4 つが消えて新しいドラゴンと柱の水晶が出る。
//	dragonfb : KARO_DRAGON_STRAFE=1 で。サバイバルで浮いて待つ → ドラゴンの火の玉（dragon_fireball）→ 当たった所に雲 → 体力が減る。

import (
	"fmt"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// gx: 試験の道具（受けたパケットの記録・コマンド・確かめ）
type gx struct {
	conn    *minecraft.Conn
	gd      minecraft.GameData
	name    string
	mu      sync.Mutex
	ents    map[uint64]string
	meta    map[uint64]protocol.EntityMetadata
	pos     map[uint64]mgl32.Vec3
	removed map[uint64]bool
	links   []protocol.EntityLink
	events  map[int32]int
	evData  map[int32][]int32
	aevents map[uint64][]uint8
	blocks  map[[3]int32]uint32
	outputs []bool
	outMsg  []string
	outN    []uint32
	texts   []string
	sounds  []string
	health  []float32
	boss    []float32
	items   map[int32]string
	ids     map[string]int32
	hot     map[uint32]protocol.ItemInstance
	tick    uint64
	at      mgl32.Vec3
	ok, ng  int
	// quiet: 位置は別の送り手（bpcap の 20 回/秒）が送るので input() は送らない
	quiet bool
}

func newGx(conn *minecraft.Conn, gd minecraft.GameData, name string) *gx {
	g := &gx{conn: conn, gd: gd, name: name, ents: map[uint64]string{}, meta: map[uint64]protocol.EntityMetadata{}, pos: map[uint64]mgl32.Vec3{}, removed: map[uint64]bool{},
		events: map[int32]int{}, evData: map[int32][]int32{}, aevents: map[uint64][]uint8{}, blocks: map[[3]int32]uint32{}, items: map[int32]string{}, ids: map[string]int32{}, hot: map[uint32]protocol.ItemInstance{}, tick: 90000, at: gd.PlayerPosition}
	for _, it := range gd.Items {
		g.items[int32(it.RuntimeID)] = it.Name
		g.ids[it.Name] = int32(it.RuntimeID)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		g.mu.Lock()
		defer g.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			g.ents[p.EntityRuntimeID] = p.EntityType
			g.pos[p.EntityRuntimeID] = p.Position
			g.meta[p.EntityRuntimeID] = p.EntityMetadata
			delete(g.removed, p.EntityRuntimeID)
			g.links = append(g.links, p.EntityLinks...)
		case *packet.SetActorData:
			if m, ok := g.meta[p.EntityRuntimeID]; ok {
				for k, v := range p.EntityMetadata {
					m[k] = v
				}
			} else {
				g.meta[p.EntityRuntimeID] = p.EntityMetadata
			}
		case *packet.SetActorLink:
			g.links = append(g.links, p.EntityLink)
		case *packet.MoveActorAbsolute:
			g.pos[p.EntityRuntimeID] = p.Position
		case *packet.RemoveActor:
			g.removed[uint64(p.EntityUniqueID)] = true
		case *packet.ActorEvent:
			g.aevents[p.EntityRuntimeID] = append(g.aevents[p.EntityRuntimeID], p.EventType)
		case *packet.LevelEvent:
			g.events[p.EventType]++
			g.evData[p.EventType] = append(g.evData[p.EventType], p.EventData)
		case *packet.LevelSoundEvent:
			g.sounds = append(g.sounds, p.SoundType)
		case *packet.UpdateBlock:
			g.blocks[[3]int32{p.Position.X(), p.Position.Y(), p.Position.Z()}] = p.NewBlockRuntimeID
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				g.outputs = append(g.outputs, m.Success)
				g.outMsg = append(g.outMsg, fmt.Sprintf("%s %v", m.Message, m.Parameters))
				g.outN = append(g.outN, p.SuccessCount)
			}
		case *packet.Text:
			g.texts = append(g.texts, p.Message+" "+strings.Join(p.Parameters, ","))
		case *packet.BossEvent:
			if p.EventType == packet.BossEventShow || p.EventType == packet.BossEventHealthPercentage {
				g.boss = append(g.boss, p.HealthPercentage)
			}
		case *packet.UpdateAttributes:
			for _, a := range p.Attributes {
				if a.Name == "minecraft:health" && p.EntityRuntimeID == g.gd.EntityRuntimeID {
					g.health = append(g.health, a.Value)
				}
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					g.hot[uint32(i)] = it
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				g.hot[p.Slot] = p.NewItem
			}
		}
	})
	return g
}

func (g *gx) result(ok bool, what string) {
	if ok {
		g.ok++
		fmt.Printf("[%s] 確認OK: %s\n", g.name, what)
	} else {
		g.ng++
		fmt.Printf("[%s] 確認NG: %s\n", g.name, what)
	}
}

func (g *gx) cmd(line string) {
	fmt.Printf("[%s] > %s\n", g.name, line)
	_ = g.conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
	time.Sleep(150 * time.Millisecond)
}

// コマンドを送り、返事の成否（返事が来なければ false）
func (g *gx) try(line string) bool {
	g.mu.Lock()
	n := len(g.outputs)
	g.mu.Unlock()
	g.cmd(line)
	ok := g.wait(3, func() bool { return len(g.outputs) > n })
	g.mu.Lock()
	defer g.mu.Unlock()
	if !ok {
		return false
	}
	fmt.Printf("[%s]   → %v %s\n", g.name, g.outputs[n], g.outMsg[n])
	return g.outputs[n]
}

// 立っている所（足）を決めて、位置を送る
func (g *gx) stand(feet mgl32.Vec3) {
	g.at = mgl32.Vec3{feet[0], feet[1] + 1.62, feet[2]}
	g.input()
}

func (g *gx) input() {
	if g.quiet {
		return
	}
	g.tick++
	_ = g.conn.WritePacket(&packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
}

// f を（g.mu を持って）0.1 秒ごとに見る。待つ間は位置を送り続ける
func (g *gx) wait(secs float64, f func() bool) bool {
	for i := 0; i < int(secs*10); i++ {
		g.mu.Lock()
		ok := f()
		g.mu.Unlock()
		if ok {
			return true
		}
		time.Sleep(100 * time.Millisecond)
		if i%2 == 0 {
			g.input()
		}
	}
	g.mu.Lock()
	defer g.mu.Unlock()
	return f()
}

func (g *gx) sleep(secs float64) { g.wait(secs, func() bool { return false }) }

// 種類の一部が合う、消えていないエンティティ（g.mu を持って呼ぶ）
func (g *gx) findL(ty string) []uint64 {
	var v []uint64
	for r, t := range g.ents {
		if strings.Contains(t, ty) && !g.removed[r] {
			v = append(v, r)
		}
	}
	sort.Slice(v, func(i, j int) bool { return v[i] < v[j] })
	return v
}

func (g *gx) find(ty string) []uint64 {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.findL(ty)
}

func (g *gx) posOf(r uint64) mgl32.Vec3 {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.pos[r]
}

func (g *gx) lastHealth() float32 {
	g.mu.Lock()
	defer g.mu.Unlock()
	if len(g.health) == 0 {
		return 20
	}
	return g.health[len(g.health)-1]
}

// 持ち物の slot を手に持つ
func (g *gx) hold(slot byte) {
	_ = g.conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: g.gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
	time.Sleep(100 * time.Millisecond)
}

// 持っている物でブロックの上面を使う
func (g *gx) clickBlock(x, y, z int32, face int32, slot int32) {
	g.mu.Lock()
	held := g.hot[uint32(slot)]
	g.mu.Unlock()
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: face, HotBarSlot: slot, Position: g.at, ClickedPosition: mgl32.Vec3{0.5, 1, 0.5},
		HeldItem: held,
	}})
	time.Sleep(150 * time.Millisecond)
}

// エンティティを殴る（click = エンティティの足からの当たった所）
func (g *gx) attack(r uint64, click mgl32.Vec3) {
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
		TargetEntityRuntimeID: r, ActionType: protocol.UseItemOnEntityActionAttack, Position: g.at, ClickedPosition: click,
	}})
}

// エンティティに触る
func (g *gx) interact(r uint64, slot int32) {
	g.mu.Lock()
	held := g.hot[uint32(slot)]
	g.mu.Unlock()
	_ = g.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
		TargetEntityRuntimeID: r, ActionType: protocol.UseItemOnEntityActionInteract, HotBarSlot: slot, Position: g.at, HeldItem: held,
	}})
}

func (g *gx) done() {
	fmt.Printf("[%s] 試験おわり OK=%d NG=%d\n", g.name, g.ok, g.ng)
}

func gaps2Test(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	g := newGx(conn, gd, name)
	go func() {
		time.Sleep(1500 * time.Millisecond)
		switch mode {
		case "dragon2":
			dragon2(g)
		case "dragonfb":
			dragonFireball(g)
		default:
			gaps2More(g, mode)
		}
		g.done()
	}()
}

func dragonEnter(g *gx) (uint64, bool) {
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamerule mobgriefing true")
	g.cmd("/difficulty normal")
	g.cmd("/gamemode creative")
	g.cmd("/execute in the_end run tp @s 100 50 0")
	cd := waitDim(g.name, 6*time.Second)
	if cd == nil || cd.Dimension != 2 {
		g.result(false, "エンドへ行く")
		return 0, false
	}
	g.sleep(0.5)
	g.stand(mgl32.Vec3{100.5, 50, 0.5})
	ok := g.wait(10, func() bool { return len(g.findL("ender_dragon")) == 1 && len(g.findL("ender_crystal")) >= 1 })
	g.result(ok, fmt.Sprintf("ドラゴンと水晶 %d 個", len(g.find("ender_crystal"))))
	if !ok {
		return 0, false
	}
	g.cmd("/kill @e[type=ender_crystal]")
	g.wait(3, func() bool { return len(g.findL("ender_crystal")) == 0 })
	return g.find("ender_dragon")[0], true
}

// 試験のワールドの出口ゲートの面は y=63（台の岩盤の柱 0,63..66,0・止まる所は y=67）
const testPortalY = 63

func dragon2(g *gx) {
	dr, ok := dragonEnter(g)
	if !ok {
		return
	}
	py := int32(testPortalY)
	// 台の上（降りる道）に石を積む
	g.cmd(fmt.Sprintf("/fill -2 %d -2 2 %d 2 stone", py+7, py+9))
	g.cmd(fmt.Sprintf("/fill 4 %d 4 4 %d 4 obsidian", py+7, py+9))
	g.try(fmt.Sprintf("/testforblock 1 %d 1 stone", py+8))
	// 降りてくるのを待つ（台の上 4 に止まる）
	g.stand(mgl32.Vec3{8.5, float32(py) + 8, 0.5})
	landed := g.wait(60, func() bool {
		p := g.pos[dr]
		return mgl32.Vec3{p[0] - 0.5, p[1] - float32(py+4), p[2] - 0.5}.Len() < 0.6
	})
	g.result(landed, fmt.Sprintf("ドラゴンが台に止まる %v", g.posOf(dr)))
	if !landed {
		return
	}
	g.sleep(0.5)
	g.mu.Lock()
	broken := 0
	for p := range g.blocks {
		if p[1] >= py+7 && p[1] <= py+9 && p[0] >= -2 && p[0] <= 2 && p[2] >= -2 && p[2] <= 2 {
			broken++
		}
	}
	g.mu.Unlock()
	g.result(broken > 0, fmt.Sprintf("降りる途中で石を壊した（更新 %d 個）", broken))
	g.result(g.try(fmt.Sprintf("/testforblock 0 %d 0 air", py+8)), "台の上の石が空気になった")
	g.result(g.try(fmt.Sprintf("/testforblock 0 %d 0 bedrock", py+3)), "岩盤の柱は残る")
	// 部位の当たり: 剣で、頭（ドラゴンはいちばん近い人の方を向く = 体の前が自分の方）と体を殴る
	g.cmd("/clear @s")
	g.cmd("/give @s diamond_sword")
	g.sleep(0.3)
	g.hold(0)
	// ドラゴンが向くのは狙える人（サバイバル）だけ
	g.cmd("/gamemode survival")
	g.cmd("/effect @s resistance 120 4 true")
	g.stand(mgl32.Vec3{6.5, float32(py) + 4, 0.5})
	g.sleep(1)
	hp := func() float32 {
		g.mu.Lock()
		defer g.mu.Unlock()
		if len(g.boss) == 0 {
			return -1
		}
		return g.boss[len(g.boss)-1]
	}
	h0 := hp()
	g.attack(dr, mgl32.Vec3{6, 2.5, 0}) // 体の前（+x 側を向いている）
	g.wait(2, func() bool { return len(g.boss) > 0 && g.boss[len(g.boss)-1] < h0 })
	g.sleep(0.6)
	h1 := hp()
	g.attack(dr, mgl32.Vec3{0, 1, 0}) // 体の真ん中
	g.wait(2, func() bool { return len(g.boss) > 0 && g.boss[len(g.boss)-1] < h1 })
	g.sleep(0.6)
	h2 := hp()
	head, body := (h0-h1)*200, (h1-h2)*200
	g.result(head > 7.5 && head < 8.5 && body > 2.5 && body < 3.5, fmt.Sprintf("頭 %.2f・体 %.2f（剣 8: 頭 8・体 8/4+1=3）", head, body))
	// 息: サバイバルで近くにいる
	g.cmd("/gamemode survival")
	g.cmd("/effect @s resistance 120 4 true")
	ok = g.wait(30, func() bool { return len(g.findL("area_effect_cloud")) > 0 })
	var cl uint64
	if ok {
		cl = g.find("area_effect_cloud")[0]
	}
	g.mu.Lock()
	part := g.meta[cl][protocol.EntityDataKeyDataParticle]
	rad := g.meta[cl][protocol.EntityDataKeyDataRadius]
	g.mu.Unlock()
	g.result(ok && fmt.Sprint(part) == "47", fmt.Sprintf("止まっている間に息の雲（粒 %v・半径 %v・%v）", part, rad, g.posOf(cl)))
	g.cmd("/gamemode creative")
	// 倒す
	g.cmd("/kill @e[type=ender_dragon]")
	ok = g.wait(14, func() bool { return g.removed[dr] })
	g.result(ok, "倒した（10 秒で消える）")
	g.sleep(1)
	g.result(g.try(fmt.Sprintf("/testforblock 1 %d 0 end_portal", py)), "出口ゲートが開いた")
	// 呼び直し: 縁の 4 か所にクリスタル
	g.cmd("/clear @s")
	g.cmd("/give @s end_crystal 4")
	g.sleep(0.5)
	g.hold(0)
	g.stand(mgl32.Vec3{0.5, float32(py) + 5, 6.5})
	for _, c := range [][2]int32{{3, 0}, {-3, 0}, {0, 3}, {0, -3}} {
		g.clickBlock(c[0], py, c[1], 1, 0)
		g.sleep(0.3)
	}
	ok = g.wait(3, func() bool { return len(g.findL("ender_crystal")) == 4 })
	g.result(ok, fmt.Sprintf("縁にクリスタルを 4 つ置いた（%d）", len(g.find("ender_crystal"))))
	g.mu.Lock()
	placed := g.findL("ender_crystal")
	g.mu.Unlock()
	ok = g.wait(4, func() bool {
		if len(placed) == 0 {
			return false
		}
		_, b := g.meta[placed[0]][protocol.EntityDataKeyBlockTarget]
		return b
	})
	g.result(ok, "儀式のクリスタルから光線（BlockTarget）")
	g.result(g.try(fmt.Sprintf("/testforblock 1 %d 0 air", py)), "儀式でゲートが閉じた")
	ok = g.wait(20, func() bool {
		for _, r := range placed {
			if !g.removed[r] {
				return false
			}
		}
		return len(g.findL("ender_dragon")) == 1
	})
	g.result(ok, fmt.Sprintf("4 つが消えて新しいドラゴンが出た（ドラゴン %d・水晶 %d）", len(g.find("ender_dragon")), len(g.find("ender_crystal"))))
	g.result(len(g.find("ender_crystal")) == 10, fmt.Sprintf("柱の水晶 %d 個", len(g.find("ender_crystal"))))
}

func dragonFireball(g *gx) {
	_, ok := dragonEnter(g)
	if !ok {
		return
	}
	g.cmd("/gamemode survival")
	g.cmd("/effect @s resistance 120 2 true")
	g.cmd("/effect @s slow_falling 120 0 true")
	g.stand(mgl32.Vec3{30.5, 75, 0.5})
	g.cmd("/tp @s 30.5 75 0.5")
	ok = g.wait(60, func() bool { return len(g.findL("dragon_fireball")) > 0 || len(g.findL("area_effect_cloud")) > 0 })
	g.result(ok, "ドラゴンが火の玉を撃った")
	ok = g.wait(15, func() bool { return len(g.findL("area_effect_cloud")) > 0 })
	g.result(ok, "火の玉が当たった所に息の雲")
	if !ok {
		return
	}
	cl := g.find("area_effect_cloud")[0]
	cp := g.posOf(cl)
	h0 := g.lastHealth()
	g.stand(mgl32.Vec3{cp[0], cp[1], cp[2]})
	g.cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", cp[0], cp[1], cp[2]))
	ok = g.wait(4, func() bool { return len(g.health) > 0 && g.health[len(g.health)-1] < h0 })
	g.result(ok, fmt.Sprintf("雲の中で体力が減る %.1f → %.1f", h0, g.lastHealth()))
}

// コマンドを送り、成功の数（返事が無ければ 0）
func (g *gx) count(line string) uint32 {
	g.mu.Lock()
	n := len(g.outputs)
	g.mu.Unlock()
	g.cmd(line)
	if !g.wait(3, func() bool { return len(g.outputs) > n }) {
		return 0
	}
	g.mu.Lock()
	defer g.mu.Unlock()
	fmt.Printf("[%s]   → %v %s（%d）\n", g.name, g.outputs[n], g.outMsg[n], g.outN[n])
	if !g.outputs[n] {
		return 0
	}
	return g.outN[n]
}

func gaps2More(g *gx, mode string) {
	switch mode {
	case "g2dim":
		g2dim(g)
	case "g2mob":
		g2mob(g)
	case "g2dig":
		g2dig(g)
	case "g2cmd":
		g2cmd(g)
	case "g2frame":
		g2frame(g)
	default:
		g.result(false, "知らないモード "+mode)
	}
}

// g2dim: ネザーの /tickingarea・ネザーのリピートのコマンドブロック（誰もいなくても動く）・セレクタは実行者の次元
func g2dim(g *gx) {
	home := g.gd.PlayerPosition
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamerule commandblocksenabled true")
	g.cmd("/gamemode creative")
	g.result(g.try("/execute in nether run tickingarea add 0 70 0 15 70 15 ntest"), "ネザーに tickingarea を足す")
	g.result(g.count("/tickingarea list") == 0, "地上の tickingarea list には出ない")
	g.result(g.try("/execute in nether run tickingarea list"), "ネザーの tickingarea list に出る")
	g.cmd("/execute in nether run fill 0 69 0 12 69 12 obsidian")
	g.cmd("/execute in nether run fill 0 70 0 12 76 12 air")
	g.cmd("/execute in nether run summon armor_stand 5 70 5")
	g.sleep(2.5)
	g.result(g.count("/testfor @e[type=armor_stand]") == 0, "地上から @e はネザーの防具立てを選ばない")
	g.result(g.count("/execute in nether run testfor @e[type=armor_stand]") == 1, "execute in nether の @e は選ぶ（tickingarea で残っている）")
	g.result(g.count("/execute in nether run testfor @a") == 1, "位置の無い @a はほかの次元の人も選ぶ")
	g.result(g.count("/execute in nether run testfor @p") == 0, "@p は実行の次元の人だけ")
	g.result(g.count("/execute in nether run testfor @a[r=100000]") == 0, "位置の引数付きの @a は実行の次元だけ")
	// ネザーへ行ってリピートのコマンドブロックを置く
	g.cmd("/execute in nether run tp @s 6 70 8")
	if cd := waitDim(g.name, 6*time.Second); cd == nil || cd.Dimension != 1 {
		g.result(false, "ネザーへ行く")
		return
	}
	g.stand(mgl32.Vec3{6.5, 70, 8.5})
	g.sleep(1)
	g.cmd("/setblock 3 70 3 repeating_command_block")
	g.sleep(0.5)
	_ = g.conn.WritePacket(&packet.CommandBlockUpdate{Block: true, Position: protocol.BlockPos{3, 70, 3}, Mode: 1, NeedsRedstone: false, TickDelay: 20, ShouldTrackOutput: true, Command: "summon chicken 8 71 3"})
	g.sleep(3)
	n0 := g.count("/testfor @e[type=chicken]")
	g.result(n0 >= 1, fmt.Sprintf("ネザーのコマンドブロックが動く（ニワトリ %d）", n0))
	// 地上へ戻る（ネザーには誰もいない）
	g.cmd(fmt.Sprintf("/execute in overworld run tp @s %.1f %.1f %.1f", home[0], home[1]-1.62, home[2]))
	if cd := waitDim(g.name, 6*time.Second); cd == nil || cd.Dimension != 0 {
		g.result(false, "地上へ戻る")
		return
	}
	g.stand(mgl32.Vec3{home[0], home[1] - 1.62, home[2]})
	g.sleep(1)
	n1 := g.count("/execute in nether run testfor @e[type=chicken]")
	g.sleep(4)
	n2 := g.count("/execute in nether run testfor @e[type=chicken]")
	g.result(n2 > n1 && n1 > 0, fmt.Sprintf("誰もいないネザーの tickingarea でもコマンドブロックが動き続ける（%d → %d）", n1, n2))
	g.result(g.count("/testfor @e[type=chicken]") == 0, "地上の @e にネザーのニワトリは入らない")
}

// g2mob: KARO_PHANTOM_TICKS=40 KARO_SINCE_REST=200000 KARO_GOLEM_FLOWER=1 で。
// ファントム（眠っていない人の上に湧く）・アイアンゴーレム（敵を殴る・村人に花）・村人が扉を開けて閉める・ネザーのベッドの爆発で火。
func g2mob(g *gx) {
	home := g.gd.PlayerPosition
	hx, hz := int32(home[0]), int32(home[2])
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/difficulty normal")
	g.cmd("/gamerule doinsomnia true")
	g.cmd("/gamerule domobspawning true")
	g.cmd("/gamerule dodaylightcycle false")
	g.cmd("/effect @s resistance 600 4 true")
	g.cmd("/effect @s slow_falling 600 0 true")
	// 1. ファントム: 空の下 y120 のガラスの床に立って夜を待つ
	g.cmd(fmt.Sprintf("/fill %d 119 %d %d 119 %d glass", hx-8, hz-8, hx+8, hz+8))
	g.cmd(fmt.Sprintf("/fill %d 120 %d %d 125 %d air", hx-8, hz-8, hx+8, hz+8))
	g.cmd(fmt.Sprintf("/tp @s %d 120 %d", hx, hz))
	g.stand(mgl32.Vec3{float32(hx) + 0.5, 120, float32(hz) + 0.5})
	g.cmd("/time set 18000")
	g.cmd("/gamemode survival")
	ok := g.wait(15, func() bool { return len(g.findL("phantom")) > 0 })
	ph := g.find("phantom")
	var py float32
	if len(ph) > 0 {
		py = g.posOf(ph[0])[1]
	}
	g.result(ok && py >= 135, fmt.Sprintf("眠っていない人の頭の上にファントムが湧く（%d 体・高さ %.0f）", len(ph), py))
	g.cmd("/gamemode creative")
	g.cmd("/gamerule doinsomnia false")
	g.cmd("/kill @e[type=phantom]")
	g.cmd("/time set 3000")
	// 2. アイアンゴーレム: 殻（ハスク）を殴って倒す → 村人に花
	g.cmd(fmt.Sprintf("/summon iron_golem %d 120 %d", hx+3, hz))
	g.cmd(fmt.Sprintf("/summon husk %d 120 %d", hx+6, hz+3))
	g.sleep(1)
	husk := g.find("husk")
	golem := g.find("iron_golem")
	ok = len(husk) > 0 && len(golem) > 0 && g.wait(20, func() bool {
		ev := g.aevents[husk[0]]
		for _, e := range ev {
			if e == 2 || e == 3 {
				return true
			}
		}
		return g.removed[husk[0]]
	})
	g.result(ok, "アイアンゴーレムが近くの敵（ハスク）を殴る")
	g.cmd("/kill @e[type=husk]")
	g.cmd(fmt.Sprintf("/summon villager %d 120 %d", hx+2, hz-2))
	ok = len(golem) > 0 && g.wait(10, func() bool {
		for _, e := range g.aevents[golem[0]] {
			if e == 19 {
				return true
			}
		}
		return false
	})
	g.result(ok, "近くに村人がいるとアイアンゴーレムが花を差し出す（ActorEvent 19）")
	g.cmd("/kill @e[type=iron_golem]")
	g.cmd("/kill @e[type=villager_v2]")
	// 3. 村人が扉を開ける: 部屋（扉 1 つ）の中の村人、外に堆肥箱（仕事場・朝）
	x0, y0, z0 := hx-20, int32(100), hz-20
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x0-1, y0-1, z0-1, x0+12, y0-1, z0+5))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x0-1, y0, z0-1, x0+12, y0+4, z0+5))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d oak_planks", x0, y0, z0, x0+4, y0+3, z0+4))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x0+1, y0, z0+1, x0+3, y0+2, z0+3))
	dx, dz := x0+4, z0+2
	g.cmd(fmt.Sprintf(`/setblock %d %d %d wooden_door ["upper_block_bit"=false]`, dx, y0, dz))
	g.cmd(fmt.Sprintf(`/setblock %d %d %d wooden_door ["upper_block_bit"=true]`, dx, y0+1, dz))
	g.cmd(fmt.Sprintf("/setblock %d %d %d composter", x0+9, y0, dz))
	g.cmd(fmt.Sprintf("/tp @s %d %d %d", x0+7, y0+3, z0+8))
	g.stand(mgl32.Vec3{float32(x0) + 7.5, float32(y0) + 3, float32(z0) + 8.5})
	g.sleep(2)
	key := [3]int32{dx, y0, dz}
	g.mu.Lock()
	closed := g.blocks[key]
	g.mu.Unlock()
	g.cmd(fmt.Sprintf("/summon villager %d %d %d", x0+2, y0, z0+2))
	opened := uint32(0)
	ok = g.wait(40, func() bool {
		if r, ok := g.blocks[key]; ok && r != closed && closed != 0 {
			opened = r
			return true
		}
		return false
	})
	g.result(ok, "村人が仕事場へ行くのに木の扉を開ける")
	ok = ok && g.wait(20, func() bool { return g.blocks[key] == closed })
	g.result(ok, "通ったあと扉を閉める")
	_ = opened
	g.cmd("/kill @e[type=villager_v2]")
	// 4. ネザーのベッドの爆発で火
	g.cmd("/execute in nether run fill 0 69 0 12 69 12 obsidian")
	g.cmd("/execute in nether run fill 0 70 0 12 76 12 air")
	g.cmd("/execute in nether run tp @s 10 70 10")
	if cd := waitDim(g.name, 6*time.Second); cd == nil || cd.Dimension != 1 {
		g.result(false, "ネザーへ行く")
		return
	}
	g.stand(mgl32.Vec3{10.5, 70, 10.5})
	g.sleep(1.5)
	g.cmd("/setblock 1 70 1 fire")
	g.sleep(0.5)
	g.mu.Lock()
	fire := g.blocks[[3]int32{1, 70, 1}]
	g.mu.Unlock()
	g.cmd("/clear")
	g.cmd("/give @s bed 1 14")
	g.cmd("/gamerule respawnblocksexplode true")
	g.sleep(0.5)
	g.hold(0)
	g.clickBlock(5, 69, 5, 1, 0)
	g.sleep(0.5)
	g.hold(1)
	g.clickBlock(5, 70, 5, 1, 1)
	nf := 0
	ok = fire != 0 && g.wait(4, func() bool {
		nf = 0
		for p, r := range g.blocks {
			if r == fire && p != [3]int32{1, 70, 1} {
				nf++
			}
		}
		return nf > 0
	})
	g.result(ok, fmt.Sprintf("ネザーでベッドを使うと爆発して火が付く（%d 個）", nf))
}

// g2dig: 行動パック tools/gt-join/testdata/g2pack をサーバーの behavior_packs/ に置き、ワールドの world_behavior_packs.json に
// [{"pack_id":"6b0f6b3e-2c1a-4f0e-9a51-7d2f1c0a9e11","version":[1,0,0]}] を書いて（karo:g2_ore: seconds_to_destroy 10・木のツルハシ 20・シャベル（タグ）5）。
// サバイバルで壊し始めたときのひび（LevelEvent 3600 の data = 65535/tick）で、サーバーの壊す時間を見る。
func g2dig(g *gx) {
	home := g.gd.PlayerPosition
	hx, hy, hz := int32(home[0]), int32(home[1]-1.62), int32(home[2])
	bp := protocol.BlockPos{hx + 2, hy, hz}
	g.cmd("/gamemode survival")
	g.cmd("/clear")
	g.cmd("/give @s wooden_pickaxe")
	g.cmd("/give @s wooden_shovel")
	g.cmd("/give @s stone_pickaxe")
	g.sleep(0.5)
	ticks := func(slot byte) float64 {
		g.cmd(fmt.Sprintf("/setblock %d %d %d karo:g2_ore", bp[0], bp[1], bp[2]))
		g.hold(slot)
		g.mu.Lock()
		n := len(g.evData[3600])
		g.mu.Unlock()
		for _, a := range []int32{protocol.PlayerActionStartBreak, protocol.PlayerActionAbortBreak} {
			g.tick++
			pk := &packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option([]protocol.PlayerBlockAction{{Action: a, BlockPos: bp, Face: 1}})
			_ = g.conn.WritePacket(pk)
			time.Sleep(300 * time.Millisecond)
		}
		var d int32
		g.wait(2, func() bool {
			if len(g.evData[3600]) > n {
				d = g.evData[3600][n]
				return true
			}
			return false
		})
		if d <= 0 {
			return -1
		}
		return 65535 / float64(d)
	}
	hand := ticks(8)
	wood := ticks(0)
	shovel := ticks(1)
	stone := ticks(2)
	g.result(hand > 250 && hand < 350, fmt.Sprintf("素手は 10 秒 ×1.5（%.0f tick）", hand))
	g.result(wood > 10 && wood < 20, fmt.Sprintf("木のツルハシは item_specific_speeds の 20 倍（%.0f tick）", wood))
	g.result(shovel > 50 && shovel < 70, fmt.Sprintf("シャベル（タグ is_shovel）は 5 倍（%.0f tick）", shovel))
	g.result(stone > 250 && stone < 350, fmt.Sprintf("表に無い石のツルハシは素手と同じ（%.0f tick）", stone))
}

// g2cmd: /ride（モブをモブに乗せる・降ろす・summon_rider）・/scriptevent（受け口）・/changesetting・/event entity（独自モブが無いので失敗の形だけ）
func g2cmd(g *gx) {
	home := g.gd.PlayerPosition
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamemode creative")
	g.cmd(fmt.Sprintf("/summon ravager %.1f %.1f %.1f", home[0]+4, home[1]-1.62, home[2]))
	g.cmd(fmt.Sprintf("/summon pillager %.1f %.1f %.1f", home[0]+6, home[1]-1.62, home[2]))
	g.sleep(1.5)
	rav, pil := g.find("ravager"), g.find("pillager")
	if len(rav) == 0 || len(pil) == 0 {
		g.result(false, "ラヴェジャーとピリジャーが出る")
		return
	}
	g.mu.Lock()
	nl := len(g.links)
	g.mu.Unlock()
	g.result(g.count("/ride @e[type=pillager] start_riding @e[type=ravager,c=1]") == 1, "/ride start_riding が 1 体")
	linked := func(from int, ty uint8) bool {
		for _, l := range g.links[from:] {
			if l.RiddenEntityUniqueID == int64(rav[0]) && l.RiderEntityUniqueID == int64(pil[0]) && l.Type == ty {
				return true
			}
		}
		return false
	}
	ok := g.wait(3, func() bool { return linked(nl, 1) })
	g.sleep(1)
	rp, pp := g.posOf(rav[0]), g.posOf(pil[0])
	g.result(ok && pp[1]-rp[1] > 1.5, fmt.Sprintf("乗った絵（SetActorLink 1）が来て、ピリジャーがラヴェジャーの上（高さの差 %.1f）", pp[1]-rp[1]))
	g.mu.Lock()
	nl = len(g.links)
	g.mu.Unlock()
	g.result(g.count("/ride @e[type=pillager] stop_riding") == 1, "/ride stop_riding")
	g.result(g.wait(3, func() bool { return linked(nl, 0) }), "降りた絵（SetActorLink 0）")
	g.result(g.count("/ride @e[type=ravager] summon_rider vindicator") == 1, "/ride summon_rider vindicator")
	g.sleep(1)
	vin := g.find("vindicator")
	g.result(len(vin) == 1 && g.posOf(vin[0])[1]-g.posOf(rav[0])[1] > 1.5, "呼んだヴィンディケーターが上に乗っている")
	g.result(g.count("/ride @e[type=ravager] evict_riders") == 1, "/ride evict_riders で降ろす")
	g.result(!g.try("/ride @e[type=pillager] start_riding @e[type=pillager]"), "自分に乗るのは失敗")
	g.result(g.try("/scriptevent karo:test hello world"), "/scriptevent を受け取る（返事は成功）")
	g.result(!g.try("/scriptevent nonamespace hi"), "/scriptevent の id に名前空間が無いと失敗")
	g.result(g.try("/changesetting difficulty hard") && g.try("/changesetting allow-cheats true"), "/changesetting difficulty・allow-cheats")
	g.result(!g.try("/event entity @e[type=ravager] minecraft:no_such_event"), "/event entity はバニラのモブでは失敗（独自モブだけ）")
}

// g2frame: 額縁 → コンパレーター → ランプ。物を入れると点き、叩いて落とすと消える。
func g2frame(g *gx) {
	home := g.gd.PlayerPosition
	x, y, z := int32(home[0])+3, int32(home[1]-1.62), int32(home[2])+3
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamemode creative")
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", x-1, y-1, z-1, x+3, y-1, z+1))
	g.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", x-1, y, z-1, x+3, y+2, z+1))
	g.cmd(fmt.Sprintf(`/setblock %d %d %d frame ["facing_direction"=1]`, x, y, z))
	g.cmd(fmt.Sprintf(`/setblock %d %d %d unpowered_comparator ["minecraft:cardinal_direction"="west"]`, x+1, y, z))
	g.cmd(fmt.Sprintf("/setblock %d %d %d redstone_lamp", x+2, y, z))
	g.cmd("/clear")
	g.cmd("/give @s apple 1")
	g.sleep(1)
	lamp := fmt.Sprintf("/testforblock %d %d %d lit_redstone_lamp", x+2, y, z)
	g.result(!g.try(lamp), "額縁が空ならランプは消えている")
	g.hold(0)
	g.clickBlock(x, y, z, 1, 0)
	ok := false
	for i := 0; i < 6 && !ok; i++ {
		g.sleep(0.5)
		ok = g.try(lamp)
	}
	g.result(ok, "額縁にリンゴを入れるとコンパレーターが読んでランプが点く")
	g.tick++
	pk := &packet.PlayerAuthInput{Position: g.at, Tick: g.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
	pk.InputData.Set(packet.InputFlagPerformBlockActions)
	pk.BlockActions = protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: protocol.BlockPos{x, y, z}, Face: 1}})
	_ = g.conn.WritePacket(pk)
	off := false
	for i := 0; i < 6 && !off; i++ {
		g.sleep(0.5)
		off = !g.try(lamp)
	}
	g.result(off, "叩いて中身を落とすとランプが消える")
}
