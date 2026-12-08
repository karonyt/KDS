package main

// earthplay: Earth の 5 パック（MakeCountry・karoearth・earthtp・KaroHallow・KaroCosmetics）を入れた karo-server を、
// 手順のファイル（KARO_EP_STEPS）どおりに bot で遊んで、届いた文字・フォーム・タイトルを記録し、expect で確かめる。
// 手順（1 行 1 つ。# から後は書かない）:
//   cmd /menu            コマンドを送る
//   chat こんにちは       チャット
//   ans btn:<文字>        次に来るフォームの答えを積む（ボタンの文字・翻訳キーを含むもの）。idx:<n>・yes・no・close・modal:<JSON 配列>・raw:<JSON>
//   sleep 2              待つ（秒）
//   mark                 ここから先に届いたものだけを expect で見る
//   expect <文字>         mark から後に届いた文字・フォーム・タイトルに <文字> が入っていれば 確認OK（最大 EP_WAIT 秒・既定 6 秒待つ）
//   expectno <文字>       入っていなければ 確認OK（その場で見る）
//   move x y z           その位置へ歩いたことにする（PlayerAuthInput）
//   hold <slot>          持つ
//   use <slot>           空中で使う
//   look                 ここまでに届いたものを全部出す
// 最後に「確認OK/確認NG: …」を出す。

