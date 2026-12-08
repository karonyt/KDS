package main

// KARO_HUMAN=1: 人に近い動きを足す（12/8 Earth の耐久でスクリプトのエラーと未実装を拾うため）。
// - フォーム（ModalFormRequest）に 0.5〜2 秒おいて答える: ボタンは乱数で選ぶ・はい/いいえも乱数・入力の多い物は既定の値（入力欄は "test"）。2 割は閉じる。
// - 近くのモブ（AddActor で覚え、MoveActorAbsolute で追う）を 1 秒に 1 回殴る（3.5 ブロック以内・人は殴らない）。
// - 自分の足場に樽を置き、上に shop_block を手で置いて樽ショップを出す（置くときはスニーク。しないと樽が開く）。中身はパンと鉄。
//   届く所に来たら（10 秒あけて）shop_block を触って設定のフォームを開く。
//   客として触ると、荒野では Earth の決まりで「shopBuy の権限がない」と断られる（本来の動き）。
// - 90 秒ごとに、となりの bot の足場へ 20 秒行き、2 秒ごとに樽を触る（買う・売るのフォーム）。48 ブロック移る動きの代わり。
// - 60 秒ごとにハスク・クモ・ブタ・ウシを 1 体となりに呼ぶ（戦う相手。昼に燃えるゾンビ・スケルトンは使わない）。殴るのは 6 ブロック以内（クリエイティブの届く距離）。

import (
	"encoding/json"
	"fmt"
	"math"
	"math/rand"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var human = os.Getenv("KARO_HUMAN") == "1"

// KARO_SHOP=1: 樽ショップを出す・見に行く。KARO_STATIONS=1: 料理・鍛冶・化学の台を並べて触る
var shopOn, stationsOn = os.Getenv("KARO_SHOP") == "1", os.Getenv("KARO_STATIONS") == "1"

var formsSeen, formsAnswered, hits atomic.Int64

type mobs struct {
	mu  sync.Mutex
	pos map[uint64]mgl32.Vec3
}

// 読んだパケットを見て、フォームに答え・モブを覚える
func (m *mobs) see(conn *minecraft.Conn, pk packet.Packet, rng *rand.Rand, rmu *sync.Mutex) {
	switch p := pk.(type) {
	case *packet.ModalFormRequest:
		formsSeen.Add(1)
		rmu.Lock()
		delay := time.Duration(500+rng.Intn(1500)) * time.Millisecond
		closeIt := rng.Intn(5) == 0
		pick := rng.Int()
		rmu.Unlock()
		id, data := p.FormID, append([]byte(nil), p.FormData...)
		time.AfterFunc(delay, func() {
			if closeIt {
				_ = conn.WritePacket(&packet.ModalFormResponse{FormID: id, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
				return
			}
			b := formAnswer(data, pick)
			if os.Getenv("KARO_FORM_LOG") != "" {
				fmt.Printf("フォーム %d: %.300s → %s\n", id, data, b)
			}
			if b != nil {
				_ = conn.WritePacket(&packet.ModalFormResponse{FormID: id, ResponseData: protocol.Option(b)})
				formsAnswered.Add(1)
			}
		})
	case *packet.Text:
		if os.Getenv("KARO_FORM_LOG") != "" && p.TextType != packet.TextTypeTip && p.TextType != packet.TextTypeJukeboxPopup {
			fmt.Printf("文 %s: %.200s %v\n", conn.IdentityData().DisplayName, p.Message, p.Parameters)
		}
	case *packet.CommandOutput:
		if os.Getenv("KARO_FORM_LOG") != "" {
			for _, m := range p.OutputMessages {
				fmt.Printf("返事 %s: ok=%v %s %v\n", conn.IdentityData().DisplayName, m.Success, m.Message, m.Parameters)
			}
		}
	case *packet.AddActor:
		if os.Getenv("KARO_FORM_LOG") != "" {
			fmt.Printf("AddActor %s %d %v\n", p.EntityType, p.EntityRuntimeID, p.Position)
		}
		t := strings.TrimPrefix(p.EntityType, "minecraft:")
		if t == "player" || t == "item" || t == "xp_orb" || strings.Contains(t, "arrow") {
			return
		}
		m.mu.Lock()
		m.pos[p.EntityRuntimeID] = p.Position
		m.mu.Unlock()
	case *packet.MoveActorAbsolute:
		m.mu.Lock()
		if _, ok := m.pos[p.EntityRuntimeID]; ok {
			m.pos[p.EntityRuntimeID] = p.Position
		}
		m.mu.Unlock()
	case *packet.RemoveActor:
		m.mu.Lock()
		delete(m.pos, uint64(p.EntityUniqueID))
		m.mu.Unlock()
	}
}

// 一番近いモブ（d 以内）
func (m *mobs) near(at mgl32.Vec3, d float32) (uint64, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	best, bd := uint64(0), d*d
	for id, p := range m.pos {
		q := p.Sub(at)
		if l := q.Dot(q); l <= bd {
			best, bd = id, l
		}
	}
	if os.Getenv("KARO_FORM_LOG") != "" {
		fmt.Printf("near %v: %d 体・選んだ %d\n", at, len(m.pos), best)
	}
	return best, best != 0
}

func formAnswer(data []byte, pick int) []byte {
	var j map[string]any
	if json.Unmarshal(data, &j) != nil {
		return nil
	}
	switch j["type"] {
	case "form":
		bs, _ := j["buttons"].([]any)
		if bs == nil {
			// 1.21.70〜 の形: elements にボタン・見出し・区切り・文が並ぶ。答えはボタンだけを数えた番号
			es, _ := j["elements"].([]any)
			for _, e := range es {
				if m, _ := e.(map[string]any); m["type"] == "button" {
					bs = append(bs, e)
				}
			}
		}
		if len(bs) == 0 {
			return nil
		}
		return []byte(itoa(pick % len(bs)))
	case "modal":
		if pick%2 == 0 {
			return []byte("true")
		}
		return []byte("false")
	case "custom_form":
		cs, _ := j["content"].([]any)
		out := make([]any, 0, len(cs))
		for _, c := range cs {
			e, _ := c.(map[string]any)
			switch e["type"] {
			case "dropdown":
				opts, _ := e["options"].([]any)
				v := 0
				if len(opts) > 0 {
					v = pick % len(opts)
				}
				out = append(out, v)
			case "step_slider":
				st, _ := e["steps"].([]any)
				v := 0
				if len(st) > 0 {
					v = pick % len(st)
				}
				out = append(out, v)
			case "toggle":
				out = append(out, pick%2 == 0)
			case "slider":
				out = append(out, e["min"])
			case "input":
				if d, ok := e["default"].(string); ok && d != "" {
					out = append(out, d)
				} else {
					out = append(out, "test")
				}
			default:
				out = append(out, nil)
			}
		}
		b, _ := json.Marshal(out)
		return b
	}
	return nil
}

func itoa(i int) string {
	b, _ := json.Marshal(i)
	return string(b)
}

// 殴る（UseItemOnEntity の攻撃と腕を振る）
func attack(conn *minecraft.Conn, rid uint64, at mgl32.Vec3, target mgl32.Vec3) {
	_ = conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: conn.GameData().EntityRuntimeID})
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
		TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, Position: at, ClickedPosition: target,
	}})
	hits.Add(1)
}

