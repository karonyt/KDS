package main

// "cmb" モード: 戦い・ダメージの計算を BDS と karo で見比べる（KARO 側は src/game/combat.rs・survival.rs）。
// この接続を「受ける人」（名前は引数 2）にし、同じ所へもう 1 本「殴る人」（名前 + "A"）でつなぐ。
// 場面ごとに: 受ける人を全快 → 装備・効果を整える → 殴る → 受けた量・残り体力・ノックバックの速さを 1 行に出す。
//   RES <場面> dmg=<減った体力> hp=<残り> abs=<衝撃吸収> kb=<x,y,z> atk_hp=<殴った人の体力> ev=<出来事>
// KARO_CMB=場面1,場面2 で場面を選ぶ（既定は全部）。

import (
	"context"
	"fmt"
	"log/slog"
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

type cmbFrame struct {
	pos   mgl32.Vec3
	flags []int
	do    func()
	use   *protocol.UseItemTransactionData
}

type cmbClient struct {
	name      string
	conn      *minecraft.Conn
	gd        minecraft.GameData
	mu        sync.Mutex
	pos       mgl32.Vec3
	yaw       float32
	pitch     float32
	hold      []int // 押し続ける印（しゃがむ・走る）
	queue     []cmbFrame
	tick      uint64
	health    float32
	absorb    float32
	players   map[string]uint64
	kb        []string
	ev        []string
	log       bool
	effects   map[int32]int32
	lastActor uint64
	slots     map[uint32]protocol.ItemInstance
	hpLog     []float32
	food      float32
	sat       float32
	exh       float32
	exhSum    float32
	hpT       []string  // 体力の知らせ（reset からの ms: 値）
	snd       []string  // 届いた音（ms@名前/実体/extra）
	t0        time.Time // 隠し満腹度が減って exhaustion が 0 に戻った分も足した合計
}

func (c *cmbClient) itemID(n string) int32 {
	for _, it := range c.gd.Items {
		if it.Name == n {
			return int32(it.RuntimeID)
		}
	}
	return 0
}

func (c *cmbClient) cmd(line string) {
	_ = c.conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
	time.Sleep(120 * time.Millisecond)
}

func (c *cmbClient) holdSlot(slot byte) {
	c.mu.Lock()
	it := c.slots[uint32(slot)]
	c.mu.Unlock()
	_ = c.conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: c.gd.EntityRuntimeID, NewItem: it, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
}

var cmbReq int32 = -1000

// 手（hotbar 0）の物を防具の slot へ置く（ItemStackRequest の place）。持ち物の番号はサーバーが送ってきたもの
func (c *cmbClient) equipArmor(slot int) {
	c.mu.Lock()
	sid := c.slots[0].StackNetworkID
	c.mu.Unlock()
	cmbReq -= 2
	pl := &protocol.PlaceStackRequestAction{}
	pl.Count = 1
	pl.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 0, StackNetworkID: sid}
	pl.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerArmor}, Slot: byte(slot), StackNetworkID: 0}
	if err := c.conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: cmbReq, Actions: []protocol.StackRequestAction{pl}}}}); err != nil {
		fmt.Printf("[%s] 防具を着せられない: %v\n", c.name, err)
	}
	if os.Getenv("KARO_CMB_DEBUG") != "" {
		fmt.Printf("[%s] 防具 slot %d へ sid=%d\n", c.name, slot, sid)
	}
}

func (c *cmbClient) useAir(slot byte, id int32) {
	_ = c.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(slot), Position: c.pos,
		HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: id}, Count: 1}},
	}})
}

// 入力を 50ms ごとに送る（列に積んだ位置があればそれを 1 つずつ）。
func (c *cmbClient) inputLoop() {
	prev := c.pos
	for {
		time.Sleep(50 * time.Millisecond)
		c.mu.Lock()
		var f cmbFrame
		if len(c.queue) > 0 {
			f = c.queue[0]
			c.queue = c.queue[1:]
			c.pos = f.pos
		} else {
			f.pos = c.pos
		}
		c.tick++
		pk := &packet.PlayerAuthInput{Position: f.pos, Yaw: c.yaw, HeadYaw: c.yaw, Pitch: c.pitch, Tick: c.tick, Delta: f.pos.Sub(prev), InputData: protocol.NewInputFlags(packet.InputFlagCount),
			InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair,
			InteractPitch: c.pitch, InteractYaw: c.yaw, CameraOrientation: cmbLook(c.yaw, c.pitch)}
		for _, x := range c.hold {
			pk.InputData.Set(x)
		}
		for _, x := range f.flags {
			pk.InputData.Set(x)
		}
		if f.use != nil {
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(*f.use)
		}
		prev = f.pos
		c.mu.Unlock()
		_ = c.conn.WritePacket(pk)
		if f.do != nil {
			f.do()
		}
	}
}

func (c *cmbClient) push(fr ...cmbFrame) {
	c.mu.Lock()
	c.queue = append(c.queue, fr...)
	c.mu.Unlock()
}

