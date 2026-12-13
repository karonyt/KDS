// gt-load: 負荷試験。1 つのプロセスで N 人の偽プレイヤーを NetherNet でつなぎ、円を歩かせ続ける。
// 使い方: gt-load <http://host:port> <人数> <秒> [中心x] [中心z]（KARO_SPREAD=半径で散らす広さ。既定 150）
// 受け取ったパケットは数えるだけで捨てる。10 秒ごとに入れた人数と受け取った量を出す。
// KARO_ACT=1: 人らしく動かす（12/7 200 人の試験）。入ったら creative・足場を作る（/fill 19×19）・石を持つ・モブを 1 体呼ぶ。
// 半径 6 の円を歩き、5 秒に 1 回 となりに石を置いて 2.5 秒後に壊す。60 秒ごとに 48 ブロック先へ移って（新しいチャンクを読む）また戻る。
// KARO_CMDS="/a;/b;…": KARO_CMD_GAP 秒（既定 20）ごとに、人ごとにずらして 1 つずつ順に打つ（/ で始まらない物はチャット）。
// Earth のスクリプトは初めて入ったときに survival へ戻すので、入って 5 秒後にもう一度 /gamemode creative を打つ。
// サーバーは creative・operator の root で動かす（KARO_ALLOW_ANON）。
package main

import (
	"context"
	"fmt"
	"github.com/google/uuid"
	"math"
	"math/rand"
	"os"
	"reflect"
	"runtime"
	"runtime/pprof"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unsafe"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var act = os.Getenv("KARO_ACT") == "1"
var cmds = splitCmds(os.Getenv("KARO_CMDS"))
var cmdGap = envInt("KARO_CMD_GAP", 20)

func splitCmds(s string) []string {
	var out []string
	for _, c := range strings.Split(s, ";") {
		if c = strings.TrimSpace(c); c != "" {
			out = append(out, c)
		}
	}
	return out
}

func envInt(k string, d int) int {
	if v, err := strconv.Atoi(os.Getenv(k)); err == nil && v > 0 {
		return v
	}
	return d
}

var mobKinds = []string{"cow", "sheep", "pig", "chicken", "zombie", "skeleton", "villager", "wolf"}

var (
	itemIDsOnce     sync.Once
	stoneID, shopID int32
)

var joined, failed, pkts, put, broke, moved atomic.Int64

// 散らす半径（ブロック）と人数
var spread = 150.0

// KARO_CENTERS=<ファイル>: 1 行に "x z"。人 i は i 番目（余りで回す）の場所のまわりを歩く
var centers = func() (out [][2]float64) {
	f := os.Getenv("KARO_CENTERS")
	if f == "" {
		return nil
	}
	b, err := os.ReadFile(f)
	if err != nil {
		panic(err)
	}
	for _, l := range strings.Split(string(b), "\n") {
		var x, z float64
		if n, _ := fmt.Sscan(l, &x, &z); n == 2 {
			out = append(out, [2]float64{x, z})
		}
	}
	return
}()
var total = 1

// 同時に入る途中の数（入る途中は表を読み解くので 1 人 100MB ほど使う。混んだ機械で入るのが遅れると、200 人が同時に入る途中になり bot が 5GB を超えた）。KARO_JOINS で変える
var joinSlots = func() chan struct{} {
	n, err := strconv.Atoi(os.Getenv("KARO_JOINS"))
	if err != nil || n <= 0 {
		n = 8
	}
	return make(chan struct{}, n)
}()

func bot(addr string, i int, dur time.Duration, cx, cz float64) {
	joinSlots <- struct{}{}
	inJoin := true
	release := func() {
		if inJoin {
			inJoin = false
			<-joinSlots
		}
	}
	defer release()
	ctx, cancel := context.WithTimeout(context.Background(), 120*time.Second)
	defer cancel()
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: fmt.Sprintf("B%03d", i)}}
	// パックは持っている扱い（本当の人はほとんど 2 回目から手元の写しを使う）。KARO_PACKS=1 で落とす
	if os.Getenv("KARO_PACKS") != "1" {
		d.DownloadResourcePack = func(uuid.UUID, string, int, int) bool { return false }
	}
	conn, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	if err != nil {
		if failed.Load() < 3 {
			fmt.Println("つなげない:", err)
		}
		failed.Add(1)
		return
	}
	// 表を外す前に、使うアイテムの番号を控える（どの bot でも同じ）
	itemIDsOnce.Do(func() {
		for _, it := range conn.GameData().Items {
			switch it.Name {
			case "minecraft:stone":
				stoneID = int32(it.RuntimeID)
			case "mc:shop_block":
				shopID = int32(it.RuntimeID)
			}
		}
	})
	// 入ったあとは要らないアイテムとブロックの表（Earth の形では 1 人 100MB ほど）を conn から外す。200 人を 1 台で動かすため
	for _, f := range []string{"Items", "CustomBlocks"} {
		if v := reflect.ValueOf(conn).Elem().FieldByName("gameData").FieldByName(f); v.IsValid() {
			reflect.NewAt(v.Type(), unsafe.Pointer(v.UnsafeAddr())).Elem().Set(reflect.Zero(v.Type()))
		}
	}
	defer conn.Close()
	if err := conn.DoSpawn(); err != nil {
		if failed.Load() < 3 {
			fmt.Println("出られない:", err)
		}
		failed.Add(1)
		return
	}
	joined.Add(1)
	release()
	runtime.GC()
	ms := &mobs{pos: map[uint64]mgl32.Vec3{}}
	rng := rand.New(rand.NewSource(int64(i) + 1))
	var rmu sync.Mutex
	go func() {
		for {
			pk, err := conn.ReadPacket()
			if err != nil {
				return
			}
			pkts.Add(1)
			if human {
				ms.see(conn, pk, rng, &rmu)
			}
		}
	}()
	if act {
		actBot(conn, i, dur, cx, cz, ms)
		return
	}
	// 人をばらけさせる: 中心のまわり半径 0〜150 に散らし、それぞれ半径 20 の円を歩く
	// 半径 spread の円の中に均等に散らす（ひまわりの並べ方）
	r0 := spread * math.Sqrt((float64(i)+0.5)/float64(total))
	a0 := float64(i) * 2.399
	ox, oz := cx+r0*math.Cos(a0), cz+r0*math.Sin(a0)
	wy := float32(80)
	if len(centers) > 0 {
		// KARO_CENTERS: 人ごとに別の場所（本物のワールドで散らす）。入ったら creative にして /tp で連れて行く
		c := centers[i%len(centers)]
		ox, oz = c[0]+float64((i/len(centers))*40), c[1]
		wy = float32(envInt("KARO_Y", 100))
		tpc := func() {
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: "/gamemode creative", CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: fmt.Sprintf("/tp @s %.1f %.0f %.1f", ox+20, wy, oz), CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		}
		tpc()
		go func() { time.Sleep(5 * time.Second); tpc() }()
	}
	ang := float64(i)
	end := time.Now().Add(dur)
	var tick uint64
	t := time.NewTicker(50 * time.Millisecond)
	defer t.Stop()
	for now := range t.C {
		if now.After(end) {
			return
		}
		ang += 4.3 / 20 / 20
		p := mgl32.Vec3{float32(ox + 20*math.Cos(ang)), wy, float32(oz + 20*math.Sin(ang))}
		tick++
		y := float32(ang*180/math.Pi) + 90
		if err := conn.WritePacket(&packet.PlayerAuthInput{Position: p, Yaw: y, HeadYaw: y, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}); err != nil {
			return
		}
	}
}

