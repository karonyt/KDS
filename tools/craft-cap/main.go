// craft-cap: 作る・加工する物の画面（作業台・金床・砥石・鍛冶台・石切台・機織り機・製図台・エンチャント台・取引・かまど）を
// 本物のクライアントと同じ ItemStackRequest で動かす。手順は行動パックのスクリプトが決める（BDS と KDS で同じ物を流して比べる）。
//
//	craft-cap http://host:port 名前 秒
//
// スクリプト → クライアント: チャットで「CC {JSON}」。クライアント → スクリプト: 終わったら /scriptevent cr:r {JSON}。
//
//	{"id":1,"op":"use","p":[x,y,z],"f":1}       ブロックを右クリック（画面を開く）
//	{"id":1,"op":"ent","u":"<entity.id>"}       エンティティに触る（取引）
//	{"id":1,"op":"close"}
//	{"id":1,"op":"req","a":[…],"f":["名前"]}     1 つの ItemStackRequest。a の中身:
//	   ["place",数,入れ物,場所,入れ物,場所] ["take",数,入れ物,場所]（出来上がりから） ["consume",数,入れ物,場所]
//	   ["recipe","レシピの名前"|番号,回数] ["auto",…同じ] ["opt",番号] ["grind"] ["loom","模様",回数] ["ench",0〜2] ["trade",件,回数]
package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type slotKey struct{ c, s byte }

type cap struct {
	conn    *minecraft.Conn
	mu      sync.Mutex
	pos     mgl32.Vec3
	tele    bool
	inv     map[byte]int32
	ui      map[slotKey]int32
	uiN     map[slotKey]byte // その場所の数（閉じる前に持ち物へ戻すのに使う）
	win     int32
	winType int32
	open    bool
	recipe  map[string]uint32
	opts    []protocol.EnchantmentOption
	optN    int
	trades  []map[string]any
	tradeN  int
	uid     map[int64]uint64
	resp    map[int32]uint8
	names   map[int32]string
	items   map[byte]protocol.ItemStack
	held    protocol.ItemInstance // ホットバー 0（BDS は手の物が合わないと右クリックを捨てる）
	reqID   int32
	dump    time.Time
	seen    map[string]int
	blocks  map[protocol.BlockPos]uint32 // 置かれた時に届いた番号（BDS は右クリックの BlockRuntimeID が合わないと捨てる）
	inter   *protocol.UseItemTransactionData
	data    [][2]int32
}

func short(n any) string { return strings.TrimPrefix(fmt.Sprint(n), "minecraft:") }

func (c *cap) slot(ct, s byte) protocol.StackRequestSlotInfo {
	c.mu.Lock()
	defer c.mu.Unlock()
	id := int32(0)
	if ct == protocol.ContainerHotBar || ct == protocol.ContainerInventory || ct == protocol.ContainerCombinedHotBarAndInventory {
		id = c.inv[s]
	} else {
		id = c.ui[slotKey{ct, s}]
	}
	return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: ct}, Slot: s, StackNetworkID: id}
}