func lookYaw(from, to mgl32.Vec3) float32 {
	d := to.Sub(from)
	return float32(math.Atan2(float64(-d[0]), float64(d[2])) * 180 / math.Pi)
}

var shopOpened, shopVisits atomic.Int64

// 自分の店を最後に触った tick（bot ごと）
var lastOwnerTouch sync.Map

func dist2(p mgl32.Vec3, x, y, z float64) float64 {
	dx, dy, dz := float64(p[0])-x, float64(p[1])-y, float64(p[2])-z
	return dx*dx + dy*dy + dz*dz
}

// 樽ショップの出店・訪問。足場の中心 (bx,bz) の +3 に樽（y=80）と shop_block（y=81）。
// 戻り値 true のときはこの tick の残りを飛ばす。
func shopStep(conn *minecraft.Conn, cmd func(string), tick, k uint64, i int, bx, bz, nx, nz float64, ox, oz *float64, shopItem, held int32) bool {
	const y = 79
	sx, sz := int32(bx)+3, int32(bz)
	click := func(x, yy, z int32, item int32, slot int32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, yy, z}, BlockFace: 1,
			ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, HotBarSlot: slot,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: item}, Count: 1}},
		}})
	}
	equip := func(slot byte, item int32) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: conn.GameData().EntityRuntimeID, NewItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: item}, Count: 1}}, InventorySlot: slot, HotBarSlot: slot, WindowID: protocol.WindowIDInventory})
	}
	if stationsOn && tick == 180 {
		for _, st := range stationSpots(bx, bz) {
			cmd(fmt.Sprintf("/setblock %d %d %d %s", st.x, y+1, st.z, st.name))
		}
		for _, g := range stationItems {
			cmd("/give @s " + g)
		}
	}
	if !shopOn {
		return false
	}
	switch tick {
	case 140:
		cmd(fmt.Sprintf("/setblock %d %d %d barrel", sx, y+1, sz))
		cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 bread 16", sx, y+1, sz))
		cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 1 iron_ingot 8", sx, y+1, sz))
		cmd("/replaceitem entity @s slot.hotbar 1 mc:shop_block 4")
		return false
	case 160:
		if shopItem != 0 {
			equip(1, shopItem)
			click(sx, y+1, sz, shopItem, 1)
		}
		return false
	case 162:
		equip(0, held)
		return false
	case 200:
		if os.Getenv("KARO_FORM_LOG") != "" {
			cmd(fmt.Sprintf("/testforblock %d %d %d mc:shop_block", sx, y+2, sz))
			cmd(fmt.Sprintf("/testforblock %d %d %d barrel", sx, y+1, sz))
		}
		return false
	}
	switch k % 1800 {
	case 900:
		cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", nx+6.5, y+1, nz+0.5))
		*ox, *oz = nx, nz
		shopVisits.Add(1)
	case 1300:
		cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", bx+6.5, y+1, bz+0.5))
		*ox, *oz = bx, bz
	}
	return false
}

