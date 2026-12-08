package main

// "pick" モード: 選ぶ（ピック・真ん中クリック）の試験。BDS（KARO_RAKNET=1）と karo-server の両方に入って見比べる。
//
//	ブロック: KARO_PICK_LIST（1 行 1 ブロック。/setblock に渡す形）を 1 つずつ置き、持ち物を空にして BlockPickRequest を送る。
//	          返ってきた持ち物（InventorySlot・InventoryContent）を「PICK B <ブロック> → <アイテム>:<meta>」で書く。
//	額縁: 額縁にダイヤを入れて選ぶ・空の輝く額縁を選ぶ。
//	エンティティ: KARO_PICK_MOBS（, 区切り。/summon に渡す名前）を出して ActorPickRequest。絵画は絵画のアイテムを壁に使って出す。
//	サバイバル: 持ち物の 5 番（ホットバーの外）にレッドストーン、手にしている 0 番に土 → レッドストーンの線を選ぶ（持ち替えの仕方）。
//
// 置く場所は KARO_PICK_BASE（x,y,z。既定は出現地点の 3 つ下）。

import (
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func pickTest(conn *minecraft.Conn, gd minecraft.GameData, cmd func(string)) {
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	ids := map[string]int32{}
	for _, it := range gd.Items {
		ids[it.Name] = int32(it.RuntimeID)
	}
	base := gd.PlayerPosition
	bx, by, bz := int32(base.X()), int32(base.Y()-1.62)-3, int32(base.Z())
	if v := os.Getenv("KARO_PICK_BASE"); v != "" {
		fmt.Sscanf(v, "%d,%d,%d", &bx, &by, &bz)
	}
	var mu sync.Mutex
	var got []string
	var unique = map[string]int64{} // 種類 → 最後に出た unique id
	var lastType string
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		desc := func(st protocol.ItemStack) string {
			if st.NetworkID == 0 {
				return "air"
			}
			n := strings.TrimPrefix(names[st.NetworkID], "minecraft:")
			s := fmt.Sprintf("%s:%d×%d", n, st.MetadataValue, st.Count)
			if len(st.NBTData) > 0 {
				s += fmt.Sprintf(" nbt=%v", st.NBTData)
			}
			return s
		}
		switch p := pk.(type) {
		case *packet.InventorySlot:
			if p.WindowID == 0 {
				got = append(got, fmt.Sprintf("slot%d=%s", p.Slot, desc(p.NewItem.Stack)))
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				var xs []string
				for i, c := range p.Content {
					if c.Stack.NetworkID != 0 {
						xs = append(xs, fmt.Sprintf("%d=%s", i, desc(c.Stack)))
					}
				}
				got = append(got, "content["+strings.Join(xs, " ")+"]")
			}
		case *packet.GUIDataPickItem:
			got = append(got, fmt.Sprintf("gui(%q,%q,%d)", p.ItemName, p.ItemEffects, p.HotBarSlot))
		case *packet.PlayerHotBar:
			got = append(got, fmt.Sprintf("hotbar%d", p.SelectedHotBarSlot))
		case *packet.MobEquipment:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				got = append(got, fmt.Sprintf("equip%d=%s", p.HotBarSlot, desc(p.NewItem.Stack)))
			}
		case *packet.AddActor:
			unique[p.EntityType] = p.EntityUniqueID
			lastType = p.EntityType
		case *packet.BlockActorData:
			fmt.Printf("  BE %v %v\n", p.Position, p.NBTData)
		case *packet.MovePlayer:
			if os.Getenv("KARO_PICK_DEBUG") != "" && p.EntityRuntimeID == gd.EntityRuntimeID {
				fmt.Printf("  MovePlayer %v mode %d\n", p.Position, p.Mode)
			}
		case *packet.CorrectPlayerMovePrediction:
			if os.Getenv("KARO_PICK_DEBUG") != "" {
				fmt.Printf("  Correct %v\n", p.Position)
			}
		case *packet.Text:
			if os.Getenv("KARO_PICK_DEBUG") != "" {
				fmt.Printf("  Text %v %v\n", p.Message, p.Parameters)
			}
		case *packet.CommandOutput:
			if os.Getenv("KARO_PICK_DEBUG") != "" {
				for _, m := range p.OutputMessages {
					fmt.Printf("  Cmd %v %v %v\n", m.Success, m.Message, m.Parameters)
				}
			}
		case *packet.AddPainting:
			unique["minecraft:painting"] = p.EntityUniqueID
		}
	})
	take := func() []string {
		mu.Lock()
		defer mu.Unlock()
		g := got
		got = nil
		return g
	}
	tick := uint64(7000)
	stand := mgl32.Vec3{float32(bx) + 0.5, float32(by) + 1 + 1.62, float32(bz) - 1.5}
	at := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: stand, Tick: tick, Pitch: 40, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
	}
	wait := func(ms int) {
		for i := 0; i < ms/50; i++ {
			at()
			time.Sleep(50 * time.Millisecond)
		}
	}
	// 持ち替え（BDS は手の物が合わないと受け取らないので、持っている物も付ける）
	holdItem := func(slot byte, item string, n uint16) {
		st := protocol.ItemInstance{}
		if item != "" {
			st.Stack = protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: ids["minecraft:"+item]}, Count: n}
		}
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: st, InventorySlot: slot, HotBarSlot: slot, WindowID: 0})
	}
	hold := func(slot byte) { holdItem(slot, "", 0) }
	p := protocol.BlockPos{bx, by, bz}
	time.Sleep(1500 * time.Millisecond)
	cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", stand[0], stand[1]-1.62, stand[2]))
	cmd("/gamemode creative")
	cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx-3, by-1, bz-3, bx+3, by-1, bz+3))
	cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx-3, by, bz-3, bx+3, by+3, bz+3))
	wait(1500)
	if os.Getenv("KARO_PICK_AIR_FIRST") != "" {
		// 全ブロック走査用: 石の囲い（中は 5×5×5。水・溶岩が出ても外へ流れない）。立つ所は中
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone hollow", bx-3, by-1, bz-3, bx+3, by+5, bz+3))
		wait(500)
	}
	hold(0)
	pw := 400
	if v := os.Getenv("KARO_PICK_WAIT"); v != "" {
		fmt.Sscanf(v, "%d", &pw)
	}
	pickBlock := func(label string, nbt bool) {
		_ = conn.WritePacket(&packet.BlockPickRequest{Position: p, AddBlockNBT: nbt, HotBarSlot: 0})
		if os.Getenv("KARO_PICK_AIR_FIRST") != "" {
			// 返事が来るまで待つ（遅い返事を次のブロックの物と取り違えない）。来なければ pw まで
			for i := 0; i < pw/50; i++ {
				at()
				time.Sleep(50 * time.Millisecond)
				mu.Lock()
				n := len(got)
				mu.Unlock()
				if n > 0 {
					wait(150)
					break
				}
			}
		} else {
			wait(pw)
		}
		fmt.Printf("PICK B %s → %s\n", label, strings.Join(take(), " "))
	}
	// ブロック
	if f := os.Getenv("KARO_PICK_LIST"); f != "" {
		b, _ := os.ReadFile(f)
		for _, line := range strings.Split(string(b), "\n") {
			line = strings.TrimSpace(line)
			if line == "" || strings.HasPrefix(line, "#") {
				continue
			}
			if os.Getenv("KARO_PICK_AIR_FIRST") != "" {
				// 置けなかったブロックが前のブロックの結果を引き継がないよう、先に空気にする（tools/build-all の全ブロック走査）
				// 立て直す（位置・中身を空気に）。囲いの中なので、水が出ても流れ出ない
				cmd(fmt.Sprintf("/tp @s %.2f %.2f %.2f", stand[0], stand[1]-1.62, stand[2]))
				if os.Getenv("KARO_PICK_NO_CLEAR") == "" {
					cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx-2, by, bz-2, bx+2, by+4, bz+2))
				}
				// 支え（上と東西南北に石）。ボタン・看板・壁の扇などが、置いた直後に落ちて何も返らなくなるのを防ぐ
				for _, d := range [][3]int32{{0, 1, 0}, {1, 0, 0}, {-1, 0, 0}, {0, 0, 1}, {0, 0, -1}} {
					cmd(fmt.Sprintf("/setblock %d %d %d stone", bx+d[0], by+d[1], bz+d[2]))
				}
				wait(100)
			}
			cmd(fmt.Sprintf("/setblock %d %d %d %s", bx, by, bz, line))
			cmd("/clear @s")
			wait(250 + (pw-400)/2)
			take()
			pickBlock(line, false)
		}
	}
	// 額縁: 南の面（石の北側）に付ける。石 (bx,by,bz+1)
	if os.Getenv("KARO_PICK_FRAME") != "" {
		cmd(fmt.Sprintf("/setblock %d %d %d stone", bx, by, bz+1))
		cmd(fmt.Sprintf("/setblock %d %d %d frame [\"facing_direction\"=2]", bx, by, bz))
		cmd("/gamemode survival")
		cmd("/clear @s")
		cmd("/give @s diamond 1")
		wait(500)
		holdItem(0, "diamond", 1)
		wait(200)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess, BlockPosition: p, BlockFace: 2, HotBarSlot: 0,
			ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, Position: stand,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: ids["minecraft:diamond"]}, Count: 1}},
		}})
		wait(500)
		cmd("/gamemode creative")
		hold(0)
		cmd("/clear @s")
		wait(400)
		take()
		pickBlock("frame(ダイヤ入り)", false)
		cmd("/clear @s")
		wait(300)
		take()
		pickBlock("frame(ダイヤ入り・NBT)", true)
		cmd(fmt.Sprintf("/setblock %d %d %d glow_frame [\"facing_direction\"=2]", bx, by, bz))
		cmd("/clear @s")
		wait(400)
		take()
		pickBlock("glow_frame(空)", false)
	}
	// 入れ物の中身（NBT つき）
	if os.Getenv("KARO_PICK_CHEST") != "" {
		cmd(fmt.Sprintf("/setblock %d %d %d chest", bx, by, bz))
		cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 diamond 5", bx, by, bz))
		cmd("/clear @s")
		wait(400)
		take()
		pickBlock("chest(ダイヤ5・NBT)", true)
		cmd("/clear @s")
		wait(300)
		take()
		pickBlock("chest(ダイヤ5)", false)
	}
	// エンティティ
	pickEnt := func(label string, uid int64) {
		cmd("/clear @s")
		wait(300)
		take()
		_ = conn.WritePacket(&packet.ActorPickRequest{EntityUniqueID: uid, HotBarSlot: 0, WithData: false})
		wait(400)
		fmt.Printf("PICK E %s → %s\n", label, strings.Join(take(), " "))
	}
	if v := os.Getenv("KARO_PICK_MOBS"); v != "" {
		cmd(fmt.Sprintf("/setblock %d %d %d air", bx, by, bz+1))
		for _, m := range strings.Split(v, ",") {
			mu.Lock()
			lastType = ""
			mu.Unlock()
			cmd(fmt.Sprintf("/summon %s %d %d %d", m, bx, by, bz+2))
			wait(600)
			mu.Lock()
			ty := lastType
			uid := unique[ty]
			mu.Unlock()
			if ty == "" {
				fmt.Printf("PICK E %s → 出なかった\n", m)
				continue
			}
			pickEnt(m+"("+ty+")", uid)
			cmd(fmt.Sprintf("/kill @e[type=%s]", strings.SplitN(m, " ", 2)[0]))
			wait(300)
		}
	}
	// 絵画: 石 (bx,by,bz+1) の北の面に絵画を使う
	if os.Getenv("KARO_PICK_PAINTING") != "" {
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d stone", bx-1, by, bz+1, bx+1, by+2, bz+1))
		cmd(fmt.Sprintf("/setblock %d %d %d air", bx, by, bz))
		cmd("/gamemode survival")
		cmd("/clear @s")
		cmd("/give @s painting 1")
		wait(500)
		holdItem(0, "painting", 1)
		wait(200)
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess, BlockPosition: protocol.BlockPos{bx, by + 1, bz + 1}, BlockFace: 2, HotBarSlot: 0,
			ClickedPosition: mgl32.Vec3{0.5, 0.5, 0}, Position: stand,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: ids["minecraft:painting"]}, Count: 1}},
		}})
		wait(800)
		cmd("/gamemode creative")
		hold(0)
		mu.Lock()
		uid, ok := unique["minecraft:painting"]
		mu.Unlock()
		if ok {
			pickEnt("painting", uid)
		} else {
			fmt.Println("PICK E painting → 出なかった")
		}
	}
	// サバイバルの持ち替え
	if os.Getenv("KARO_PICK_SURV") != "" {
		cmd("/gamemode survival")
		cmd(fmt.Sprintf("/fill %d %d %d %d %d %d air", bx-1, by, bz, bx+1, by+2, bz+2))
		cmd(fmt.Sprintf("/setblock %d %d %d redstone_wire", bx, by, bz))
		cmd("/clear @s")
		cmd("/replaceitem entity @s slot.hotbar 0 dirt 4")
		cmd("/replaceitem entity @s slot.inventory 5 redstone 3")
		wait(600)
		holdItem(0, "dirt", 4)
		wait(300)
		take()
		pickBlock("survival: 手=土(0)・redstone は inventory 5", false)
		cmd("/replaceitem entity @s slot.hotbar 0 dirt 4")
		cmd("/replaceitem entity @s slot.hotbar 4 redstone 2")
		cmd("/replaceitem entity @s slot.inventory 5 air")
		wait(500)
		holdItem(0, "dirt", 4)
		wait(300)
		take()
		pickBlock("survival: redstone は hotbar 4", false)
		cmd("/clear @s")
		cmd("/replaceitem entity @s slot.hotbar 0 dirt 4")
		wait(500)
		holdItem(0, "dirt", 4)
		wait(300)
		take()
		pickBlock("survival: 持っていない", false)
		cmd("/gamemode creative")
		cmd("/clear @s")
		for i := 0; i < 9; i++ {
			cmd(fmt.Sprintf("/replaceitem entity @s slot.hotbar %d dirt", i))
		}
		wait(500)
		holdItem(3, "dirt", 1)
		wait(300)
		take()
		_ = conn.WritePacket(&packet.BlockPickRequest{Position: p, HotBarSlot: 3})
		wait(400)
		fmt.Printf("PICK B creative: ホットバー満杯・手 3 → %s\n", strings.Join(take(), " "))
		// 手 3 は土・1 と 6 が空
		cmd("/clear @s")
		for i := 0; i < 9; i++ {
			if i != 1 && i != 6 {
				cmd(fmt.Sprintf("/replaceitem entity @s slot.hotbar %d dirt", i))
			}
		}
		wait(500)
		holdItem(3, "dirt", 1)
		wait(300)
		take()
		_ = conn.WritePacket(&packet.BlockPickRequest{Position: p, HotBarSlot: 3})
		wait(400)
		fmt.Printf("PICK B creative: 1 と 6 が空・手 3 → %s\n", strings.Join(take(), " "))
		// サバイバル: 手 3 は土・空き無し・redstone は inventory 5
		cmd("/gamemode survival")
		cmd("/replaceitem entity @s slot.hotbar 1 dirt")
		cmd("/replaceitem entity @s slot.hotbar 6 dirt")
		cmd("/replaceitem entity @s slot.inventory 5 redstone 7")
		wait(500)
		holdItem(3, "dirt", 1)
		wait(300)
		take()
		_ = conn.WritePacket(&packet.BlockPickRequest{Position: p, HotBarSlot: 3})
		wait(400)
		fmt.Printf("PICK B survival: ホットバー満杯・手 3・redstone は inventory 5 → %s\n", strings.Join(take(), " "))
	}
	fmt.Println("PICK 終わり")
}