func (c *cap) handle(pk packet.Packet, todo chan string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if time.Now().Before(c.dump) {
		c.seen[strings.TrimPrefix(fmt.Sprintf("%T", pk), "*packet.")]++
	}
	switch p := pk.(type) {
	case *packet.Text:
		if i := strings.Index(p.Message, "CC {"); i >= 0 {
			s := p.Message[i+3:]
			if strings.Contains(p.Message[:i], `"rawtext"`) {
				var m struct {
					Rawtext []struct {
						Text string `json:"text"`
					} `json:"rawtext"`
				}
				if json.Unmarshal([]byte(p.Message), &m) == nil && len(m.Rawtext) > 0 {
					s = m.Rawtext[0].Text[3:]
				}
			}
			todo <- s
		}
	case *packet.MovePlayer:
		if p.EntityRuntimeID == c.conn.GameData().EntityRuntimeID {
			c.pos, c.tele = p.Position, true
		}
	case *packet.CorrectPlayerMovePrediction:
		c.pos = p.Position
	case *packet.PacketViolationWarning:
		fmt.Printf("違反 %+v\n", p)
	case *packet.InventoryContent:
		if p.WindowID == 0 {
			for i, it := range p.Content {
				c.inv[byte(i)] = it.StackNetworkID
				c.items[byte(i)] = it.Stack
				if i == 0 {
					c.held = it
				}
			}
		} else if p.WindowID == uint32(c.win) {
			for i, it := range p.Content {
				c.ui[slotKey{p.Container.ContainerID, byte(i)}] = it.StackNetworkID
				for _, ct := range []byte{protocol.ContainerFurnaceResult, protocol.ContainerFurnaceIngredient, protocol.ContainerFurnaceFuel} {
					c.ui[slotKey{ct, byte(i)}] = it.StackNetworkID
				}
			}
		}
	case *packet.InventorySlot:
		if p.WindowID == 0 {
			c.inv[byte(p.Slot)] = p.NewItem.StackNetworkID
			c.items[byte(p.Slot)] = p.NewItem.Stack
			if p.Slot == 0 {
				c.held = p.NewItem
			}
		}
		// かまどの出来上がりなど（窓の番号と場所だけで、入れ物の種類は来ないことがある）
		if p.WindowID == uint32(c.win) {
			for _, ct := range []byte{protocol.ContainerFurnaceResult, protocol.ContainerFurnaceIngredient, protocol.ContainerFurnaceFuel} {
				c.ui[slotKey{ct, byte(p.Slot)}] = p.NewItem.StackNetworkID
			}
		}
	case *packet.ContainerOpen:
		c.win, c.winType, c.open = int32(p.WindowID), int32(p.ContainerType), true
		_ = c
	case *packet.ContainerClose:
		c.open = false
	case *packet.CraftingData:
		for _, r := range p.ShapedRecipes {
			c.recipe[r.RecipeID] = r.RecipeNetworkID
		}
		for _, r := range p.ShapelessRecipes {
			c.recipe[r.RecipeID] = r.RecipeNetworkID
		}
		for _, r := range p.UserDataShapelessRecipes {
			c.recipe[r.RecipeID] = r.RecipeNetworkID
		}
		for _, r := range p.SmithingTransformRecipes {
			c.recipe[r.RecipeID] = r.RecipeNetworkID
		}
		for _, r := range p.SmithingTrimRecipes {
			c.recipe[r.RecipeID] = r.RecipeNetworkID
		}
		for _, r := range p.MultiRecipes {
			c.recipe[r.UUID.String()] = r.RecipeNetworkID
		}
	case *packet.UpdateBlock:
		if p.Layer == 0 {
			c.blocks[p.Position] = p.NewBlockRuntimeID
		}
	case *packet.UpdateSubChunkBlocks:
		for _, b := range p.Blocks {
			c.blocks[b.BlockPos] = b.BlockRuntimeID
		}
	case *packet.ContainerSetData:
		c.data = append(c.data, [2]int32{p.Key, p.Value})
	case *packet.PlayerEnchantOptions:
		c.opts = p.Options
		c.optN++
	case *packet.AddActor:
		c.uid[p.EntityUniqueID] = p.EntityRuntimeID
	case *packet.UpdateTrade:
		var m map[string]any
		if nbt.NewDecoderWithEncoding(bytes.NewReader(p.SerialisedOffers), nbt.NetworkLittleEndian).Decode(&m) != nil {
			return
		}
		c.trades = nil
		rs, _ := m["Recipes"].([]any)
		for _, r := range rs {
			if x, ok := r.(map[string]any); ok {
				c.trades = append(c.trades, x)
			}
		}
		c.win, c.open = int32(p.WindowID), true
		c.tradeN++
	case *packet.ItemStackResponse:
		for _, r := range p.Responses {
			c.resp[r.RequestID] = r.Status
			for _, ci := range r.ContainerInfo {
				for _, s := range ci.SlotInfo {
					id := s.StackNetworkID
					if s.Count == 0 {
						id = 0
					}
					ct := ci.Container.ContainerID
					if ct == protocol.ContainerHotBar || ct == protocol.ContainerInventory || ct == protocol.ContainerCombinedHotBarAndInventory {
						c.inv[s.Slot] = id
					} else {
						c.ui[slotKey{ct, s.Slot}] = id
						if c.uiN == nil {
							c.uiN = map[slotKey]byte{}
						}
						c.uiN[slotKey{ct, s.Slot}] = s.Count
					}
				}
			}
		}
	}
}

