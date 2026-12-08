package main

// miscprobe: BDS と karo-server で、小さな差（効能付きの矢・弾を殴る・投げ物で鐘・鐘と襲撃者・NPC の会話・
// aimassist/controlscheme/place などのコマンド）のパケットをそのまま並べて見る（比べるための道具。確認OK/NG は出さない）。
//   KARO_PROBE=tipped,reflect,bellproj,bellraid,dialogue,cmds（カンマで並べる。既定は全部）

import (
	"fmt"
	"math"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func miscProbe(conn *minecraft.Conn, gd minecraft.GameData) {
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	var mu sync.Mutex
	types := map[uint64]string{}
	uids := map[uint64]int64{}
	last := map[string]uint64{}
	trunc := func(s string) string {
		if len(s) > 700 && !strings.Contains(s, "PresetID") {
			return s[:700] + "…"
		}
		return s
	}
	noisy := map[string]bool{"*packet.LevelChunk": true, "*packet.SubChunk": true, "*packet.NetworkChunkPublisherUpdate": true, "*packet.SetTime": true,
		"*packet.MoveActorDelta": true, "*packet.UpdateAttributes": true, "*packet.SetActorMotion": true, "*packet.MovePlayer": true, "*packet.CorrectPlayerMovePrediction": true,
		"*packet.PlayerList": true, "*packet.UpdateAbilities": true, "*packet.AvailableCommands": true, "*packet.CreativeContent": true, "*packet.CraftingData": true,
		"*packet.BiomeDefinitionList": true, "*packet.ItemRegistry": true, "*packet.UpdateSubChunkBlocks": true, "*packet.ServerboundLoadingScreen": true, "*packet.LevelEventGeneric": true,
		"*packet.UpdateAdventureSettings": true, "*packet.SyncActorProperty": true, "*packet.InventoryContent": true}
	watched := func(rid uint64) bool {
		mu.Lock()
		defer mu.Unlock()
		_, ok := types[rid]
		return ok
	}
	near := make(chan uint64, 4)
	inv := map[int]protocol.ItemInstance{}
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.MoveActorAbsolute); ok {
			mu.Lock()
			t := types[p.EntityRuntimeID]
			mu.Unlock()
			if strings.Contains(t, "fireball") && math.Abs(float64(p.Position[0])-0.5) < 2.6 {
				select {
				case near <- p.EntityRuntimeID:
				default:
				}
			}
		}
		switch p := pk.(type) {
		case *packet.BlockActorData:
			if os.Getenv("KARO_BETYPES") != "" {
				for k, v := range p.NBTData {
					fmt.Printf("[M %6d] BEtype %s %T\n", ms(), k, v)
				}
			}
			fmt.Printf("[M %6d] %T %s\n", ms(), pk, trunc(fmt.Sprintf("%+v", pk)))
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				mu.Lock()
				for i, it := range p.Content {
					inv[i] = it
				}
				mu.Unlock()
			}
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				mu.Lock()
				inv[int(p.Slot)] = p.NewItem
				mu.Unlock()
			}
		case *packet.AddActor:
			mu.Lock()
			types[p.EntityRuntimeID] = p.EntityType
			uids[p.EntityRuntimeID] = p.EntityUniqueID
			last[p.EntityType] = p.EntityRuntimeID
			mu.Unlock()
			if v, ok := p.EntityMetadata[18]; ok {
				fmt.Printf("[M %6d] meta18 %T %v\n", ms(), v, v)
			}
			fmt.Printf("[M %6d] AddActor type=%s uid=%d rid=%d pos=%v vel=%v pitch=%v yaw=%v meta=%v props=%+v\n", ms(), p.EntityType, p.EntityUniqueID, p.EntityRuntimeID, p.Position, p.Velocity, p.Pitch, p.Yaw, p.EntityMetadata, p.EntityProperties)
		case *packet.MoveActorDelta:
			if watched(p.EntityRuntimeID) {
				mu.Lock()
				t := types[p.EntityRuntimeID]
				mu.Unlock()
				if !strings.Contains(t, "villager") && !strings.Contains(t, "pillager") {
					fmt.Printf("[M %6d] MoveDelta %s %+v\n", ms(), t, *p)
				}
			}
		case *packet.SetActorMotion:
			mu.Lock()
			t := types[p.EntityRuntimeID]
			mu.Unlock()
			fmt.Printf("[M %6d] SetActorMotion %s rid=%d %v\n", ms(), t, p.EntityRuntimeID, p.Velocity)
		case *packet.SetActorData:
			mu.Lock()
			t := types[p.EntityRuntimeID]
			mu.Unlock()
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				t = "自分"
			}
			fmt.Printf("[M %6d] SetActorData %s rid=%d %v\n", ms(), t, p.EntityRuntimeID, p.EntityMetadata)
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				for _, a := range p.Attributes {
					if a.Name == "minecraft:health" {
						fmt.Printf("[M %6d] 体力 %v\n", ms(), a.Value)
					}
				}
			}
		default:
			n := fmt.Sprintf("%T", pk)
			if noisy[n] {
				return
			}
			fmt.Printf("[M %6d] %s %s\n", ms(), n, trunc(fmt.Sprintf("%+v", pk)))
		}
	})
	cmd := func(line string) {
		fmt.Printf("[M %6d] > %s\n", ms(), line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(300 * time.Millisecond)
	}
	p0 := gd.PlayerPosition
	bx, by, bz := int32(p0[0]), int32(p0[1]-1.62)+40, int32(p0[2])
	if v := os.Getenv("KARO_AT"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	eye := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1.62, float32(bz) + 0.5}
	yaw, pitch := float32(-90), float32(0)
	tick := uint64(9000)
	auth := func(flags ...int) {
		tick++
		y, pt := float64(yaw)*math.Pi/180, float64(pitch)*math.Pi/180
		cam := mgl32.Vec3{float32(-math.Sin(y) * math.Cos(pt)), float32(-math.Sin(pt)), float32(math.Cos(y) * math.Cos(pt))}
		pk := &packet.PlayerAuthInput{Position: eye, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount), Yaw: yaw, HeadYaw: yaw, Pitch: pitch, InputMode: packet.InputModeMouse, InteractionModel: packet.InteractionModelCrosshair, CameraOrientation: cam}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	stay := func(n int) {
		for i := 0; i < n; i++ {
			auth()
			time.Sleep(50 * time.Millisecond)
		}
	}
	at := func(dx, dy, dz int32) string { return fmt.Sprintf("%d %d %d", bx+dx, by+dy, bz+dz) }
	hit := func(rid uint64) {
		fmt.Printf("[M %6d] ---- 殴る rid=%d\n", ms(), rid)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
			TargetEntityRuntimeID: rid, ActionType: protocol.UseItemOnEntityActionAttack, Position: eye,
		}})
	}
	phase := func(s string) { fmt.Printf("[M %6d] ==== %s ====\n", ms(), s) }
	ground := func() {
		cmd(fmt.Sprintf("/fill %s %s air", at(-12, 0, -12), at(12, 8, 12)))
		cmd(fmt.Sprintf("/fill %s %s stone", at(-12, -1, -12), at(12, -1, 12)))
		cmd("/kill @e[type=!player]")
		stay(10)
	}
	time.Sleep(1500 * time.Millisecond)
	cmd("/gamerule domobspawning false")
	cmd("/gamerule dodaylightcycle false")
	cmd("/gamerule sendcommandfeedback true")
	cmd(fmt.Sprintf("/tp @s %d %d %d -90 0", bx, by, bz))
	auth(packet.InputFlagHandledTeleport)
	stay(20)
	want := map[string]bool{}
	for _, s := range strings.Split(os.Getenv("KARO_PROBE"), ",") {
		if s != "" {
			want[s] = true
		}
	}
	on := func(s string) bool { return len(want) == 0 || want[s] }

	if on("tipped") {
		for _, aux := range []string{"26", "24", "6", "0"} {
			ground()
			cmd("/gamemode survival")
			cmd("/effect @s clear")
			cmd("/effect @s resistance 30 4 true")
			stay(5)
			cmd(fmt.Sprintf("/setblock %s dispenser [\"facing_direction\"=4]", at(4, 1, 0)))
			cmd(fmt.Sprintf("/replaceitem block %s slot.container 0 arrow 1 %s", at(4, 1, 0), aux))
			stay(5)
			phase("効能付きの矢 aux=" + aux + " → 自分")
			cmd("/setblock " + at(4, 1, 1) + " redstone_block")
			stay(80)
		}
		cmd("/gamemode creative")
		cmd("/effect @s clear")
	}

	if on("reflect") {
		ground()
		cmd("/gamemode survival")
		cmd("/effect @s resistance 60 4 true")
		cmd("/effect @s fire_resistance 60 0 true")
		cmd(fmt.Sprintf("/setblock %s dispenser [\"facing_direction\"=4]", at(11, 1, 0)))
		cmd(fmt.Sprintf("/replaceitem block %s slot.container 0 fire_charge 1", at(11, 1, 0)))
		mu.Lock()
		delete(last, "minecraft:small_fireball")
		mu.Unlock()
		stay(5)
		phase("ディスペンサーの小さい火の玉を殴る")
		cmd("/setblock " + at(11, 1, 1) + " redstone_block")
		for len(near) > 0 {
			<-near
		}
		select {
		case r := <-near:
			hit(r)
		case <-time.After(3 * time.Second):
			fmt.Printf("[M %6d] 火の玉が近づかない\n", ms())
		}
		stay(60)
		for _, e := range []string{"wind_charge_projectile"} {
			ground()
			cmd("/gamemode survival")
			mu.Lock()
			delete(last, "minecraft:"+e)
			mu.Unlock()
			phase("/summon " + e + " を殴る")
			cmd(fmt.Sprintf("/summon %s %s", e, at(2, 1, 0)))
			stay(4)
			mu.Lock()
			r, ok := last["minecraft:"+e]
			mu.Unlock()
			if ok {
				hit(r)
			} else {
				fmt.Printf("[M %6d] 見えない %s\n", ms(), e)
			}
			stay(40)
		}
		cmd("/gamemode creative")
		cmd("/effect @s clear")
	}

	if on("bellproj") {
		for _, it := range []string{"snowball 1"} {
			ground()
			cmd(fmt.Sprintf("/setblock %s bell [\"attachment\"=\"standing\",\"direction\"=1]", at(5, 1, 0)))
			cmd(fmt.Sprintf("/setblock %s dispenser [\"facing_direction\"=5]", at(1, 1, 0)))
			cmd(fmt.Sprintf("/replaceitem block %s slot.container 0 %s", at(1, 1, 0), it))
			stay(5)
			phase("ディスペンサーの " + it + " → 鐘")
			cmd("/setblock " + at(1, 1, 1) + " redstone_block")
			stay(100)
			phase("赤石で鐘")
			cmd("/setblock " + at(5, 1, 1) + " redstone_block")
			stay(60)
			cmd("/setblock " + at(5, 1, 1) + " air")
			stay(60)
		}
	}

	if on("bellraid") {
		ground()
		cmd(fmt.Sprintf("/fill %s %s stone", at(-12, -1, -12), at(70, -1, 12)))
		cmd(fmt.Sprintf("/fill %s %s air", at(-12, 0, -12), at(70, 6, 12)))
		cmd(fmt.Sprintf("/setblock %s bell [\"attachment\"=\"standing\"]", at(2, 0, 0)))
		for _, d := range []int32{8, 24, 33, 40, 49, 56} {
			cmd(fmt.Sprintf("/summon pillager %s", at(2+d, 0, 4)))
			cmd(fmt.Sprintf("/summon villager %s", at(2+d, 0, -4)))
		}
		cmd("/effect @e[type=!player] slowness 60 255 true")
		stay(20)
		mu.Lock()
		for r, t := range types {
			if strings.Contains(t, "pillager") || strings.Contains(t, "villager") {
				fmt.Printf("[M %6d] 一覧 %s rid=%d uid=%d\n", ms(), t, r, uids[r])
			}
		}
		mu.Unlock()
		phase("赤石で鐘を鳴らす（襲撃者 8/24/33/40/49/56）")
		cmd("/setblock " + at(2, 0, 1) + " redstone_block")
		stay(140)
		cmd("/setblock " + at(2, 0, 1) + " air")
		cmd("/kill @e[type=!player]")
		stay(10)
	}

	if on("dialogue") {
		ground()
		phase("NPC の会話")
		cmd(fmt.Sprintf("/summon npc %s", at(3, 0, 0)))
		stay(10)
		cmd("/dialogue open @e[type=npc,c=1] @s")
		stay(20)
		cmd("/dialogue open @e[type=npc,c=1] @s nosuchscene")
		stay(20)
		cmd("/dialogue change @e[type=npc,c=1] nosuchscene @s")
		stay(20)
		cmd("/dialogue change @e[type=npc,c=1] nosuchscene")
		stay(20)
		cmd("/dialogue open @s @s")
		stay(10)
		mu.Lock()
		r, ok := last["minecraft:npc"]
		mu.Unlock()
		if ok {
			fmt.Printf("[M %6d] ---- NPC に触る rid=%d\n", ms(), r)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemOnEntityTransactionData{
				TargetEntityRuntimeID: r, ActionType: protocol.UseItemOnEntityActionInteract, Position: eye,
			}})
			stay(20)
			_ = conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: r, RequestType: packet.NPCRequestActionExecuteAction, CommandString: "", ActionType: 0, SceneName: ""})
			stay(10)
			_ = conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: r, RequestType: packet.NPCRequestActionExecuteClosingCommands, SceneName: ""})
			stay(10)
		}
	}

	if on("cmds") {
		ground()
		for _, c := range []string{
			"/aimassist @s set",
			"/aimassist @s set 20 30 10 angle minecraft:aim_assist_default",
			"/aimassist @s set 20 30 10 distance nosuch:preset",
			"/aimassist @s set 0 30",
			"/aimassist @s set 100 30",
			"/aimassist @s set 20 30 0.5",
			"/aimassist @s clear",
			"/controlscheme @s set camera_relative",
			"/controlscheme @s set player_relative_strafe",
			"/controlscheme @s set locked_player_relative_strafe",
			"/controlscheme @s clear",
			"/place feature minecraft:oak_tree_feature " + at(3, 0, 0),
			"/place feature minecraft:nosuch_feature " + at(3, 0, 0),
			"/place featurerule minecraft:plains_first_double_plant_sunflower_feature " + at(-3, 0, 0),
			"/place structure minecraft:village_plains " + at(30, 0, 0),
			"/place structure minecraft:nosuch " + at(30, 0, 0),
			"/place jigsaw minecraft:village/plains/town_centers minecraft:bottom 2 " + at(30, 0, 30),
			"/serveridentity status",
			"/packstack server",
			"/sendshowstoreoffer @s marketplace abc",
			"/sendshowstoreoffer @s server",
			"/wsserver ws://127.0.0.1:1",
			"/wsserver out",
		} {
			phase(c)
			cmd(c)
			stay(30)
		}
	}
	if on("cam") {
		for _, c := range []string{
			"/camera @s set minecraft:third_person",
			"/aimassist @s set",
			"/aimassist @s set 20 30 10 angle minecraft:aim_assist_default",
			"/aimassist @s set 20 30 10 distance",
			"/aimassist @s set 20 5",
			"/aimassist @s set 20 30 10 angle aim_assist_default",
			"/aimassist @s set 20 30 10 angle a:b:c",
			"/aimassist @s clear",
			"/controlscheme @s set camera_relative",
			"/controlscheme @s set locked_player_relative_strafe",
			"/controlscheme @s clear",
			"/camera @s set minecraft:free",
			"/controlscheme @s set camera_relative_strafe",
			"/aimassist @s set 15 25 4",
			"/camera @s set minecraft:first_person",
			"/controlscheme @s set player_relative",
			"/aimassist @s set",
			"/camera @s clear",
			"/controlscheme @s set camera_relative",
			"/controlscheme @s clear",
		} {
			phase(c)
			cmd(c)
			stay(20)
		}
	}
	if on("llama") {
		ground()
		phase("ラマとオオカミ")
		cmd(fmt.Sprintf("/summon llama %s", at(3, 0, 3)))
		cmd(fmt.Sprintf("/summon wolf %s", at(9, 0, 3)))
		cmd("/effect @e[type=wolf] slowness 60 255 true")
		stay(600)
	}
	if on("cam2") {
		cs := []string{}
		for _, cam := range []string{"", "minecraft:first_person", "minecraft:third_person", "minecraft:third_person_front", "minecraft:free", "minecraft:fixed_boom", "minecraft:follow_orbit"} {
			if cam == "" {
				cs = append(cs, "/camera @s clear")
			} else {
				cs = append(cs, "/camera @s set "+cam)
			}
			for _, sc := range []string{"locked_player_relative_strafe", "camera_relative", "camera_relative_strafe", "player_relative", "player_relative_strafe"} {
				cs = append(cs, "/controlscheme @s set "+sc)
			}
			cs = append(cs, "/aimassist @s set")
		}
		cs = append(cs, "/camera @s set minecraft:free", "/controlscheme @s set camera_relative", "/camera @s set minecraft:free", "/camera @s clear")
		for _, c := range cs {
			phase(c)
			cmd(c)
			stay(12)
		}
	}
	if on("copper") {
		ground()
		click := func(x, y, z, face int32, slot int32, cp mgl32.Vec3) {
			_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, InventorySlot: byte(slot), HotBarSlot: byte(slot), WindowID: 0})
			stay(2)
			mu.Lock()
			held := inv[int(slot)]
			mu.Unlock()
			fmt.Printf("[M %6d] ---- 使う slot=%d (%d,%d,%d) face=%d\n", ms(), slot, x, y, z, face)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: face, HotBarSlot: slot, Position: eye, ClickedPosition: cp,
				HeldItem: held, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			}})
			stay(10)
		}
		top := mgl32.Vec3{0.5, 1, 0.5}
		cmd("/clear @s")
		cmd("/give @s copper_chest 3")
		cmd("/give @s exposed_copper_chest 2")
		cmd("/give @s copper_golem_statue 3")
		cmd("/give @s honeycomb 4")
		cmd("/give @s iron_axe")
		cmd("/give @s chest 2")
		stay(80)
		if os.Getenv("KARO_COPPER_SET") != "" {
			cmd(fmt.Sprintf("/setblock %s copper_chest", at(2, 0, 0)))
			cmd(fmt.Sprintf("/setblock %s copper_golem_statue", at(4, 0, 3)))
			stay(10)
		}
		phase("銅のチェストを置く")
		click(bx+2, by-1, bz, 1, 0, top)
		phase("隣に少し錆びた銅のチェスト")
		click(bx+2, by-1, bz+1, 1, 1, top)
		phase("ふつうのチェストを反対の隣に")
		click(bx+2, by-1, bz-1, 1, 5, top)
		phase("銅のチェストを開ける（空の手 slot 8）")
		click(bx+2, by, bz, 4, 8, mgl32.Vec3{0, 0.5, 0.5})
		stay(10)
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: 1})
		stay(10)
		phase("ハニカムを銅のチェストに")
		click(bx+2, by, bz, 4, 3, mgl32.Vec3{0, 0.5, 0.5})
		stay(10)
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: 1})
		phase("斧で少し錆びた銅のチェストを")
		click(bx+2, by, bz+1, 4, 4, mgl32.Vec3{0, 0.5, 0.5})
		stay(10)
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: 1})
		phase("銅の像を置く")
		click(bx+4, by-1, bz+3, 1, 2, top)
		phase("像を空の手で使う ×5")
		for i := 0; i < 5; i++ {
			click(bx+4, by, bz+3, 4, 8, mgl32.Vec3{0, 0.5, 0.5})
		}
		phase("像をハニカムで")
		click(bx+4, by, bz+3, 4, 3, mgl32.Vec3{0, 0.5, 0.5})
		phase("像を斧で")
		click(bx+4, by, bz+3, 4, 4, mgl32.Vec3{0, 0.5, 0.5})
		phase("setblock で錆びた像・チェスト")
		cmd(fmt.Sprintf("/setblock %s oxidized_copper_golem_statue", at(4, 0, -3)))
		cmd(fmt.Sprintf("/setblock %s weathered_copper_chest", at(6, 0, 0)))
		stay(20)
	}
	phase("おわり")
	stay(20)
}