import (
	"bufio"
	"encoding/json"
	"fmt"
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

type epState struct {
	mu        sync.Mutex
	seen      []string // 届いたもの（種類: 中身）
	mark      int
	ans       []string // 積んだ答え
	forms     int
	pos       mgl32.Vec3
	tick      uint64
	inv       map[int]string
	slots     map[int]protocol.ItemInstance
	ents      map[uint64]epEnt
	hand      int
	sneak     bool
	reqID     int32
	yaw       float32
	pitch     float32
	window    byte
	sneakEdge int // 1: 始めた・2: やめた（次の 1 回だけ送る）
}

// 送る PlayerAuthInput の入力（しゃがみを足す）
func (st *epState) flags() protocol.InputFlags {
	f := protocol.NewInputFlags(packet.InputFlagCount)
	if st.sneak {
		f.Set(packet.InputFlagSneaking)
		f.Set(packet.InputFlagSneakDown)
	}
	switch st.sneakEdge {
	case 1:
		f.Set(packet.InputFlagStartSneaking)
	case 2:
		f.Set(packet.InputFlagStopSneaking)
	}
	st.sneakEdge = 0
	return f
}

type epEnt struct {
	ty  string
	pos mgl32.Vec3
}

// 記録に出す長さ（KARO_EP_TRUNC。チェスト型フォームは長いので、中身を見るときに伸ばす）
var epTrunc = func() int {
	if n, err := strconv.Atoi(os.Getenv("KARO_EP_TRUNC")); err == nil && n > 0 {
		return n
	}
	return 600
}()

func earthPlay(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	st := &epState{pos: gd.PlayerPosition, tick: 5000, inv: map[int]string{}, slots: map[int]protocol.ItemInstance{}, ents: map[uint64]epEnt{}}
	itemNames := map[int32]string{}
	for _, it := range gd.Items {
		itemNames[int32(it.RuntimeID)] = it.Name
	}
	add := func(kind, s string) {
		st.mu.Lock()
		st.seen = append(st.seen, kind+": "+s)
		st.mu.Unlock()
		fmt.Printf("[%s] %s: %s\n", name, kind, trunc(s, epTrunc))
	}
	answer := func(f *packet.ModalFormRequest) {
		st.mu.Lock()
		st.forms++
		// 積んだ答えのうち、最初に合うもの（「if:<文字> 答え」は、フォームにその文字があるときだけ使う。
		// 条件の無い答えはどのフォームにも使う）。合うものが無ければ閉じる（アンケートなど、思わぬフォーム）
		var spec string
		for i, a := range st.ans {
			if strings.HasPrefix(a, "if:") {
				cond, rest, _ := strings.Cut(strings.TrimPrefix(a, "if:"), " ")
				if !strings.Contains(string(f.FormData), cond) {
					continue
				}
				a = rest
			}
			spec = a
			st.ans = append(st.ans[:i:i], st.ans[i+1:]...)
			break
		}
		st.mu.Unlock()
		var form map[string]any
		_ = json.Unmarshal(f.FormData, &form)
		var resp []byte
		switch {
		case spec == "" || spec == "close":
			resp = nil
		case spec == "yes":
			resp = []byte("true")
		case spec == "no":
			resp = []byte("false")
		case strings.HasPrefix(spec, "pat:"):
			// pat:<目印>|<鍵>=<番号>,...|<既定の番号>: フォームの中で目印の後に最初に出る translate の鍵から押す番号を決める（鍛冶の打ち方の型など）
			parts := strings.SplitN(strings.TrimPrefix(spec, "pat:"), "|", 3)
			pick := parts[len(parts)-1]
			raw := string(f.FormData)
			if len(parts) == 3 {
				if i := strings.Index(raw, parts[0]); i >= 0 {
					rest := raw[i:]
					if j := strings.Index(rest, `"translate":"`); j >= 0 {
						key := rest[j+len(`"translate":"`):]
						key = key[:strings.Index(key, `"`)]
						for _, kv := range strings.Split(parts[1], ",") {
							if k, v, ok := strings.Cut(kv, "="); ok && k == key {
								pick = v
							}
						}
						fmt.Printf("[%s] 型の今: %s → %s\n", name, key, pick)
					}
				}
			}
			resp = []byte(pick)
		case strings.HasPrefix(spec, "idx:"):
			resp = []byte(strings.TrimPrefix(spec, "idx:"))
		case strings.HasPrefix(spec, "raw:"):
			resp = []byte(strings.TrimPrefix(spec, "raw:"))
		case strings.HasPrefix(spec, "modal:"):
			resp = []byte(strings.TrimPrefix(spec, "modal:"))
		case strings.HasPrefix(spec, "btn:"):
			want := strings.TrimPrefix(spec, "btn:")
			btns, _ := form["buttons"].([]any)
			if btns == nil {
				// 1.26 の ActionForm は elements に button・divider・label が並ぶ。答えは button だけを数えた番号
				els, _ := form["elements"].([]any)
				for _, e := range els {
					if m, ok := e.(map[string]any); ok && m["type"] == "button" {
						btns = append(btns, e)
					}
				}
			}
			for i, b := range btns {
				bj, _ := json.Marshal(b)
				if strings.Contains(string(bj), want) {
					resp = []byte(strconv.Itoa(i))
					break
				}
			}
			if resp == nil {
				fmt.Printf("[%s] 答え %s: そのボタンが無い → 閉じる\n", name, spec)
			}
		}
		if resp != nil {
			fmt.Printf("[%s] フォーム %d に答える %s → %s\n", name, f.FormID, spec, resp)
			_ = conn.WritePacket(&packet.ModalFormResponse{FormID: f.FormID, ResponseData: protocol.Option(resp)})
		} else {
			fmt.Printf("[%s] フォーム %d を閉じる（%s）\n", name, f.FormID, spec)
			_ = conn.WritePacket(&packet.ModalFormResponse{FormID: f.FormID, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
		}
	}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.Text:
			if p.TextType == packet.TextTypeChat {
				add("チャット", p.SourceName+": "+p.Message)
			} else {
				add(fmt.Sprintf("文字%d", p.TextType), p.Message+" "+strings.Join(p.Parameters, ","))
			}
		case *packet.SetTitle:
			if p.Text != "" {
				add(fmt.Sprintf("タイトル%d", p.ActionType), p.Text)
			}
		case *packet.ToastRequest:
			add("トースト", p.Title+" / "+p.Message)
		case *packet.ModalFormRequest:
			add(fmt.Sprintf("フォーム%d", p.FormID), string(p.FormData))
			go func(p *packet.ModalFormRequest) {
				time.Sleep(300 * time.Millisecond)
				answer(p)
			}(p)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				add("返事", fmt.Sprintf("ok=%v %s %v", m.Success, m.Message, m.Parameters))
			}
		case *packet.AddActor:
			st.mu.Lock()
			st.ents[p.EntityRuntimeID] = epEnt{ty: p.EntityType, pos: p.Position}
			st.mu.Unlock()
		case *packet.MoveActorAbsolute:
			st.mu.Lock()
			if e, ok := st.ents[p.EntityRuntimeID]; ok {
				e.pos = p.Position
				st.ents[p.EntityRuntimeID] = e
			}
			st.mu.Unlock()
		case *packet.SetActorData:
			// 名前の札（ダンジョンの敵は HP を名前に出す）
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyName]; ok {
				if n, ok := v.(string); ok && n != "" {
					add("名前", fmt.Sprintf("rid=%d %q", p.EntityRuntimeID, n))
				}
			}
		case *packet.RemoveActor:
			st.mu.Lock()
			delete(st.ents, uint64(p.EntityUniqueID))
			st.mu.Unlock()
		case *packet.ContainerOpen:
			st.mu.Lock()
			st.window = p.WindowID
			st.mu.Unlock()
			add("開いた", fmt.Sprintf("window=%d type=%d %v", p.WindowID, p.ContainerType, p.ContainerPosition))
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				add("持ち物の返事", fmt.Sprintf("req=%d status=%d", r.RequestID, r.Status))
			}
		case *packet.ActorEvent:
			if p.EntityRuntimeID == gd.EntityRuntimeID && p.EventType == packet.ActorEventDeath {
				add("死んだ", "")
			}
		case *packet.Respawn:
			if p.State == packet.RespawnStateReadyToSpawn {
				add("復活", fmt.Sprintf("%.1f %.1f %.1f", p.Position[0], p.Position[1]-1.62, p.Position[2]))
				st.mu.Lock()
				st.pos = p.Position
				st.mu.Unlock()
			}
		case *packet.SetHealth:
			add("体力", fmt.Sprintf("%d", p.Health))
		case *packet.Disconnect:
			add("切断", p.Message)
		case *packet.Transfer:
			add("転送", fmt.Sprintf("%s:%d", p.Address, p.Port))
		case *packet.ChangeDimension:
			add("次元", fmt.Sprintf("%d %v", p.Dimension, p.Position))
		case *packet.MovePlayer:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				st.mu.Lock()
				st.pos = p.Position
				st.mu.Unlock()
				if p.Mode == packet.MoveModeTeleport || p.Mode == packet.MoveModeReset {
					add("移動", fmt.Sprintf("%.1f %.1f %.1f", p.Position[0], p.Position[1]-1.62, p.Position[2]))
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				n := itemNames[p.NewItem.Stack.NetworkID]
				st.mu.Lock()
				st.inv[int(p.Slot)] = fmt.Sprintf("%s x%d", n, p.NewItem.Stack.Count)
				st.slots[int(p.Slot)] = p.NewItem
				st.mu.Unlock()
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				st.mu.Lock()
				for i, it := range p.Content {
					st.slots[i] = it
					if it.Stack.NetworkID != 0 {
						st.inv[i] = fmt.Sprintf("%s x%d", itemNames[it.Stack.NetworkID], it.Stack.Count)
					} else {
						delete(st.inv, i)
					}
				}
				st.mu.Unlock()
			}
		}
	})
	results := []string{}
	check := func(ok bool, what string) {
		r := "確認NG: " + what
		if ok {
			r = "確認OK: " + what
		}
		results = append(results, r)
		fmt.Printf("[%s]   -> %v %s\n", name, ok, what)
	}
	since := func(sub string) bool {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, s := range st.seen[st.mark:] {
			if strings.Contains(s, sub) {
				return true
			}
		}
		return false
	}
	waitSecs := 6
	if v := os.Getenv("EP_WAIT"); v != "" {
		waitSecs, _ = strconv.Atoi(v)
	}
	path := os.Getenv("KARO_EP_STEPS")
	go func() {
		// 本物のクライアントと同じく、読み込み画面の終わりを知らせる（BDS はこれが無いと操作を突き返す）
		_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
		_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
		time.Sleep(2 * time.Second)
		f, err := os.Open(path)
		if err != nil {
			fmt.Println("NG 手順のファイル:", err)
			return
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 1<<20), 1<<20)
		for sc.Scan() {
			line := strings.TrimSpace(sc.Text())
			if i := strings.Index(line, " #"); i >= 0 {
				line = strings.TrimSpace(line[:i])
			}
			if line == "" || strings.HasPrefix(line, "#") {
				continue
			}
			op, arg, _ := strings.Cut(line, " ")
			fmt.Printf("[%s] >> %s\n", name, line)
			switch op {
			case "cmd":
				_ = conn.WritePacket(&packet.CommandRequest{CommandLine: arg, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
				time.Sleep(300 * time.Millisecond)
			case "chat":
				_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: arg})
				time.Sleep(300 * time.Millisecond)
			case "ans":
				st.mu.Lock()
				st.ans = append(st.ans, arg)
				st.mu.Unlock()
			case "sleep":
				s, _ := strconv.ParseFloat(arg, 64)
				time.Sleep(time.Duration(s * float64(time.Second)))
			case "mark":
				st.mu.Lock()
				st.mark = len(st.seen)
				st.mu.Unlock()
			case "expect":
				ok := false
				for i := 0; i < waitSecs*10; i++ {
					if since(arg) {
						ok = true
						break
					}
					time.Sleep(100 * time.Millisecond)
				}
				check(ok, "届く: "+arg)
			case "waitfor": // waitfor <秒> <文字>: mark のあとに <文字> が届くまで待つ（ダンジョンの生成など長いもの）
				secs, text, _ := strings.Cut(arg, " ")
				n, _ := strconv.Atoi(secs)
				ok := false
				for i := 0; i < n*10; i++ {
					if since(text) {
						ok = true
						break
					}
					time.Sleep(100 * time.Millisecond)
				}
				check(ok, "待った: "+text)
			case "expectno":
				check(!since(arg), "届かない: "+arg)
			case "move":
				var x, y, z float32
				fmt.Sscanf(arg, "%f %f %f", &x, &y, &z)
				// 近ければ 1 tick に 0.2 ずつ歩く（チート対策の速さの見張りに掛からないように）。遠ければ一度に
				st.mu.Lock()
				from := st.pos
				st.mu.Unlock()
				to := mgl32.Vec3{x, y + 1.62, z}
				steps := 1
				if d := to.Sub(from).Len(); d < 12 {
					steps = int(d/0.2) + 1
				}
				for i := 1; i <= steps; i++ {
					p := from.Add(to.Sub(from).Mul(float32(i) / float32(steps)))
					st.mu.Lock()
					st.tick++
					st.pos = p
					pk := &packet.PlayerAuthInput{Position: p, Tick: st.tick, InputData: st.flags(), Yaw: st.yaw, HeadYaw: st.yaw, Pitch: st.pitch}
					st.mu.Unlock()
					_ = conn.WritePacket(pk)
					if steps > 1 {
						time.Sleep(50 * time.Millisecond)
					}
				}
			case "hold":
				s, _ := strconv.Atoi(arg)
				st.mu.Lock()
				st.hand = s
				held := st.slots[s]
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: byte(s), HotBarSlot: byte(s), WindowID: 0})
			case "use":
				s, _ := strconv.Atoi(arg)
				// 本物と同じく持っている物・位置・入力の種類を入れる（無いと BDS は itemUse を出さない。12/8 ロビーのコンパス）
				st.mu.Lock()
				held, pos := st.slots[s], st.pos
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
					ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(s), HeldItem: held, Position: pos,
					TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
				}})
			case "dig": // dig x y z [tick 数=30]
				var x, y, z, n int32
				n = 30
				fmt.Sscanf(arg, "%d %d %d %d", &x, &y, &z, &n)
				bp := protocol.BlockPos{x, y, z}
				st.mu.Lock()
				pos := st.pos
				st.mu.Unlock()
				send := func(acts []protocol.PlayerBlockAction) {
					st.mu.Lock()
					st.tick++
					pk := &packet.PlayerAuthInput{Position: pos, Tick: st.tick, InputData: st.flags(), Yaw: st.yaw, HeadYaw: st.yaw, Pitch: st.pitch}
					st.mu.Unlock()
					if acts != nil {
						pk.InputData.Set(packet.InputFlagPerformBlockActions)
						pk.BlockActions = protocol.Option(acts)
					}
					_ = conn.WritePacket(pk)
				}
				send([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: bp, Face: 1}})
				for i := int32(0); i < n; i++ {
					time.Sleep(50 * time.Millisecond)
					send([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCrackBreak, BlockPos: bp, Face: 1}})
				}
				send([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: bp, Face: 1}})
				time.Sleep(300 * time.Millisecond)
			case "place", "useblock": // place x y z face slot（その面に置く・使う）
				var x, y, z, face, slot int32
				slot = -1
				fmt.Sscanf(arg, "%d %d %d %d %d", &x, &y, &z, &face, &slot)
				st.mu.Lock()
				if slot < 0 {
					slot = int32(st.hand)
				}
				held := st.slots[int(slot)]
				pos := st.pos
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
					ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: face, HotBarSlot: slot,
					HeldItem: held, Position: pos, ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
				}})
				time.Sleep(300 * time.Millisecond)
			case "attack", "interact": // attack <種類の一部> [回数=1]
				what, cnt := arg, 1
				if a, b, ok := strings.Cut(arg, " "); ok {
					what = a
					cnt, _ = strconv.Atoi(b)
				}
				st.mu.Lock()
				var best uint64
				bd := float32(1e9)
				for id, e := range st.ents {
					if strings.Contains(e.ty, what) {
						if d := e.pos.Sub(st.pos).Len(); d < bd {
							best, bd = id, d
						}
					}
				}
				pos := st.pos
				held := st.slots[st.hand]
				st.mu.Unlock()
				if best == 0 {
					fmt.Printf("[%s] %s が見つからない\n", name, what)
					break
				}
				act := int32(protocol.UseItemOnEntityActionAttack)
				if op == "interact" {
					act = protocol.UseItemOnEntityActionInteract
				}
				fmt.Printf("[%s] %s %d（距離 %.1f）\n", name, op, best, bd)
				for i := 0; i < cnt; i++ {
					_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
						TargetEntityRuntimeID: best, ActionType: act, Position: pos, HotBarSlot: int32(st.hand), HeldItem: held,
					}})
					time.Sleep(550 * time.Millisecond)
				}
			case "hunt": // hunt <種類の一部> <体数> [1 体あたりの打つ回数=8]: 近いものへ /tp して殴る（ダンジョンは壁があるので歩かない）
				parts := strings.Fields(arg)
				what, n, hits := parts[0], 1, 8
				if len(parts) > 1 {
					n, _ = strconv.Atoi(parts[1])
				}
				if len(parts) > 2 {
					hits, _ = strconv.Atoi(parts[2])
				}
				for k := 0; k < n; k++ {
					st.mu.Lock()
					var best uint64
					var bp mgl32.Vec3
					bd := float32(1e9)
					for id, e := range st.ents {
						if strings.Contains(e.ty, what) {
							if d := e.pos.Sub(st.pos).Len(); d < bd {
								best, bd, bp = id, d, e.pos
							}
						}
					}
					ty := ""
					if best != 0 {
						ty = st.ents[best].ty
					}
					st.mu.Unlock()
					if best == 0 {
						fmt.Printf("[%s] hunt: %s が見つからない（%d 体目）\n", name, what, k+1)
						break
					}
					fmt.Printf("[%s] hunt %d 体目: %s %d（距離 %.1f）\n", name, k+1, ty, best, bd)
					_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("/tp @s %.2f %.2f %.2f", bp[0]+1, bp[1], bp[2]), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
					time.Sleep(700 * time.Millisecond)
					for i := 0; i < hits; i++ {
						st.mu.Lock()
						e, alive := st.ents[best]
						pos := st.pos
						held := st.slots[st.hand]
						st.mu.Unlock()
						if alive {
							// 離れたら寄り直し、相手の方を向く（向いていない・届かない攻撃は karo のチート対策が止める）
							if d := e.pos.Sub(pos.Sub(mgl32.Vec3{0, 1.62, 0})).Len(); d > 3 {
								_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("/tp @s %.2f %.2f %.2f", e.pos[0]+1, e.pos[1], e.pos[2]), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
								time.Sleep(400 * time.Millisecond)
								st.mu.Lock()
								pos = st.pos
								st.mu.Unlock()
							}
							dx, dy, dz := float64(e.pos[0]-pos[0]), float64(e.pos[1]+0.9-pos[1]), float64(e.pos[2]-pos[2])
							st.mu.Lock()
							st.yaw = float32(math.Atan2(-dx, dz) * 180 / math.Pi)
							st.pitch = float32(-math.Atan2(dy, math.Hypot(dx, dz)) * 180 / math.Pi)
							st.tick++
							_ = conn.WritePacket(&packet.PlayerAuthInput{Position: st.pos, Tick: st.tick, InputData: st.flags(), Yaw: st.yaw, HeadYaw: st.yaw, Pitch: st.pitch})
							st.mu.Unlock()
							time.Sleep(100 * time.Millisecond)
						}
						if !alive {
							fmt.Printf("[%s] hunt: %d が消えた（%d 発）\n", name, best, i)
							break
						}
						_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
							TargetEntityRuntimeID: best, ActionType: protocol.UseItemOnEntityActionAttack, Position: pos, HotBarSlot: int32(st.hand), HeldItem: held,
						}})
						time.Sleep(600 * time.Millisecond)
					}
					time.Sleep(800 * time.Millisecond)
				}
			case "ents":
				st.mu.Lock()
				for id, e := range st.ents {
					fmt.Printf("[%s] 物 %d %s %.1f %.1f %.1f\n", name, id, e.ty, e.pos[0], e.pos[1], e.pos[2])
				}
				st.mu.Unlock()
			case "respawn":
				_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: gd.EntityRuntimeID})
				_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: gd.EntityRuntimeID, ActionType: protocol.PlayerActionRespawn})
			case "sneak": // sneak 1 / sneak 0
				st.mu.Lock()
				st.sneak = arg == "1"
				if st.sneak {
					st.sneakEdge = 1
				} else {
					st.sneakEdge = 2
				}
				st.tick++
				pk := &packet.PlayerAuthInput{Position: st.pos, Tick: st.tick, InputData: st.flags(), Yaw: st.yaw, HeadYaw: st.yaw, Pitch: st.pitch}
				st.mu.Unlock()
				_ = conn.WritePacket(pk)
			case "holditem": // holditem minecraft:diamond_axe（その物のある slot を持つ。ホットバー 0〜8）
				st.mu.Lock()
				slot := -1
				for i := 0; i < 9; i++ {
					if it, ok := st.slots[i]; ok && it.Stack.NetworkID != 0 && itemNames[it.Stack.NetworkID] == arg {
						slot = i
						break
					}
				}
				if slot >= 0 {
					st.hand = slot
				}
				held := st.slots[st.hand]
				st.mu.Unlock()
				if slot < 0 {
					fmt.Printf("[%s] %s を持っていない\n", name, arg)
					break
				}
				fmt.Printf("[%s] slot %d の %s を持つ\n", name, slot, arg)
				_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: held, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
			case "tobarrel": // tobarrel <ホットバーの slot> <樽の slot> <個数>（樽を開いている間）
				var from, to, n int
				fmt.Sscanf(arg, "%d %d %d", &from, &to, &n)
				st.mu.Lock()
				sid := st.slots[from].StackNetworkID
				st.reqID -= 2
				rid := st.reqID
				st.mu.Unlock()
				a := &protocol.PlaceStackRequestAction{}
				a.Count = byte(n)
				a.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: byte(from), StackNetworkID: sid}
				a.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerBarrel}, Slot: byte(to), StackNetworkID: 0}
				_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: rid, Actions: []protocol.StackRequestAction{a}}}})
				time.Sleep(300 * time.Millisecond)
			case "closewin":
				st.mu.Lock()
				w := st.window
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.ContainerClose{WindowID: w})
				time.Sleep(200 * time.Millisecond)
			case "inv":
				st.mu.Lock()
				fmt.Printf("[%s] 持ち物 %v\n", name, st.inv)
				st.mu.Unlock()
			case "look":
				st.mu.Lock()
				for _, s := range st.seen[st.mark:] {
					fmt.Printf("[%s]   見た %s\n", name, trunc(s, 300))
				}
				st.mu.Unlock()
			default:
				fmt.Printf("[%s] 知らない手順 %s\n", name, op)
			}
		}
		// ずっと PlayerAuthInput を送らないと動いていないことになるので、最後に 1 回送る
		st.mu.Lock()
		fmt.Printf("[%s] フォーム %d 個・届いたもの %d 件\n", name, st.forms, len(st.seen))
		st.mu.Unlock()
		for _, r := range results {
			fmt.Printf("[%s] %s\n", name, r)
		}
		fmt.Printf("[%s] 手順おわり\n", name)
	}()
	// 立っていることにする（1 秒に 1 回）
	go func() {
		for {
			time.Sleep(time.Second)
			st.mu.Lock()
			st.tick++
			pk := &packet.PlayerAuthInput{Position: st.pos, Tick: st.tick, InputData: st.flags(), Yaw: st.yaw, HeadYaw: st.yaw, Pitch: st.pitch}
			st.mu.Unlock()
			_ = conn.WritePacket(pk)
		}
	}()
}