func item(x any) string {
	m, ok := x.(map[string]any)
	if !ok {
		return ""
	}
	s := fmt.Sprintf("%s*%v", short(m["Name"]), m["Count"])
	if d := fmt.Sprint(m["Damage"]); d != "0" && d != "<nil>" {
		s += "#" + d
	}
	if t, ok := m["tag"].(map[string]any); ok {
		var ks []string
		if l, ok := t["ench"].([]any); ok {
			for _, e := range l {
				if em, ok := e.(map[string]any); ok {
					ks = append(ks, fmt.Sprintf("%v:%v", em["id"], em["lvl"]))
				}
			}
		}
		for k, v := range t {
			if k != "ench" && k != "map_uuid" {
				ks = append(ks, fmt.Sprintf("%s=%v", k, v))
			}
		}
		sort.Strings(ks)
		s += "{" + strings.Join(ks, ",") + "}"
	}
	return s
}

func (c *cap) cmd(line string) {
	_ = c.conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
}

func waitFor(ms int, f func() bool) bool {
	for i := 0; i < ms/10; i++ {
		if f() {
			return true
		}
		time.Sleep(10 * time.Millisecond)
	}
	return f()
}

func num(x any) int { f, _ := x.(float64); return int(f) }

type op struct {
	ID int       `json:"id"`
	Op string    `json:"op"`
	P  []int32   `json:"p"`
	F  int32     `json:"f"`
	C  []float32 `json:"c"`
	U  string    `json:"u"`
	N  string    `json:"n"`
	K  int       `json:"k"`
	A  [][]any   `json:"a"`
	S  []string  `json:"s"`
	L  []op      `json:"l"`
}

func (c *cap) run(s string) {
	var o op
	if err := json.Unmarshal([]byte(s), &o); err != nil {
		fmt.Println("読めない:", err, s)
		return
	}
	res := map[string]any{"id": o.ID}
	if o.Op == "batch" {
		var st []any
		for _, x := range o.L {
			r := c.do(x)
			if v, ok := r["st"]; ok {
				st = append(st, v)
			} else if v, ok := r["open"]; ok && v == false {
				st = append(st, "開かない")
			}
		}
		res["st"] = st
	} else {
		for k, v := range c.do(o) {
			res[k] = v
		}
	}
	b, _ := json.Marshal(res)
	c.cmd("/scriptevent cr:r " + string(b))
	_ = c.conn.Flush()
}

