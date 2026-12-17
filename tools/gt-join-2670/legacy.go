package main

// "legacy" モード（12/17 防具・左手が外せない件）: 手に持った防具を使って着る（ClickAir）とき、
// 本物のクライアントと同じく LegacyRequestID（負の偶数）と LegacySetItemSlots を付けて送ると、サーバーが何を返すか。
// そのあと、防具の枠を LegacyRequestID の番号で指して外せるか（本物のクライアントは返事が来るまでその番号で枠を指す）。
//   KARO_LEGACY=equipL,equip0,swapL,noslots,comb,place,offL（既定は全部）

import (
	"fmt"
	"os"
	"reflect"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func legacyTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) {
	var mu sync.Mutex
	names := map[int32]string{}
	for _, it := range gd.Items {
		names[int32(it.RuntimeID)] = it.Name
	}
	st := func(it protocol.ItemInstance) string {
		if it.Stack.NetworkID == 0 {
			return "空"
		}
		return fmt.Sprintf("%s×%d#%d", strings.TrimPrefix(names[it.Stack.NetworkID], "minecraft:"), it.Stack.Count, it.StackNetworkID)
	}
	phase := "準備"
	// 本物のクライアントの模型（12/16 の本番ログと PocketMine-MP の回避策から）:
	//  - 左手（窓 119）の InventorySlot は無視する
	//  - 届いた物が今の物と同じ中身なら、番号を書き換えない
	//  - 手で使って変えた枠は legacy の番号で覚える（useAirV が入れる）
	type cmEnt struct {
		it protocol.ItemInstance
		id int32
	}
	cm := map[string]cmEnt{}
	cmApply := func(k string, win uint32, it protocol.ItemInstance, viaSlot bool) {
		if viaSlot && win == 119 {
			return
		}
		if old, ok := cm[k]; ok && old.it.Stack.NetworkID != 0 && reflect.DeepEqual(old.it.Stack, it.Stack) {
			return
		}
		cm[k] = cmEnt{it, it.StackNetworkID}
	}
	respID := map[string]int32{}                // "入れ物:場所" → 最後の返事の番号
	items := map[string]protocol.ItemInstance{} // "窓:場所" → サーバーが送ってきた物
	lastResp := map[int32]uint8{}               // 要求 → 結果
	pos := gd.PlayerPosition
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		pf := func(f string, a ...any) { fmt.Printf("LG %s "+f+"\n", append([]any{phase}, a...)...) }
		switch p := pk.(type) {
		case *packet.InventorySlot:
			pf("InventorySlot 窓 %d 場所 %d %s", p.WindowID, p.Slot, st(p.NewItem))
			items[fmt.Sprintf("%d:%d", p.WindowID, p.Slot)] = p.NewItem
			cmApply(fmt.Sprintf("%d:%d", p.WindowID, p.Slot), p.WindowID, p.NewItem, true)
		case *packet.InventoryContent:
			var b []string
			for i, it := range p.Content {
				items[fmt.Sprintf("%d:%d", p.WindowID, i)] = it
				cmApply(fmt.Sprintf("%d:%d", p.WindowID, i), p.WindowID, it, false)
				if it.Stack.NetworkID != 0 {
					b = append(b, fmt.Sprintf("%d=%s", i, st(it)))
				}
			}
			pf("InventoryContent 窓 %d 数 %d 中身 %v", p.WindowID, len(p.Content), b)
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				var b []string
				for _, ci := range r.ContainerInfo {
					for _, sl := range ci.SlotInfo {
						b = append(b, fmt.Sprintf("[入れ物%d 場所%d:%d 数%d id%d 傷%d]", ci.Container.ContainerID, sl.Slot, sl.HotbarSlot, sl.Count, sl.StackNetworkID, sl.DurabilityCorrection))
						respID[fmt.Sprintf("%d:%d", ci.Container.ContainerID, sl.Slot)] = sl.StackNetworkID
					}
				}
				lastResp[r.RequestID] = r.Status
				pf("★返事 ItemStackResponse 要求 %d 結果 %d %v", r.RequestID, r.Status, b)
			}
		case *packet.MobEquipment:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				pf("MobEquipment（自分） 窓 %d 場所 %d %s", p.WindowID, p.InventorySlot, st(p.NewItem))
			}
		case *packet.MobArmourEquipment:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				pf("MobArmourEquipment（自分） 頭 %s 胴 %s 脚 %s 足 %s", st(p.Helmet), st(p.Chestplate), st(p.Leggings), st(p.Boots))
			}
		case *packet.UpdateBlock:
			pf("UpdateBlock %v", p.Position)
		case *packet.PlayerHotBar:
			pf("PlayerHotBar 選ぶ %d 窓 %d select=%v", p.SelectedHotBarSlot, p.WindowID, p.SelectHotBarSlot)
		case *packet.PlayerArmourDamage:
			pf("PlayerArmourDamage %+v", *p)
		case *packet.ContainerClose:
			pf("ContainerClose 窓 %d 種 %d server %v", p.WindowID, p.ContainerType, p.ServerSide)
		case *packet.ContainerOpen:
			pf("ContainerOpen 窓 %d 種 %d", p.WindowID, p.ContainerType)
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				pf("コマンドの返事 %s %v", m.Message, m.Parameters)
			}
		case *packet.Disconnect:
			pf("切断 %s", p.Message)
		}
	})
	want := os.Getenv("KARO_LEGACY")
	on := func(k string) bool {
		if want == "" {
			return true
		}
		for _, x := range strings.Split(want, ",") {
			if x == k {
				return true
			}
		}
		return false
	}
	tick := uint64(1000)
	input := func(flags ...int) {
		tick++
		pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		for _, f := range flags {
			pk.InputData.Set(f)
		}
		_ = conn.WritePacket(pk)
	}
	set := func(p string) {
		mu.Lock()
		phase = p
		mu.Unlock()
		fmt.Printf("LG ==== %s\n", p)
	}
	item := func(k string) protocol.ItemInstance {
		mu.Lock()
		defer mu.Unlock()
		return items[k]
	}
	wait := func(ms int) {
		for i := 0; i < ms/50; i++ {
			time.Sleep(50 * time.Millisecond)
			input()
		}
	}
	req := int32(-1)
	send := func(acts ...protocol.StackRequestAction) int32 {
		req -= 2
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: req, Actions: acts}}})
		return req
	}
	slot := func(c byte, s byte, id int32) protocol.StackRequestSlotInfo {
		return protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: c}, Slot: s, StackNetworkID: id}
	}
	take := func(n byte, a, b protocol.StackRequestSlotInfo) protocol.StackRequestAction {
		t := &protocol.TakeStackRequestAction{}
		t.Count, t.Source, t.Destination = n, a, b
		return t
	}
	place := func(n byte, a, b protocol.StackRequestSlotInfo) protocol.StackRequestAction {
		t := &protocol.PlaceStackRequestAction{}
		t.Count, t.Source, t.Destination = n, a, b
		return t
	}
	openInv := func() {
		_ = conn.WritePacket(&packet.Interact{ActionType: packet.InteractActionOpenInventory, TargetEntityRuntimeID: gd.EntityRuntimeID})
		wait(300)
	}
	closeInv := func() {
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: 0, ContainerType: 0xff})
		wait(500)
	}
	// 手の物（ホットバー hb）を何もない所へ使う。legacy != 0 なら LegacyRequestID と LegacySetItemSlots を付ける
	useAir := func(hb int, legacy int32, slots []protocol.LegacySetItemSlot) {
		held := item(fmt.Sprintf("0:%d", hb))
		d := protocol.UseItemTransactionData{
			LegacyRequestID: legacy,
			TriggerType:     protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(hb), HeldItem: held, Position: mgl32.Vec3(pos),
		}
		if legacy != 0 {
			d.LegacySetItemSlots = protocol.Option(slots)
		}
		tick++
		pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		pk.InputData.Set(packet.InputFlagPerformItemInteraction)
		pk.ItemInteractionData = protocol.Option(d)
		_ = conn.WritePacket(pk)
		fmt.Printf("LG %s > 使う（ClickAir）ホットバー %d 持つ物 %s legacy=%d slots=%v\n", phase, hb, st(held), legacy, slots)
	}
	predArmor := byte(1) // 先読みで着る防具の枠
	// 本物のクライアントに近い形: 手の枠の動き（古い物 → 新しい物）を付ける。armorAct なら防具の枠の動きも付ける
	useAirV := func(hb int, legacy int32, slots []protocol.LegacySetItemSlot, via30 bool, newHand protocol.ItemInstance, armorAct *protocol.InventoryAction) {
		held := item(fmt.Sprintf("0:%d", hb))
		acts := []protocol.InventoryAction{{
			SourceType: protocol.InventoryActionSourceContainer, WindowID: protocol.Option(int8(protocol.WindowIDInventory)),
			InventorySlot: uint32(hb), OldItem: held, NewItem: newHand,
		}}
		if armorAct != nil {
			acts = append(acts, *armorAct)
		}
		d := protocol.UseItemTransactionData{
			LegacyRequestID: legacy, Actions: acts,
			TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			ActionType: protocol.UseItemActionClickAir, HotBarSlot: int32(hb), HeldItem: held, Position: mgl32.Vec3(pos),
		}
		if legacy != 0 {
			d.LegacySetItemSlots = protocol.Option(slots)
		}
		if via30 {
			d2 := d
			d2.LegacyRequestID, d2.LegacySetItemSlots, d2.Actions = 0, protocol.Optional[[]protocol.LegacySetItemSlot]{}, nil
			pk := &packet.InventoryTransaction{LegacyRequestID: legacy, Actions: acts, TransactionData: &d2}
			if legacy != 0 {
				pk.LegacySetItemSlots = slots
			}
			_ = conn.WritePacket(pk)
		} else {
			tick++
			pk := &packet.PlayerAuthInput{Position: mgl32.Vec3(pos), Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
			pk.InputData.Set(packet.InputFlagPerformItemInteraction)
			pk.ItemInteractionData = protocol.Option(d)
			_ = conn.WritePacket(pk)
		}
		fmt.Printf("LG %s > 使う（ClickAir・動きつき・via30=%v）ホットバー %d 持つ物 %s legacy=%d slots=%v 動き %d 件\n", phase, via30, hb, st(held), legacy, slots, len(acts))
		// 模型: 一覧の枠は legacy の番号で覚える（防具の枠 = 持っていた物・手の枠 = 新しい手の物）
		if legacy != 0 {
			mu.Lock()
			for _, l := range slots {
				for _, sl := range l.Slots {
					switch l.ContainerID {
					case protocol.ContainerArmor:
						if sl == predArmor {
							cm[fmt.Sprintf("120:%d", sl)] = cmEnt{held, legacy}
						} else if e, ok := cm[fmt.Sprintf("120:%d", sl)]; ok {
							cm[fmt.Sprintf("120:%d", sl)] = cmEnt{e.it, legacy}
						}
					case protocol.ContainerHotBar, protocol.ContainerInventory, protocol.ContainerCombinedHotBarAndInventory:
						cm[fmt.Sprintf("0:%d", sl)] = cmEnt{newHand, legacy}
					}
				}
			}
			mu.Unlock()
		}
	}
	_ = useAirV
	ls := func(c byte, s ...byte) protocol.LegacySetItemSlot {
		return protocol.LegacySetItemSlot{ContainerID: c, Slots: s}
	}
	result := func(r int32) string {
		mu.Lock()
		defer mu.Unlock()
		if v, ok := lastResp[r]; ok {
			if v == 0 {
				return "通った"
			}
			return fmt.Sprintf("断られた(%d)", v)
		}
		return "返事なし"
	}
	// 胴の枠（入れ物 6 の 1）を番号 id で指してカーソルへ取り、戻す
	tryTake := func(label string, c byte, s byte, id int32) bool {
		openInv()
		r := send(take(1, slot(c, s, id), slot(protocol.ContainerCursor, 0, 0)))
		wait(500)
		res := result(r)
		fmt.Printf("LG %s 【%s】入れ物 %d/%d を番号 %d で外す → %s\n", phase, label, c, s, id, res)
		ok := res == "通った"
		if ok {
			// 戻す（カーソル → 元の枠。カーソルは今の要求の番号で指す）
			r2 := send(place(1, slot(protocol.ContainerCursor, 0, r), slot(c, s, 0)))
			wait(400)
			fmt.Printf("LG %s 　戻す → %s\n", phase, result(r2))
		}
		closeInv()
		return ok
	}
	cmKey := func(c byte, sl byte) string {
		switch c {
		case protocol.ContainerArmor:
			return fmt.Sprintf("120:%d", sl)
		case protocol.ContainerOffhand:
			return "119:0"
		}
		return fmt.Sprintf("0:%d", sl)
	}
	// クライアントの模型が覚えている番号で、枠の物をカーソルへ取って戻す。断られたら（送り直しを受けたあと）もう 1 回だけ試す。
	// 返す: 何回目で通ったか（0 = 2 回とも断られた）
	cmTake := func(label string, c byte, sl byte) int {
		k := cmKey(c, sl)
		for try := 1; try <= 3; try++ {
			mu.Lock()
			e := cm[k]
			sv := items[k]
			mu.Unlock()
			if e.it.Stack.NetworkID == 0 {
				fmt.Printf("LG %s 【%s】%s は模型では空（サーバー %s）\n", phase, label, k, st(sv))
				return -1
			}
			openInv()
			r := send(take(byte(e.it.Stack.Count), slot(c, sl, e.id), slot(protocol.ContainerCursor, 0, 0)))
			wait(500)
			res := result(r)
			fmt.Printf("LG %s 【%s】%d 回目: %s を模型の番号 %d（サーバーの番号 %d）で外す → %s\n", phase, label, try, k, e.id, sv.StackNetworkID, res)
			if res == "通った" {
				r2 := send(place(byte(e.it.Stack.Count), slot(protocol.ContainerCursor, 0, r), slot(c, sl, 0)))
				wait(400)
				mu.Lock()
				if id, ok := respID[fmt.Sprintf("%d:%d", c, sl)]; ok && lastResp[r2] == 0 {
					cm[k] = cmEnt{e.it, id}
				}
				mu.Unlock()
				fmt.Printf("LG %s 　戻す → %s\n", phase, result(r2))
				closeInv()
				return try
			}
			closeInv()
			wait(600)
		}
		return 0
	}
	_ = cmTake
	verdict := func(name string, n int) {
		v := "×ずっと断られる（外せない）"
		switch {
		case n == 1:
			v = "○ 1 回で通った"
		case n > 1:
			v = fmt.Sprintf("△ %d 回目で通った（%d 回戻された）", n, n-1)
		case n < 0:
			v = "－（空）"
		}
		fmt.Printf("LG 判定 %-28s %s\n", name, v)
	}
	_ = verdict
	go func() {
		wait(8000)
		cmd("/gamerule sendcommandfeedback true")
		cmd("/gamemode survival")
		if os.Getenv("KARO_LEGACY_NOTP") == "" {
			cmd("/tp @s 0 -60 0")
			pos = mgl32.Vec3{0.5, -58.38, 0.5}
		}
		wait(1500)
		_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: item("0:0"), InventorySlot: 0, HotBarSlot: 0, WindowID: 0})
		wait(300)
		legacy := int32(0)
		next := func() int32 { legacy -= 2; return legacy }

		if on("equipL") {
			set("equipL 手の鉄の胸当てを使って着る（legacy あり・枠 6/1 と 28/0）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)})
			wait(1500)
			fmt.Printf("LG %s 着たあと 120:1=%s 0:0=%s\n", phase, st(item("120:1")), st(item("0:0")))
			if !tryTake("legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("equip0") {
			set("equip0 手の鉄の胸当てを使って着る（legacy なし）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			useAir(0, 0, nil)
			wait(1500)
			fmt.Printf("LG %s 着たあと 120:1=%s 0:0=%s\n", phase, st(item("120:1")), st(item("0:0")))
			tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
		}
		if on("swapL") {
			set("swapL ダイヤの胸当てを着て、手のエリトラを使う（入れ替え・legacy あり）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.armor.chest 0 diamond_chestplate")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 elytra")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)})
			wait(1500)
			fmt.Printf("LG %s 入れ替えたあと 120:1=%s 0:0=%s\n", phase, st(item("120:1")), st(item("0:0")))
			if !tryTake("legacy の番号（胴）", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号（胴）", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
			if !tryTake("legacy の番号（手 28/0）", protocol.ContainerHotBar, 0, l) {
				tryTake("サーバーの番号（手 28/0）", protocol.ContainerHotBar, 0, item("0:0").StackNetworkID)
			}
		}
		if on("noslots") {
			set("noslots 着る（legacy あり・枠の一覧は空）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{})
			wait(1500)
			if !tryTake("legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("comb") {
			set("comb 着る（legacy あり・枠 6/1 と 12/0＝まとめた持ち物）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerCombinedHotBarAndInventory, 0)})
			wait(1500)
			if !tryTake("legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("armoronly") {
			set("armoronly 着る（legacy あり・枠 6/1 だけ）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1)})
			wait(1500)
			if !tryTake("legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("fail") {
			set("fail 着られない物（土）を legacy ありで使う（枠 6/1 と 28/0）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 dirt 5")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)})
			wait(1500)
			tryTake("legacy の番号（手 28/0）", protocol.ContainerHotBar, 0, l)
		}
		if on("totem") {
			set("totem 左手にトーテム・legacy 付きで手の胸当てを着る（枠に 34/1 も入れる）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 totem_of_undying")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0), ls(protocol.ContainerOffhand, 1)})
			wait(1500)
			if !tryTake("legacy の番号（左手 34/1）", protocol.ContainerOffhand, 1, l) {
				tryTake("サーバーの番号（左手 34/1）", protocol.ContainerOffhand, 1, item("119:0").StackNetworkID)
			}
		}
		if on("stale") {
			// 取り込んだあとの古い legacy の番号は、あとからでも通るか（本番: -3518 を何分もあとに使っている）
			set("stale 着てから別の要求を 3 つ挟み、古い legacy の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			cmd("/replaceitem entity @s slot.hotbar 3 dirt 8")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)})
			wait(1500)
			openInv()
			for i := 0; i < 3; i++ {
				r := send(take(1, slot(protocol.ContainerHotBar, 3, item("0:3").StackNetworkID), slot(protocol.ContainerCursor, 0, 0)))
				wait(300)
				r2 := send(place(1, slot(protocol.ContainerCursor, 0, r), slot(protocol.ContainerHotBar, byte(4+i), 0)))
				wait(300)
				fmt.Printf("LG %s 挟む要求 %d → %s / %d → %s\n", phase, r, result(r), r2, result(r2))
			}
			closeInv()
			if !tryTake("古い legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("resetsame") {
			set("resetsame 左手・胴に同じ物を 2 回入れ直す（番号は変わるか・何が届くか）")
			cmd("/clear @s")
			wait(800)
			set("resetsame 1回目 左手に盾")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			wait(1000)
			set("resetsame 2回目 左手に盾（同じ物）")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			wait(1000)
			set("resetsame 1回目 胴に鉄の胸当て")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			wait(1000)
			set("resetsame 2回目 胴に鉄の胸当て（同じ物）")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			wait(1000)
			set("resetsame 1回目 ホットバー2 に土")
			cmd("/replaceitem entity @s slot.hotbar 2 dirt 3")
			wait(1000)
			set("resetsame 2回目 ホットバー2 に土（同じ物）")
			cmd("/replaceitem entity @s slot.hotbar 2 dirt 3")
			wait(1000)
			fmt.Printf("LG %s 今の番号 119:0=%s 120:1=%s 0:2=%s\n", phase, st(item("119:0")), st(item("120:1")), st(item("0:2")))
		}
		if on("resetvar") {
			// 少しだけ違う物を入れ直したとき、番号は変わるか（BDS の決まりを見る）
			show := func(what string) {
				wait(1000)
				fmt.Printf("LG %s 【%s】119:0=%s 120:1=%s 0:2=%s\n", phase, what, st(item("119:0")), st(item("120:1")), st(item("0:2")))
			}
			set("resetvar")
			cmd("/clear @s")
			wait(800)
			cmd("/replaceitem entity @s slot.hotbar 2 dirt 3")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			show("はじめ")
			cmd("/replaceitem entity @s slot.hotbar 2 dirt 4")
			show("土を 3 → 4 個（数だけ違う）")
			cmd("/replaceitem entity @s slot.hotbar 2 dirt 4")
			show("土 4 個をもう 1 回（同じ）")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield 1 10")
			show("盾を傷 10 に（値が違う）")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield 1 10")
			show("盾 傷 10 をもう 1 回（同じ）")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			show("盾を傷なしに戻す")
			cmd(`/replaceitem entity @s slot.armor.chest 0 iron_chestplate 1 0 {"minecraft:keep_on_death":{}}`)
			show("胸当てに keep_on_death（NBT が違う）")
			cmd(`/replaceitem entity @s slot.armor.chest 0 iron_chestplate 1 0 {"minecraft:keep_on_death":{}}`)
			show("同じ胸当てをもう 1 回")
			cmd("/replaceitem entity @s slot.armor.chest 0 diamond_chestplate")
			show("胸当てをダイヤに（別の物）")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			show("胸当てを鉄に戻す")
			cmd("/replaceitem entity @s slot.armor.chest 0 air")
			show("胴を空に")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			show("胴に鉄の胸当て（空のあと）")
		}
		if on("mismatch") {
			set("mismatch クライアントが持ち物のずれを知らせる（InventoryMismatch）→ 全部の窓が届くか")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			wait(1500)
			fmt.Printf("LG %s > InventoryMismatch を送る\n", phase)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.MismatchTransactionData{}})
			wait(1500)
			fmt.Printf("LG %s > もう 2 回すぐ送る（1 秒に 1 回まで）\n", phase)
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.MismatchTransactionData{}})
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.MismatchTransactionData{}})
			wait(1500)
			fmt.Printf("LG %s > 終わり\n", phase)
		}
		if on("snow") {
			set("snow 雪玉を投げる（ClickAir・legacy あり・枠 28/0）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 snowball 8")
			wait(1200)
			l := next()
			useAir(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerHotBar, 0)})
			wait(1500)
			fmt.Printf("LG %s 投げたあと 0:0=%s\n", phase, st(item("0:0")))
			if !tryTake("legacy の番号（手 28/0）", protocol.ContainerHotBar, 0, l) {
				tryTake("サーバーの番号（手 28/0）", protocol.ContainerHotBar, 0, item("0:0").StackNetworkID)
			}
		}
		if on("eqtake") {
			// 画面から着て（ItemStackRequest）、その要求の番号で外す（ふつうの道の確かめ）
			set("eqtake 画面で着る（28/0→6/1）→ その要求の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1200)
			openInv()
			r := send(place(1, slot(protocol.ContainerHotBar, 0, item("0:0").StackNetworkID), slot(protocol.ContainerArmor, 1, 0)))
			wait(500)
			fmt.Printf("LG %s 画面で着る 要求 %d → %s\n", phase, r, result(r))
			r2 := send(take(1, slot(protocol.ContainerArmor, 1, r), slot(protocol.ContainerCursor, 0, 0)))
			wait(500)
			fmt.Printf("LG %s 要求の番号 %d で外す → %s\n", phase, r, result(r2))
			closeInv()
		}
		for _, v := range []struct {
			key   string
			via30 bool
			armor bool
			slots []protocol.LegacySetItemSlot
		}{
			{"wf30", true, false, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}},
			{"wfauth", false, false, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}},
			{"wf30a", true, true, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}},
			{"wfautha", false, true, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}},
			{"wf30armor", true, false, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1)}},
		} {
			if !on(v.key) {
				continue
			}
			set(v.key + " 動きつきで着る（via30=" + fmt.Sprint(v.via30) + "・防具の動き=" + fmt.Sprint(v.armor) + "）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1500)
			l := next()
			var aa *protocol.InventoryAction
			if v.armor {
				aa = &protocol.InventoryAction{SourceType: protocol.InventoryActionSourceContainer, WindowID: protocol.Option(int8(protocol.WindowIDArmour)), InventorySlot: 1, OldItem: protocol.ItemInstance{}, NewItem: item("0:0")}
			}
			useAirV(0, l, v.slots, v.via30, protocol.ItemInstance{}, aa)
			wait(1500)
			fmt.Printf("LG %s 着たあと 120:1=%s 0:0=%s\n", phase, st(item("120:1")), st(item("0:0")))
			if !tryTake("legacy の番号", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("wfnoslots") {
			set("wfnoslots 動きつき・枠の一覧なしで着る → legacy の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1500)
			l := next()
			useAirV(0, l, nil, true, protocol.ItemInstance{}, nil)
			wait(1500)
			if !tryTake("legacy の番号（一覧なし）", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
		}
		if on("wfother") {
			set("wfother 一覧に関係ない枠（頭 6/0）も入れる → 頭を legacy の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.armor.head 0 iron_helmet")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1500)
			l := next()
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 0, 1)}, true, protocol.ItemInstance{}, nil)
			wait(1500)
			if !tryTake("legacy の番号（変わっていない頭）", protocol.ContainerArmor, 0, l) {
				tryTake("サーバーの番号（頭）", protocol.ContainerArmor, 0, item("120:0").StackNetworkID)
			}
		}
		if on("wfswap") {
			set("wfswap ダイヤの胸当てを着て、手のエリトラを動きつきで使う（入れ替え）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.armor.chest 0 diamond_chestplate")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 elytra")
			wait(1500)
			l := next()
			worn := item("120:1")
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, worn, nil)
			wait(1500)
			fmt.Printf("LG %s 入れ替えたあと 120:1=%s 0:0=%s\n", phase, st(item("120:1")), st(item("0:0")))
			if !tryTake("legacy の番号（胴）", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号（胴）", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
			if !tryTake("legacy の番号（手 28/0）", protocol.ContainerHotBar, 0, l) {
				if !tryTake("legacy の番号（手 12/0）", protocol.ContainerCombinedHotBarAndInventory, 0, l) {
					tryTake("サーバーの番号（手 28/0）", protocol.ContainerHotBar, 0, item("0:0").StackNetworkID)
				}
			}
		}
		if on("wfreset") {
			set("wfreset 動きつきで着る → 同じ物を replaceitem → legacy の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1500)
			l := next()
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, protocol.ItemInstance{}, nil)
			wait(1200)
			cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
			wait(1200)
			if !tryTake("legacy の番号（同じ物を入れ直したあと）", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
			set("wfreset2 動きつきで着る → 別の legacy 取引（雪玉を投げる）→ 前の legacy の番号で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			cmd("/replaceitem entity @s slot.hotbar 1 snowball 8")
			wait(1500)
			l = next()
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, protocol.ItemInstance{}, nil)
			wait(1200)
			_ = conn.WritePacket(&packet.MobEquipment{EntityRuntimeID: gd.EntityRuntimeID, NewItem: item("0:1"), InventorySlot: 1, HotBarSlot: 1, WindowID: 0})
			wait(300)
			l2 := next()
			sb := item("0:1")
			sb2 := sb
			sb2.Stack.Count--
			useAirV(1, l2, []protocol.LegacySetItemSlot{ls(protocol.ContainerHotBar, 1)}, true, sb2, nil)
			wait(1200)
			fmt.Printf("LG %s 投げたあと 0:1=%s\n", phase, st(item("0:1")))
			if !tryTake("前の legacy の番号（胴）", protocol.ContainerArmor, 1, l) {
				tryTake("サーバーの番号", protocol.ContainerArmor, 1, item("120:1").StackNetworkID)
			}
			if !tryTake("legacy の番号（雪玉 28/1）", protocol.ContainerHotBar, 1, l2) {
				tryTake("サーバーの番号（雪玉 28/1）", protocol.ContainerHotBar, 1, item("0:1").StackNetworkID)
			}
		}
		if on("cm") {
			// ---- クライアントの模型での確かめ ----
			set("cm-equip 手で着る（legacy）→ 模型の番号（= legacy の番号）で外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1500)
			l := next()
			predArmor = 1
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, protocol.ItemInstance{}, nil)
			wait(1500)
			verdict("手で着た胸当てを外す", cmTake("胴", protocol.ContainerArmor, 1))

			set("cm-swap ダイヤの胸当てを着て、手のエリトラを使う（入れ替え・legacy）→ 胴と手を外す")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.armor.chest 0 diamond_chestplate")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 elytra")
			wait(1500)
			l = next()
			worn := item("120:1")
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, worn, nil)
			wait(1500)
			verdict("入れ替えたエリトラを外す", cmTake("胴", protocol.ContainerArmor, 1))
			verdict("入れ替えで手に来た胸当てを動かす", cmTake("手", protocol.ContainerHotBar, 0))

			set("cm-cancel スクリプトが itemUse を止める → 手で着ようとする（着られない）")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			cmd("/scriptevent test:inv cancelon")
			wait(1500)
			l = next()
			predArmor = 1
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, protocol.ItemInstance{}, nil)
			wait(1500)
			mu.Lock()
			fmt.Printf("LG %s 模型: 胴 %s（番号 %d）手 %s／サーバー: 胴 %s 手 %s\n", phase, st(cm["120:1"].it), cm["120:1"].id, st(cm["0:0"].it), st(items["120:1"]), st(items["0:0"]))
			okc := reflect.DeepEqual(cm["120:1"].it.Stack, items["120:1"].Stack) && reflect.DeepEqual(cm["0:0"].it.Stack, items["0:0"].Stack)
			mu.Unlock()
			if okc {
				fmt.Printf("LG 判定 %-28s ○ 止められたあと、画面がサーバーと同じ\n", "cancel 見た目")
			} else {
				fmt.Printf("LG 判定 %-28s ×止められたあと、画面がサーバーと違う（着たままに見える）\n", "cancel 見た目")
			}
			verdict("cancel 手の胸当てを動かす", cmTake("手", protocol.ContainerHotBar, 0))
			cmd("/scriptevent test:inv canceloff")
			wait(800)

			prep := func() {
				cmd("/clear @s")
				cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
				cmd("/replaceitem entity @s slot.armor.chest 0 iron_chestplate")
				cmd("/replaceitem entity @s slot.armor.head 0 iron_helmet")
				cmd("/replaceitem entity @s slot.hotbar 2 diamond_sword")
				cmd("/replaceitem entity @s slot.inventory 3 dirt 20")
				wait(1800)
			}
			for _, m := range []struct{ mode, label string }{
				{"reoff", "スクリプトが左手に同じ物を入れ直す"},
				{"lockunlock", "全品にロックを付けて外す（同じ tick）"},
				{"lock", "全品にロックを付ける"},
				{"unlock", "（続き）全品のロックを外す"},
				{"dp", "動的プロパティだけ書き換えて入れ直す（1 回目）"},
				{"dp", "動的プロパティだけ書き換えて入れ直す（2 回目・続き）"},
				{"restore", "全部消して同じ物を入れ直す（同じ tick・鯖移動の復元）"},
				{"restore2", "全部消して 6 tick 後に入れ直す"},
				{"newoff", "左手を別の物（トーテム）に替える"},
				{"clearoff", "左手を空にする"},
			} {
				if m.mode != "unlock" && !strings.Contains(m.label, "続き") {
					prep()
				}
				set("cm-" + m.mode + " " + m.label)
				cmd("/scriptevent test:inv " + m.mode)
				wait(1500)
				mu.Lock()
				fmt.Printf("LG %s 模型: 左手 %s（番号 %d）／サーバー: 左手 %s\n", phase, st(cm["119:0"].it), cm["119:0"].id, st(items["119:0"]))
				same := reflect.DeepEqual(cm["119:0"].it.Stack, items["119:0"].Stack)
				mu.Unlock()
				if !same {
					fmt.Printf("LG 判定 %-28s ×左手の見た目がサーバーと違う\n", m.mode+" 左手の見た目")
				} else {
					fmt.Printf("LG 判定 %-28s ○ 左手の見た目がサーバーと同じ\n", m.mode+" 左手の見た目")
				}
				if m.mode == "lock" {
					continue
				}
				verdict(m.mode+" 左手を外す", cmTake("左手", protocol.ContainerOffhand, 1))
				verdict(m.mode+" 胴を外す", cmTake("胴", protocol.ContainerArmor, 1))
				verdict(m.mode+" 剣（ホットバー2）", cmTake("剣", protocol.ContainerHotBar, 2))
				verdict(m.mode+" 土（持ち物12）", cmTake("土", protocol.ContainerInventory, 12))
			}
		}
		if on("resume") {
			// 入口つきで動かす（runres.sh が途中で本体へ USR1 を送る = 止めずに入れ替え）。入れ替えの前に着て・持って、あとで外す
			set("resume-前 手で着る（legacy）・左手に盾・剣・土")
			cmd("/clear @s")
			cmd("/replaceitem entity @s slot.weapon.offhand 0 shield")
			cmd("/replaceitem entity @s slot.armor.head 0 iron_helmet")
			cmd("/replaceitem entity @s slot.hotbar 2 diamond_sword")
			cmd("/replaceitem entity @s slot.inventory 3 dirt 20")
			cmd("/replaceitem entity @s slot.weapon.mainhand 0 iron_chestplate")
			wait(1800)
			l := next()
			predArmor = 1
			useAirV(0, l, []protocol.LegacySetItemSlot{ls(protocol.ContainerArmor, 1), ls(protocol.ContainerHotBar, 0)}, true, protocol.ItemInstance{}, nil)
			wait(1500)
			fmt.Println("LG RESUME-READY")
			wait(16000)
			set("resume-後 入れ替えのあとで外す")
			mu.Lock()
			for _, k := range []string{"119:0", "120:0", "120:1", "0:2", "0:12"} {
				fmt.Printf("LG %s %s 模型 %s（番号 %d）／サーバー %s\n", phase, k, st(cm[k].it), cm[k].id, st(items[k]))
			}
			mu.Unlock()
			verdict("入れ替え後 胴（手で着た）", cmTake("胴", protocol.ContainerArmor, 1))
			verdict("入れ替え後 頭", cmTake("頭", protocol.ContainerArmor, 0))
			verdict("入れ替え後 左手", cmTake("左手", protocol.ContainerOffhand, 1))
			verdict("入れ替え後 剣（ホットバー2）", cmTake("剣", protocol.ContainerHotBar, 2))
			verdict("入れ替え後 土（持ち物12）", cmTake("土", protocol.ContainerInventory, 12))
		}
		fmt.Println("LG DONE")
	}()
}
