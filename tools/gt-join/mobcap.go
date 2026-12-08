package main

// mobcap: モブの動きのパケットを全部記録する（BDS と karo-server で同じ手順を流して比べる。12/7）。
//   KARO_RAKNET=1 gt-join <BDS> Cap 80 mobcap     … BDS
//   gt-join http://<karo> Cap 80 mobcap             … karo-server
// 記録は MOBCAP_OUT（既定 mobcap.log）へ 1 行 1 パケット:
//   <ms> <型> <rid> <名前> <中身>
// 場面（# phase の行で区切る）: 足場（40×40 の平ら・段差の列・水たまり）→ 動物（歩く・見回す）→
//   敵（追いかける・段差でジャンプ）→ 泳ぐ（水の中の牛・ゾンビ・鶏）。

import (
	"bytes"
	"fmt"
	"strings"

	"github.com/go-gl/mathgl/mgl32"
	"os"
	"reflect"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// mobcap の間は MoveActorDelta をそのまま記録する（main の読みで Absolute に直す前に渡す）
var mobcapOn bool

// モブの見え方に使うパケットの大きさ（圧縮前・id 抜き。種類ごと）。MOBCAP の phase ごとに記録へ出す
var (
	mbMu    sync.Mutex
	mbBytes = map[string]int{}
	mbCount = map[string]int{}
)

func mobcapBytes(pk packet.Packet) {
	switch pk.(type) {
	case *packet.MoveActorDelta, *packet.MoveActorAbsolute, *packet.SetActorData, *packet.SetActorMotion, *packet.MotionPredictionHints, *packet.AddActor, *packet.RemoveActor, *packet.ActorEvent, *packet.Animate, *packet.UpdateAttributes, *packet.MobEquipment, *packet.MobArmourEquipment:
	default:
		return
	}
	var buf bytes.Buffer
	pk.Marshal(protocol.NewWriter(&buf, 0))
	n := fmt.Sprintf("%T", pk)[8:]
	mbMu.Lock()
	mbBytes[n] += buf.Len() + 2
	mbCount[n]++
	mbMu.Unlock()
}

// 今までの分を出して 0 に戻す
func mobcapBytesTake() string {
	mbMu.Lock()
	defer mbMu.Unlock()
	out, tot := "", 0
	for k, v := range mbBytes {
		out += fmt.Sprintf(" %s=%d/%d", k, v, mbCount[k])
		tot += v
	}
	mbBytes, mbCount = map[string]int{}, map[string]int{}
	return fmt.Sprintf("total=%d%s", tot, out)
}

// 位置と向きの覚え（MoveActorDelta → MoveActorAbsolute）
var absState = map[uint64]*packet.MoveActorAbsolute{}

func trackAbs(pk packet.Packet) {
	switch p := pk.(type) {
	case *packet.AddActor:
		absState[p.EntityRuntimeID] = &packet.MoveActorAbsolute{EntityRuntimeID: p.EntityRuntimeID, Position: p.Position, Rotation: mgl32.Vec3{p.Pitch, p.Yaw, p.HeadYaw}}
	case *packet.MoveActorAbsolute:
		c := *p
		absState[p.EntityRuntimeID] = &c
	}
}

func deltaToAbs(d *packet.MoveActorDelta) *packet.MoveActorAbsolute {
	a := packet.MoveActorAbsolute{EntityRuntimeID: d.EntityRuntimeID}
	if s, ok := absState[d.EntityRuntimeID]; ok {
		a = *s
	}
	set := func(o protocol.Optional[float32], v *float32) {
		if x, ok := o.Value(); ok {
			*v = x
		}
	}
	set(d.PositionX, &a.Position[0])
	set(d.PositionY, &a.Position[1])
	set(d.PositionZ, &a.Position[2])
	set(d.RotationX, &a.Rotation[0])
	set(d.RotationY, &a.Rotation[1])
	set(d.RotationYHead, &a.Rotation[2])
	a.Flags = 0x80 // 直したものの印
	if d.OnGround {
		a.Flags |= packet.MoveFlagOnGround
	}
	return &a
}

func mobcapTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	mobcapOn = true
	outPath := os.Getenv("MOBCAP_OUT")
	if outPath == "" {
		outPath = "mobcap.log"
	}
	f, err := os.Create(outPath)
	if err != nil {
		fmt.Println("NG 記録:", err)
		return
	}
	var mu sync.Mutex
	t0 := time.Now()
	me := gd.EntityRuntimeID
	kind := map[uint64]string{}
	logf := func(format string, a ...any) {
		fmt.Fprintf(f, "%d ", time.Since(t0).Milliseconds())
		fmt.Fprintf(f, format, a...)
		fmt.Fprintln(f)
	}
	opt := func(o protocol.Optional[float32]) string {
		if v, ok := o.Value(); ok {
			return fmt.Sprintf("%.4f", v)
		}
		return "-"
	}
	// 死んだら生き返って元の所へ戻る（死んだままだと敵が狙わない）
	dead := false
	var respawn func()
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			kind[p.EntityRuntimeID] = p.EntityType
			logf("AddActor %d %s pos=%.3f,%.3f,%.3f vel=%.4f,%.4f,%.4f pitch=%.2f yaw=%.2f head=%.2f body=%.2f", p.EntityRuntimeID, p.EntityType,
				p.Position[0], p.Position[1], p.Position[2], p.Velocity[0], p.Velocity[1], p.Velocity[2], p.Pitch, p.Yaw, p.HeadYaw, p.BodyYaw)
		case *packet.RemoveActor:
			logf("RemoveActor %d", p.EntityUniqueID)
		case *packet.MoveActorDelta:
			logf("Delta %d %s x=%s y=%s z=%s rx=%s ry=%s rh=%s g=%v fm=%v fml=%v fc=%v ticks=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID],
				opt(p.PositionX), opt(p.PositionY), opt(p.PositionZ), opt(p.RotationX), opt(p.RotationY), opt(p.RotationYHead), p.OnGround, p.ForceMove, p.ForceMoveLocalEntity, p.ForceCompletion, p.Ticks)
		case *packet.MoveActorAbsolute:
			if p.Flags&0x80 != 0 {
				return // Delta から直したもの（Delta として記録済み）
			}
			logf("Abs %d %s flags=%d pos=%.4f,%.4f,%.4f rot=%.2f,%.2f,%.2f", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Flags, p.Position[0], p.Position[1], p.Position[2], p.Rotation[0], p.Rotation[1], p.Rotation[2])
		case *packet.SetActorMotion:
			logf("Motion %d %s vel=%.4f,%.4f,%.4f tick=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Velocity[0], p.Velocity[1], p.Velocity[2], p.Tick)
		case *packet.SetActorData:
			fl, _ := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64)
			keys := []uint32{}
			for k := range p.EntityMetadata {
				keys = append(keys, k)
			}
			logf("Data %d %s flags=%#x keys=%v tick=%d", p.EntityRuntimeID, kind[p.EntityRuntimeID], fl, keys, p.Tick)
		case *packet.MotionPredictionHints:
			logf("Hints %d %s vel=%.4f,%.4f,%.4f g=%v", p.EntityRuntimeID, kind[p.EntityRuntimeID], p.Velocity[0], p.Velocity[1], p.Velocity[2], p.OnGround)
		case *packet.MovePlayer:
			if p.EntityRuntimeID != me {
				logf("MovePlayer %d", p.EntityRuntimeID)
			}
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == me {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" && a.Value <= 0 && !dead {
						dead = true
						logf("Died")
						go respawn()
					}
				}
			}
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				logf("Cmd ok=%v %s %v", m.Success, m.Message, m.Parameters)
			}
		default:
			// ほかにモブを指すもの（型の名前と rid だけ）
			v := reflect.ValueOf(pk).Elem()
			if fv := v.FieldByName("EntityRuntimeID"); fv.IsValid() && fv.Kind() == reflect.Uint64 && fv.Uint() != me {
				logf("%s %d %s", v.Type().Name(), fv.Uint(), kind[fv.Uint()])
			}
		}
	})
	cmd := func(line string) {
		mu.Lock()
		logf("> %s", line)
		mu.Unlock()
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(150 * time.Millisecond)
	}
	phase := func(s string) {
		mu.Lock()
		logf("Bytes %s", mobcapBytesTake())
		logf("# phase %s", s)
		mu.Unlock()
		fmt.Printf("[%s] 場面 %s\n", name, s)
	}
	// 基準の足の位置: MOBCAP_BASE="x y z"（BDS の平らな世界は "0 -60 0"）。無ければ入った所
	p := gd.PlayerPosition
	x, y, z := int(p[0]), int(p[1]-1.62+0.01), int(p[2])
	if p[0] < 0 {
		x--
	}
	if p[2] < 0 {
		z--
	}
	if b := os.Getenv("MOBCAP_BASE"); b != "" {
		fmt.Sscan(b, &x, &y, &z)
	}
	// MOBCAP_LIFT: 入った所より上に浮かせた足場にする（karo の地形の写しで周りの地形を避ける）
	if v := os.Getenv("MOBCAP_LIFT"); v != "" {
		var l int
		fmt.Sscan(v, &l)
		y += l
	}
	at := func(dx, dy, dz int) string { return fmt.Sprintf("%d %d %d", x+dx, y+dy, z+dz) }
	summon := func(list ...string) {
		for _, c := range list {
			var ty string
			var dx, dy, dz int
			fmt.Sscan(c, &ty, &dx, &dy, &dz)
			cmd("summon " + ty + " " + at(dx, dy, dz))
		}
	}
	respawn = func() {
		time.Sleep(500 * time.Millisecond)
		_ = conn.WritePacket(&packet.Respawn{State: packet.RespawnStateClientReadyToSpawn, EntityRuntimeID: me})
		_ = conn.WritePacket(&packet.PlayerAction{EntityRuntimeID: me, ActionType: protocol.PlayerActionRespawn})
		time.Sleep(time.Second)
		cmd("tp @s " + at(0, 0, 0))
		for _, c := range []string{"effect @s regeneration 100000 255 true", "effect @s saturation 100000 255 true", "effect @s health_boost 100000 9 true"} {
			cmd(c)
		}
		mu.Lock()
		dead = false
		mu.Unlock()
	}
	secs := 120
	if v := os.Getenv("MOBCAP_SECS"); v != "" {
		fmt.Sscan(v, &secs)
	}
	scen := os.Getenv("MOBCAP_SCEN")
	// 立っている入力を 20 回/秒送る（BDS はこれが無いとプレイヤーを狙わない）
	go func() {
		tick := uint64(1)
		eye := mgl32.Vec3{float32(x) + 0.5, float32(y) + 1.62, float32(z) + 0.5}
		for {
			time.Sleep(50 * time.Millisecond)
			tick++
			pos := p
			if time.Since(t0) > 2500*time.Millisecond {
				pos = eye
			}
			if conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair}) != nil {
				return
			}
		}
	}()
	go func() {
		time.Sleep(2 * time.Second)
		phase("setup")
		cmd("tp @s " + at(0, 0, 0))
		for _, c := range []string{"gamerule domobspawning false", "gamerule dodaylightcycle false", "gamerule mobgriefing false", "time set noon", "weather clear",
			"gamemode survival", "difficulty normal", "effect @s regeneration 100000 255 true", "effect @s saturation 100000 255 true", "effect @s health_boost 100000 9 true",
			"kill @e[type=!player]"} {
			// MOBCAP_RES=1: 耐性も付ける（BDS は耐性の効果を付けた人を狙わないことがあるので、既定は付けない）
			// MOBCAP_NOEFF=1: 効果を何も付けない
			if os.Getenv("MOBCAP_NOEFF") != "" && strings.HasPrefix(c, "effect") {
				continue
			}
			cmd(c)
		}
		if os.Getenv("MOBCAP_RES") != "" {
			cmd("effect @s resistance 100000 3 true")
		}
		// 囲い（41×41 の草・柵の輪）。中: 石の段差 1 段の列（x=-14・z -10..10）・柵の列（x=-4・z -4..4。見通せるが越えられない）・水たまり（x 4..9・z -12..-6）
		cmd("fill " + at(-21, -5, -21) + " " + at(21, -2, 21) + " dirt") // karo は足場を浮かせるので、穴や水たまりの下まで埋める
		cmd("fill " + at(-21, -1, -21) + " " + at(21, -1, 21) + " grass_block")
		cmd("fill " + at(-21, 0, -21) + " " + at(21, 6, 21) + " air")
		cmd("fill " + at(-21, 0, -21) + " " + at(21, 0, -21) + " oak_fence")
		cmd("fill " + at(-21, 0, 21) + " " + at(21, 0, 21) + " oak_fence")
		cmd("fill " + at(-21, 0, -21) + " " + at(-21, 0, 21) + " oak_fence")
		cmd("fill " + at(21, 0, -21) + " " + at(21, 0, 21) + " oak_fence")
		cmd("fill " + at(-14, 0, -10) + " " + at(-14, 0, 10) + " stone")
		cmd("fill " + at(-4, 0, -4) + " " + at(-4, 0, 4) + " oak_fence")
		cmd("fill " + at(4, -1, -12) + " " + at(9, -1, -6) + " water")
		time.Sleep(2 * time.Second)
		cmd("kill @e[type=!player]")
		time.Sleep(time.Second)
		switch scen {
		case "swim":
			// 深さ 3 の水たまりで泳ぐ（浮く・岸へ上がる）
			cmd("fill " + at(4, -4, -12) + " " + at(9, -4, -6) + " stone")
			cmd("fill " + at(4, -3, -12) + " " + at(9, -1, -6) + " water")
			time.Sleep(time.Second)
			phase("swim")
			summon("cow 6 -2 -9", "pig 7 -2 -8", "chicken 5 -1 -10", "sheep 8 -2 -10")
			time.Sleep(time.Duration(secs) * time.Second)
			cmd("kill @e[type=!player]")
		case "near":
			cmd("time set midnight")
			phase("near")
			summon("zombie 4 0 3", "zombie 12 0 -2", "husk 16 0 6")
			time.Sleep(time.Duration(secs) * time.Second)
			cmd("kill @e[type=!player]")
		case "chase":
			cmd("time set midnight") // 夜（ゾンビ・スケルトンが燃えない・クモが襲う）
			// 敵が段差を越え、柵の列を回って来る（3 回）
			for i := 0; i < 3; i++ {
				phase(fmt.Sprintf("chase%d", i))
				summon("zombie -18 0 -1", "husk -18 0 3", "creeper -17 0 -6", "spider -17 0 7")
				time.Sleep(time.Duration(secs/3) * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
			}
		case "spider":
			// クモの壁登り: 深さ 3 の穴（3×3）と、高さ 4 の壁（夜）
			cmd("time set midnight")
			cmd("fill " + at(-12, -4, 8) + " " + at(-10, -4, 10) + " stone")
			cmd("fill " + at(-12, -3, 8) + " " + at(-10, -1, 10) + " air")
			cmd("fill " + at(12, 0, -2) + " " + at(12, 3, 10) + " stone")
			time.Sleep(time.Second)
			for i := 0; i < 2; i++ {
				phase(fmt.Sprintf("spider%d", i))
				summon("spider -11 -3 9", "spider 15 0 4", "cave_spider -11 -3 9")
				time.Sleep(time.Duration(secs/2) * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
			}
		case "village":
			// 村人の一日: ベッド 2 つ・堆肥箱・鐘。時刻を止めて区切りごとに進める
			// ベッドは足と頭を別々に置く（setblock bed の置き方が BDS と karo で同じか確かめていないので）
			for _, bx := range []int{14, 16} {
				cmd("setblock " + at(bx, 0, 14) + ` bed ["direction"=0,"head_piece_bit"=false]`)
				cmd("setblock " + at(bx, 0, 15) + ` bed ["direction"=0,"head_piece_bit"=true]`)
			}
			cmd("setblock " + at(-14, 0, -12) + " composter")
			cmd("setblock " + at(-12, 0, 14) + " bell")
			time.Sleep(time.Second)
			summon("villager 0 0 0", "villager 2 0 2")
			for _, t := range []int{2000, 4000, 8500, 11200, 12500} {
				cmd(fmt.Sprintf("time set %d", t))
				phase(fmt.Sprintf("t%d", t))
				time.Sleep(time.Duration(secs/5) * time.Second)
			}
			cmd("kill @e[type=!player]")
		case "chaseopen":
			// 見通しのよい所から（柵も段差もはさまない）
			cmd("time set midnight")
			for i := 0; i < 3; i++ {
				phase(fmt.Sprintf("open%d", i))
				summon("zombie -2 0 14", "husk 3 0 14", "spider 8 0 12", "zombie -10 0 10")
				time.Sleep(time.Duration(secs/3) * time.Second)
				cmd("kill @e[type=!player]")
				time.Sleep(time.Second)
			}
		default:
			phase("wander")
			summon("cow 3 0 3", "cow -3 0 10", "pig 10 0 0", "sheep 12 0 12", "sheep -15 0 -15", "chicken 0 0 -15", "pig -10 0 -2", "cow 15 0 -15", "villager 6 0 -3")
			time.Sleep(time.Duration(secs) * time.Second)
			cmd("kill @e[type=!player]")
		}
		phase("end")
		mu.Lock()
		f.Sync()
		mu.Unlock()
	}()
}