func (c *cmbClient) waitQueue() {
	for {
		c.mu.Lock()
		n := len(c.queue)
		c.mu.Unlock()
		if n == 0 {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func (c *cmbClient) readLoop() {
	me := c.gd.EntityRuntimeID
	for {
		pk, err := c.conn.ReadPacket()
		if err != nil {
			fmt.Printf("[%s] 切れた: %v\n", c.name, err)
			return
		}
		c.mu.Lock()
		switch p := pk.(type) {
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == me {
				for _, a := range p.Attributes {
					switch a.Name {
					case "minecraft:health":
						if a.Value <= 0 && c.health > 0 {
							// 死んだ: 生き返る（BDS は Respawn 0 → こちらから 2、karo はこちらから送れば戻す）
							go func() {
								time.Sleep(500 * time.Millisecond)
								_ = c.conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: me, ActionType: protocol.PlayerActionRespawn})
								_ = c.conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
							}()
						}
						c.health = a.Value
						c.hpLog = append(c.hpLog, a.Value)
						c.hpT = append(c.hpT, fmt.Sprintf("%d:%.1f", time.Since(c.t0).Milliseconds(), a.Value))
					case "minecraft:absorption":
						c.absorb = a.Value
					case "minecraft:player.hunger":
						c.food = a.Value
					case "minecraft:player.saturation":
						c.sat = a.Value
					case "minecraft:player.exhaustion":
						if a.Value < c.exh {
							c.exhSum += 4 - c.exh + a.Value
						} else {
							c.exhSum += a.Value - c.exh
						}
						c.exh = a.Value
					}
				}
			}
		case *packet.LevelSoundEvent:
			if !c.t0.IsZero() {
				c.snd = append(c.snd, fmt.Sprintf("%d@%s/%s/%d", time.Since(c.t0).Milliseconds(), p.SoundType, strings.TrimPrefix(p.EntityType, "minecraft:"), p.ExtraData))
			}
		case *packet.PlaySound:
			if !c.t0.IsZero() {
				c.snd = append(c.snd, fmt.Sprintf("%d@ps:%s", time.Since(c.t0).Milliseconds(), p.SoundName))
			}
		case *packet.SetActorMotion:
			if p.EntityRuntimeID == me {
				c.kb = append(c.kb, fmt.Sprintf("%.4f,%.4f,%.4f", p.Velocity[0], p.Velocity[1], p.Velocity[2]))
			}
		case *packet.MotionPredictionHints:
			if p.EntityRuntimeID == me {
				c.ev = append(c.ev, fmt.Sprintf("hint(%.3f,%.3f,%.3f)", p.Velocity[0], p.Velocity[1], p.Velocity[2]))
			}
		case *packet.MovePlayer:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] MovePlayer rid=%d %v mode=%d\n", c.name, p.EntityRuntimeID, p.Position, p.Mode)
			}
		case *packet.SetPlayerGameType:
			fmt.Printf("[%s] ゲームモード %d\n", c.name, p.GameType)
		case *packet.CorrectPlayerMovePrediction:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] corr %v\n", c.name, p.Position)
			}
			c.ev = append(c.ev, fmt.Sprintf("corr(%.2f,%.2f,%.2f d=%.3f,%.3f,%.3f)", p.Position[0], p.Position[1], p.Position[2], p.Delta[0], p.Delta[1], p.Delta[2]))
		case *packet.Animate:
			c.ev = append(c.ev, fmt.Sprintf("anim%d@%d", p.ActionType, p.EntityRuntimeID))
		case *packet.MobEffect:
			if p.EntityRuntimeID == me {
				if p.Operation == packet.MobEffectRemove {
					delete(c.effects, p.EffectType)
				} else {
					c.effects[p.EffectType] = p.Amplifier
				}
			}
		case *packet.InventoryContent:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] InventoryContent win=%d n=%d slot0=%d\n", c.name, p.WindowID, len(p.Content), func() int32 {
					if len(p.Content) > 0 {
						return p.Content[0].Stack.NetworkID
					}
					return -1
				}())
			}
			if p.WindowID == 0 {
				for i, it := range p.Content {
					c.slots[uint32(i)] = it
				}
			}
		case *packet.InventorySlot:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] InventorySlot win=%d slot=%d id=%d\n", c.name, p.WindowID, p.Slot, p.NewItem.Stack.NetworkID)
			}
			if p.WindowID == 0 {
				c.slots[p.Slot] = p.NewItem
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				if r.Status != 0 {
					fmt.Printf("[%s] スタック要求 %d 断られた %d\n", c.name, r.RequestID, r.Status)
				}
				for _, ci := range r.ContainerInfo {
					if ci.Container.ContainerID == protocol.ContainerHotBar || ci.Container.ContainerID == protocol.ContainerCombinedHotBarAndInventory || ci.Container.ContainerID == protocol.ContainerInventory {
						for _, sl := range ci.SlotInfo {
							it := c.slots[uint32(sl.Slot)]
							it.StackNetworkID = sl.StackNetworkID
							if sl.Count == 0 {
								it = protocol.ItemInstance{}
							}
							c.slots[uint32(sl.Slot)] = it
						}
					}
				}
			}
		case *packet.AddActor:
			c.lastActor = p.EntityRuntimeID
		case *packet.ActorEvent:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] ActorEvent rid=%d ev=%d\n", c.name, p.EntityRuntimeID, p.EventType)
			}
			if p.EntityRuntimeID == me {
				c.ev = append(c.ev, fmt.Sprintf("ev%d", p.EventType))
			}
		case *packet.AddPlayer:
			c.players[p.Username] = p.EntityRuntimeID
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				if !m.Success || c.log {
					fmt.Printf("[%s] 返事 ok=%v %s %v\n", c.name, m.Success, m.Message, m.Parameters)
				}
			}
		case *packet.Text:
			if c.log {
				fmt.Printf("[%s] 文字 %q %v\n", c.name, p.Message, p.Parameters)
			}
		case *packet.Respawn:
			if os.Getenv("KARO_CMB_DEBUG") != "" {
				fmt.Printf("[%s] Respawn state=%d\n", c.name, p.State)
			}
			if p.State == packet.RespawnStateSearchingForSpawn {
				go func() {
					_ = c.conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: me, ActionType: protocol.PlayerActionRespawn})
					_ = c.conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
				}()
			}
		}
		c.mu.Unlock()
	}
}

func (c *cmbClient) hunger() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return fmt.Sprintf("%.0f/%.2f/%.3f", c.food, c.sat, c.exhSum)
}

func (c *cmbClient) snapshot() (float32, float32) {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.health, c.absorb
}

func (c *cmbClient) reset() {
	c.mu.Lock()
	c.kb, c.ev, c.hpLog, c.hpT, c.snd = nil, nil, nil, nil, nil
	c.t0 = time.Now()
	c.mu.Unlock()
}

func cmbDial(addr, name string) *minecraft.Conn {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	d := minecraft.Dialer{ErrorLog: slog.New(slog.NewTextHandler(os.Stderr, nil))}
	d.IdentityData.DisplayName = name
	var conn *minecraft.Conn
	var err error
	if os.Getenv("KARO_RAKNET") != "" {
		conn, err = d.DialContext(ctx, "raknet", addr)
	} else {
		conn, err = d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	}
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	if err := conn.DoSpawnContext(ctx); err != nil {
		fmt.Println("NG スポーン:", err)
		os.Exit(1)
	}
	// KARO_CMB_NOLS_A=1: 殴る人だけ読み込み画面を閉じない（受ける人は KARO_NO_LOADSCREEN）
	if os.Getenv("KARO_CMB_NOLS_A") == "" {
		sendLoadingScreenEnd(conn)
	}
	return conn
}

func newCmbClient(conn *minecraft.Conn, name string) *cmbClient {
	gd := conn.GameData()
	return &cmbClient{name: name, conn: conn, gd: gd, pos: gd.PlayerPosition, log: os.Getenv("KARO_CMB_LOG") != "", players: map[string]uint64{}, slots: map[uint32]protocol.ItemInstance{}, health: 20, effects: map[int32]int32{}}
}

type cmbScene struct {
	name string
	// 殴る人の手（空なら素手）・殴る人の手のエンチャント
	weapon string
	wench  []string
	// 受ける人の防具（頭・胴・脚・足）とそれぞれのエンチャント
	armor []string
	aench []string
	vfx   []string // 受ける人の効果 "resistance 1"
	pre   []string // 始める前に受ける人が打つコマンド（終わったら post）
	post  []string
	afx   []string // 殴る人の効果
	how   string   // "" ふつう / "crit" 落ちながら / "sprint" 走って / "double" 素手→剣 5 tick あと / "env:<コマンド>"
	wait  int      // 殴ってから測るまでの ms
	sneak bool     // 受ける人がしゃがむ（盾）
	offh  string   // 受ける人のオフハンド
	hp    int      // 受ける人の体力をこれに（/damage で減らす）
	diff  string
}

// /damage の原因ごとに鉄の防具で減るか（10 を受ける。減れば 6）
func cmbCauseScenes() []cmbScene {
	iron := []string{"iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots"}
	out := []cmbScene{}
	for _, c := range []string{"lava", "fire_tick", "magma", "contact", "drowning", "suffocation", "starve", "wither", "freezing", "lightning", "block_explosion", "anvil", "falling_block", "fireworks", "thorns", "fly_into_wall", "sonic_boom", "stalactite", "override", "void", "mace_smash"} {
		out = append(out, cmbScene{name: "cause_" + c + "_iron", how: "env:damage @s 10 " + c, armor: iron})
	}
	out = append(out, cmbScene{name: "env_lava_iron", how: "env:lava", armor: iron, wait: 2000}, cmbScene{name: "env_fire_block_iron", how: "env:fire", armor: iron, wait: 2000})
	return out
}

