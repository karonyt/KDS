package main

// モブ（防具立て以外）の防具（karo の src/game/mobs/gear.rs）。BDS と karo の両方に同じ手順で流して比べる。
//
//	gearstat: 難しさふつう・夜にして、ゾンビを KARO_N 体（既定 100）出し、MobArmorEquipment で防具を着ている数・場所・素材を数える。
//	gearhit:  鉄の防具 4 つを着せたゾンビと裸のゾンビに /damage 5 entity_attack を 0.6 秒おきに当て、死ぬまでの回数を比べる。
//	gearsun:  昼にして、革の兜をかぶせたゾンビと裸のゾンビを出し、燃える印（フラグ 0）を見る。
//	gearsyn: /summon の形を 1 つずつ打って、通るかを出す。
//	gearsave1 / gearsave2: 名前 Keep のゾンビに鉄の兜・鉄の剣を持たせる → サーバーを止めて起こし直す → 読み込んだ Keep に兜と剣が残るか。
import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type gearState struct {
	mu      sync.Mutex
	ents    map[uint64]string
	names   map[uint64]string
	order   []uint64
	armor   map[uint64][4]string
	hand    map[uint64]string
	flags   map[uint64]int64
	dead    map[uint64]bool
	armorPk int
	outs    []string
}

func gearTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &gearState{ents: map[uint64]string{}, names: map[uint64]string{}, armor: map[uint64][4]string{}, hand: map[uint64]string{}, flags: map[uint64]int64{}, dead: map[uint64]bool{}}
	itemName := map[int32]string{}
	for _, it := range gd.Items {
		itemName[int32(it.RuntimeID)] = it.Name
	}
	hooks = append(hooks, func(pk packet.Packet) {
		st.mu.Lock()
		defer st.mu.Unlock()
		switch p := pk.(type) {
		case *packet.AddActor:
			st.ents[p.EntityRuntimeID] = p.EntityType
			st.order = append(st.order, p.EntityRuntimeID)
			if n, ok := p.EntityMetadata[protocol.EntityDataKeyName].(string); ok {
				st.names[p.EntityRuntimeID] = n
			}
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.SetActorData:
			if f, ok := p.EntityMetadata[protocol.EntityDataKeyFlags].(int64); ok {
				st.flags[p.EntityRuntimeID] = f
			}
		case *packet.MobArmourEquipment:
			st.armorPk++
			st.armor[p.EntityRuntimeID] = [4]string{itemName[p.Helmet.Stack.NetworkID], itemName[p.Chestplate.Stack.NetworkID], itemName[p.Leggings.Stack.NetworkID], itemName[p.Boots.Stack.NetworkID]}
		case *packet.MobEquipment:
			if p.InventorySlot == 0 && p.WindowID == 0 {
				st.hand[p.EntityRuntimeID] = itemName[p.NewItem.Stack.NetworkID]
			}
		case *packet.ActorEvent:
			if p.EventType == packet.ActorEventDeath {
				st.dead[p.EntityRuntimeID] = true
			}
		case *packet.RemoveActor:
			st.dead[uint64(p.EntityUniqueID)] = true
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				st.outs = append(st.outs, fmt.Sprintf("%v %s", m.Success, m.Message))
				if !m.Success && mode != "gearsyn" {
					fmt.Printf("[%s] コマンド失敗: %s %v\n", name, m.Message, m.Parameters)
				}
			}
		}
	})
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(150 * time.Millisecond)
	}
	p := gd.PlayerPosition
	tick := uint64(30000)
	keep := func(d time.Duration) {
		end := time.Now().Add(d)
		for time.Now().Before(end) {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(100 * time.Millisecond)
		}
	}
	result := func(ok bool, what string) {
		if ok {
			fmt.Printf("[%s] 確認OK: %s\n", name, what)
		} else {
			fmt.Printf("[%s] 確認NG: %s\n", name, what)
		}
	}
	zombies := func(after int) []uint64 {
		st.mu.Lock()
		defer st.mu.Unlock()
		var v []uint64
		for _, r := range st.order[after:] {
			if st.ents[r] == "minecraft:zombie" {
				v = append(v, r)
			}
		}
		return v
	}
	nOrder := func() int {
		st.mu.Lock()
		defer st.mu.Unlock()
		return len(st.order)
	}
	go func() {
		keep(3 * time.Second)
		cmd("/gamemode creative")
		diff := os.Getenv("KARO_DIFF")
		if diff == "" {
			diff = "normal"
		}
		cmd("/difficulty " + diff)
		switch mode {
		case "gearstat":
			n := 100
			if v, err := strconv.Atoi(os.Getenv("KARO_N")); err == nil && v > 0 {
				n = v
			}
			// 時間（地域の難しさに効くか見るため KARO_TIME で変えられる。夜のうちにする）
			tm := os.Getenv("KARO_TIME")
			if tm == "" {
				tm = "18000"
			}
			cmd("/time set " + tm)
			// 前の回で倒したゾンビの落とし物を拾うと手の物・防具が増えて数がずれるので、落とさず・落ちている物も消す
			cmd("/gamerule domobloot false")
			cmd("/kill @e[type=zombie]")
			keep(time.Second)
			cmd("/kill @e[type=item]")
			keep(500 * time.Millisecond)
			n0 := nOrder()
			for i := 0; i < n; i++ {
				cmd(fmt.Sprintf("/summon zombie ~%d ~ ~%d", i%10-5, i/10+4))
				if i%10 == 9 {
					keep(200 * time.Millisecond)
				}
			}
			keep(5 * time.Second)
			zs := zombies(n0)
			st.mu.Lock()
			worn, hand := 0, 0
			slot := [4]int{}
			mat := map[string]int{}
			for _, z := range zs {
				a := st.armor[z]
				any := false
				for i, s := range a {
					if s != "" && s != "minecraft:air" {
						any = true
						slot[i]++
						mat[strings.SplitN(strings.TrimPrefix(s, "minecraft:"), "_", 2)[0]]++
					}
				}
				if any {
					worn++
				}
				if h := st.hand[z]; h != "" && h != "minecraft:air" {
					hand++
					mat["手:"+strings.TrimPrefix(h, "minecraft:")]++
				}
			}
			pk := st.armorPk
			st.mu.Unlock()
			var ms []string
			for k, v := range mat {
				ms = append(ms, fmt.Sprintf("%s %d", k, v))
			}
			sort.Strings(ms)
			fmt.Printf("[%s] 集計: ゾンビ %d 体・防具を着ている %d 体（%.1f%%）・頭 %d 胴 %d 脚 %d 足 %d・手に物 %d 体・MobArmorEquipment %d 個・素材 %s\n",
				name, len(zs), worn, 100*float64(worn)/float64(max(len(zs), 1)), slot[0], slot[1], slot[2], slot[3], hand, pk, strings.Join(ms, "・"))
			result(len(zs) >= n*9/10 && pk > 0, fmt.Sprintf("ゾンビ %d 体が見え、MobArmorEquipment を %d 個受けた", len(zs), pk))
		case "gearhit":
			cmd("/time set 18000")
			cmd("/kill @e[type=zombie]")
			// 足元に台を置いて、そこへ出す（karo の試験のワールドは宙に浮いて入るので、落ちて落下のダメージを受ける）
			cmd("/fill ~-2 ~-1 ~-2 ~2 ~-1 ~2 stone")
			keep(time.Second)
			hits := map[string]int{}
			for _, who := range []string{"Bare", "Iron"} {
				n0 := nOrder()
				cmd(fmt.Sprintf("/summon zombie ~ ~ ~ 0 0 minecraft:entity_spawned %s", who))
				// 足元の台に出す。落ち着くまで待つ
				keep(2 * time.Second)
				// 湧いたときの防具・手の物を消してから
				for _, s := range []string{"slot.armor.head", "slot.armor.chest", "slot.armor.legs", "slot.armor.feet", "slot.weapon.mainhand"} {
					cmd(fmt.Sprintf("/replaceitem entity @e[type=zombie,name=%s] %s 0 air", who, s))
				}
				if who == "Iron" {
					cmd("/replaceitem entity @e[type=zombie,name=Iron] slot.armor.head 0 iron_helmet")
					cmd("/replaceitem entity @e[type=zombie,name=Iron] slot.armor.chest 0 iron_chestplate")
					cmd("/replaceitem entity @e[type=zombie,name=Iron] slot.armor.legs 0 iron_leggings")
					cmd("/replaceitem entity @e[type=zombie,name=Iron] slot.armor.feet 0 iron_boots")
				}
				keep(time.Second)
				zs := zombies(n0)
				if len(zs) == 0 {
					result(false, who+" のゾンビが見えない")
					continue
				}
				z := zs[0]
				n := 0
				for ; n < 40; n++ {
					st.mu.Lock()
					d := st.dead[z]
					st.mu.Unlock()
					if d {
						break
					}
					cmd(fmt.Sprintf("/damage @e[type=zombie,name=%s] 5 entity_attack", who))
					keep(600 * time.Millisecond)
				}
				hits[who] = n
				fmt.Printf("[%s] 集計: %s は /damage 5 を %d 回で死んだ\n", name, who, n)
			}
			result(hits["Bare"] > 0 && hits["Iron"] > hits["Bare"], fmt.Sprintf("鉄の防具で死ぬまでの回数が増える（裸 %d・鉄 %d）", hits["Bare"], hits["Iron"]))
		case "gearsun":
			cmd("/kill @e[type=zombie]")
			cmd("/time set 6000")
			cmd("/weather clear")
			keep(time.Second)
			n0 := nOrder()
			cmd("/summon zombie ~3 ~ ~3 0 0 minecraft:entity_spawned Bare")
			cmd("/summon zombie ~-3 ~ ~3 0 0 minecraft:entity_spawned Hat")
			keep(time.Second)
			for _, s := range []string{"slot.armor.head", "slot.armor.chest", "slot.armor.legs", "slot.armor.feet"} {
				cmd(fmt.Sprintf("/replaceitem entity @e[type=zombie,name=Bare] %s 0 air", s))
			}
			cmd("/replaceitem entity @e[type=zombie,name=Hat] slot.armor.head 0 leather_helmet")
			keep(8 * time.Second)
			st.mu.Lock()
			fire := map[string]bool{}
			for _, r := range st.order[n0:] {
				if st.ents[r] == "minecraft:zombie" {
					fire[st.names[r]] = st.flags[r]&1 != 0 || st.dead[r]
				}
			}
			st.mu.Unlock()
			fmt.Printf("[%s] 集計: 燃えた 裸 %v・兜 %v\n", name, fire["Bare"], fire["Hat"])
			result(fire["Bare"], "裸のゾンビは昼に燃える（比べるための対照）")
			result(!fire["Hat"], "兜をかぶったゾンビは昼に燃えない")
			cmd("/time set 18000")
		case "gearsave1":
			cmd("/time set 18000")
			cmd("/kill @e[type=zombie]")
			keep(time.Second)
			cmd("/summon zombie ~3 ~ ~3 0 0 minecraft:entity_spawned Keep")
			keep(time.Second)
			for _, s := range []string{"slot.armor.chest", "slot.armor.legs", "slot.armor.feet"} {
				cmd(fmt.Sprintf("/replaceitem entity @e[type=zombie,name=Keep] %s 0 air", s))
			}
			cmd("/replaceitem entity @e[type=zombie,name=Keep] slot.armor.head 0 iron_helmet")
			cmd("/replaceitem entity @e[type=zombie,name=Keep] slot.weapon.mainhand 0 iron_sword")
			keep(2 * time.Second)
			st.mu.Lock()
			ok := false
			for r, n := range st.names {
				if n == "Keep" && st.armor[r][0] == "minecraft:iron_helmet" && st.hand[r] == "minecraft:iron_sword" {
					ok = true
				}
			}
			st.mu.Unlock()
			result(ok, "Keep に鉄の兜と鉄の剣（保存の前）")
		case "gearsyn":
			// /summon の形を 1 つずつ打って、通るか（BDS と karo で比べる）
			cmd("/kill @e[type=zombie]")
			keep(time.Second)
			for _, line := range []string{
				"/summon zombie",
				"/summon zombie ~1 ~ ~1",
				"/summon zombie ~1 ~ ~1 0",
				"/summon zombie ~1 ~ ~1 0 0",
				"/summon zombie ~1 ~ ~1 0 0 minecraft:entity_spawned",
				"/summon zombie ~1 ~ ~1 0 0 minecraft:entity_spawned A",
				"/summon zombie ~1 ~ ~1 ~ ~ minecraft:entity_spawned B",
				"/summon zombie ~1 ~ ~1 minecraft:entity_spawned C",
				"/summon zombie ~1 ~ ~1 0 minecraft:entity_spawned D",
				"/summon zombie ~1 ~ ~1 facing @s minecraft:entity_spawned E",
				"/summon zombie ~1 ~ ~1 facing ~ ~ ~5 minecraft:entity_spawned F",
				"/summon zombie G",
				"/summon zombie H ~1 ~ ~1",
				"/summon zombie I ~1 ~ ~1 extra",
				"/summon zombie ~1 ~ ~1 0 0 minecraft:entity_spawned J extra",
				"/summon zombie ~1 ~",
			} {
				st.mu.Lock()
				n := len(st.outs)
				st.mu.Unlock()
				_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
				keep(400 * time.Millisecond)
				st.mu.Lock()
				got := "（返事なし）"
				if len(st.outs) > n {
					got = st.outs[n]
				}
				st.mu.Unlock()
				fmt.Printf("[%s] 形: %-60s → %s\n", name, line, got)
			}
		case "gearsave2":
			keep(6 * time.Second)
			st.mu.Lock()
			ok, seen := false, false
			got := ""
			for r, n := range st.names {
				if n == "Keep" {
					seen = true
					got = fmt.Sprintf("頭 %q・手 %q", st.armor[r][0], st.hand[r])
					ok = st.armor[r][0] == "minecraft:iron_helmet" && st.hand[r] == "minecraft:iron_sword"
				}
			}
			st.mu.Unlock()
			result(seen, "読み直したあとに Keep がいる")
			result(ok, "読み直したあとも Keep に鉄の兜と鉄の剣（"+got+"）")
		}
		_ = mgl32.Vec3{}
	}()
}