func (c *cap) do(o op) map[string]any {
	res := map[string]any{}
	switch o.Op {
	case "show":
		// 持ち物の K 番を NBT ごと（サーバーが送ってきたまま）
		c.mu.Lock()
		it := c.items[byte(o.K)]
		c.mu.Unlock()
		b, _ := json.Marshal(item(map[string]any{"Name": c.names[it.NetworkID], "Count": it.Count, "Damage": it.MetadataValue, "tag": map[string]any(it.NBTData)}))
		fmt.Printf("PAR nbt|%s|%s\n", o.N, b)
	case "data":
		// 開いた窓へ来た ContainerSetData（かまどの矢印・炎）。K ミリ秒ぶん
		time.Sleep(time.Duration(o.K) * time.Millisecond)
		c.mu.Lock()
		b, _ := json.Marshal(c.data)
		c.mu.Unlock()
		fmt.Printf("PAR data|%s|%s\n", o.N, b)
	case "use", "ent":
		c.mu.Lock()
		c.data = nil
		c.opts = nil
		c.open = false
		c.ui = map[slotKey]int32{}
		tn := c.tradeN
		pos, held := c.pos, c.held
		c.mu.Unlock()
		if o.Op == "use" {
			d := protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, HeldItem: held, BlockPosition: protocol.BlockPos{o.P[0], o.P[1], o.P[2]}, BlockFace: o.F,
				ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, Position: pos, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			}
			// さわる点は面の上（BDS は面の上にない点・見えない面の右クリックを捨てる）
			d.ClickedPosition = [6]mgl32.Vec3{{0.5, 0, 0.5}, {0.5, 1, 0.5}, {0.5, 0.5, 0}, {0.5, 0.5, 1}, {0, 0.5, 0.5}, {1, 0.5, 0.5}}[o.F]
			if len(o.C) == 3 {
				d.ClickedPosition = mgl32.Vec3{o.C[0], o.C[1], o.C[2]}
			}
			c.mu.Lock()
			d.BlockRuntimeID = c.blocks[d.BlockPosition]
			c.mu.Unlock()
			res["pos"] = fmt.Sprint(pos, d.BlockRuntimeID)
			// 本物と同じく PlayerAuthInput に載せる（だめなら InventoryTransaction で）
			_ = c.conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: c.conn.GameData().EntityRuntimeID, NewItem: held})
			// 本物と同じく PlayerAuthInput に載せる。BDS はときどき捨てるので、開くまで送り直す
			c.mu.Lock()
			c.seen, c.dump = map[string]int{}, time.Now().Add(400*time.Millisecond)
			c.mu.Unlock()
			for n := 1; n <= 6; n++ {
				c.mu.Lock()
				d.BlockRuntimeID, d.HeldItem, d.Position = c.blocks[d.BlockPosition], c.held, c.pos
				x := d
				c.inter = &x
				c.mu.Unlock()
				if waitFor(400, func() bool { c.mu.Lock(); defer c.mu.Unlock(); return c.open }) {
					res["n"] = n
					break
				}
				if n == 1 {
					c.mu.Lock()
					res["seen"] = c.seen
					c.seen = map[string]int{}
					c.mu.Unlock()
				}
			}
			_ = c.conn.Flush()
			res["open"] = waitFor(1000, func() bool { c.mu.Lock(); defer c.mu.Unlock(); return c.open })
			res["type"] = c.winType
		} else {
			u, _ := strconv.ParseInt(o.U, 10, 64)
			waitFor(1000, func() bool { c.mu.Lock(); defer c.mu.Unlock(); return c.uid[u] != 0 })
			c.mu.Lock()
			rid := c.uid[u]
			c.mu.Unlock()
			_ = c.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{TargetEntityRuntimeID: rid, HeldItem: held, ActionType: protocol.UseItemOnEntityActionInteract, Position: pos, ClickedPosition: mgl32.Vec3{0, 1, 0}}})
			ok := waitFor(1200, func() bool { c.mu.Lock(); defer c.mu.Unlock(); return c.tradeN > tn })
			res["open"] = ok
			c.mu.Lock()
			var L []string
			for i, m := range c.trades {
				L = append(L, fmt.Sprintf("%d) t%v %s(%v) + %s(%v) = %s max%v xp%v/%v m%.3v/%.3v d%v", i, m["tier"], item(m["buyA"]), m["buyCountA"], item(m["buyB"]), m["buyCountB"], item(m["sell"]), m["maxUses"], m["traderExp"], m["rewardExp"], m["priceMultiplierA"], m["priceMultiplierB"], m["demand"]))
			}
			c.mu.Unlock()
			if ok {
				b, _ := json.Marshal(L)
				fmt.Printf("PAR trade|%s|%s\n", o.N, b)
			}
		}
	case "close":
		c.mu.Lock()
		w, was := c.win, c.open
		// 画面に残った物は、本物と同じく閉じる前に持ち物へ戻す（BDS は閉じても戻さない）
		back := []any{}
		k := 27
		for sl, id := range c.ui {
			if id != 0 && c.uiN[sl] > 0 && sl.c != protocol.ContainerCreatedOutput && sl.c != protocol.ContainerCursor && c.winType != 2 {
				back = append(back, []any{"place", float64(c.uiN[sl]), float64(sl.c), float64(sl.s), float64(protocol.ContainerCombinedHotBarAndInventory), float64(k)})
				k++
			}
		}
		c.uiN = nil
		c.mu.Unlock()
		if was && len(back) > 0 {
			for _, b := range back {
				x := o
				x.Op, x.A = "req", [][]any{b.([]any)}
				res["back"] = c.do(x)["st"]
			}
		}
		// 閉じた返事（ContainerClose）が来るまで送り直す
		for n := 1; n <= 4; n++ {
			_ = c.conn.WritePacket(&packet.ContainerClose{WindowID: byte(w), ContainerType: byte(c.winType)})
			_ = c.conn.Flush()
			if waitFor(300, func() bool { c.mu.Lock(); defer c.mu.Unlock(); return !c.open }) {
				if was {
					res["cl"] = n
				}
				break
			}
		}
		time.Sleep(60 * time.Millisecond)
	case "opts":
		// エンチャント台の候補
		time.Sleep(120 * time.Millisecond)
		c.mu.Lock()
		var L []any
		for _, e := range c.opts {
			var es []string
			for _, l := range e.Enchantments.Enchantments {
				for _, x := range l {
					es = append(es, fmt.Sprintf("%d:%d", x.Type, x.Level))
				}
			}
			L = append(L, []any{e.Cost, es})
		}
		c.mu.Unlock()
		b, _ := json.Marshal(L)
		fmt.Printf("PAR opts|%s|%s\n", o.N, b)
		res["n"] = len(L)
	case "req":
		c.reqID -= 2
		id := c.reqID
		var acts []protocol.StackRequestAction
		recipe := func(x any) uint32 {
			if s, ok := x.(string); ok {
				c.mu.Lock()
				defer c.mu.Unlock()
				r, ok := c.recipe[s]
				if !ok {
					fmt.Println("レシピが無い:", s)
				}
				return r
			}
			return uint32(num(x))
		}
		for _, a := range o.A {
			switch a[0] {
			case "place":
				x := &protocol.PlaceStackRequestAction{}
				x.Count, x.Source, x.Destination = byte(num(a[1])), c.slot(byte(num(a[2])), byte(num(a[3]))), c.slot(byte(num(a[4])), byte(num(a[5])))
				acts = append(acts, x)
			case "take":
				x := &protocol.TakeStackRequestAction{}
				x.Count = byte(num(a[1]))
				x.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: id}
				x.Destination = c.slot(byte(num(a[2])), byte(num(a[3])))
				acts = append(acts, x)
			case "consume":
				x := &protocol.ConsumeStackRequestAction{}
				x.Count, x.Source = byte(num(a[1])), c.slot(byte(num(a[2])), byte(num(a[3])))
				acts = append(acts, x)
			case "create":
				acts = append(acts, &protocol.CreateStackRequestAction{ResultsSlot: byte(num(a[1]))})
			case "recipe":
				acts = append(acts, &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: recipe(a[1]), NumberOfCrafts: byte(num(a[2]))})
			case "opt":
				acts = append(acts, &protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: recipe(a[1]), FilterStringIndex: 0})
			case "grind":
				g := &protocol.CraftGrindstoneRecipeStackRequestAction{NumberOfCrafts: 1}
				if len(a) >= 4 {
					g.NumberOfCrafts, g.Cost, g.RecipeNetworkID = byte(num(a[1])), int32(num(a[2])), uint32(num(a[3]))
				}
				acts = append(acts, g)
			case "results": // ["results","名前"] 本物が付ける、できた物の控え
				x := protocol.StackRequestItem{Identifier: "minecraft:" + a[1].(string), Count: 1}
				acts = append(acts, &protocol.CraftResultsDeprecatedStackRequestAction{ResultItems: []protocol.StackRequestItem{x}, TimesCrafted: 1})
			case "loom":
				acts = append(acts, &protocol.CraftLoomRecipeStackRequestAction{Pattern: a[1].(string), TimesCrafted: byte(num(a[2]))})
			case "ench":
				c.mu.Lock()
				i, r, ok := num(a[1]), uint32(0), false
				if i < len(c.opts) {
					r, ok = c.opts[i].RecipeNetworkID, true
				}
				c.mu.Unlock()
				if !ok {
					res["st"] = "候補なし"
					return res
				}
				acts = append(acts, &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: r, NumberOfCrafts: 1})
			case "trade":
				c.mu.Lock()
				i, r := num(a[1]), uint32(0)
				if i < len(c.trades) {
					if v, ok := c.trades[i]["netId"].(int32); ok {
						r = uint32(v)
					}
				}
				c.mu.Unlock()
				acts = append(acts, &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: r, NumberOfCrafts: byte(num(a[2]))})
			}
		}
		_ = c.conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: id, Actions: acts, FilterStrings: o.S}}})
		_ = c.conn.Flush()
		got := waitFor(1000, func() bool { c.mu.Lock(); defer c.mu.Unlock(); _, ok := c.resp[id]; return ok })
		c.mu.Lock()
		if got {
			res["st"] = c.resp[id]
		} else {
			res["st"] = -1
		}
		c.mu.Unlock()
	}
	return res
}