// 弓・クロスボウ・トライデント・メイス（KARO_CMB_SET=ranged）
func cmbRangedScenes() []cmbScene {
	iron := []string{"iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots"}
	thunder := []string{"/weather thunder"}
	clear := []string{"/weather clear"}
	return []cmbScene{
		{name: "bow_tap", weapon: "bow", how: "shoot:bow:3", wait: 1500},
		{name: "bow_miss", weapon: "bow", how: "shoot:bow:25", wait: 4000, pre: []string{"/tp @s ~6 ~ ~"}},
		{name: "crossbow_miss", weapon: "crossbow", how: "shoot:crossbow:30", wait: 4000, pre: []string{"/tp @s ~6 ~ ~"}},
		{name: "trident_miss", weapon: "trident", how: "shoot:trident:15", wait: 4000, pre: []string{"/tp @s ~6 ~ ~"}},
		{name: "bow_half", weapon: "bow", how: "shoot:bow:8", wait: 1500},
		{name: "bow_full", weapon: "bow", how: "shoot:bow:25", wait: 1500},
		{name: "bow_full2", weapon: "bow", how: "shoot:bow:25", wait: 1500},
		{name: "bow_full3", weapon: "bow", how: "shoot:bow:25", wait: 1500},
		{name: "bow_full4", weapon: "bow", how: "shoot:bow:25", wait: 1500},
		{name: "bow_full5", weapon: "bow", how: "shoot:bow:25", wait: 1500},
		{name: "bow_power1b", weapon: "bow", wench: []string{"power 1"}, how: "shoot:bow:25", wait: 1500},
		{name: "bow_power5b", weapon: "bow", wench: []string{"power 5"}, how: "shoot:bow:25", wait: 1500, vfx: []string{"absorption 3"}},
		{name: "bow_flameb", weapon: "bow", wench: []string{"flame 1"}, how: "shoot:bow:25", wait: 5000},
		{name: "bow_power1", weapon: "bow", wench: []string{"power 1"}, how: "shoot:bow:25", wait: 1500},
		{name: "bow_power5", weapon: "bow", wench: []string{"power 5"}, how: "shoot:bow:25", wait: 1500, vfx: []string{"absorption 3"}},
		{name: "bow_punch1", weapon: "bow", wench: []string{"punch 1"}, how: "shoot:bow:25", wait: 1500},
		{name: "bow_punch2", weapon: "bow", wench: []string{"punch 2"}, how: "shoot:bow:25", wait: 1500},
		{name: "bow_flame", weapon: "bow", wench: []string{"flame 1"}, how: "shoot:bow:25", wait: 5000},
		{name: "bow_full_iron", weapon: "bow", how: "shoot:bow:25", armor: iron, wait: 1500},
		{name: "bow_full_iron_pp4", weapon: "bow", how: "shoot:bow:25", armor: iron, aench: []string{"projectile_protection 4"}, wait: 1500},
		{name: "crossbow", weapon: "crossbow", how: "shoot:crossbow:30", wait: 1500},
		{name: "crossbow2", weapon: "crossbow", how: "shoot:crossbow:30", wait: 1500},
		{name: "crossbow_multishot", weapon: "crossbow", wench: []string{"multishot 1"}, how: "shoot:crossbow:30", wait: 1500},
		{name: "crossbow_piercing4", weapon: "crossbow", wench: []string{"piercing 4"}, how: "shoot:crossbow:30", wait: 1500},
		{name: "crossbow_quick3", weapon: "crossbow", wench: []string{"quick_charge 3"}, how: "shoot:crossbow:12", wait: 1500},
		{name: "trident_throw", weapon: "trident", how: "shoot:trident:15", wait: 1500},
		{name: "trident_throw2", weapon: "trident", how: "shoot:trident:15", wait: 1500},
		{name: "trident_impaling5", weapon: "trident", wench: []string{"impaling 5"}, how: "shoot:trident:15", wait: 1500},
		{name: "trident_impaling5_rain", weapon: "trident", wench: []string{"impaling 5"}, how: "shoot:trident:15", wait: 1500, pre: []string{"/weather rain"}, post: clear},
		{name: "trident_loyalty3", weapon: "trident", wench: []string{"loyalty 3"}, how: "shoot:trident:15", wait: 3000},
		{name: "trident_channeling", weapon: "trident", wench: []string{"channeling 1"}, how: "shoot:trident:15", wait: 3000, pre: thunder, post: clear, vfx: []string{"absorption 3"}},
		{name: "mace_at0.05", weapon: "mace", how: "smash:6@0.05", vfx: []string{"absorption 6"}},
		{name: "mace_at0.5", weapon: "mace", how: "smash:6@0.5", vfx: []string{"absorption 6"}},
		{name: "mace_at2", weapon: "mace", how: "smash:6@2", vfx: []string{"absorption 6"}},
		{name: "mace_at3", weapon: "mace", how: "smash:6@3", vfx: []string{"absorption 6"}},
		{name: "mace_fall2.5", weapon: "mace", how: "smash:3.7"},
		{name: "mace_fall3", weapon: "mace", how: "smash:4.2", vfx: []string{"absorption 2"}},
		{name: "mace_fall5", weapon: "mace", how: "smash:6.2", vfx: []string{"absorption 4"}},
		{name: "mace_fall8", weapon: "mace", how: "smash:9.2", vfx: []string{"absorption 4"}, afx: []string{"resistance 4"}},
		{name: "mace_fall12", weapon: "mace", how: "smash:13.2", vfx: []string{"absorption 6"}, afx: []string{"resistance 4"}},
		{name: "mace_density3_5", weapon: "mace", wench: []string{"density 3"}, how: "smash:6.2", vfx: []string{"absorption 6"}},
		{name: "mace_density5_5", weapon: "mace", wench: []string{"density 5"}, how: "smash:6.2", vfx: []string{"absorption 6"}},
		{name: "mace_fall5_iron", weapon: "mace", how: "smash:6.2", armor: iron, vfx: []string{"absorption 4"}},
		{name: "mace_breach4_5_iron", weapon: "mace", wench: []string{"breach 4"}, how: "smash:6.2", armor: iron, vfx: []string{"absorption 4"}},
		{name: "mace_breach2_ground_iron", weapon: "mace", wench: []string{"breach 2"}, armor: iron},
		{name: "mace_breach4_ground_iron", weapon: "mace", wench: []string{"breach 4"}, armor: iron},
		{name: "mace_wind3_5", weapon: "mace", wench: []string{"wind_burst 3"}, how: "smash:6.2", vfx: []string{"absorption 4"}},
	}
}

// 空腹（KARO_CMB_SET=hunger）。hun= は 満腹度/隠し満腹度/exhaustion の合計
func cmbHungerScenes() []cmbScene {
	return []cmbScene{
		{name: "hun_idle", how: "move:walk:0", wait: 5000},
		{name: "hun_walk100", how: "move:walk:100"},
		{name: "hun_sprint100", how: "move:sprint:100"},
		{name: "hun_jump100", how: "move:jump:100"},
		{name: "hun_sprintjump100", how: "move:sprintjump:100"},
		{name: "hun_swim100", how: "move:swim:100"},
		{name: "hun_hits10", weapon: "diamond_sword", how: "hits:10", vfx: []string{"resistance 4"}},
		{name: "hun_hurt", how: "env:damage @s 4"},
		{name: "hun_regen16", how: "env:natural", hp: 10, wait: 16000},
	}
}