func main() {
	addr := os.Args[1]
	n, _ := strconv.Atoi(os.Args[2])
	secs, _ := strconv.Atoi(os.Args[3])
	// KARO_HEAP=<ファイル>: 40 秒後にヒープの内訳を書く（bot の重さを調べる）
	if f := os.Getenv("KARO_HEAP"); f != "" {
		go func() {
			time.Sleep(40 * time.Second)
			runtime.GC()
			if w, err := os.Create(f); err == nil {
				_ = pprof.WriteHeapProfile(w)
				w.Close()
			}
		}()
	}
	cx, cz := 0.0, 15000.0
	if len(os.Args) > 5 {
		cx, _ = strconv.ParseFloat(os.Args[4], 64)
		cz, _ = strconv.ParseFloat(os.Args[5], 64)
	}
	total = n
	if v := os.Getenv("KARO_SPREAD"); v != "" {
		spread, _ = strconv.ParseFloat(v, 64)
	}
	dur := time.Duration(secs) * time.Second
	gap := 150 * time.Millisecond
	if v, err := strconv.Atoi(os.Getenv("KARO_GAP")); err == nil {
		gap = time.Duration(v) * time.Millisecond
	}
	start := time.Now()
	for i := 0; i < n; i++ {
		go bot(addr, i, dur-time.Since(start), cx, cz)
		time.Sleep(gap)
	}
	for time.Since(start) < dur {
		time.Sleep(10 * time.Second)
		fmt.Printf("%3.0f 秒: 入った %d・失敗 %d・受け取ったパケット %d・置いた %d・壊した %d・移った %d・フォーム %d（答えた %d）・殴った %d・店を触った %d・店へ行った %d・台を触った %d\n", time.Since(start).Seconds(), joined.Load(), failed.Load(), pkts.Load(), put.Load(), broke.Load(), moved.Load(), formsSeen.Load(), formsAnswered.Load(), hits.Load(), shopOpened.Load(), shopVisits.Load(), stationTouches.Load())
	}
}