func main() {
	secs, _ := strconv.Atoi(os.Args[3])
	ctx, cancel := context.WithTimeout(context.Background(), 40*time.Second)
	defer cancel()
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: os.Args[2]}}
	conn, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, os.Args[1])
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	defer conn.Close()
	c := &cap{conn: conn, inv: map[byte]int32{}, items: map[byte]protocol.ItemStack{}, names: map[int32]string{}, ui: map[slotKey]int32{}, recipe: map[string]uint32{}, blocks: map[protocol.BlockPos]uint32{}, uid: map[int64]uint64{}, resp: map[int32]uint8{}, reqID: -5001, win: -1, pos: conn.GameData().PlayerPosition}
	for _, it := range conn.GameData().Items {
		c.names[int32(it.RuntimeID)] = it.Name
	}
	todo := make(chan string, 256)
	go func() {
		for {
			pk, err := conn.ReadPacket()
			if err != nil {
				fmt.Println("切れた:", err)
				os.Exit(0)
			}
			c.handle(pk, todo)
		}
	}()
	if err := conn.DoSpawnContext(ctx); err != nil {
		fmt.Println("NG スポーン:", err)
	}
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
	fmt.Println("入った")
	go func() {
		t := uint64(100)
		for {
			time.Sleep(50 * time.Millisecond)
			t++
			c.mu.Lock()
			pk := &packet.PlayerAuthInput{Position: c.pos, Tick: t, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: 1, Delta: mgl32.Vec3{0, -0.0784, 0}}
			pk.InputData.Set(packet.InputFlagVerticalCollision)
			if c.tele {
				pk.InputData.Set(packet.InputFlagHandledTeleport)
				c.tele = false
			}
			if c.inter != nil {
				pk.InputData.Set(packet.InputFlagPerformItemInteraction)
				pk.ItemInteractionData = protocol.Option(*c.inter)
				c.inter = nil
			}
			c.mu.Unlock()
			_ = conn.WritePacket(pk)
		}
	}()
	end := time.After(time.Duration(secs) * time.Second)
	for {
		select {
		case s := <-todo:
			c.run(s)
		case <-end:
			return
		}
	}
}