// 合っていない物を詳しく見る場面（KARO_CMB_SET=probe）
func cmbProbeScenes() []cmbScene {
	return []cmbScene{
		{name: "fb_none", how: "env:damage @s 10 falling_block"},
		{name: "fb_ironhelm", how: "env:damage @s 10 falling_block", armor: []string{"iron_helmet"}},
		{name: "fb_diahelm", how: "env:damage @s 10 falling_block", armor: []string{"diamond_helmet"}},
		{name: "fb_iron_nohelm", how: "env:damage @s 10 falling_block", armor: []string{"iron_chestplate", "iron_leggings", "iron_boots"}},
		{name: "fb_iron_p4", how: "env:damage @s 10 falling_block", armor: []string{"iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots"}, aench: []string{"protection 4"}},
		{name: "fb_anvil_none", how: "env:damage @s 10 anvil"},
		{name: "fb_anvil_ironhelm", how: "env:damage @s 10 anvil", armor: []string{"iron_helmet"}},
		{name: "fb_dmg4_ironhelm", how: "env:damage @s 4 falling_block", armor: []string{"iron_helmet"}},
		{name: "suff_dmg_open", how: "env:damage @s 10 suffocation"},
		{name: "suff_dmg_wall", how: "env:wall_damage", wait: 600},
		{name: "suff_real2", how: "env:wall", wait: 2000},
		{name: "lava_1s", how: "env:lava", wait: 1000},
		{name: "lava_3s", how: "env:lava", wait: 3000},
		{name: "lava_2s_fr", how: "env:lava", wait: 2000, vfx: []string{"fire_resistance 0"}},
		{name: "fire_1s", how: "env:fire", wait: 1000},
		{name: "fire_3s", how: "env:fire", wait: 3000},
	}
}

func cmbScenes() []cmbScene {
	iron := []string{"iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots"}
	dia := []string{"diamond_helmet", "diamond_chestplate", "diamond_leggings", "diamond_boots"}
	neth := []string{"netherite_helmet", "netherite_chestplate", "netherite_leggings", "netherite_boots"}
	leather := []string{"leather_helmet", "leather_chestplate", "leather_leggings", "leather_boots"}
	p4 := []string{"protection 4"}
	return []cmbScene{
		{name: "pig", how: "pig"},
		{name: "fist"},
		{name: "wood_sword", weapon: "wooden_sword"},
		{name: "stone_sword", weapon: "stone_sword"},
		{name: "iron_sword", weapon: "iron_sword"},
		{name: "dia_sword", weapon: "diamond_sword"},
		{name: "neth_sword", weapon: "netherite_sword"},
		{name: "dia_axe", weapon: "diamond_axe"},
		{name: "iron_axe", weapon: "iron_axe"},
		{name: "dia_pick", weapon: "diamond_pickaxe"},
		{name: "dia_shovel", weapon: "diamond_shovel"},
		{name: "trident_melee", weapon: "trident"},
		{name: "mace_ground", weapon: "mace"},
		{name: "dia_sharp1", weapon: "diamond_sword", wench: []string{"sharpness 1"}},
		{name: "dia_sharp5", weapon: "diamond_sword", wench: []string{"sharpness 5"}},
		{name: "dia_crit", weapon: "diamond_sword", how: "crit"},
		{name: "fist_crit", how: "crit"},
		{name: "dia_sharp5_crit", weapon: "diamond_sword", wench: []string{"sharpness 5"}, how: "crit", vfx: []string{"absorption 3"}},
		{name: "dia_sprint", weapon: "diamond_sword", how: "sprint"},
		{name: "dia_kb1", weapon: "diamond_sword", wench: []string{"knockback 1"}},
		{name: "dia_kb2", weapon: "diamond_sword", wench: []string{"knockback 2"}},
		{name: "dia_kb1_again", weapon: "diamond_sword", wench: []string{"knockback 1"}},
		{name: "dia_kb1_sprint", weapon: "diamond_sword", wench: []string{"knockback 1"}, how: "sprint"},
		{name: "dia_kb2_sprint", weapon: "diamond_sword", wench: []string{"knockback 2"}, how: "sprint"},
		{name: "fist_sprint", how: "sprint"},
		{name: "dia_v_neth1_kb", weapon: "diamond_sword", armor: []string{"netherite_helmet"}},
		{name: "dia_v_neth_plain", weapon: "diamond_sword", armor: []string{"netherite_helmet", "netherite_chestplate", "netherite_leggings", "netherite_boots"}},
		{name: "dia_str1", weapon: "diamond_sword", afx: []string{"strength 0"}},
		{name: "dia_str2", weapon: "diamond_sword", afx: []string{"strength 1"}},
		{name: "dia_str1_crit", weapon: "diamond_sword", afx: []string{"strength 0"}, how: "crit", vfx: []string{"absorption 3"}},
		{name: "dia_sharp5_str1", weapon: "diamond_sword", wench: []string{"sharpness 5"}, afx: []string{"strength 0"}, vfx: []string{"absorption 3"}},
		{name: "dia_weak2", weapon: "diamond_sword", afx: []string{"weakness 1"}},
		{name: "dia_sharp3", weapon: "diamond_sword", wench: []string{"sharpness 3"}},
		{name: "fist_str1", afx: []string{"strength 0"}},
		{name: "dia_weak1", weapon: "diamond_sword", afx: []string{"weakness 0"}},
		{name: "fist_weak1", afx: []string{"weakness 0"}},
		{name: "dia_v_res1", weapon: "diamond_sword", vfx: []string{"resistance 0"}},
		{name: "dia_v_res2", weapon: "diamond_sword", vfx: []string{"resistance 1"}},
		{name: "dia_v_leather", weapon: "diamond_sword", armor: leather},
		{name: "dia_v_iron", weapon: "diamond_sword", armor: iron},
		{name: "dia_v_dia", weapon: "diamond_sword", armor: dia},
		{name: "dia_v_neth", weapon: "diamond_sword", armor: neth},
		{name: "fist_v_dia", armor: dia},
		{name: "dia_sharp5_v_iron", weapon: "diamond_sword", wench: []string{"sharpness 5"}, armor: iron},
		{name: "dia_sharp5_v_iron_p4", weapon: "diamond_sword", wench: []string{"sharpness 5"}, armor: iron, aench: p4},
		{name: "dia_v_iron_p4", weapon: "diamond_sword", armor: iron, aench: p4},
		{name: "dia_v_dia_p4", weapon: "diamond_sword", armor: dia, aench: p4},
		{name: "neth_sharp5_crit_v_neth_p4", weapon: "netherite_sword", wench: []string{"sharpness 5"}, how: "crit", armor: neth, aench: p4, vfx: []string{"absorption 3"}},
		{name: "dia_v_neth_kb", weapon: "diamond_sword", wench: []string{"knockback 2"}, armor: neth},
		{name: "dia_v_iron_thorns3", weapon: "diamond_sword", armor: iron, aench: []string{"thorns 3"}},
		{name: "dia_fire2", weapon: "diamond_sword", wench: []string{"fire_aspect 2"}, wait: 4500},
		{name: "double_fist_dia", weapon: "diamond_sword", how: "double"},
		{name: "double_dia_fist", weapon: "diamond_sword", how: "double2"},
		{name: "shield_front", weapon: "diamond_sword", sneak: true, offh: "shield"},
		{name: "shield_axe", weapon: "diamond_axe", sneak: true, offh: "shield"},
		{name: "totem", weapon: "diamond_sword", hp: 2, offh: "totem_of_undying", wait: 1500},
		{name: "abs_gapple", weapon: "diamond_sword", vfx: []string{"absorption 1"}},
		// 環境（/damage と効果）
		{name: "env_damage10", how: "env:damage @s 10"},
		{name: "env_damage10_iron", how: "env:damage @s 10", armor: iron},
		{name: "env_attack10_iron", how: "env:damage @s 10 entity_attack", armor: iron},
		{name: "env_attack10_iron_p4", how: "env:damage @s 10 entity_attack", armor: iron, aench: p4},
		{name: "env_fall10_iron_ff4", how: "env:damage @s 10 fall", armor: iron, aench: []string{"feather_falling 4"}},
		{name: "env_fall10_res1", how: "env:damage @s 10 fall", vfx: []string{"resistance 0"}},
		{name: "env_fire10_fp4", how: "env:damage @s 10 fire", armor: iron, aench: []string{"fire_protection 4"}},
		{name: "env_blast10_bp4", how: "env:damage @s 10 entity_explosion", armor: iron, aench: []string{"blast_protection 4"}},
		{name: "env_blast10_iron", how: "env:damage @s 10 entity_explosion", armor: iron},
		{name: "env_proj10_pp4", how: "env:damage @s 10 projectile", armor: iron, aench: []string{"projectile_protection 4"}},
		{name: "env_magic10_iron_p4", how: "env:damage @s 10 magic", armor: iron, aench: p4},
		{name: "env_poison", how: "env:effect @s poison 5 0", wait: 5200},
		{name: "env_wither", how: "env:effect @s wither 5 0", wait: 5200},
		{name: "env_harm1", how: "env:effect @s instant_damage 1 0", wait: 500},
		{name: "env_harm2_iron_p4", how: "env:effect @s instant_damage 1 1", armor: iron, aench: p4, wait: 500},
		{name: "env_regen1", how: "env:effect @s regeneration 5 0", hp: 10, wait: 5200},
		{name: "env_heal1", how: "env:effect @s instant_health 1 0", hp: 10, wait: 500},
		{name: "env_fall_real8", how: "fall:8", wait: 800},
		{name: "env_fall_real8_iron_ff4", how: "fall:8", armor: iron, aench: []string{"feather_falling 4"}, wait: 800},
		{name: "env_fall_real8_jb", how: "fall:8", vfx: []string{"jump_boost 1"}, wait: 800},
		{name: "env_starve", how: "env:starve", wait: 9000},
		// 自然回復: 8 秒・16 秒で何回治るか（BDS は満腹でも 4 秒に 1 回、2283c1c）
		{name: "regen_natural8", how: "env:natural", hp: 10, wait: 8000},
		{name: "regen_natural16", how: "env:natural", hp: 6, wait: 16000},
		{name: "mob_zombie_easy", how: "mob:zombie", diff: "easy", wait: 3000},
		{name: "mob_zombie_normal", how: "mob:zombie", diff: "normal", wait: 3000},
		{name: "mob_zombie_hard", how: "mob:zombie", diff: "hard", wait: 3000},
		{name: "mob_zombie_hard_iron", how: "mob:zombie", diff: "hard", armor: []string{"iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots"}, wait: 3000},
		{name: "mob_husk_normal", how: "mob:husk", diff: "normal", wait: 3000},
		{name: "mob_spider_normal", how: "mob:spider", diff: "normal", wait: 3000},
		{name: "mob_vindicator_normal", how: "mob:vindicator", diff: "normal", wait: 3000},
		{name: "env_lava", how: "env:lava", wait: 2000},
		{name: "env_fire_block", how: "env:fire", wait: 2000},
	}
}