func actBot(conn *minecraft.Conn, i int, dur time.Duration, cx, cz float64, ms *mobs) {
	stone, shopItem := stoneID, shopID
	cmd := func(line string) {
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
	}
	r0 := spread * math.Sqrt((float64(i)+0.5)/float64(total))
	a0 := float64(i) * 2.399
	bx, bz := math.Floor(cx+r0*math.Cos(a0)), math.Floor(cz+r0*math.Sin(a0))
	// となりの bot の足場（店を見に行く先）
	j := (i + 1) % total
	r1, a1 := spread*math.Sqrt((float64(j)+0.5)/float64(total)), float64(j)*2.399
	nx, nz := math.Floor(cx+r1*math.Cos(a1)), math.Floor(cz+r1*math.Sin(a1))
	// 移る向き（外向き）
	dx, dz := math.Round(math.Cos(a0)), math.Round(math.Sin(a0))
	if dx == 0 && dz == 0 {
		dx = 1
	}
	const y = 79
	platform := func(ox, oz float64) {
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", int(ox)-9, y, int(oz)-9, int(ox)+9, y, int(oz)+9))
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", int(ox)-9, y+1, int(oz)-9, int(ox)+9, y+3, int(oz)+9))
	}
	cmd("/gamemode creative")
	ox, oz := bx, bz
	platform(ox, oz)
	cmd(fmt.Sprintf("/tp @s %.1f %d %.1f", ox+6.5, y+1, oz+0.5))
	cmd("/give @s stone 64")
	cmd(fmt.Sprintf("/summon %s %.1f %d %.1f", mobKinds[i%len(mobKinds)], ox+0.5, y+1, oz+0.5))
	ang := float64(i)
	end := time.Now().Add(dur)
	var tick uint64
	var placed *protocol.BlockPos
	away := false
	phase := uint64(i * 7)
	t := time.NewTicker(50 * time.Millisecond)
	defer t.Stop()
	for now := range t.C {
		if now.After(end) {
			return
		}
		tick++
		k := tick + phase
		if tick == 100 {
			cmd("/gamemode creative")
		}
		if len(cmds) > 0 && tick%uint64(cmdGap*20) == uint64(i*13)%uint64(cmdGap*20) {
			c := cmds[(int(tick)/(cmdGap*20)+i)%len(cmds)]
			if strings.HasPrefix(c, "/") {
				cmd(c)
			} else {
				_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: conn.IdentityData().DisplayName, Message: c, XUID: ""})
			}
		}
		if human {
			if done := shopStep(conn, cmd, tick, k, i, bx, bz, nx, nz, &ox, &oz, shopItem, stone); done {
				continue
			}
		}
		if !human && k%1200 == 0 {
			// 60 秒ごとに 48 ブロック先へ（新しいチャンク）・次はもとへ
			away = !away
			ox, oz = bx, bz
			if away {
				ox, oz = bx+48*dx, bz+48*dz
			}
			placed = nil
			platform(ox, oz)
			moved.Add(1)
		}
		ang += 4.3 / 20 / 6
		fx, fz := ox+0.5+6*math.Cos(ang), oz+0.5+6*math.Sin(ang)
		p := mgl32.Vec3{float32(fx), y + 1 + 1.62, float32(fz)}
		yaw := float32(ang*180/math.Pi) + 90
		pk := &packet.PlayerAuthInput{Position: p, Yaw: yaw, HeadYaw: yaw, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if human {
			// 樽の上に shop_block を置くあいだはスニーク（しないと樽が開く）
			switch {
			case tick == 150:
				pk.InputData.Set(packet.InputFlagStartSneaking)
				pk.InputData.Set(packet.InputFlagSneaking)
				pk.InputData.Set(packet.InputFlagSneakDown)
			case tick > 150 && tick < 165:
				pk.InputData.Set(packet.InputFlagSneaking)
				pk.InputData.Set(packet.InputFlagSneakDown)
			case tick == 165:
				pk.InputData.Set(packet.InputFlagStopSneaking)
			}
		}
		if k%100 == 50 && placed != nil {
			pk.InputData.Set(packet.InputFlagPerformBlockActions)
			pk.BlockActions = protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: *placed, Face: 1}})
			placed = nil
			broke.Add(1)
		}
		if err := conn.WritePacket(pk); err != nil {
			return
		}
		if human && k%1200 == 600 {
			kind := []string{"husk", "spider", "pig", "cow"}[(int(k)/1200+i)%4]
			cmd(fmt.Sprintf("/summon %s %.1f %d %.1f", kind, fx+1, y+1, fz))
		}
		if human {
			shopTouch(conn, k, p, bx, bz, ox, oz, stone)
		}
		if human && k%20 == 10 {
			if rid, ok := ms.near(p, 6); ok {
				ms.mu.Lock()
				tp := ms.pos[rid]
				ms.mu.Unlock()
				attack(conn, rid, p, tp)
			}
		}
		if k%100 == 0 && placed == nil {
			// 円の外側 2 ブロック（足場の上）に石を置く
			gx, gz := int32(math.Floor(ox+0.5+8*math.Cos(ang))), int32(math.Floor(oz+0.5+8*math.Sin(ang)))
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{gx, y, gz}, BlockFace: 1,
				ClickedPosition: mgl32.Vec3{0.5, 1, 0.5}, Position: p,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: stone}, Count: 64}},
			}})
			placed = &protocol.BlockPos{gx, y + 1, gz}
			put.Add(1)
		}
	}
}
