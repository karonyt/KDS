// gt-join: gophertunnel をクライアントにして karo-server に入り、スポーンまで進むか確かめる。
// 使い方: gt-join http://host:port [名前] [秒]
package main

import (
	encjson "encoding/json"
	"sort"
	"bytes"
	"context"
	"fmt"
	"github.com/go-gl/mathgl/mgl32"
	"log/slog"
	"math"
	"net"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// KARO_CMDS の「#mark」で数え直す（受け取ったパケットの数と量）
var countMark atomic.Bool
var pkBytes = map[string]int{}

// 流す命令（| 区切り）。長いときは KARO_CMDS_FILE のファイルから（環境変数は 128KB まで）
// 出てきたエンティティ（runtime id → 種類）。!hit / !touch の相手を探す
var entMu sync.Mutex
var entSeen = map[uint64]string{}
var entUID = map[int64]uint64{}

// !look で決める向き（!use / !hold / !hit の入力に付ける。既定は前と同じ 向き 0・下へ 30 度）
var lookYaw, lookPitch float32 = 0, 30

func karoCmds() string {
	if f := os.Getenv("KARO_CMDS_FILE"); f != "" {
		if b, err := os.ReadFile(f); err == nil {
			return strings.TrimSpace(string(b))
		}
	}
	return os.Getenv("KARO_CMDS")
}

// 開いている入れ物（!close 用。-1 = 無し）
var openWin int32 = -1
var openType int32

func main() {
	addr := os.Args[1]
	name := "KaroTester"
	if len(os.Args) > 2 {
		name = os.Args[2]
	}
	secs := 3
	if len(os.Args) > 3 {
		secs, _ = strconv.Atoi(os.Args[3])
	}
	dialSecs := 30
	if v := os.Getenv("KARO_DIAL_SECS"); v != "" {
		dialSecs, _ = strconv.Atoi(v)
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(dialSecs)*time.Second)
	defer cancel()
	t := time.Now()
	dialer := minecraft.Dialer{
		ErrorLog:     slog.New(slog.NewTextHandler(os.Stderr, nil)),
		IdentityData: login.IdentityData{DisplayName: name},
	}
	// KARO_XUID=<数>: 試験モードのサーバーへ xuid を名乗る（bds_enhancer の「xuid: 数字」の行の試験。src/console.rs）
	if x := os.Getenv("KARO_XUID"); x != "" {
		dialer.IdentityData.XUID = x
		dialer.KeepXBLIdentityData = true
	}
	// KARO_FIXED_IDENTITY=1: identity を名前から決める（BDS の player_<SelfSignedId> が毎回同じになる。書き出しの試験）
	if os.Getenv("KARO_FIXED_IDENTITY") != "" {
		dialer.IdentityData.Identity = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test:"+name)).String()
		dialer.ClientData.SelfSignedID = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test-ss:"+name)).String()
	}
	// KARO_PKDUMP=300,316: その番号のパケットを生のまま 16 進で出す（読み違いの確かめ）
	if d := os.Getenv("KARO_PKDUMP"); d != "" {
		want := map[uint32]bool{}
		for _, x := range strings.Split(d, ",") {
			n, _ := strconv.Atoi(x)
			want[uint32(n)] = true
		}
		dialer.PacketFunc = func(h packet.Header, payload []byte, src, dst net.Addr) {
			if want[h.PacketID] {
				fmt.Printf("RAW %d %s %x\n", h.PacketID, src, payload)
			}
		}
	}
	// KARO_NO_PACKS=1: リソースパックを受け取らない（大きな RP の鯖で、受け取るうちに時間切れになるのを避ける。census など）
	if os.Getenv("KARO_NO_PACKS") != "" {
		dialer.DownloadResourcePack = func(uuid.UUID, string, int, int) bool { return false }
	}
	var conn *minecraft.Conn
	var err error
	if os.Getenv("KARO_RAKNET") != "" {
		conn, err = dialer.DialContext(ctx, "raknet", addr)
	} else {
		conn, err = dialer.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	}
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	defer conn.Close()
	gd := conn.GameData()
	// KARO_DUMP_ITEMS=<ファイル>: アイテムの番号と名前を書き出す（12/12。ItemRegistry は接続中に GameData へ入る）
	if f := os.Getenv("KARO_DUMP_ITEMS"); f != "" {
		m := map[int16]string{}
		for _, it := range gd.Items {
			m[it.RuntimeID] = it.Name
		}
		if b, err := encjson.Marshal(m); err == nil {
			_ = os.WriteFile(f, b, 0o644)
		}
	}
	fmt.Printf("ログイン完了 %v: 位置=%v ゲームモード=%d ワールド=%q アイテム=%d\n", time.Since(t).Round(time.Millisecond), gd.PlayerPosition, gd.PlayerGameMode, gd.WorldName, len(gd.Items))
	// KARO_MAP_EARLY=番号: 入り直した実機と同じく、読み込み画面の間（SetLocalPlayerAsInitialized の前）に MapInfoRequest を送り、
	// その地図の中身が届くかを出す（持ち物・額縁の地図はこの間に頼まれる）。
	// ただし gophertunnel は ChunkRadiusUpdated と PlayStatus(spawn) が来るとすぐ SetLocalPlayerAsInitialised を送るので、
	// 実機のように読み込み画面を長く続けることはできない（サーバーの状態は多くの場合もう InGame）
	// KARO_HOLD_INIT_MAP=番号: 初期化（SetLocalPlayerAsInitialised）の前に MapInfoRequest を送る（実機の入り直しと同じ順）。
	// gophertunnel は初期化をすぐ送るので、試験用に直した写し（/srv/bulk/work/agent-jfx-gophertunnel、-modfile で使う）でだけ効く。
	// ここでは返ってきた地図を出す（included の一覧・全体の画素が来れば答えた）
	if v := os.Getenv("KARO_HOLD_INIT_MAP"); v != "" {
		var id int64
		fmt.Sscanf(v, "%d", &id)
		hooks = append(hooks, func(pk packet.Packet) {
			if p, ok := pk.(*packet.ClientBoundMapItemData); ok && p.MapID == id {
				px, _ := p.Pixels.Value()
				inc, _ := p.MapsIncludedIn.Value()
				fmt.Printf("[hold] 地図 %d が届いた（画素 %d・included %v）\n", id, len(px), inc)
			}
		})
	}
	if v := os.Getenv("KARO_MAP_EARLY"); v != "" {
		var id int64
		fmt.Sscanf(v, "%d", &id)
		hooks = append(hooks, func(pk packet.Packet) {
			if p, ok := pk.(*packet.ClientBoundMapItemData); ok && p.MapID == id {
				px, _ := p.Pixels.Value()
				inc, _ := p.MapsIncludedIn.Value()
				sc, _ := p.Scale.Value()
				fmt.Printf("[early] 地図 %d が届いた（画素 %d・dim %d・origin %v・scale %d・locked %v・included %v）\n", id, len(px), p.Dimension, p.Origin, sc, p.LockedMap, inc)
			}
			if p, ok := pk.(*packet.InventoryContent); ok {
				for i, it := range p.Content {
					if v, ok := it.Stack.NBTData["map_uuid"]; ok {
						fmt.Printf("[early] 持ち物 窓 %d 枠 %d の地図: map_uuid %v（%T）tag %v\n", p.WindowID, i, v, v, it.Stack.NBTData)
					}
				}
			}
		})
		_ = conn.WritePacket(&packet.MapInfoRequest{MapID: id})
		_ = conn.Flush()
		fmt.Printf("[early] 読み込み中に地図 %d を頼んだ\n", id)
		// 入り終える（SetLocalPlayerAsInitialized）前に答えが来るか、3 秒だけ読む
		_ = conn.SetReadDeadline(time.Now().Add(3 * time.Second))
		for {
			pk, err := conn.ReadPacket()
			if err != nil {
				break
			}
			if p, ok := pk.(*packet.ClientBoundMapItemData); ok && p.MapID == id {
				px, _ := p.Pixels.Value()
				inc, _ := p.MapsIncludedIn.Value()
				fmt.Printf("[early] 入り終える前に地図 %d の答え（画素 %d・included %v）\n", id, len(px), inc)
			}
		}
		_ = conn.SetReadDeadline(time.Time{})
	}
	if err := conn.DoSpawnContext(ctx); err != nil {
		fmt.Println("NG スポーン:", err)
		os.Exit(1)
	}
	fmt.Printf("スポーン完了 %v\n", time.Since(t).Round(time.Millisecond))
	// 読み込み画面を閉じた知らせ（実機と同じ）。BDS はこれが来るまで体を無敵にし、殴る・触るを突き返す。
	// KARO_NO_LOADSCREEN=1 で送らない（読み込み中の扱いを確かめるとき）
	if os.Getenv("KARO_NO_LOADSCREEN") == "" {
		sendLoadingScreenEnd(conn)
	}
	counts := map[string]int{}
	deadline := time.Now().Add(time.Duration(secs) * time.Second)
	if len(os.Args) > 4 && os.Args[4] == "build" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			var gold int32
			for _, it := range gd.Items {
				if it.Name == "minecraft:gold_block" {
					gold = int32(it.RuntimeID)
				}
			}
			// 金ブロックを (1,47,15016) の上面に置く → (1,48,15016)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{posX(), 47, 15016}, BlockFace: 1,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: gold}, BlockRuntimeID: 1549804739, Count: 1}},
			}})
			time.Sleep(300 * time.Millisecond)
			// (-2,49,15016) の草ブロックをクリエイティブで壊す
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: gd.PlayerPosition, Tick: 1,
				BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: protocol.BlockPos{-2, 49, 15016}, Face: 1}})})
		}()
	}
	if len(os.Args) > 4 && os.Args[4] == "surv" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			// 草ブロックの隣（届く所）へテレポートで行く（出現地点は空中で、草まで 15 ブロック。チート対策で、
			// 遠くから壊す・位置を飛ばして動くのは断られる）
			bp := breakPos()
			stand := mgl32.Vec3{float32(bp.X()) + 1.5, float32(bp.Y()) + 1 + 1.62, float32(bp.Z()) + 0.5}
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("/tp @s %.2f %.2f %.2f", stand[0], stand[1]-1.62, stand[2]), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			time.Sleep(400 * time.Millisecond)
			// 草ブロックを壊す（本物のクライアントと同じ: 叩き始め → 掘る時間ぶん tick を送る → 壊したと予測）→ 土が落ちる → 近くへ動いて拾う
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: 1,
				BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: bp, Face: 1}})})
			for i := 0; i < 30; i++ {
				time.Sleep(50 * time.Millisecond)
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: uint64(2 + i)})
			}
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: 40,
				BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: bp, Face: 1}})})
			time.Sleep(1500 * time.Millisecond)
			// 壊した穴へ 1 ブロック歩いて落ちる（拾う）
			for i := 1; i <= 5; i++ {
				f := float32(i) / 5
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: mgl32.Vec3{stand[0] - f, stand[1] - f, stand[2]}, Tick: uint64(40 + i)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
	}
	if len(os.Args) > 4 && os.Args[4] == "fall" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			for _, line := range strings.Split(karoCmds(), "|") {
				if line != "" {
					_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
					time.Sleep(300 * time.Millisecond)
				}
			}
			bp := breakPos()
			for i := 0; i < 200; i++ {
				y := float32(bp.Y()) + 40 - float32(i)*0.5
				if os.Getenv("KARO_FEET") != "" {
					y = float32(bp.Y()) + 3 - float32(i)*0.5
				}
				floor := float32(bp.Y()) + 1
				if v := os.Getenv("KARO_FEET"); v != "" {
					f, _ := strconv.ParseFloat(v, 32)
					floor = float32(f)
				}
				if y < floor {
					y = floor
				}
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: mgl32.Vec3{float32(bp.X()) + 0.5, y + 1.62, float32(bp.Z()) + 0.5}, Tick: uint64(10 + i)})
				time.Sleep(20 * time.Millisecond)
			}
			time.Sleep(1500 * time.Millisecond)
			_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn})
		}()
	}
	if len(os.Args) > 4 && os.Args[4] == "inv" {
		go func() {
			time.Sleep(1000 * time.Millisecond)
			if os.Getenv("KARO_INV_CREATIVE") != "" {
				_ = conn.WritePacket(&packet.CommandRequest{CommandLine: "/gamemode creative", CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			}
			time.Sleep(500 * time.Millisecond)
			src := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: -1}
			dst := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 0, StackNetworkID: 0}
			take := &protocol.TakeStackRequestAction{}
			take.Count, take.Source, take.Destination = 64, src, dst
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -1, Actions: []protocol.StackRequestAction{
				&protocol.CraftCreativeStackRequestAction{CreativeItemNetworkID: 1, NumberOfCrafts: 1}, take,
			}}}})
			time.Sleep(500 * time.Millisecond)
			// 持ち物の 0 番から 10 個を 1 番へ（前の要求 -1 で入った物）
			move := &protocol.PlaceStackRequestAction{}
			move.Count = 10
			move.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 0, StackNetworkID: -1}
			move.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 1, StackNetworkID: 0}
			drop := &protocol.DropStackRequestAction{Count: 5, Source: protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: 1, StackNetworkID: -2}}
			_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: -2, Actions: []protocol.StackRequestAction{move}}, {RequestID: -3, Actions: []protocol.StackRequestAction{drop}}}})
		}()
	}
	if len(os.Args) > 4 && os.Args[4] == "act" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: "こんにちは from " + name})
			if c := os.Getenv("KARO_CMD"); c != "" {
				for _, line := range strings.Split(c, ";") {
					_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
				}
				_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionOpenInventory})
			}
			pos := gd.PlayerPosition
			for i := 0; i < 20; i++ {
				pos[0] += 0.2
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Yaw: float32(i * 10), Tick: uint64(i)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
	}
	itemNames := map[int16]string{}
	for _, it := range gd.Items {
		itemNames[it.RuntimeID] = it.Name
	}
	if len(os.Args) > 4 && os.Args[4] == "blk" {
		go blockTest(conn, gd)
	}
	if len(os.Args) > 4 && (os.Args[4] == "cb" || os.Args[4] == "rs") {
		go cbTest(conn, gd)
	}
	// 体まわりの試験（survival.rs・combat.rs・xp.rs）
	var cmu sync.Mutex
	creative := map[int32]uint32{} // アイテムの番号 → クリエイティブの番号
	players := map[string]uint64{} // 名前 → runtime id
	itemID := func(n string) int32 {
		for _, it := range gd.Items {
			if it.Name == n {
				return int32(it.RuntimeID)
			}
		}
		return 0
	}
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
	}
	reqID := int32(-100)
	// クリエイティブの一覧から持ち物の slot へ n 個
	give := func(name string, slot byte, n byte) {
		cmu.Lock()
		cid := creative[itemID(name)]
		cmu.Unlock()
		reqID -= 2
		src := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: reqID}
		dst := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerHotBar}, Slot: slot, StackNetworkID: 0}
		take := &protocol.TakeStackRequestAction{}
		take.Count, take.Source, take.Destination = n, src, dst
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{
			&protocol.CraftCreativeStackRequestAction{CreativeItemNetworkID: cid, NumberOfCrafts: 1}, take,
		}}}})
		fmt.Printf("[%s] クリエイティブから %s (cid=%d) → slot %d\n", name, name, cid, slot)
	}
	hold := func(slot byte) {
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
	}
	useAir := func(slot byte, id int32) {
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(slot), HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: id}, Count: 1}},
		}})
	}
	tick := uint64(1000)
	move := func(p mgl32.Vec3, flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	mode := ""
	if len(os.Args) > 4 {
		mode = os.Args[4]
	}
	// 体の大きさ・姿勢・能力・奈落（pbox.go）
	if mode == "pbox" {
		pboxTest(conn, gd, cmd)
	}
	// AvailableCommands のコマンド 1 つの形（cmdget.go）
	if mode == "cmdget" || os.Getenv("KARO_CMDGET") != "" {
		cmdgetHook(name)
	}
	// 戦い・ダメージの見比べ（cmbcap.go）
	if mode == "cmb" {
		cmbTest(conn, name)
	}
	// TNT の試験（tnt.go）
	if mode == "tnt" {
		go tntTest(conn, gd, cmd, hold, itemID)
	}
	// TNT のパケットを全部書き出す（tntcap.go）
	if mode == "tntcap" {
		tntCapture(conn, gd, cmd)
	}
	// ウィザー・ガーディアンのパケットを全部書き出す（bosscap.go）
	// ウィザー・ガーディアンの試験（boss.go）
	if mode == "wither" || mode == "guardian" {
		go bossTest(conn, gd, mode, name)
	}
	if mode == "bosscap" {
		go bossCapture(conn, gd, cmd)
	}
	// 投げ物のパケットを全部書き出す（projcap.go）
	if mode == "projcap" {
		projCapture(conn, gd, cmd)
	}
	// 地図のパケットを書き出す（mapcap.go）
	if mode == "mapcap" {
		mapCapture(conn, gd, cmd)
	}
	// 防具立てのパケットを全部書き出す（standcap.go）
	if mode == "standcap" {
		standCapture(conn, gd, cmd)
	}
	// 26.70 の SwapOffhand（swapoh.go）
	if mode == "swapoh" {
		swapOffhandTest(conn, gd, cmd)
	}
	// 選ぶ（ピック）の試験（pick.go）
	if mode == "pick" {
		go pickTest(conn, gd, cmd)
	}
	// 拾う範囲・待ち時間と /replaceitem entity のパケットを書き出す（pickcap.go）
	if mode == "pickcap" {
		pickCapture(conn, gd, cmd)
	}
	// スポーンエッグの試験（egg）: クリエイティブで KARO_EGG（アイテムの名前）を持って足元のブロックをクリックする
	if mode == "egg" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamemode creative")
			time.Sleep(500 * time.Millisecond)
			egg := itemID(os.Getenv("KARO_EGG"))
			fmt.Printf("[%s] スポーンエッグ %s id=%d\n", name, os.Getenv("KARO_EGG"), egg)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{posX(), 47, 15016}, BlockFace: 1,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: egg}, Count: 1}},
			}})
		}()
	}
	// ベッド・アンカー・角笛・不吉な瓶（bed）、襲撃・パトロール（raid）: sleep.go
	if mode == "bed" || mode == "raid" {
		for _, it := range gd.Items {
			itemIDs[it.Name] = int32(it.RuntimeID)
		}
		bedTest(conn, gd, mode, name, move, itemID)
	}
	// 動物・取引・乗る（life.go）
	// エリトラ・激流・効果（ely.go）
	if mode == "elytra" || mode == "riptide" || mode == "fx" {
		elyTest(conn, gd, mode, name, cmd, hold, useAir, itemID)
	}
	// トロッコ・馬の鎧（cart.go）
	// ホッパー・ドロッパー・ディスペンサー・クラフター（hopper.go）
	if mode == "hopper" {
		hopperTest(conn, gd, name)
	}
	// チート対策（cheat.go）
	if mode == "cheat" {
		go cheatTest(conn, gd, name, cmd, hold, itemID)
	}
	// 足場・はしごの上り下り（scaffold.go）
	if mode == "scaffold" {
		go scaffoldTest(conn, gd, name, cmd)
	}
	// ScriptAPI（script.go・src/script）
	if mode == "script" || mode == "script2" || mode == "earth" {
		scriptTest(conn, gd, mode, name)
	}
	// ブロックへ右クリックの itemUse（useblk.go・tools/addon-run/use-probe）
	if mode == "useblk" {
		useBlkTest(conn, gd, name, give)
	}
	// ロケーターバー（locbar.go・tools/addon-run/lb-probe）
	if mode == "sapimiss" {
		sapimissTest(conn, gd, name)
	}
	if mode == "locbar" {
		locbarTest(conn, gd, name)
	}
	// ワイヤー機動装置（wire.go・Earth のパック）
	if mode == "wire" {
		wireTest(conn, gd, name, give)
	}
	// ScriptAPI の通信・管理・UI・コマンド（scriptef.go）
	// Earth の通し（earthplay.go）
	if mode == "census" {
		census(conn, gd, name)
	}
	lobbyCap(conn, gd, name)
	if mode == "earthplay" {
		earthPlay(conn, gd, name)
	}
	if mode == "scriptef" {
		scriptEFTest(conn, name)
	}
	if mode == "scriptab" {
		scriptABTest(conn, gd, name)
	}
	// ScriptAPI の受け持ち 2 の残り（scripts2.go）
	if mode == "scripts2" {
		scriptS2Test(conn, gd, name)
	}
	if mode == "samples" {
		samplesPlay(conn, gd, name)
	}
	if mode == "propcap" {
		propcapInit(conn, gd, name)
	}
	if mode == "s2probe" {
		scriptS2Probe(conn, gd, name)
	}
	// karo だけのイベント（kevents*.go。試験パック script-pack/KaroScriptK*）
	if mode == "kevents" {
		kEventsTest(conn, gd, name)
	}
	// ==== A: kev-blocks ここから ====
	if mode == "kevblocks" {
		kevBlocksTest(conn, gd, name)
	}
	// ==== A ここまで ====

	if mode == "itemdp" || mode == "itemdp2" {
		itemDPTest(conn, gd, name, mode == "itemdp2")
	}
	if mode == "chesttake" {
		chestTakeTest(conn, gd, name)
	}
	// ==== B: kev-cont ここから ====
	if mode == "kevcont" {
		kevContTest(conn, gd, name)
	}
	// ==== B ここまで ====

	// ==== C: kev-dmg ここから ====
	if mode == "kevdmg" {
		kevDmgTest(conn, gd, name)
	}
	// ==== C ここまで ====

	// ==== D: kev-text ここから ====
	if mode == "kevtext" {
		kevTextTest(conn, gd, name)
	}
	// ==== D ここまで ====

	// ==== E: kev-work ここから ====
	// 作業台・取引・エンチャント・金床・砥石・かまど・醸造・ベッド・落とす（kevwork.go・script-pack/KaroScriptKW）
	if mode == "kevwork" {
		kWorkTest(conn, gd, name)
	}
	// ==== E ここまで ====

	// ScriptAPI の操作で起きるイベント・飛び道具・名札（scriptev.go）
	if mode == "scriptev" {
		scriptEVTest(conn, gd, name)
	}
	// コマンドの出力を集める（cmdcap.go）
	if mode == "cmdcap" {
		cmdCapTest(conn, name)
	}
	if mode == "evwatch" {
		evWatch(conn, gd, name)
	}
	// ScriptAPI の受け持ち 1 のワールド側（sw1.go）
	if mode == "sw1" {
		sw1Test(conn, mode, name)
	}
	// ScriptAPI の持ち物・アイテム／次元・ブロック（scd.go）
	if mode == "scd" || mode == "scdperf" {
		scdTest(conn, mode, name)
	}
	// ディスペンサーのハサミ・鞍・鎧、額縁の地図、鐘、旗の取引（gaps.go）
	if mode == "dispx" || mode == "framemap" || mode == "bell" || mode == "bannertrade" || mode == "mapimport" {
		gapsTest(conn, gd, mode, name)
	}
	// 行動パックの部品（addon.go）
	if mode == "bpx" || mode == "bpsamples" || mode == "bpcap" || mode == "bpgear" || mode == "bpabsorb" {
		addonTest(conn, gd, mode, name)
	}
	// 12/7 バニラとの差の残り（gaps2.go）
	if mode == "dragon2" || mode == "dragonfb" || strings.HasPrefix(mode, "g2") {
		gaps2Test(conn, gd, mode, name)
	}
	if mode == "hopperf" {
		hopperPerf(conn, gd, name)
	}
	// モブがブロックを壊す・持つ（grief.go）
	if strings.HasPrefix(mode, "grief") {
		griefTest(conn, gd, mode, name)
	}
	// モブの防具（gear.go）
	if strings.HasPrefix(mode, "gear") {
		gearTest(conn, gd, mode, name)
	}
	if mode == "cart" || mode == "cart2" || mode == "harmor" {
		cartTest(conn, gd, mode, name)
	}
	// ウォーデン・ブリーズ・トライアルチャンバー・新しいモブ（newmob.go）
	if mode == "warden" || mode == "breeze" || mode == "trial" || mode == "newmob" {
		newmobTest(conn, gd, mode, name)
	}
	// モブの見た目のパケットを記録（petcap.go）・飼う/小動物/残りのモブの試験（tame.go）
	if mode == "petcap" {
		petcapTest(conn, gd, name)
	}
	if mode == "tame" || mode == "critters" || mode == "mobs3" || mode == "mobs4" {
		tameTest(conn, gd, mode, name)
	}
	// モブの動きのパケットを記録（mobcap.go）
	if mode == "mobcap" {
		mobcapTest(conn, gd, name)
	}
	if mode == "breed" || mode == "trade" || mode == "ride" {
		lifeTest(conn, gd, mode, name, func() {})
	}
	// 防具立て（armorstand.go）
	if mode == "armorstand" || mode == "armorstand2" {
		armorStandTest(conn, gd, mode, name)
	}
	// 村人の職業・値段・補充・治療、馬・ロバ・チェスト付きボートの持ち物、ボートの 2 人目（vil.go）
	if mode == "vlife" || mode == "slime" || mode == "raidsave" || mode == "raidback" || mode == "vperf" {
		vlifeTest(conn, gd, mode, name)
	}
	// 肌の橋渡し（skin.go）
	if mode == "skin" || mode == "skinchange" {
		skinTest(conn, gd, mode, name)
	}
	if mode == "villager" || mode == "horse" || mode == "boat2" || mode == "boat2p" || mode == "spawnrule" {
		vilTest(conn, gd, mode, name)
	}
	if mode == "body" {
		// 経験値・食べる・奈落: クリエイティブでダイヤのツルハシと金のりんごを取り、ダイヤ鉱石を置く → サバイバルで掘る → 食べる → 奈落へ
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamemode creative")
			time.Sleep(300 * time.Millisecond)
			give("minecraft:diamond_pickaxe", 0, 1)
			time.Sleep(200 * time.Millisecond)
			give("minecraft:golden_apple", 1, 4)
			time.Sleep(200 * time.Millisecond)
			bp := protocol.BlockPos{posX(), 47, 15016}
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: 1,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:diamond_ore")}, BlockRuntimeID: 1419890941, Count: 1}},
			}})
			time.Sleep(300 * time.Millisecond)
			cmd("/gamemode survival")
			time.Sleep(300 * time.Millisecond)
			hold(0)
			ore := protocol.BlockPos{bp.X(), bp.Y() + 1, bp.Z()}
			stand := mgl32.Vec3{float32(ore.X()) + 1.5, float32(ore.Y()) + 1.62, float32(ore.Z()) + 0.5}
			move(stand)
			time.Sleep(100 * time.Millisecond)
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: tick + 1,
				BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionPredictDestroyBlock, BlockPos: ore, Face: 1}})})
			// オーブが寄ってくるのを待つ（立っているだけ）
			for i := 0; i < 60; i++ {
				move(stand)
				time.Sleep(50 * time.Millisecond)
			}
			// 走って疲れる（20 ブロック往復を数回）
			fmt.Printf("[%s] 走る\n", name)
			p := stand
			move(p, packet.InputFlagStartSprinting)
			for i := 0; i < 200; i++ {
				if (i/40)%2 == 0 {
					p[0] += 0.28
				} else {
					p[0] -= 0.28
				}
				f := []int{packet.InputFlagSprinting}
				if i%10 == 0 {
					f = append(f, packet.InputFlagStartJumping)
				}
				move(p, f...)
				time.Sleep(10 * time.Millisecond)
			}
			move(p, packet.InputFlagStopSprinting)
			// 金のりんごを食べる（使い始め → 1.6 秒 → もう一度）
			hold(1)
			time.Sleep(200 * time.Millisecond)
			fmt.Printf("[%s] 食べ始め\n", name)
			useAir(1, itemID("minecraft:golden_apple"))
			time.Sleep(1700 * time.Millisecond)
			useAir(1, itemID("minecraft:golden_apple"))
			fmt.Printf("[%s] 食べ終わり\n", name)
			time.Sleep(time.Second)
			// 奈落へ
			if os.Getenv("KARO_VOID") != "" {
				fmt.Printf("[%s] 奈落へ\n", name)
				for i := 0; i < 160; i++ {
					move(mgl32.Vec3{p[0], -150, p[2]})
					time.Sleep(50 * time.Millisecond)
				}
				_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn})
			}
		}()
	}
	if mode == "shield" {
		// 盾をオフハンドに持ってしゃがみ、前（+z）のゾンビに殴らせる。os.Args[5] = "noshield" なら盾なし
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/difficulty normal")
			cmd("/gamemode survival")
			cmd("/clear")
			cmd("/effect @s clear")
			if len(os.Args) <= 5 || os.Args[5] != "noshield" {
				cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			}
			p := mgl32.Vec3{0.5, 49.62, 15016.5}
			cmd("/tp @s 0.5 48 15016.5")
			cmd("/summon zombie 0.5 48 15018.5")
			for i := 0; i < 160; i++ {
				tick++
				in := protocol.NewInputFlags(packet.InputFlagCount)
				in.Set(packet.InputFlagSneaking)
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: 0, Yaw: 0, HeadYaw: 0, Tick: tick, InputData: in})
				time.Sleep(50 * time.Millisecond)
			}
			fmt.Printf("[%s] 盾の試験おわり\n", name)
		}()
	}
	if mode == "hold" {
		// 長押しで続けて壊す: 土を 2 つ置き、1 つ目は 0（始め）、2 つ目は 27（次へ）だけ送り、「壊した」(26) は送らない
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/gamemode survival")
			cmd("/clear")
			cmd("/setblock -145 60 14898 dirt")
			cmd("/setblock -145 61 14898 dirt")
			time.Sleep(300 * time.Millisecond)
			p := mgl32.Vec3{-144.5, 61.62, 14896.5}
			send := func(acts []protocol.PlayerBlockAction) {
				tick++
				pk := &packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
				if acts != nil {
					pk.InputData.Set(packet.InputFlagPerformBlockActions)
					pk.BlockActions = protocol.Option(acts)
				}
				_ = conn.WritePacket(pk)
				time.Sleep(50 * time.Millisecond)
			}
			send([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionStartBreak, BlockPos: protocol.BlockPos{-145, 60, 14898}, Face: 2}})
			for i := 0; i < 25; i++ {
				send(nil)
			}
			send([]protocol.PlayerBlockAction{{Action: 27, BlockPos: protocol.BlockPos{-145, 61, 14898}, Face: 2}})
			for i := 0; i < 25; i++ {
				send(nil)
			}
			fmt.Printf("[%s] 長押しおわり\n", name)
		}()
	}
	if mode == "throw" {
		// os.Args[5] を /give して、os.Args[6] の下向き角度で投げる（例: ender_pearl 30）
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/gamemode survival")
			cmd("/clear")
			cmd("/effect @s clear")
			time.Sleep(200 * time.Millisecond)
			cmd("/give @s " + os.Args[5])
			time.Sleep(400 * time.Millisecond)
			hold(0)
			pitch, _ := strconv.ParseFloat(os.Args[6], 32)
			p := mgl32.Vec3{0.5, 52.62, 15016.5}
			for i := 0; i < 3; i++ {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: float32(pitch), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
			fmt.Printf("[%s] 投げる %s\n", name, os.Args[5])
			name5 := strings.Fields(os.Args[5])[0]
			useAir(0, itemID("minecraft:"+name5))
			if name5 == "potion" {
				time.Sleep(1700 * time.Millisecond)
				useAir(0, itemID("minecraft:"+name5))
				fmt.Printf("[%s] 飲み終わり\n", name)
			}
		}()
	}
	if mode == "use" {
		// os.Args[5] のブロックを (KARO_PX, 50, 15016) に置き、素手で右クリックする（作業台などが開くか）
		go func() {
			time.Sleep(1500 * time.Millisecond)
			bp := protocol.BlockPos{posX(), 50, 15016}
			cmd(fmt.Sprintf("/setblock %d %d %d %s", bp.X(), bp.Y(), bp.Z(), os.Args[5]))
			time.Sleep(400 * time.Millisecond)
			move(mgl32.Vec3{float32(bp.X()) + 1.5, 51.62, float32(bp.Z()) + 0.5})
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: 5,
			}})
			fmt.Printf("[%s] 右クリック %s\n", name, os.Args[5])
		}()
	}
	if mode == "walk" {
		// 負荷試験: 半径 30 の円を歩く速さ（4.3 m/s）で回り続ける。KARO_PX で中心をずらす
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cx, cz := float64(posX()), 15000.0
			ang := float64(len(name)%7) + float64(posX()%13)
			for {
				ang += 4.3 / 30 / 20
				p := mgl32.Vec3{float32(cx + 30*math.Cos(ang)), 80, float32(cz + 30*math.Sin(ang))}
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Yaw: float32(ang * 180 / math.Pi), HeadYaw: float32(ang * 180 / math.Pi), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
		}()
	}
	if mode == "portal" {
		// 黒曜石の枠（中 2×3）を作り、火打石で下の枠の上面を右クリックする
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/gamemode survival")
			cmd("/clear")
			cmd("/fill -146 60 14898 -143 64 14898 obsidian")
			cmd("/fill -145 61 14898 -144 63 14898 air")
			cmd("/give @s flint_and_steel")
			time.Sleep(500 * time.Millisecond)
			hold(0)
			move(mgl32.Vec3{-144.5, 61.62, 14896.5})
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{-145, 60, 14898}, BlockFace: 1,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: 301}, Count: 1}},
			}})
			time.Sleep(500 * time.Millisecond)
			cmd("/testforblock -145 61 14898 portal")
			cmd("/testforblock -144 63 14898 portal")
			time.Sleep(800 * time.Millisecond)
			fmt.Printf("[%s] ゲートの試験おわり\n", name)
		}()
	}
	if mode == "recipe" {
		recipeTest(conn, gd, name, cmd, move)
	}
	if mode == "bundle" {
		go bundleTest(conn, gd, name, cmd, move)
	}
	// 釣り・額縁・銅（fish.go・frame.go・copper.go）
	if mode == "fish" {
		go fishTest(conn, gd, name, cmd, hold, useAir, itemID)
	}
	// karo だけの釣りイベント（fishev.go。script-pack/KaroScriptFish を入れたワールドで）
	// karo.display（kdisp.go。script-pack/KaroScriptDisp を入れたワールドで）
	if mode == "kdisp" {
		go kdispTest(conn, gd, name, cmd)
	}
	if mode == "fishev" {
		go fishEvTest(conn, gd, name, cmd, hold, useAir, itemID)
	}
	// karo.beforeEvents/afterEvents.blockDrops（kevdrops.go。script-pack/KaroScriptDrops を入れたワールドで）
	if mode == "kevdrops" {
		go kevDropsTest(conn, gd, name, cmd, hold)
	}
	if mode == "hangprobe" {
		go hangProbe(conn, gd, name)
	}
	// 小さな差のパケットを並べる（miscprobe.go）
	if mode == "miscprobe" {
		go miscProbe(conn, gd)
	}
	// 書見台のパケットを並べる（lectern.go）
	if mode == "lectern" {
		go lecternProbe(conn, gd)
	}
	// 植木鉢（flowerpot.go）
	if mode == "flowerpot" {
		go flowerpotProbe(conn, gd)
	}
	// モンスタースポナー（spawner.go）
	if mode == "spawner" {
		go spawnerProbe(conn, gd)
	}
	// 絵画・首ひもの結び目・エンダーアイ・ラマの唾・シュルカーの弾（hang.go）
	if mode == "hang" || mode == "hang2" {
		go hangTest(conn, gd, mode, name)
	}
	if mode == "frame" {
		go frameTest(conn, gd, name, cmd, hold, itemID)
	}
	// karo だけのイベント（kev.go。script-pack/KaroScriptKEV を入れたワールドで）
	if mode == "kevframe" {
		go kevFrameTest(conn, gd, name, cmd, hold, itemID)
	}
	if mode == "copper" {
		go copperTest(conn, gd, name, cmd, hold, itemID)
	}
	if mode == "nether" {
		go netherTest(name, cmd, hold, move, conn)
	}
	if mode == "end" {
		go endTest(name, cmd, hold, move, conn, itemID("minecraft:ender_eye"))
	}
	if mode == "dragon" {
		dragonTest(conn, gd, name, cmd, move)
	}
	// 次元ごとのレッドストーン・ホッパー（rsnether）、光とバイオームの自然湧き（light）: dimtest.go
	if mode == "rsnether" || mode == "light" {
		go dimLightTest(conn, gd, mode, name, move)
	}
	if mode == "nspawn" {
		netherSpawnTest(name, cmd, move)
	}
	if mode == "bow" {
		// 弓: サバイバルで弓と矢を持ち、前（+z）4 ブロックのブタへ向けて 1.2 秒引いて放す
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/gamemode survival")
			cmd("/clear")
			time.Sleep(200 * time.Millisecond)
			cmd("/give @s bow")
			cmd("/give @s arrow 3")
			cmd("/summon pig -1.5 48 15020.5")
			time.Sleep(500 * time.Millisecond)
			hold(0)
			p := mgl32.Vec3{-1.5, 52.62, 15016.5}
			for i := 0; i < 3; i++ {
				tick++
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: 45, Yaw: 0, HeadYaw: 0, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
			fmt.Printf("[%s] 弓を引く\n", name)
			useAir(0, itemID("minecraft:bow"))
			for i := 0; i < 24; i++ {
				tick++
				if i == 22 {
					cmd("/tp @e[type=pig] -1.5 48 15020.5")
				}
				_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: 45, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
				time.Sleep(50 * time.Millisecond)
			}
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0}})
			fmt.Printf("[%s] 放した\n", name)
		}()
	}
	// 作業ブロックとクロスボウの試験（station）: os.Args[5] = anvil | enchant | brew | xbow | grind
	// 持ち物の番号（stack id）は InventorySlot・ItemStackResponse から覚える
	var smu sync.Mutex
	stackIDs := map[byte]int32{}
	// 持ち物の場所 → サーバーが送ってきた物（KARO_HIT_SLOT）
	slotItems := map[byte]protocol.ItemInstance{}
	blockRIDs := map[protocol.BlockPos]uint32{} // UpdateBlock で知ったブロック（!use の BlockRuntimeID に入れる）
	uiIDs := map[[2]byte]int32{} // 作業ブロックの場所（入れ物・場所）→ 番号
	slotInfo := func(c byte, slot byte) protocol.StackRequestSlotInfo {
		smu.Lock()
		defer smu.Unlock()
		id := int32(0)
		if c == protocol.ContainerHotBar || c == protocol.ContainerInventory {
			id = stackIDs[slot]
		} else {
			id = uiIDs[[2]byte{c, slot}]
		}
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: slot, StackNetworkID: id}
	}
	stationReq := int32(-5000)
	place := func(fromSlot byte, toC byte, toSlot byte, n byte) {
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = n, slotInfo(protocol.ContainerHotBar, fromSlot), slotInfo(toC, toSlot)
		stationReq -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: stationReq, Actions: []protocol.StackRequestAction{a}}}})
		fmt.Printf("[%s] 置く hotbar %d → %d/%d ×%d\n", name, fromSlot, toC, toSlot, n)
	}
	takeOut := func(craft protocol.StackRequestAction, consume []protocol.StackRequestSlotInfo, toSlot byte, filters []string) {
		acts := []protocol.StackRequestAction{craft}
		for _, c := range consume {
			c.StackNetworkID = slotInfo(c.Container.ContainerID, c.Slot).StackNetworkID
			d := &protocol.ConsumeStackRequestAction{}
			d.Count, d.Source = 1, c
			acts = append(acts, d)
		}
		t := &protocol.TakeStackRequestAction{}
		t.Count = 1
		stationReq -= 2
		t.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: stationReq}
		t.Destination = slotInfo(protocol.ContainerHotBar, toSlot)
		acts = append(acts, t)
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: stationReq, Actions: acts, FilterStrings: filters}}})
		fmt.Printf("[%s] 作る %T → hotbar %d\n", name, craft, toSlot)
	}
	openBlock := func(block string) {
		bp := protocol.BlockPos{posX(), 50, 15016}
		if strings.HasSuffix(block, "anvil") {
			// 金床は落ちるので、下が固い所（y=48）に置く
			bp = protocol.BlockPos{posX(), 48, 15016}
		}
		cmd(fmt.Sprintf("/setblock %d %d %d %s", bp.X(), bp.Y(), bp.Z(), block))
		time.Sleep(400 * time.Millisecond)
		move(mgl32.Vec3{float32(bp.X()) + 1.5, 51.62, float32(bp.Z()) + 0.5})
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: 5,
		}})
		time.Sleep(400 * time.Millisecond)
	}
	// 地図・旗の試験（map.go）
	if mode == "map" || mode == "banner" || mode == "mapcopy" || mode == "craftmulti" {
		tools := stationTools{cmd: cmd, hold: hold, useAir: useAir, move: move, itemID: itemID, openBlock: openBlock, place: place, takeOut: takeOut, slotInfo: slotInfo}
		if mode == "map" {
			go mapTest(conn, gd, name, tools)
		} else if mode == "mapcopy" {
			go mapCopyTest(conn, gd, name, tools)
		} else if mode == "craftmulti" {
			go craftMultiTest(conn, gd, name, tools)
		} else {
			go bannerTest(conn, gd, name, tools)
		}
	}
	enchOpt := make(chan uint32, 4)
	if mode == "station" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamerule commandblocksenabled false")
			cmd("/gamemode survival")
			cmd("/clear")
			cmd("/xp 30L")
			time.Sleep(300 * time.Millisecond)
			switch os.Args[5] {
			case "anvil":
				cmd("/give @s diamond_sword")
				time.Sleep(500 * time.Millisecond)
				openBlock("anvil")
				place(0, protocol.ContainerAnvilInput, 1, 1)
				time.Sleep(300 * time.Millisecond)
				takeOut(&protocol.CraftRecipeOptionalStackRequestAction{RecipeNetworkID: 0, FilterStringIndex: 0},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerAnvilInput}, Slot: 1}}, 1, []string{"Karo Blade"})
			case "grind":
				cmd("/give @s diamond_sword")
				time.Sleep(300 * time.Millisecond)
				cmd("/enchant @s sharpness 3")
				time.Sleep(500 * time.Millisecond)
				openBlock("grindstone")
				place(0, protocol.ContainerGrindstoneInput, 16, 1)
				time.Sleep(300 * time.Millisecond)
				takeOut(&protocol.CraftGrindstoneRecipeStackRequestAction{RecipeNetworkID: 0, NumberOfCrafts: 1},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerGrindstoneInput}, Slot: 16}}, 1, nil)
			case "enchant":
				cmd("/give @s diamond_sword")
				cmd("/give @s lapis_lazuli 3")
				time.Sleep(500 * time.Millisecond)
				openBlock("enchanting_table")
				place(0, protocol.ContainerEnchantingInput, 14, 1)
				time.Sleep(200 * time.Millisecond)
				place(1, protocol.ContainerEnchantingMaterial, 15, 3)
				var opt uint32
				select {
				case opt = <-enchOpt:
				case <-time.After(3 * time.Second):
					fmt.Printf("[%s] 候補が来ない\n", name)
					return
				}
				takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: opt, NumberOfCrafts: 1},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerEnchantingInput}, Slot: 14}}, 2, nil)
			case "brew":
				cmd("/give @s nether_wart")
				cmd("/give @s potion 1 0")
				cmd("/give @s blaze_powder")
				time.Sleep(500 * time.Millisecond)
				openBlock("brewing_stand")
				place(0, protocol.ContainerBrewingStandInput, 0, 1)
				time.Sleep(150 * time.Millisecond)
				place(1, protocol.ContainerBrewingStandResult, 1, 1)
				time.Sleep(150 * time.Millisecond)
				place(2, protocol.ContainerBrewingStandFuel, 4, 1)
			case "smith":
				// 鍛冶台: ダイヤの剣（鋭さ 3）→ ネザライトの剣（レシピ 4439）
				cmd("/give @s diamond_sword")
				time.Sleep(300 * time.Millisecond)
				cmd("/enchant @s sharpness 3")
				cmd("/give @s netherite_ingot")
				cmd("/give @s netherite_upgrade_smithing_template")
				time.Sleep(500 * time.Millisecond)
				openBlock("smithing_table")
				place(0, protocol.ContainerSmithingTableInput, 51, 1)
				time.Sleep(150 * time.Millisecond)
				place(1, protocol.ContainerSmithingTableMaterial, 52, 1)
				time.Sleep(150 * time.Millisecond)
				place(2, protocol.ContainerSmithingTableTemplate, 53, 1)
				time.Sleep(300 * time.Millisecond)
				takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 4439, NumberOfCrafts: 1},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerSmithingTableInput}, Slot: 51}}, 3, nil)
				time.Sleep(300 * time.Millisecond)
				cmd("/testfor @s[hasitem={item=netherite_sword}]")
			case "carto":
				// 地図製作台: 紙 → 白紙の地図（レシピ 4044）。描いた地図 + 白紙の地図 → 2 枚（multi 2864）
				cmd("/give @s paper 2")
				cmd("/give @s filled_map")
				time.Sleep(500 * time.Millisecond)
				openBlock("cartography_table")
				place(0, protocol.ContainerCartographyInput, 12, 1)
				time.Sleep(300 * time.Millisecond)
				takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 4044, NumberOfCrafts: 1},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyInput}, Slot: 12}}, 3, nil)
				time.Sleep(400 * time.Millisecond)
				place(1, protocol.ContainerCartographyInput, 12, 1)
				time.Sleep(200 * time.Millisecond)
				place(3, protocol.ContainerCartographyAdditional, 13, 1)
				time.Sleep(300 * time.Millisecond)
				a := &protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 2864, NumberOfCrafts: 1}
				acts := []protocol.StackRequestAction{a}
				for _, c := range []protocol.StackRequestSlotInfo{
					{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyInput}, Slot: 12},
					{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCartographyAdditional}, Slot: 13},
				} {
					c.StackNetworkID = slotInfo(c.Container.ContainerID, c.Slot).StackNetworkID
					d := &protocol.ConsumeStackRequestAction{}
					d.Count, d.Source = 1, c
					acts = append(acts, d)
				}
				t := &protocol.TakeStackRequestAction{}
				t.Count = 2
				stationReq -= 2
				t.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: stationReq}
				t.Destination = slotInfo(protocol.ContainerHotBar, 4)
				acts = append(acts, t)
				_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: stationReq, Actions: acts}}})
				fmt.Printf("[%s] 地図を写す\n", name)
				time.Sleep(500 * time.Millisecond)
				cmd("/testfor @s[hasitem={item=filled_map,quantity=2}]")
				cmd("/testfor @s[hasitem={item=empty_map,quantity=0}]")
				cmd("/testfor @s[hasitem={item=paper,quantity=1}]")
			case "beacon":
				// ビーコン: 1 段のピラミッド（鉄ブロック 3×3）。攻撃力（3 段が要る）は断られ、移動速度は通って 4 秒以内に効果が来る
				x := posX()
				cmd(fmt.Sprintf("/fill %d 49 15015 %d 49 15017 iron_block", x-1, x+1))
				cmd(fmt.Sprintf("/fill %d 51 15016 %d 120 15016 air", x, x))
				cmd("/give @s iron_ingot 2")
				time.Sleep(500 * time.Millisecond)
				openBlock("beacon")
				pay := func(primary int32) {
					place(0, protocol.ContainerBeaconPayment, 27, 1)
					time.Sleep(300 * time.Millisecond)
					c := slotInfo(protocol.ContainerBeaconPayment, 27)
					d := &protocol.ConsumeStackRequestAction{}
					d.Count, d.Source = 1, c
					stationReq -= 2
					_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: stationReq, Actions: []protocol.StackRequestAction{
						&protocol.BeaconPaymentStackRequestAction{PrimaryEffect: primary, SecondaryEffect: 0}, d,
					}}}})
					fmt.Printf("[%s] ビーコンに払う 主=%d\n", name, primary)
					time.Sleep(500 * time.Millisecond)
				}
				pay(5)
				pay(1)
				time.Sleep(4500 * time.Millisecond)
			case "cut":
				// 石切台: ブラックストーン → ハーフ 2 個（レシピ 4464）
				cmd("/give @s blackstone 2")
				time.Sleep(500 * time.Millisecond)
				openBlock("stonecutter_block")
				place(0, protocol.ContainerStonecutterInput, 3, 2)
				time.Sleep(300 * time.Millisecond)
				takeOut(&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: 4464, NumberOfCrafts: 1},
					[]protocol.StackRequestSlotInfo{{Container: protocol.FullContainerName{ContainerID: protocol.ContainerStonecutterInput}, Slot: 3}}, 3, nil)
			case "trident":
				// トライデント: 構えて 0.75 秒で放す（前 6 ブロックのブタへ）。忠誠つきなら戻ってくる
				cmd("/give @s trident")
				time.Sleep(300 * time.Millisecond)
				if len(os.Args) > 6 {
					cmd("/enchant @s " + os.Args[6])
				}
				cmd("/summon pig -1.5 48 15022.5")
				time.Sleep(500 * time.Millisecond)
				hold(0)
				p := mgl32.Vec3{-1.5, 52.62, 15016.5}
				look := func(n int) {
					for i := 0; i < n; i++ {
						tick++
						_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: 35, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						time.Sleep(50 * time.Millisecond)
					}
				}
				look(3)
				useAir(0, itemID("minecraft:trident"))
				look(15)
				cmd("/tp @e[type=pig] -1.5 48 15022.5")
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0}})
				fmt.Printf("[%s] 投げた\n", name)
				look(80)
			case "xbow":
				cmd("/give @s crossbow")
				cmd("/give @s arrow 3")
				cmd("/summon pig -1.5 48 15022.5")
				time.Sleep(500 * time.Millisecond)
				hold(0)
				p := mgl32.Vec3{-1.5, 52.62, 15016.5}
				look := func(n int) {
					for i := 0; i < n; i++ {
						tick++
						_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Pitch: 35, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						time.Sleep(50 * time.Millisecond)
					}
				}
				look(3)
				fmt.Printf("[%s] クロスボウを引く\n", name)
				useAir(0, itemID("minecraft:crossbow"))
				look(28)
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: 0}})
				fmt.Printf("[%s] 込めた\n", name)
				look(5)
				cmd("/tp @e[type=pig] -1.5 48 15022.5")
				useAir(0, itemID("minecraft:crossbow"))
				fmt.Printf("[%s] 撃った\n", name)
			}
		}()
	}
	if mode == "hazard" {
		// クリエイティブで (KARO_PX, 48〜49, 15016) にブロック（os.Args[5] = ネットワークのハッシュ）を 2 段置き、サバイバルでその中に立つ
		// 例: 溶岩 2765474998・水 1211861802
		h, _ := strconv.ParseUint(os.Args[5], 10, 32)
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamemode creative")
			time.Sleep(300 * time.Millisecond)
			for _, y := range []int32{47, 48} {
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
					ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{posX(), y, 15016}, BlockFace: 1,
					HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: 1}, BlockRuntimeID: int32(uint32(h)), Count: 1}},
				}})
				time.Sleep(200 * time.Millisecond)
			}
			cmd("/gamemode survival")
			time.Sleep(300 * time.Millisecond)
			p := mgl32.Vec3{float32(posX()) + 0.5, 48 + 1.62, 15016.5}
			if os.Getenv("KARO_EYE") != "" {
				p[1] = 48.2 // 目が 2 段目の中
			}
			for i := 0; i < 400; i++ {
				move(p)
				time.Sleep(50 * time.Millisecond)
			}
		}()
	}
	if mode == "pvp" {
		// 相手（os.Args[5]）をダイヤの剣で殴る。2 回目は落ちながら（クリティカル）
		target := os.Args[5]
		go func() {
			time.Sleep(1500 * time.Millisecond)
			cmd("/gamemode creative")
			time.Sleep(300 * time.Millisecond)
			give("minecraft:diamond_sword", 0, 1)
			time.Sleep(300 * time.Millisecond)
			cmd("/gamemode survival")
			hold(0)
			time.Sleep(300 * time.Millisecond)
			var rid uint64
			for i := 0; i < 50 && rid == 0; i++ {
				cmu.Lock()
				rid = players[target]
				cmu.Unlock()
				time.Sleep(100 * time.Millisecond)
			}
			fmt.Printf("[%s] 相手 %s rid=%d\n", name, target, rid)
			p := gd.PlayerPosition
			for n := 0; n < 4; n++ {
				if n == 1 {
					// 少し上から落ちながら
					move(mgl32.Vec3{p[0], p[1] + 1.2, p[2]})
					time.Sleep(60 * time.Millisecond)
					move(mgl32.Vec3{p[0], p[1] + 0.8, p[2]})
					time.Sleep(60 * time.Millisecond)
				}
				_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
					TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, HotBarSlot: 0,
					HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID("minecraft:diamond_sword")}, Count: 1}},
				}})
				fmt.Printf("[%s] 殴った %d\n", name, n)
				if n == 1 {
					move(p)
				}
				time.Sleep(700 * time.Millisecond)
			}
		}()
	}
	// コマンドの試験: KARO_CMDS を「|」で区切って 1 つずつ送る（KARO_CMD_GAP ミリ秒おき、既定 300）
	if mode == "cmd" || mode == "mob" {
		go func() {
			time.Sleep(1500 * time.Millisecond)
			gap := 300
			if v := os.Getenv("KARO_CMD_GAP"); v != "" {
				gap, _ = strconv.Atoi(v)
			}
			usePos := gd.PlayerPosition
			useTick := uint64(9000)
			airSlot := -1
			for i, line := range strings.Split(karoCmds(), "|") {
				// 「#mark」: ここから数え直す（受け取ったパケットの数と量。送らない）
				if line == "#mark" {
					countMark.Store(true)
					fmt.Printf("[%s] ここから数える\n", name)
					continue
				}
				// 「!at <x> <y> <z>」: 立っている所（目の高さ）を決める。「!use <ホットバーの場所> <x> <y> <z> [面]」: その場所の物
				// （サーバーが送ってきたまま）を持って、ブロックを右クリックする（BDS に通る形: useblk.go と同じ欄）
				// 「!sign <x> <y> <z> <front|back> <文字>」: 開いた看板に文字を書いて閉じる（本物のクライアントと同じ BlockActorData）
				if strings.HasPrefix(line, "!sign ") {
					f := strings.SplitN(line, " ", 6)
					if len(f) == 6 {
						x, _ := strconv.Atoi(f[1])
						y, _ := strconv.Atoi(f[2])
						z, _ := strconv.Atoi(f[3])
						side := func(text string) map[string]any {
							return map[string]any{"Text": text, "TextOwner": "", "SignTextColor": int32(-16777216), "IgnoreLighting": byte(0), "HideGlowOutline": byte(0), "PersistFormatting": byte(1), "FilteredText": ""}
						}
						front, back := "", ""
						if f[4] == "back" {
							back = f[5]
						} else {
							front = f[5]
						}
						_ = conn.WritePacket(&packet.BlockActorData{Position: protocol.BlockPos{int32(x), int32(y), int32(z)}, NBTData: map[string]any{
							"id": "Sign", "x": int32(x), "y": int32(y), "z": int32(z), "IsWaxed": byte(0), "FrontText": side(front), "BackText": side(back),
						}})
						fmt.Printf("[%s] > %s\n", name, line)
					}
					time.Sleep(time.Duration(gap) * time.Millisecond)
					continue
				}
				// 「!inv」: ホットバーの中身（サーバーが送ってきたまま）を出す
				if strings.HasPrefix(line, "!track ") {
					// 位置の台帳（ロードストーンコンパス）を問い合わせる: !track <番号>
					var n int
					fmt.Sscanf(strings.TrimPrefix(line, "!track "), "%d", &n)
					_ = conn.WritePacket(&packet.PositionTrackingDBClientRequest{RequestAction: 0, TrackingID: int32(n)})
					fmt.Printf("[%s] > %s\n", name, line)
					continue
				}
				if strings.HasPrefix(line, "!look ") { // !look <yaw> <pitch>: これからの入力の向き（サーバーが視線で当たりを調べる物 = ブラシなど）
					f := strings.Fields(line)
					if len(f) >= 3 {
						y, _ := strconv.ParseFloat(f[1], 32)
						pi, _ := strconv.ParseFloat(f[2], 32)
						lookYaw, lookPitch = float32(y), float32(pi)
					}
					continue
				}
				if strings.HasPrefix(line, "!hold ") { // !hold <回数>: 入力を 50ms おきに送り続ける（使い続ける・時間を進める）
					f := strings.Fields(line)
					n := 20
					if len(f) >= 2 {
						n, _ = strconv.Atoi(f[1])
					}
					for k := 0; k < n; k++ {
						time.Sleep(50 * time.Millisecond)
						useTick++
						_ = conn.WritePacket(&packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
					}
					fmt.Printf("[%s] > %s\n", name, line)
					continue
				}
				if strings.HasPrefix(line, "!hit ") || strings.HasPrefix(line, "!touch ") {
					// !hit <ホットバー> <種類の一部>: いちばん新しく出たそのエンティティを殴る。!touch は触る（乗る・使う）
					f := strings.Fields(line)
					if len(f) >= 3 {
						n, _ := strconv.Atoi(f[1])
						entMu.Lock()
						var rid uint64
						for r, ty := range entSeen {
							if strings.Contains(ty, f[2]) && r > rid {
								rid = r
							}
						}
						entMu.Unlock()
						if rid == 0 {
							fmt.Printf("[%s] > %s（相手がいない）\n", name, line)
							continue
						}
						// 持ち替えは、その場所の物を添えて送る（空のまま送ると BDS は持ち替えを受け付けず、直後の 1 回めのクリックが捨てられる）
						smu.Lock()
						eq := slotItems[byte(n)]
						smu.Unlock()
						_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: eq, InventorySlot: byte(n), HotBarSlot: byte(n), WindowID: 0})
						time.Sleep(200 * time.Millisecond)
						smu.Lock()
						held := slotItems[byte(n)]
						smu.Unlock()
						act := int32(protocol.UseItemOnEntityActionAttack)
						if strings.HasPrefix(line, "!touch ") {
							act = protocol.UseItemOnEntityActionInteract
						} else {
							_ = conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: gd.EntityRuntimeID})
						}
						_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
							TargetEntityRuntimeID: rid, ActionType: act, HotBarSlot: int32(n), HeldItem: held, Position: usePos, ClickedPosition: mgl32.Vec3{},
						}})
						// BDS は次の入力の tick で処理する
						for k := 0; k < 4; k++ {
							time.Sleep(50 * time.Millisecond)
							useTick++
							_ = conn.WritePacket(&packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						}
						fmt.Printf("[%s] > %s（相手 rid=%d）\n", name, line, rid)
					}
					continue
				}
				if line == "!close" { // 開いている入れ物を閉じる（続けてクリックするときに前の画面が残らないように）
					if w := atomic.SwapInt32(&openWin, -1); w >= 0 {
						_ = conn.WritePacket(&packet.ContainerClose{WindowID: byte(w), ContainerType: byte(atomic.LoadInt32(&openType))})
					}
					continue
				}
				if line == "!inv" {
					smu.Lock()
					for k := byte(0); k < 36; k++ {
						it := slotItems[k]
						if it.Stack.NetworkID != 0 {
							fmt.Printf("[%s] ホットバー %d: id=%d meta=%d 数=%d nbt=%v\n", name, k, it.Stack.NetworkID, it.Stack.MetadataValue, it.Stack.Count, it.Stack.NBTData)
						}
					}
					smu.Unlock()
					continue
				}
				if strings.HasPrefix(line, "!stay ") {
					// !stay x y z <秒>: その場所へ /tp して、決めた秒数のあいだ毎 tick その位置を送り続ける（サーバーにそこへ地形を作らせる。12/12 地形の比べ）
					f := strings.Fields(line)
					if len(f) >= 5 {
						x, _ := strconv.ParseFloat(f[1], 32)
						y, _ := strconv.ParseFloat(f[2], 32)
						z, _ := strconv.ParseFloat(f[3], 32)
						secs, _ := strconv.Atoi(f[4])
						_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("/tp @s %.2f %.2f %.2f", x, y, z), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
						time.Sleep(500 * time.Millisecond)
						pos := mgl32.Vec3{float32(x), float32(y) + 1.62, float32(z)}
						for i := 0; i < secs*20; i++ {
							_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: uint64(1000 + i)})
							time.Sleep(50 * time.Millisecond)
						}
						fmt.Println("[stay] 終わり", f[1], f[2], f[3])
					}
					continue
				}
				if strings.HasPrefix(line, "!at ") {
					f := strings.Fields(line)
					if len(f) >= 4 {
						x, _ := strconv.ParseFloat(f[1], 32)
						y, _ := strconv.ParseFloat(f[2], 32)
						z, _ := strconv.ParseFloat(f[3], 32)
						usePos = mgl32.Vec3{float32(x), float32(y), float32(z)}
					}
					continue
				}
				if strings.HasPrefix(line, "!air ") || strings.HasPrefix(line, "!release ") {
					// !air <ホットバー> [あとに送る入力の回数]: 何もない所へ使う（食べる・投げる・弓を引く）。同じ場所を続けて使うときは持ち替えを送らない。
					// !release <ホットバー>: 使うのをやめる（弓を放つ）。
					f := strings.Fields(line)
					if len(f) >= 2 {
						n, _ := strconv.Atoi(f[1])
						hold := 4
						if len(f) >= 3 {
							hold, _ = strconv.Atoi(f[2])
						}
						if strings.HasPrefix(line, "!air ") && airSlot != n {
							smu.Lock()
							eq := slotItems[byte(n)]
							smu.Unlock()
							_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: eq, InventorySlot: byte(n), HotBarSlot: byte(n), WindowID: 0})
							time.Sleep(200 * time.Millisecond)
						}
						airSlot = n
						smu.Lock()
						held := slotItems[byte(n)]
						smu.Unlock()
						useTick++
						in := &packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
						if strings.HasPrefix(line, "!air ") {
							in.InputData.Set(packet.InputFlagStartUsingItem)
							_ = conn.WritePacket(in)
							d := protocol.UseItemTransactionData{
								TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
								ActionType: protocol.UseItemActionClickAir, BlockFace: -1, HotBarSlot: int32(n), HeldItem: held, Position: usePos,
							}
							_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &d})
						} else {
							_ = conn.WritePacket(in)
							d := protocol.ReleaseItemTransactionData{ActionType: protocol.ReleaseItemActionRelease, HotBarSlot: int32(n), HeldItem: held, HeadPosition: usePos}
							_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &d})
							airSlot = -1
						}
						for k := 0; k < hold; k++ {
							time.Sleep(50 * time.Millisecond)
							useTick++
							_ = conn.WritePacket(&packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						}
						fmt.Printf("[%s] > %s（持つ物 id=%d meta=%d 数=%d）\n", name, line, held.Stack.NetworkID, held.Stack.MetadataValue, held.Stack.Count)
					}
					time.Sleep(time.Duration(gap) * time.Millisecond)
					continue
				}
				if strings.HasPrefix(line, "!use ") || strings.HasPrefix(line, "!use2 ") {
					f := strings.Fields(line)
					if len(f) >= 5 {
						n, _ := strconv.Atoi(f[1])
						x, _ := strconv.Atoi(f[2])
						y, _ := strconv.Atoi(f[3])
						z, _ := strconv.Atoi(f[4])
						face := 1
						if len(f) >= 6 {
							face, _ = strconv.Atoi(f[5])
						}
						// 面の中の当てる位置（7〜9 番めの引数。省くと面の真ん中）: !use 3 x y z 3 0.1 0.5 1
						click := [6]mgl32.Vec3{{0.5, 0, 0.5}, {0.5, 1, 0.5}, {0.5, 0.5, 0}, {0.5, 0.5, 1}, {0, 0.5, 0.5}, {1, 0.5, 0.5}}[face%6]
						if len(f) >= 9 {
							cx, _ := strconv.ParseFloat(f[6], 32)
							cy, _ := strconv.ParseFloat(f[7], 32)
							cz, _ := strconv.ParseFloat(f[8], 32)
							click = mgl32.Vec3{float32(cx), float32(cy), float32(cz)}
						}
						useTick++
						_ = conn.WritePacket(&packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						// 持ち替えは、その場所の物を添えて送る（空のまま送ると BDS は持ち替えを受け付けず、直後の 1 回めのクリックが捨てられる）
						smu.Lock()
						eq := slotItems[byte(n)]
						smu.Unlock()
						_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: eq, InventorySlot: byte(n), HotBarSlot: byte(n), WindowID: 0})
						time.Sleep(200 * time.Millisecond)
						smu.Lock()
						held := slotItems[byte(n)]
						smu.Unlock()
						bp := protocol.BlockPos{int32(x), int32(y), int32(z)}
						smu.Lock()
						rid := blockRIDs[bp]
						smu.Unlock()
						d := protocol.UseItemTransactionData{
							TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
							ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: int32(face), BlockRuntimeID: rid,
							HotBarSlot: int32(n), HeldItem: held, Position: usePos, ClickedPosition: click,
						}
						if strings.HasPrefix(line, "!use2 ") {
							// 古い形: InventoryTransaction で送る
							_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &d})
						} else {
							// 本物のクライアントと同じ: PlayerAuthInput の中に入れる（PerformItemInteraction）
							useTick++
							pk := &packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
							pk.InputData.Set(packet.InputFlagPerformItemInteraction)
							pk.ItemInteractionData = protocol.Option(d)
							_ = conn.WritePacket(pk)
						}
						for k := 0; k < 4; k++ {
							time.Sleep(50 * time.Millisecond)
							useTick++
							_ = conn.WritePacket(&packet.PlayerAuthInput{Position: usePos, Pitch: lookPitch, Yaw: lookYaw, HeadYaw: lookYaw, Tick: useTick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
						}
						fmt.Printf("[%s] > %s（持つ物 id=%d meta=%d 数=%d）\n", name, line, held.Stack.NetworkID, held.Stack.MetadataValue, held.Stack.Count)
					}
					time.Sleep(time.Duration(gap) * time.Millisecond)
					continue
				}
				fmt.Printf("[%s] > %s\n", name, line)
				_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: strconv.Itoa(i)}, Version: "latest"})
				time.Sleep(time.Duration(gap) * time.Millisecond)
			}
		}()
	}
	// モブの試験（mob）: KARO_CMDS を送りつつ、近く（5 ブロック）の KARO_HIT（種類の一部）のモブを 0.5 秒ごとに殴る。
	// KARO_TOUCH=1 なら殴らずに触る（ハサミで毛を刈る）。KARO_HIT_ITEM の物を持っている扱い。
	type mobInfo struct {
		ty  string
		pos mgl32.Vec3
		n   int
	}
	mobs := map[uint64]*mobInfo{}
	var mmu sync.Mutex
	if mode == "mob" {
		go func() {
			time.Sleep(2000 * time.Millisecond)
			// 出現地点は空中なので、真下の地面に立つ（浮いたままはチート対策で「飛ぶ」になる）。/tp で降りる
			// 読み込み画面を閉じた知らせ（BDS はこれが来るまで殴れない。wt-combat の cmbcap.go と同じ）
			_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
			_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
			p := gd.PlayerPosition
			if v := os.Getenv("KARO_AT"); v != "" { // 目の位置を決めて立つ（地面を探さない）
				fmt.Sscanf(v, "%f,%f,%f", &p[0], &p[1], &p[2])
			} else {
				p = groundEye(gd.PlayerPosition)
			}
			if p != gd.PlayerPosition {
				cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", p[0], p[1]-1.62, p[2]))
				time.Sleep(300 * time.Millisecond)
				fmt.Printf("[%s] 地面へ %v\n", name, p)
			}
			for time.Now().Before(deadline) {
				move(p)
				if hit := os.Getenv("KARO_HIT"); hit != "" {
					mmu.Lock()
					for rid, m := range mobs {
						d := m.pos.Sub(mgl32.Vec3{p[0], p[1] - 1.62, p[2]}).Len()
						if strings.Contains(m.ty, hit) && d < 5 {
							act := int32(protocol.UseItemOnEntityActionAttack)
							if os.Getenv("KARO_TOUCH") != "" {
								act = protocol.UseItemOnEntityActionInteract
							}
							var held protocol.ItemInstance
							if it := os.Getenv("KARO_HIT_ITEM"); it != "" {
								held = protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: itemID(it)}, Count: 1}}
							}
							slot := int32(0)
							if v := os.Getenv("KARO_HIT_SLOT"); v != "" { // 持ち物のその場所の物を（サーバーが送ってきたまま）持って殴る
								n, _ := strconv.Atoi(v)
								slot = int32(n)
								smu.Lock()
								held = slotItems[byte(n)]
								smu.Unlock()
								_ = conn.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: gd.EntityRuntimeID})
							}
							_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
								TargetEntityRuntimeID: rid, ActionType: act, HotBarSlot: slot, HeldItem: held, Position: p, ClickedPosition: mgl32.Vec3{},
							}})
							fmt.Printf("[%s] モブを殴る/触る %s rid=%d 距離 %.1f\n", name, m.ty, rid, d)
							if os.Getenv("KARO_HIT_SLOT") != "" {
								fmt.Printf("[%s] 持って殴る物 %+v\n", name, held)
							}
						}
					}
					mmu.Unlock()
				}
				time.Sleep(500 * time.Millisecond)
			}
		}()
	}
	_ = conn.SetReadDeadline(deadline)
	for time.Now().Before(deadline) {
		pk, err := conn.ReadPacket()
		if err != nil {
			if time.Now().Before(deadline) {
				fmt.Println("NG 受け取りが止まった:", err)
			}
			break
		}
		if countMark.Swap(false) {
			counts = map[string]int{}
			pkBytes = map[string]int{}
		}
		if mobcapOn {
			mobcapBytes(pk)
		}
		chunkLog(conn, pk)
		// MoveActorDelta（12/7 から karo も BDS と同じく使う）は、それまでの位置に重ねて MoveActorAbsolute に直して渡す（試験は Absolute で見ている）
		if d, ok := pk.(*packet.MoveActorDelta); ok {
			counts["*packet.MoveActorDelta"]++
			if mobcapOn {
				for _, h := range hooks {
					h(pk)
				}
			}
			pk = deltaToAbs(d)
		}
		trackAbs(pk)
		counts[fmt.Sprintf("%T", pk)]++
		if os.Getenv("KARO_PKBYTES") != "" {
			var b bytes.Buffer
			pk.Marshal(protocol.NewWriter(&b, 0))
			pkBytes[fmt.Sprintf("%T", pk)] += b.Len()
			// 変わったブロックの数（UpdateSubChunkBlocks の 1 層目・UpdateBlock の 0 層）と、落ちた物の数（アイテムの個数の合計）
			switch p := pk.(type) {
			case *packet.UpdateSubChunkBlocks:
				counts["#blocks"] += len(p.Blocks)
				counts["#blocks2"] += len(p.Extra)
				if os.Getenv("KARO_BLKLOG") != "" {
					for _, e := range p.Blocks {
						fmt.Printf("blk %d %d %d %d\n", e.BlockPos.X(), e.BlockPos.Y(), e.BlockPos.Z(), e.BlockRuntimeID)
					}
				}
			case *packet.UpdateBlock:
				if p.Layer == 0 {
					counts["#blocks"]++
					if os.Getenv("KARO_BLKLOG") != "" {
						fmt.Printf("blk %d %d %d %d\n", p.Position.X(), p.Position.Y(), p.Position.Z(), p.NewBlockRuntimeID)
					}
				}
			case *packet.AddItemActor:
				counts["#items"] += int(p.Item.Stack.Count)
				if os.Getenv("KARO_BLKLOG") != "" {
					fmt.Printf("item %d %d %.1f %.1f %.1f %d\n", p.Item.Stack.NetworkID, p.Item.Stack.Count, p.Position.X(), p.Position.Y(), p.Position.Z(), p.EntityRuntimeID)
				}
			}
		}
		for _, h := range hooks {
			h(pk)
		}
		blkSeen(pk, itemNames)
		dimSeen(conn, gd.EntityRuntimeID, name, pk)
		if mode == "rs" && rsSeen(pk, t) {
			continue
		}
		if mode == "tnt" && tntSeen(pk) {
			continue
		}
		switch p := pk.(type) {
		case *packet.InventoryContent:
			// 持ち物まるごとの知らせでも、手元の覚えを直す（enchant コマンドのあと BDS はこちらで知らせる。覚えが古いと殴りが捨てられる）
			if p.WindowID == 0 {
				smu.Lock()
				for i, it := range p.Content {
					stackIDs[byte(i)] = it.StackNetworkID
					slotItems[byte(i)] = it
				}
				smu.Unlock()
				if len(p.Content) > 0 && p.Content[0].Stack.NetworkID != 0 {
					fmt.Printf("[%s] ホットバー 0: id=%d meta=%d 数=%d nbt=%v\n", name, p.Content[0].Stack.NetworkID, p.Content[0].Stack.MetadataValue, p.Content[0].Stack.Count, p.Content[0].Stack.NBTData)
				}
			}
			if os.Getenv("KARO_HIT_SLOT") != "" && len(p.Content) > 0 && p.Content[0].Stack.NetworkID != 0 {
				fmt.Printf("[%s] 中身 窓=%d 0番 %+v\n", name, p.WindowID, p.Content[0])
			}
			if p.WindowID != 0 && p.WindowID < 100 {
				n := 0
				for _, it := range p.Content {
					if it.Stack.NetworkID != 0 {
						n++
					}
				}
				fmt.Printf("[%s] 入れ物の中身 窓=%d 場所=%d 物あり=%d\n", name, p.WindowID, len(p.Content), n)
			}
			if p.WindowID == 0 {
				smu.Lock()
				for i, it := range p.Content {
					stackIDs[byte(i)] = it.StackNetworkID
					slotItems[byte(i)] = it
				}
				smu.Unlock()
			}
		case *packet.ContainerSetData:
			if p.Value%20 == 0 || p.Key != 0 && p.Value%100 == 0 {
				fmt.Printf("[%s] かまど 窓=%d %d=%d\n", name, p.WindowID, p.Key, p.Value)
			}
		case *packet.LevelSoundEvent:
			if os.Getenv("KARO_SND_DATA") != "" { // 音の data（ブロックの番号など）と、だれの音かも出す
				fmt.Printf("[%s] 音 %s %v data=%d ent=%q%s\n", name, p.SoundType, p.Position, p.ExtraData, p.EntityType, tsNow())
			} else {
				fmt.Printf("[%s] 音 %s %v%s\n", name, p.SoundType, p.Position, tsNow())
			}
		case *packet.BlockActorData:
			if mode == "cb" || os.Getenv("KARO_NBT_TYPES") != "" { // 型つき
				fmt.Printf("[%s] ブロックエンティティ %v %s\n", name, p.Position, nbtTypes(p.NBTData))
			} else {
				fmt.Printf("[%s] ブロックエンティティ %v %v\n", name, p.Position, p.NBTData)
			}
		case *packet.BlockEvent:
			fmt.Printf("[%s] ブロックの動き %v type=%d data=%d\n", name, p.Position, p.EventType, p.EventData)
		case *packet.OpenSign:
			fmt.Printf("[%s] 看板を開く %v front=%v\n", name, p.Position, p.FrontSide)
		case *packet.ContainerClose:
			fmt.Printf("[%s] 入れ物を閉じた（サーバー）窓=%d server=%v\n", name, p.WindowID, p.ServerSide)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				fmt.Printf("[%s] 返事 ok=%v %s %v（成功 %d）\n", name, m.Success, m.Message, m.Parameters, p.SuccessCount)
			}
		case *packet.AvailableCommands:
			names := []string{}
			for _, c := range p.Commands {
				names = append(names, c.Name)
			}
			fmt.Printf("[%s] コマンド一覧 %d 個: %s\n", name, len(names), strings.Join(names, " "))
		case *packet.SetTitle:
			fmt.Printf("[%s] タイトル type=%d %q\n", name, p.ActionType, p.Text)
		case *packet.GameRulesChanged:
			if len(p.GameRules) <= 3 {
				fmt.Printf("[%s] ゲームルール %+v\n", name, p.GameRules)
			} else {
				fmt.Printf("[%s] ゲームルール %d 個\n", name, len(p.GameRules))
			}
		case *packet.SetDifficulty:
			fmt.Printf("[%s] 難しさ %d\n", name, p.Difficulty)
		case *packet.SetScore:
			fmt.Printf("[%s] スコア %+v\n", name, p)
		case *packet.SetDisplayObjective:
			fmt.Printf("[%s] 表示 %s %s %q\n", name, p.DisplaySlot, p.ObjectiveName, p.DisplayName)
		case *packet.MoveActorDelta:
			if os.Getenv("KARO_ENT_FINE") != "" {
				entMu.Lock()
				ty := entSeen[p.EntityRuntimeID]
				entMu.Unlock()
				px, okx := p.PositionX.Value()
				py, oky := p.PositionY.Value()
				pz, okz := p.PositionZ.Value()
				fmt.Printf("[%s] 細かく動いた(差分) %s 位置=[%.4f(%v) %.4f(%v) %.4f(%v)]%s\n", name, ty, px, okx, py, oky, pz, okz, tsNow())
			}
		case *packet.MoveActorAbsolute:
			if os.Getenv("KARO_ENT_FINE") != "" {
				entMu.Lock()
				ty := entSeen[p.EntityRuntimeID]
				entMu.Unlock()
				fmt.Printf("[%s] 細かく動いた %s 位置=[%.4f %.4f %.4f]%s\n", name, ty, p.Position[0], p.Position[1], p.Position[2], tsNow())
			}
			mmu.Lock()
			if m, ok := mobs[p.EntityRuntimeID]; ok {
				m.pos = p.Position
				m.n++
				if m.n%20 == 1 {
					fmt.Printf("[%s] モブが動いた %s rid=%d %.1f %.1f %.1f\n", name, m.ty, p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2])
				}
			} else if mode != "mob" {
				fmt.Printf("[%s] 動いた %T %v\n", name, p, p.Position)
			}
			mmu.Unlock()
		case *packet.SetActorData:
			if os.Getenv("KARO_FZ") != "" {
				fmt.Printf("[%s] FZ %s データ rid=%d %v\n", name, time.Now().Format("05.000"), p.EntityRuntimeID, p.EntityMetadata)
			}
			if mode == "mob" {
				fmt.Printf("[%s] 状態 rid=%d flags=%v property=%v %v\n", name, p.EntityRuntimeID, p.EntityMetadata[0], p.EntityProperties.IntegerProperties, p.EntityProperties.FloatProperties)
			}
			if os.Getenv("KARO_SHOW_DATA") != "" { // モブの状態の変化（アイテムをモブに使う突き合わせ用。tools/use-cmp/mobuse.py）
				entMu.Lock()
				ty := entSeen[p.EntityRuntimeID]
				entMu.Unlock()
				keys := make([]int, 0, len(p.EntityMetadata))
				for k := range p.EntityMetadata {
					keys = append(keys, int(k))
				}
				sort.Ints(keys)
				fmt.Printf("[%s] データ %s rid=%d :", name, ty, p.EntityRuntimeID)
				for _, k := range keys {
					fmt.Printf(" %d=%v", k, p.EntityMetadata[uint32(k)])
				}
				if len(p.EntityProperties.IntegerProperties)+len(p.EntityProperties.FloatProperties) > 0 {
					fmt.Printf(" 性質=%v %v", p.EntityProperties.IntegerProperties, p.EntityProperties.FloatProperties)
				}
				fmt.Println()
			}
		case *packet.AvailableActorIdentifiers:
			fmt.Printf("[%s] エンティティの一覧 %dB\n", name, len(p.SerialisedEntityIdentifiers))
			censusActors(p.SerialisedEntityIdentifiers)
		case *packet.SyncActorProperty:
			if counts["*packet.SyncActorProperty"] <= 2 || os.Getenv("KARO_SHOW_SYNC") != "" {
				fmt.Printf("[%s] SyncActorProperty %v\n", name, p.PropertyData["type"])
			}
		case *packet.MobEquipment:
			if mode == "mob" {
				fmt.Printf("[%s] 手に持つ rid=%d id=%d\n", name, p.EntityRuntimeID, p.NewItem.Stack.NetworkID)
			}
			if os.Getenv("KARO_SHOW_DATA") != "" {
				entMu.Lock()
				ty := entSeen[p.EntityRuntimeID]
				entMu.Unlock()
				fmt.Printf("[%s] 持ち物 %s rid=%d slot=%d id=%d 数=%d\n", name, ty, p.EntityRuntimeID, p.InventorySlot, p.NewItem.Stack.NetworkID, p.NewItem.Stack.Count)
			}
		case *packet.LevelEvent:
			fmt.Printf("[%s] 出来事(場所) %d data=%d %v%s\n", name, p.EventType, p.EventData, p.Position, tsNow())
		case *packet.MovePlayer:
			fmt.Printf("[%s] 動いた %T %v\n", name, p, p.Position)
		case *packet.UpdateBlock:
			if p.Layer == 0 {
				smu.Lock()
				blockRIDs[p.Position] = p.NewBlockRuntimeID
				smu.Unlock()
			}
			fmt.Printf("[%s] ブロック: %v -> %d%s\n", name, p.Position, p.NewBlockRuntimeID, tsNow())
		case *packet.PositionTrackingDBServerBroadcast:
			fmt.Printf("[%s] 位置の台帳: action=%d id=%d %v%s\n", name, p.BroadcastAction, p.TrackingID, p.Payload, tsNow())
		case *packet.UpdateSubChunkBlocks:
			// 同じ tick に 2 か所以上変わるとこちらで届く（setblock のあとに置いたときの処理が続くブロックなど）
			for _, e := range p.Blocks {
				smu.Lock()
				blockRIDs[e.BlockPos] = e.BlockRuntimeID
				smu.Unlock()
				fmt.Printf("[%s] ブロック: %v -> %d%s\n", name, e.BlockPos, e.BlockRuntimeID, tsNow())
			}
		case *packet.Text:
			fmt.Printf("[%s] 文字(type=%d): %q %q %v\n", name, p.TextType, p.SourceName, p.Message, p.Parameters)
		case *packet.UpdateAttributes:
			if os.Getenv("KARO_FZ") != "" {
				for _, a := range p.Attributes {
					fmt.Printf("[%s] FZ %s 属性 rid=%d %s=%v\n", name, time.Now().Format("05.000"), p.EntityRuntimeID, a.Name, a.Value)
				}
			}
			for _, a := range p.Attributes {
				switch a.Name {
				case "minecraft:health":
					// ほかのエンティティの体力は種類つきで出す（殴った相手の体力を見分ける）
					entMu.Lock()
					hty := entSeen[p.EntityRuntimeID]
					entMu.Unlock()
					if hty != "" && p.EntityRuntimeID != conn.GameData().EntityRuntimeID {
						fmt.Printf("[%s] 体力(%s) %v\n", name, hty, a.Value)
					} else {
						fmt.Printf("[%s] 体力 %v\n", name, a.Value)
					}
				case "minecraft:movement", "minecraft:player.exhaustion":
				default:
					if mode == "body" || mode == "pvp" || mode == "idle" || mode == "cmd" || mode == "cb" {
						fmt.Printf("[%s] 値 %s=%v\n", name, a.Name, a.Value)
					}
				}
			}
		case *packet.CreativeContent:
			// KARO_DUMP_CREATIVE=<ファイル>: クリエイティブの一覧を JSON で書き出す（BDS と KDS の突き合わせ。12/12）
			if f := os.Getenv("KARO_DUMP_CREATIVE"); f != "" {
				if b, err := encjson.Marshal(p); err == nil {
					_ = os.WriteFile(f, b, 0o644)
				}
			}
			cmu.Lock()
			for _, it := range p.Items {
				if _, ok := creative[it.Item.NetworkID]; !ok {
					creative[it.Item.NetworkID] = it.CreativeItemNetworkID
				}
			}
			cmu.Unlock()
		case *packet.MobEffect:
			fmt.Printf("[%s] 効果 %s op=%d id=%d 強さ=%d 時間=%d rid=%d\n", name, time.Now().Format("05.000"), p.Operation, p.EffectType, p.Amplifier, p.Duration, p.EntityRuntimeID)
		case *packet.SetActorMotion:
			fmt.Printf("[%s] ノックバック rid=%d %v\n", name, p.EntityRuntimeID, p.Velocity)
		case *packet.Animate:
			fmt.Printf("[%s] 動き action=%d rid=%d\n", name, p.ActionType, p.EntityRuntimeID)
		case *packet.ActorEvent:
			if p.EventType != 57 || counts["*packet.ActorEvent"] < 3 {
				fmt.Printf("[%s] 出来事 rid=%d event=%d data=%d\n", name, p.EntityRuntimeID, p.EventType, p.EventData)
			}
		case *packet.AddActor:
			if !strings.Contains(p.EntityType, "zombie") {
				fmt.Printf("[%s] 出た %s rid=%d\n", name, p.EntityType, p.EntityRuntimeID)
			}
			if os.Getenv("KARO_SHOW_BABY") != "" { // 子供の印（flags の 11 番目）と大きさ（38）
				f, _ := p.EntityMetadata[0].(int64)
				fmt.Printf("[%s] 出たB %s rid=%d baby=%v scale=%v\n", name, p.EntityType, p.EntityRuntimeID, f&(1<<11) != 0, p.EntityMetadata[38])
			}
			mmu.Lock()
			mobs[p.EntityRuntimeID] = &mobInfo{ty: p.EntityType, pos: p.Position}
			entMu.Lock()
			entSeen[p.EntityRuntimeID] = p.EntityType
			entUID[p.EntityUniqueID] = p.EntityRuntimeID
			entMu.Unlock()
			mmu.Unlock()
			fmt.Printf("[%s] エンティティ %s rid=%d %.1f %.1f %.1f 属性 %v\n", name, p.EntityType, p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2], p.Attributes)
			if os.Getenv("KARO_ENT_FINE") != "" { // 細かい位置と速さ（投げ物の物理を比べる）
				fmt.Printf("[%s] 細かく %s 位置=[%.4f %.4f %.4f] 速さ=[%.4f %.4f %.4f]\n", name, p.EntityType, p.Position[0], p.Position[1], p.Position[2], p.Velocity[0], p.Velocity[1], p.Velocity[2])
			}
			if os.Getenv("KARO_SHOW_META") != "" { // 全モブの見た目の値（BDS との突き合わせ用。tools/use-cmp/mobmeta.py）
				keys := make([]int, 0, len(p.EntityMetadata))
				for k := range p.EntityMetadata {
					keys = append(keys, int(k))
				}
				sort.Ints(keys)
				if os.Getenv("KARO_SHOW_YAW") != "" { // 置いた向きを確かめる
					fmt.Printf("[%s] 向き %s rid=%d uid=%d 位置 %.3f %.3f %.3f yaw=%.1f head=%.1f body=%.1f pitch=%.1f\n", name, p.EntityType, p.EntityRuntimeID, p.EntityUniqueID, p.Position[0], p.Position[1], p.Position[2], p.Yaw, p.HeadYaw, p.BodyYaw, p.Pitch)
				}
				fmt.Printf("[%s] メタ %s %.0f %.0f %.0f :", name, p.EntityType, p.Position[0], p.Position[1], p.Position[2])
				for _, k := range keys {
					fmt.Printf(" %d=%v", k, p.EntityMetadata[uint32(k)])
				}
				fmt.Printf(" 型: 3=%T 43=%T 82=%T 122=%T 36=%T", p.EntityMetadata[3], p.EntityMetadata[43], p.EntityMetadata[82], p.EntityMetadata[122], p.EntityMetadata[36])
				fmt.Printf("\n")
			}
			if strings.Contains(p.EntityType, ":") && !strings.HasPrefix(p.EntityType, "minecraft:") {
				// 独自モブ: property と見た目の値（variant 2・scale 38・mark_variant 43・幅 53・高さ 54・skin_id 104・当たりの箱 118）
				fmt.Printf("[%s] 独自モブ %s property int=%v float=%v variant=%v scale=%v mark=%v 幅=%v 高さ=%v skin=%v 箱=%v flags=%v\n", name, p.EntityType,
					p.EntityProperties.IntegerProperties, p.EntityProperties.FloatProperties, p.EntityMetadata[2], p.EntityMetadata[38], p.EntityMetadata[43],
					p.EntityMetadata[53], p.EntityMetadata[54], p.EntityMetadata[104], p.EntityMetadata[118], p.EntityMetadata[0])
			}
		case *packet.RemoveActor:
			fmt.Printf("[%s] 消えた %d\n", name, p.EntityUniqueID)
			entMu.Lock()
			if r, ok := entUID[p.EntityUniqueID]; ok {
				delete(entSeen, r)
			}
			entMu.Unlock()
		case *packet.SetActorLink:
			fmt.Printf("[%s] つながり type=%d 乗り物=%d 乗る人=%d\n", name, p.EntityLink.Type, p.EntityLink.RiddenEntityUniqueID, p.EntityLink.RiderEntityUniqueID)
		case *packet.Respawn:
			fmt.Printf("[%s] リスポーン state=%d %v\n", name, p.State, p.Position)
		case *packet.AddItemActor:
			fmt.Printf("[%s] 物が出た: id=%d 数=%d %v 速さ=%v\n", name, p.Item.Stack.NetworkID, p.Item.Stack.Count, p.Position, p.Velocity)
		case *packet.TakeItemActor:
			fmt.Printf("[%s] 拾った: 物=%d 人=%d\n", name, p.ItemEntityRuntimeID, p.TakerEntityRuntimeID)
		case *packet.InventorySlot:
			fmt.Printf("[%s] 持ち物 %d/%d: id=%d meta=%d 数=%d 番号=%d %v\n", name, p.WindowID, p.Slot, p.NewItem.Stack.NetworkID, p.NewItem.Stack.MetadataValue, p.NewItem.Stack.Count, p.NewItem.StackNetworkID, p.NewItem.Stack.NBTData)
			if p.WindowID == 0 {
				smu.Lock()
				stackIDs[byte(p.Slot)] = p.NewItem.StackNetworkID
				slotItems[byte(p.Slot)] = p.NewItem
				smu.Unlock()
			}
		case *packet.PlayerEnchantOptions:
			for _, o := range p.Options {
				fmt.Printf("[%s] エンチャントの候補 番号=%d 必要レベル=%d %q %+v\n", name, o.RecipeNetworkID, o.Cost, o.Name, o.Enchantments)
			}
			if len(p.Options) > 0 {
				enchOpt <- p.Options[len(p.Options)-1].RecipeNetworkID
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				fmt.Printf("[%s] 持ち物の返事: 要求=%d 結果=%d %+v\n", name, r.RequestID, r.Status, r.ContainerInfo)
				smu.Lock()
				for _, ci := range r.ContainerInfo {
					if ci.Container.ContainerID == protocol.ContainerHotBar || ci.Container.ContainerID == protocol.ContainerInventory || ci.Container.ContainerID == protocol.ContainerCombinedHotBarAndInventory {
						for _, sl := range ci.SlotInfo {
							stackIDs[sl.Slot] = sl.StackNetworkID
						}
					} else {
						for _, sl := range ci.SlotInfo {
							uiIDs[[2]byte{ci.Container.ContainerID, sl.Slot}] = sl.StackNetworkID
						}
					}
				}
				smu.Unlock()
			}
		case *packet.ContainerOpen:
			fmt.Printf("[%s] 入れ物を開いた: window=%d type=%d\n", name, p.WindowID, p.ContainerType)
			atomic.StoreInt32(&openWin, int32(p.WindowID))
			atomic.StoreInt32(&openType, int32(p.ContainerType))
		case *packet.SetPlayerGameType:
			fmt.Printf("[%s] ゲームモード: %d\n", name, p.GameType)
		case *packet.CraftingData:
			// KARO_DUMP_CRAFT=<ファイル>: 受け取ったレシピを JSON で書き出す（BDS と KDS のレシピの突き合わせ用。12/11）
			if f := os.Getenv("KARO_DUMP_CRAFT"); f != "" {
				if b, err := encjson.Marshal(p); err == nil {
					_ = os.WriteFile(f, b, 0o644)
				}
				fmt.Printf("[%s] レシピ 形あり %d・形なし %d を書き出した\n", name, len(p.ShapedRecipes), len(p.ShapelessRecipes))
			}
		case *packet.SetTime:
			fmt.Printf("[%s] 時刻: %d\n", name, p.Time)
		case *packet.AddPlayer:
			fmt.Printf("[%s] 見えた: %s %v\n", name, p.Username, p.Position)
			cmu.Lock()
			players[p.Username] = p.EntityRuntimeID
			cmu.Unlock()
		case *packet.PlayerList:
			for _, e := range p.Entries {
				fmt.Printf("[%s] 一覧: action=%d %s skin=%dx%d\n", name, e.ActionType, e.Username, e.Skin.SkinImageWidth, e.Skin.SkinImageHeight)
			}
		}
		// KARO_MOVE_LOG: ロードなしのサーバー移動を見るための記録（暗転・チャンクの数・次元・切断・読み込み画面）
		if os.Getenv("KARO_MOVE_LOG") != "" {
			switch p := pk.(type) {
			case *packet.CameraInstruction:
				_, fade := p.Fade.Value()
				fmt.Printf("[%s] カメラ fade=%v%s\n", name, fade, tsNow())
			case *packet.LevelChunk:
				fmt.Printf("[%s] チャンク %v 次元=%d%s\n", name, p.Position, p.Dimension, tsNow())
			case *packet.NetworkChunkPublisherUpdate:
				fmt.Printf("[%s] チャンクの中心 %v 半径=%d%s\n", name, p.Position, p.Radius, tsNow())
			case *packet.ChangeDimension:
				fmt.Printf("[%s] 次元を変える %d %v%s\n", name, p.Dimension, p.Position, tsNow())
			case *packet.StartGame:
				fmt.Printf("[%s] StartGame%s\n", name, tsNow())
			case *packet.Disconnect:
				fmt.Printf("[%s] 切断 %s%s\n", name, p.Message, tsNow())
			case *packet.Transfer:
				fmt.Printf("[%s] Transfer %s:%d%s\n", name, p.Address, p.Port, tsNow())
			case *packet.RemoveObjective:
				fmt.Printf("[%s] スコアボードを消す %s%s\n", name, p.ObjectiveName, tsNow())
			case *packet.BossEvent:
				fmt.Printf("[%s] ボスバー uid=%d type=%d%s\n", name, p.BossEntityUniqueID, p.EventType, tsNow())
			case *packet.PlayerList:
				fmt.Printf("[%s] 一覧 %d 人%s\n", name, len(p.Entries), tsNow())
			}
		}
		if lc, ok := pk.(*packet.LevelChunk); ok && counts["*packet.LevelChunk"] == 1 {
			fmt.Printf("最初のチャンク %v sub=%d %dB\n", lc.Position, lc.SubChunkCount, len(lc.RawPayload))
		}
	}
	fmt.Println("受け取ったパケット:", counts)
	if os.Getenv("KARO_PKBYTES") != "" {
		fmt.Println("受け取った量（バイト、圧縮前・頭なし）:", pkBytes)
	}
	fmt.Println("OK")
}

// KARO_PX で置く x を変える（既定 1）
func posX() int32 {
	if v := os.Getenv("KARO_PX"); v != "" {
		var n int32
		fmt.Sscan(v, &n)
		return n
	}
	return 1
}

func breakPos() protocol.BlockPos {
	var x, y, z int32 = -2, 50, 15016
	if v := os.Getenv("KARO_BREAK"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &x, &y, &z)
	}
	return protocol.BlockPos{x, y, z}
}

// 読み込み画面の始まりと終わり（ServerBoundLoadingScreen 1→2）を送る。
func sendLoadingScreenEnd(conn *minecraft.Conn) {
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
}

// KARO_TS=1 のとき、行の終わりに時刻（分:秒.ミリ秒）を付ける
func tsNow() string {
	if os.Getenv("KARO_TS") == "" {
		return ""
	}
	return " @" + time.Now().Format("04:05.000")
}