func cmbTest(conn *minecraft.Conn, name string) {
	addr := os.Args[1]
	v := newCmbClient(conn, name)
	ac := cmbDial(addr, name+"A")
	a := newCmbClient(ac, name+"A")
	fmt.Printf("[cmb] 受ける人 %s rid=%d / 殴る人 %s rid=%d\n", v.name, v.gd.EntityRuntimeID, a.name, a.gd.EntityRuntimeID)
	go v.readLoop()
	go a.readLoop()
	base := v.gd.PlayerPosition
	bx, by, bz := int(math.Floor(float64(base[0]))), int(math.Floor(float64(base[1]-1.62)))+2, int(math.Floor(float64(base[2])))
	if s := os.Getenv("KARO_CMB_BASE"); s != "" {
		fmt.Sscanf(s, "%d,%d,%d", &bx, &by, &bz)
	}
	vpos := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	apos := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) - 1.5}
	v.pos, a.pos = vpos, apos
	v.yaw, a.yaw = 180, 0
	go v.inputLoop()
	go a.inputLoop()
	time.Sleep(1500 * time.Millisecond)
	v.cmd("/gamerule commandblocksenabled false")
	v.cmd("/gamerule pvp true")
	v.cmd("/gamerule doimmediaterespawn true")
	v.cmd("/gamerule naturalregeneration false")
	v.cmd("/gamerule domobspawning false")
	v.cmd("/time set noon")
	v.cmd("/weather clear")
	v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx-6, by, bz-8, bx+6, by+12, bz+8))
	v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx-6, by-1, bz-8, bx+6, by-1, bz+8))
	// 溶岩・火の場所（受ける人の横 x+4）
	v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by-2, bz-1, bx+5, by-2, bz+1))
	v.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 180 0", "@s", vpos[0], by, vpos[2]))
	a.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 0 0", "@s", apos[0], by, apos[2]))
	v.cmd(fmt.Sprintf("/gamemode survival %s", "@s"))
	a.cmd(fmt.Sprintf("/gamemode survival %s", "@s"))
	if d := os.Getenv("KARO_CMB_DIFF"); d != "" {
		v.cmd("/difficulty " + d)
	} else {
		v.cmd("/difficulty normal")
	}
	time.Sleep(1000 * time.Millisecond)
	var vrid uint64
	for i := 0; i < 50 && vrid == 0; i++ {
		a.mu.Lock()
		for n, id := range a.players {
			if strings.HasPrefix(n, v.name) && !strings.HasPrefix(n, v.name+"A") {
				vrid = id
			}
		}
		a.mu.Unlock()
		time.Sleep(100 * time.Millisecond)
	}
	fmt.Printf("[cmb] 殴る人から見た受ける人 rid=%d\n", vrid)
	want := map[string]bool{}
	if s := os.Getenv("KARO_CMB"); s != "" {
		for _, x := range strings.Split(s, ",") {
			want[x] = true
		}
	}
	from := os.Getenv("KARO_CMB_FROM")
	all := append(cmbScenes(), cmbCauseScenes()...)
	switch os.Getenv("KARO_CMB_SET") {
	case "probe":
		all = cmbProbeScenes()
	case "ranged":
		all = cmbRangedScenes()
	case "bowdist":
		// 満タンの弓の分布（KARO_CMB_N 発。会心の上乗せの幅を BDS と比べる）
		n := 30
		if v, err := strconv.Atoi(os.Getenv("KARO_CMB_N")); err == nil && v > 0 {
			n = v
		}
		all = nil
		for i := 1; i <= n; i++ {
			all = append(all, cmbScene{name: fmt.Sprintf("bowd%02d", i), weapon: "bow", how: "shoot:bow:25", wait: 1500})
		}
	case "hunger":
		all = cmbHungerScenes()
	}
	for _, sc := range all {
		if len(want) > 0 && !want[sc.name] {
			continue
		}
		// KARO_CMB_FROM=場面: その場面から始める
		if from != "" {
			if sc.name != from {
				continue
			}
			from = ""
		}
		// 殴りが突き返された（持ち物の知らせが遅れた）ときは 2 回までやり直す
		for try_ := 0; try_ < 3; try_++ {
			if cmbRun(v, a, vrid, sc, vpos, apos, bx, by, bz, try_ == 2) {
				break
			}
			fmt.Printf("[cmb] %s やり直し\n", sc.name)
		}
	}
	fmt.Println("[cmb] おわり")
	time.Sleep(500 * time.Millisecond)
	_ = a.conn.Close()
	_ = conn.Close()
	time.Sleep(1500 * time.Millisecond)
	fmt.Println("OK")
	os.Exit(0)
}