// 歩いている位置 p から、店を触れるなら触る
func shopTouch(conn *minecraft.Conn, k uint64, p mgl32.Vec3, bx, bz, ox, oz float64, held int32) {
	const y = 79
	click := func(x, yy, z int32) {
		// 人と同じく、こちらを向いている横の面の真ん中を触る（上の面を下から触ると、見えない面・壁越しとして断られる）
		face, cp := sideFace(p, x, z)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, yy, z}, BlockFace: face,
			ClickedPosition: cp, Position: p,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: held}, Count: 64}},
		}})
		shopOpened.Add(1)
	}
	home := ox == bx && oz == bz
	if stationsOn && home {
		touchStation(conn, k, p, bx, bz, held)
	}
	if !shopOn {
		return
	}
	tx, tz := int32(ox)+3, int32(oz)
	if dist2(p, float64(tx)+0.5, y+1.5, float64(tz)+0.5) > 25 {
		return
	}
	if v, _ := lastOwnerTouch.Load(conn); home && (v == nil || k >= v.(uint64)+200) {
		lastOwnerTouch.Store(conn, k)
		click(tx, y+2, tz) // 自分の shop_block（設定）
	}
	if !home && k%40 == 20 {
		click(tx, y+1, tz) // となりの樽（買う・売る）
	}
}

// p から見えるブロック (x, z) の横の面と、その面の真ん中（ブロックの中の位置）
func sideFace(p mgl32.Vec3, x, z int32) (int32, mgl32.Vec3) {
	dx, dz := float64(p[0])-(float64(x)+0.5), float64(p[2])-(float64(z)+0.5)
	if math.Abs(dx) >= math.Abs(dz) {
		if dx > 0 {
			return 5, mgl32.Vec3{1, 0.5, 0.5}
		}
		return 4, mgl32.Vec3{0, 0.5, 0.5}
	}
	if dz > 0 {
		return 3, mgl32.Vec3{0.5, 0.5, 1}
	}
	return 2, mgl32.Vec3{0.5, 0.5, 0}
}

// 料理（domain/cooking）・鍛冶（mc:blacksmith）・化学（mc:chemical_lab）の台。触ると before の playerInteractWithBlock でフォームが開く
var stationNames = []string{"mc:fryingpan", "mc:stew", "mc:deep_stew", "mc:fry_stew", "mc:oven_range", "mc:mixer", "mc:cutting_board",
	"mc:fermentation_machine", "mc:iron_board", "mc:rice_cooker", "mc:shaved_ice_machine", "mc:steamer", "mc:blacksmith", "mc:chemical_lab"}

// 台で使いそうな材料（足りないレシピは「足りない」の表示を通る）
var stationItems = []string{"iron_ingot 64", "raw_iron 32", "coal 64", "copper_ingot 32", "gold_ingot 16", "wheat 64", "potato 32", "carrot 32",
	"beef 16", "porkchop 16", "chicken 16", "egg 16", "sugar 32", "milk_bucket 1", "water_bucket 1", "apple 16", "salmon 8", "redstone 32", "gunpowder 16"}

type spot struct {
	x, z int32
	name string
}

// 足場の中心から半径 3.5 の輪に台を並べる（同じ所に重なる物は飛ばす）。樽ショップの (+3, 0) は避ける
func stationSpots(bx, bz float64) []spot {
	var out []spot
	seen := map[[2]int32]bool{{int32(bx) + 3, int32(bz)}: true, {int32(bx) + 3, int32(bz) + 1}: true}
	for i, n := range stationNames {
		a := float64(i)/float64(len(stationNames))*2*math.Pi + 0.2
		x, z := int32(math.Floor(bx+0.5+3.5*math.Cos(a))), int32(math.Floor(bz+0.5+3.5*math.Sin(a)))
		if seen[[2]int32{x, z}] {
			continue
		}
		seen[[2]int32{x, z}] = true
		out = append(out, spot{x, z, n})
	}
	return out
}

var stationTouches atomic.Int64
var lastStationTouch sync.Map

// 届く台（目から 4 ブロック以内）があれば、4 秒あけて横の面を触る
func touchStation(conn *minecraft.Conn, k uint64, p mgl32.Vec3, bx, bz float64, held int32) {
	if v, _ := lastStationTouch.Load(conn); v != nil && k < v.(uint64)+80 {
		return
	}
	const y = 79
	best, bd := spot{}, 16.0
	for _, s := range stationSpots(bx, bz) {
		if d := dist2(p, float64(s.x)+0.5, y+1.5, float64(s.z)+0.5); d < bd {
			best, bd = s, d
		}
	}
	if best.name == "" {
		return
	}
	lastStationTouch.Store(conn, k)
	face, cp := sideFace(p, best.x, best.z)
	_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{best.x, y + 1, best.z}, BlockFace: face,
		ClickedPosition: cp, Position: p,
		HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: held}, Count: 64}},
	}})
	stationTouches.Add(1)
}