func cmbRun(v, a *cmbClient, vrid uint64, sc cmbScene, vpos, apos mgl32.Vec3, bx, by, bz int, last bool) bool {
	// 整える
	for _, c := range []*cmbClient{v, a} {
		c.mu.Lock()
		c.queue, c.hold = nil, nil
		c.mu.Unlock()
		c.cmd("/clear @s")
		c.cmd("/effect @s clear")
		c.cmd("/effect @s instant_health 1 6 true")
		c.cmd("/effect @s saturation 1 20 true")
		c.holdSlot(0)
	}
	v.pos, a.pos = vpos, apos
	v.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 180 0", "@s", vpos[0], by, vpos[2]))
	a.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 0 0", "@s", apos[0], by, apos[2]))
	v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+3, by-1, bz-1, bx+5, by+1, bz+1))
	v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx+3, by-1, bz-1, bx+5, by-1, bz+1))
	// 受ける人の防具
	for i, it := range sc.armor {
		v.cmd(fmt.Sprintf("/give %s %s", "@s", it))
		time.Sleep(150 * time.Millisecond)
		if len(sc.aench) > 0 {
			for _, e := range sc.aench {
				v.cmd(fmt.Sprintf("/enchant %s %s", "@s", e))
			}
		}
		// 持ち物の知らせ（エンチャント後）を取り直してから手で使って着る
		v.cmd("/give @s stick")
		v.cmd("/clear @s stick")
		time.Sleep(300 * time.Millisecond)
		if os.Getenv("KARO_CMB_STACKREQ") != "" {
			v.equipArmor(i)
		} else {
			v.mu.Lock()
			held := v.slots[0]
			v.mu.Unlock()
			v.holdSlot(0)
			v.push(cmbFrame{pos: v.pos, use: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0, HeldItem: held, Position: v.pos,
				ClientPrediction: protocol.ClientPredictionSuccess,
			}})
			v.waitQueue()
		}
		time.Sleep(250 * time.Millisecond)
	}
	if sc.offh != "" {
		v.cmd(fmt.Sprintf("/replaceitem entity %s slot.weapon.offhand 0 %s", "@s", sc.offh))
	}
	// 殴る人の手
	if sc.weapon != "" {
		a.cmd(fmt.Sprintf("/give %s %s", "@s", sc.weapon))
		time.Sleep(150 * time.Millisecond)
		for _, e := range sc.wench {
			a.cmd(fmt.Sprintf("/enchant %s %s", "@s", e))
		}
		if sc.weapon == "bow" || sc.weapon == "crossbow" {
			a.cmd("/give @s arrow 64")
		}
		// エンチャントのあとの持ち物を取り直す（BDS は /enchant のあと送ってこない）
		a.cmd("/give @s stick")
		a.cmd("/clear @s stick")
	}
	for _, c := range sc.pre {
		v.cmd(c)
	}
	for _, e := range sc.vfx {
		v.cmd(fmt.Sprintf("/effect %s %s 60 %s true", "@s", strings.Fields(e)[0], strings.Fields(e)[1]))
	}
	for _, e := range sc.afx {
		a.cmd(fmt.Sprintf("/effect %s %s 60 %s true", "@s", strings.Fields(e)[0], strings.Fields(e)[1]))
	}
	if sc.hp > 0 {
		time.Sleep(700 * time.Millisecond)
		h, _ := v.snapshot()
		if d := int(h) - sc.hp; d > 0 {
			v.cmd(fmt.Sprintf("/damage %s %d", "@s", d))
		}
	}
	if sc.sneak {
		v.mu.Lock()
		v.hold = []int{packet.InputFlagSneaking, packet.InputFlagSneakDown}
		v.mu.Unlock()
		v.push(cmbFrame{pos: vpos, flags: []int{packet.InputFlagStartSneaking}})
	}
	// 無敵時間が切れるのを待つ（持ち物の知らせが届いてから手を決める）
	time.Sleep(700 * time.Millisecond)
	a.holdSlot(0)
	if os.Getenv("KARO_CMB_DEBUG") != "" {
		a.mu.Lock()
		fmt.Printf("[cmb] 殴る人の手 %+v\n", a.slots[0])
		a.mu.Unlock()
	}
	time.Sleep(500 * time.Millisecond)
	h0, ab0 := v.snapshot()
	ah0, _ := a.snapshot()
	vh0, ah0h := v.hunger(), a.hunger()
	v.reset()
	a.reset()
	wid := a.itemID("minecraft:" + sc.weapon)
	if sc.weapon == "" {
		wid = 0
	}
	_ = wid
	hit := func(slot byte) func() {
		return func() {
			a.mu.Lock()
			held := a.slots[uint32(slot)]
			pos := a.pos
			a.mu.Unlock()
			hv := os.Getenv("KARO_CMB_HV")
			if !strings.Contains(hv, "noanim") {
				_ = a.conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: a.gd.EntityRuntimeID})
			}
			if strings.Contains(hv, "empty") {
				held = protocol.ItemInstance{}
			}
			if strings.Contains(hv, "nosid") {
				held.StackNetworkID = 0
			}
			tr := &packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: vrid, ActionType: protocol.UseItemOnEntityActionAttack, HotBarSlot: int32(slot), Position: pos,
				ClickedPosition: mgl32.Vec3{0, 1, 0}, HeldItem: held,
			}}
			if strings.Contains(hv, "legacy") {
				tr.LegacyRequestID = -2
			}
			if strings.Contains(hv, "feet") {
				tr.TransactionData.(*protocol.UseItemOnEntityTransactionData).Position = pos.Sub(mgl32.Vec3{0, 1.62, 0})
			}
			_ = a.conn.WritePacket(tr)
		}
	}
	wait := 700
	if sc.wait > 0 {
		wait = sc.wait
	}
	switch {
	case sc.how == "":
		a.push(cmbFrame{pos: apos, do: hit(0)})
	case sc.how == "crit":
		// ジャンプ: vy=0.42、重力 0.08・空気 0.98。下り始めて 2 tick 目で殴る
		p := apos
		vy := float32(0.42)
		fr := []cmbFrame{}
		for i := 0; i < 14; i++ {
			flags := []int{}
			if i == 0 {
				flags = []int{packet.InputFlagStartJumping, packet.InputFlagJumping, packet.InputFlagJumpDown, packet.InputFlagJumpPressedRaw, packet.InputFlagJumpCurrentRaw}
			}
			p[1] += vy
			vy = (vy - 0.08) * 0.98
			if p[1] < apos[1] {
				p[1] = apos[1]
			}
			f := cmbFrame{pos: p, flags: flags}
			if i == 7 {
				f.do = hit(0)
			}
			fr = append(fr, f)
		}
		a.push(fr...)
	case sc.how == "sprint":
		// 1 ブロック後ろから走って近づき殴る
		p := apos
		p[2] -= 1.2
		a.pos = p
		a.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 0 0", "@s", p[0], by, p[2]))
		time.Sleep(300 * time.Millisecond)
		fr := []cmbFrame{{pos: p, flags: []int{packet.InputFlagStartSprinting, packet.InputFlagSprinting, packet.InputFlagUp, packet.InputFlagSprintDown}}}
		for i := 0; i < 4; i++ {
			p[2] += 0.3
			f := cmbFrame{pos: p, flags: []int{packet.InputFlagSprinting, packet.InputFlagUp, packet.InputFlagSprintDown}}
			if i == 3 {
				f.do = hit(0)
			}
			fr = append(fr, f)
		}
		fr = append(fr, cmbFrame{pos: p, flags: []int{packet.InputFlagStopSprinting}})
		a.push(fr...)
	case sc.how == "double" || sc.how == "double2":
		// 素手（手は空にしたまま slot 1）→ 5 tick → 剣（slot 0）。double2 は逆
		first, second := byte(1), byte(0)
		if sc.how == "double2" {
			first, second = 0, 1
		}
		a.holdSlot(first)
		time.Sleep(200 * time.Millisecond)
		a.push(cmbFrame{pos: apos, do: hit(first)}, cmbFrame{pos: apos}, cmbFrame{pos: apos}, cmbFrame{pos: apos},
			cmbFrame{pos: apos, do: func() { a.holdSlot(second) }}, cmbFrame{pos: apos, do: hit(second)})
	case sc.how == "pig":
		// 豚を殴る（確かめ用）
		a.cmd(fmt.Sprintf("/summon pig %.2f %d %.2f", apos[0], by, apos[2]+1.5))
		time.Sleep(500 * time.Millisecond)
		var pig uint64
		a.mu.Lock()
		pig = a.lastActor
		a.mu.Unlock()
		fmt.Printf("[cmb] 豚 rid=%d\n", pig)
		a.push(cmbFrame{pos: apos, do: func() {
			_ = a.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: pig, ActionType: protocol.UseItemOnEntityActionAttack, HotBarSlot: 0, Position: a.pos, HeldItem: a.slots[0]}})
		}})
	case strings.HasPrefix(sc.how, "mob:"):
		// モブに殴らせる（受ける人の前 z+1.6）。最初の 1 回の量を first= に出す
		if sc.diff != "" {
			v.cmd("/difficulty " + sc.diff)
		}
		v.cmd(fmt.Sprintf("/summon %s %.2f %d %.2f", strings.TrimPrefix(sc.how, "mob:"), vpos[0], by, vpos[2]+1.6))
	case strings.HasPrefix(sc.how, "env:"):
		c := strings.TrimPrefix(sc.how, "env:")
		switch c {
		case "lava", "fire":
			blk := map[string]string{"lava": "lava", "fire": "fire"}[c]
			v.cmd(fmt.Sprintf("/setblock %d %d %d %s", bx+4, by, bz, blk))
			p := mgl32.Vec3{float32(bx) + 4.5, float32(by) + 1.62, float32(bz) + 0.5}
			v.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f", "@s", p[0], by, p[2]))
			v.pos = p
		case "wall", "wall_damage":
			// 頭の高さにブロックを置いて窒息させる（wall_damage は置いてから /damage suffocation）。終わったら外す
			hx, hz := int(math.Floor(float64(vpos[0]))), int(math.Floor(float64(vpos[2])))
			v.cmd(fmt.Sprintf("/setblock %d %d %d stone", hx, by+1, hz))
			if c == "wall_damage" {
				time.Sleep(300 * time.Millisecond)
				v.cmd("/damage @s 10 suffocation")
			}
			go func(w int) {
				time.Sleep(time.Duration(w+300) * time.Millisecond)
				v.cmd(fmt.Sprintf("/setblock %d %d %d air", hx, by+1, hz))
			}(sc.wait)
		case "natural":
			// 自然回復（満腹・隠し満腹度も満タン）。終わったら止める
			v.cmd("/gamerule naturalregeneration true")
			go func(w int) {
				time.Sleep(time.Duration(w) * time.Millisecond)
				v.cmd("/gamerule naturalregeneration false")
			}(sc.wait)
		case "starve":
			v.cmd(fmt.Sprintf("/effect %s hunger 60 255 true", "@s"))
			v.cmd(fmt.Sprintf("/effect %s saturation 1 0 true", "@s"))
			v.cmd("/difficulty hard")
		default:
			v.cmd("/" + strings.ReplaceAll(c, "@s", "@s"))
		}
	case strings.HasPrefix(sc.how, "shoot:"):
		// shoot:<bow|crossbow|trident>:<溜める tick>。殴る人が受ける人へ撃つ・投げる
		var kind string
		var n int
		f := strings.Split(sc.how, ":")
		kind = f[1]
		fmt.Sscanf(f[2], "%d", &n)
		use := func() *protocol.UseItemTransactionData {
			a.mu.Lock()
			held := a.slots[0]
			a.mu.Unlock()
			return &protocol.UseItemTransactionData{ActionType: protocol.UseItemActionClickAir, TriggerType: protocol.TriggerTypePlayerInput, HotBarSlot: 0, HeldItem: held, Position: apos, ClientPrediction: protocol.ClientPredictionSuccess}
		}
		release := func() {
			a.mu.Lock()
			held := a.slots[0]
			a.mu.Unlock()
			_ = a.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{
				ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0, HeldItem: held, HeadPosition: apos}})
		}
		fr := []cmbFrame{{pos: apos, use: use(), flags: []int{packet.InputFlagStartUsingItem}}}
		for i := 0; i < n; i++ {
			fr = append(fr, cmbFrame{pos: apos})
		}
		fr = append(fr, cmbFrame{pos: apos, do: release})
		a.push(fr...)
		a.waitQueue()
		if kind == "crossbow" {
			time.Sleep(300 * time.Millisecond)
			a.push(cmbFrame{pos: apos, use: use()})
		}
	case strings.HasPrefix(sc.how, "smash:"):
		// smash:<高さ>。殴る人が上から落ちながら殴る（メイス）。地面の 0.2 上で殴る
		var h float32
		// smash:<高さ>[@<地面から何ブロック上で殴るか>]（既定 1.2。着いてからだと落ちた距離が 0 に戻る）
		hs := strings.TrimPrefix(sc.how, "smash:")
		smashAt := float32(1.2)
		if i := strings.Index(hs, "@"); i >= 0 {
			fmt.Sscanf(hs[i+1:], "%f", &smashAt)
			hs = hs[:i]
		}
		fmt.Sscanf(hs, "%f", &h)
		p := apos
		p[1] += h
		a.mu.Lock()
		a.pos = p
		a.mu.Unlock()
		a.cmd(fmt.Sprintf("/tp %s %.2f %.2f %.2f 0 0", "@s", p[0], p[1]-1.62, p[2]))
		time.Sleep(500 * time.Millisecond)
		vy := float32(0)
		fr := []cmbFrame{}
		for {
			vy = (vy - 0.08) * 0.98
			p[1] += vy
			if p[1] <= apos[1]+smashAt {
				p[1] = apos[1] + smashAt
				fr = append(fr, cmbFrame{pos: p, do: hit(0)})
				break
			}
			fr = append(fr, cmbFrame{pos: p})
		}
		fr = append(fr, cmbFrame{pos: apos}, cmbFrame{pos: apos})
		a.push(fr...)
	case strings.HasPrefix(sc.how, "move:"):
		// move:<walk|sprint|jump|sprintjump|swim>:<tick>。受ける人が x 方向に行き来する（隠し満腹度の減りを見る）
		f := strings.Split(sc.how, ":")
		var n int
		fmt.Sscanf(f[2], "%d", &n)
		speed := map[string]float32{"walk": 0.2158, "sprint": 0.2806, "jump": 0, "sprintjump": 0.2806, "swim": 0.2}[f[1]]
		if f[1] == "swim" {
			v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d water", bx-5, by, bz-1, bx+3, by+2, bz+1))
			time.Sleep(500 * time.Millisecond)
		}
		p := vpos
		dir := float32(1)
		fr := []cmbFrame{}
		vy, ground := float32(0), true
		for i := 0; i < n; i++ {
			flags := []int{packet.InputFlagUp}
			switch f[1] {
			case "sprint", "sprintjump":
				flags = append(flags, packet.InputFlagSprinting, packet.InputFlagSprintDown)
				if i == 0 {
					flags = append(flags, packet.InputFlagStartSprinting)
				}
			case "swim":
				flags = append(flags, packet.InputFlagSprinting)
				if i == 0 {
					flags = append(flags, packet.InputFlagStartSwimming, packet.InputFlagStartSprinting)
				}
			}
			if (f[1] == "jump" || f[1] == "sprintjump") && ground {
				vy, ground = 0.42, false
				flags = append(flags, packet.InputFlagJumping, packet.InputFlagStartJumping, packet.InputFlagJumpDown)
			}
			if !ground {
				p[1] += vy
				vy = (vy - 0.08) * 0.98
				if p[1] <= vpos[1] {
					p[1], ground = vpos[1], true
				}
			}
			p[0] += dir * speed
			if p[0] > vpos[0]+3 || p[0] < vpos[0]-4 {
				dir = -dir
			}
			fr = append(fr, cmbFrame{pos: p, flags: flags})
		}
		stop := []int{packet.InputFlagStopSprinting}
		if f[1] == "swim" {
			stop = append(stop, packet.InputFlagStopSwimming)
		}
		fr = append(fr, cmbFrame{pos: p, flags: stop})
		v.push(fr...)
		v.waitQueue()
		if f[1] == "swim" {
			v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx-5, by, bz-1, bx+3, by+2, bz+1))
		}
		v.cmd(fmt.Sprintf("/tp %s %.2f %d %.2f 180 0", "@s", vpos[0], by, vpos[2]))
		v.mu.Lock()
		v.pos = vpos
		v.mu.Unlock()
	case strings.HasPrefix(sc.how, "hits:"):
		// hits:<回数>。殴る人が 12 tick ごとに殴る（殴る人の隠し満腹度の減りを見る）
		var n int
		fmt.Sscanf(strings.TrimPrefix(sc.how, "hits:"), "%d", &n)
		fr := []cmbFrame{}
		for i := 0; i < n; i++ {
			fr = append(fr, cmbFrame{pos: apos, do: hit(0)})
			for j := 0; j < 11; j++ {
				fr = append(fr, cmbFrame{pos: apos})
			}
		}
		a.push(fr...)
	case strings.HasPrefix(sc.how, "fall:"):
		var h float32
		fmt.Sscanf(strings.TrimPrefix(sc.how, "fall:"), "%f", &h)
		p := vpos
		p[1] += h
		v.mu.Lock()
		v.pos = p
		v.mu.Unlock()
		v.cmd(fmt.Sprintf("/tp %s %.2f %.2f %.2f", "@s", p[0], p[1]-1.62, p[2]))
		time.Sleep(400 * time.Millisecond)
		vy := float32(0)
		fr := []cmbFrame{}
		for p[1] > vpos[1] {
			vy = (vy - 0.08) * 0.98
			p[1] += vy
			if p[1] < vpos[1] {
				p[1] = vpos[1]
			}
			fr = append(fr, cmbFrame{pos: p})
		}
		for i := 0; i < 3; i++ {
			fr = append(fr, cmbFrame{pos: vpos})
		}
		v.push(fr...)
	}
	a.waitQueue()
	v.waitQueue()
	time.Sleep(time.Duration(wait) * time.Millisecond)
	h1, ab1 := v.snapshot()
	ah1, _ := a.snapshot()
	v.mu.Lock()
	kb := strings.Join(v.kb, " ")
	a.mu.Lock()
	akb := strings.Join(a.kb, " ")
	a.mu.Unlock()
	ev := strings.Join(v.ev, " ")
	if akb != "" {
		ev = "akb=[" + akb + "] " + ev
	}
	effs := fmt.Sprint(v.effects)
	v.mu.Unlock()
	if len(ev) > 300 {
		ev = ev[:300]
	}
	melee := sc.how == "" || sc.how == "crit" || sc.how == "sprint" || strings.HasPrefix(sc.how, "double") || strings.HasPrefix(sc.how, "shoot:") || strings.HasPrefix(sc.how, "smash:")
	ok := !melee || sc.sneak || kb != "" || h0 != h1 || ab0 != ab1
	if !ok && !last {
		v.mu.Lock()
		v.hold = nil
		v.pos = vpos
		v.mu.Unlock()
		return false
	}
	first := float32(0)
	v.mu.Lock()
	prevHP := h0
	for _, x := range v.hpLog {
		if x < prevHP {
			first = prevHP - x
			break
		}
		prevHP = x
	}
	v.mu.Unlock()
	if sc.how == "env:lava" || sc.how == "env:fire" || strings.HasPrefix(sc.how, "shoot:") || strings.HasPrefix(sc.how, "smash:") {
		// 体力の移り変わり（届いた時刻つき）
		v.mu.Lock()
		hs := []string{}
		for _, x := range v.hpT {
			hs = append(hs, x)
		}
		v.mu.Unlock()
		ev = "hpT=[" + strings.Join(hs, " ") + "] " + ev
	}
	if strings.HasPrefix(sc.how, "mob:") {
		v.cmd("/kill @e[type=" + strings.TrimPrefix(sc.how, "mob:") + "]")
		v.cmd("/difficulty normal")
		ev = fmt.Sprintf("first=%.3f ", first) + ev
	}
	if os.Getenv("KARO_CMB_SND") != "" {
		// 音（殴る人側で聞こえた物）を別の行に
		a.mu.Lock()
		fmt.Printf("SND %-28s %s\n", sc.name, strings.Join(a.snd, " "))
		a.mu.Unlock()
	}
	fmt.Printf("RES %-28s dmg=%.3f hp=%.3f(%.3f) abs=%.2f→%.2f kb=[%s] atk_hp=%.2f→%.2f hun=%s→%s ahun=%s→%s fx=%s ev=%s\n", sc.name, h0-h1+(ab0-ab1), h1, h0, ab0, ab1, kb, ah0, ah1, vh0, v.hunger(), ah0h, a.hunger(), effs, ev)
	for _, c := range sc.post {
		v.cmd(c)
	}
	// 後始末（しゃがみ・溶岩・難しさ）
	v.mu.Lock()
	v.hold = nil
	v.pos = vpos
	v.mu.Unlock()
	if sc.how == "env:lava" || sc.how == "env:fire" {
		v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d water", bx+3, by, bz-1, bx+5, by+1, bz+1))
		time.Sleep(600 * time.Millisecond)
	}
	if strings.HasPrefix(sc.how, "env:") {
		v.cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx+3, by, bz-1, bx+5, by+1, bz+1))
		v.cmd("/difficulty normal")
	}
	return true
}

// 向き（度）→ 見ている向きの単位ベクトル（統合版: yaw 0 = +z、pitch 正 = 下）
func cmbLook(yaw, pitch float32) mgl32.Vec3 {
	y, p := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
	return mgl32.Vec3{float32(-math.Sin(y) * math.Cos(p)), float32(-math.Sin(p)), float32(math.Cos(y) * math.Cos(p))}
}
