package main

// karo だけのイベント（容器・ホッパー。担当 B）の試験。
//   kevcont: 試験用パック（tools/gt-join/script-pack/KaroScriptKB）を入れたワールドで、
//            樽を開く → before で止めて開かない（ContainerOpen が来ない）、チェストを開く → 開く（before・after）、
//            チェストのダイヤを取る → containerItemMove の before で止めて要求が失敗・中身が残る、エメラルドを取る → 通る（after も）、
//            範囲の中のホッパー → hopperItemMove が出る・ダイヤは止めて動かない、範囲の外のホッパー → 動くがイベントは出ない、を確かめる。
//   走らせ方: script-pack/run.sh 40 kevcont pack:08abb50f-2f20-4728-b25a-18b3f0345897

import (
	"fmt"
	"math"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kevContTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
	var mu sync.Mutex
	var opens []*packet.ContainerOpen
	content := map[byte][]protocol.ItemInstance{}
	resp := map[int32]uint8{}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.ContainerOpen:
			opens = append(opens, p)
		case *packet.InventoryContent:
			if p.WindowID != 0 && p.WindowID < 100 {
				content[byte(p.WindowID)] = p.Content
			}
		case *packet.ItemStackResponse:
			for _, r := range p.Responses {
				resp[r.RequestID] = r.Status
			}
		}
	})
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		time.Sleep(200 * time.Millisecond)
	}
	mark := 0
	setMark := func() {
		g.mu.Lock()
		mark = len(g.texts)
		g.mu.Unlock()
	}
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:kb") {
				continue
			}
			all := true
			for _, s := range subs {
				if !strings.Contains(t, s) {
					all = false
					break
				}
			}
			if all {
				return true
			}
		}
		return false
	}
	seenIn := func(secs float64, subs ...string) bool { return g.wait(secs, func() bool { return has(subs...) }) }
	seen := func(subs ...string) bool { return seenIn(4, subs...) }
	nOpens := func() int {
		mu.Lock()
		defer mu.Unlock()
		return len(opens)
	}
	reqID := int32(-1)
	// 開いている窓の slot から手（カーソル）へ取る。返すのは要求の番号
	take := func(win byte, slot byte, count byte) int32 {
		mu.Lock()
		var sid int32
		if c := content[win]; int(slot) < len(c) {
			sid = c[slot].StackNetworkID
		}
		mu.Unlock()
		reqID -= 2
		a := &protocol.TakeStackRequestAction{}
		a.Count = count
		a.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerLevelEntity}, Slot: slot, StackNetworkID: sid}
		a.Destination = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCursor}, Slot: 0, StackNetworkID: 0}
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{a}}}})
		time.Sleep(400 * time.Millisecond)
		return reqID
	}
	status := func(id int32) (uint8, bool) {
		mu.Lock()
		defer mu.Unlock()
		s, ok := resp[id]
		return s, ok
	}

	go func() {
		defer g.done()
		g.result(seenIn(10, "ready true"), "globalThis.karo がある（KaroScriptKB）")
		feet := gd.PlayerPosition.Sub(mgl32.Vec3{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		home := mgl32.Vec3{float32(fx) + 0.5, float32(fy), float32(fz) + 0.5}
		g.stand(home)
		g.try("/gamemode creative @s")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-8, fy-1, fz-8, fx+14, fy-1, fz+8))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-8, fy, fz-8, fx+14, fy+5, fz+8))
		g.try("/clear @s")
		g.sleep(0.5)

		// ---- containerOpen: 樽は止める・チェストは開く ----
		bx, cx := fx+2, fx-2
		g.try(fmt.Sprintf("/setblock %d %d %d barrel", bx, fy, fz))
		g.try(fmt.Sprintf("/setblock %d %d %d chest", cx, fy, fz))
		g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 diamond 5", cx, fy, fz))
		g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 1 emerald 3", cx, fy, fz))
		g.sleep(0.3)
		setMark()
		n0 := nOpens()
		g.clickBlock(bx, fy, fz, 1, 8)
		g.result(seen("openB minecraft:barrel cancel=true"), "karo.beforeEvents.containerOpen（樽・cancel）")
		g.sleep(0.8)
		g.result(nOpens() == n0 && !has("open minecraft:barrel minecraft:barrel"), "止めた樽は開かない（ContainerOpen も after も無い）")
		setMark()
		g.clickBlock(cx, fy, fz, 1, 8)
		g.result(seen("openB minecraft:chest cancel=false"), "containerOpen の before（チェスト・止めない）")
		g.result(seen("open minecraft:chest minecraft:chest"), "karo.afterEvents.containerOpen（チェスト）")
		g.wait(2, func() bool { return nOpens() > n0 })
		mu.Lock()
		var win byte
		if len(opens) > n0 {
			win = opens[len(opens)-1].WindowID
		}
		mu.Unlock()
		g.result(win != 0, fmt.Sprintf("チェストの ContainerOpen が来た（窓 %d）", win))

		// ---- containerItemMove: ダイヤは止める・エメラルドは通る ----
		setMark()
		id := take(win, 0, 5)
		g.result(seen("moveB container:0->cursor:0 minecraft:diamondx5 minecraft:chest cancel=true"), "karo.beforeEvents.containerItemMove（チェスト 0 → カーソル・ダイヤ 5・cancel）")
		g.wait(2, func() bool { _, ok := status(id); return ok })
		st, ok := status(id)
		g.result(ok && st != protocol.ItemStackResponseStatusOK, fmt.Sprintf("止めた要求は失敗で返る（status %d）", st))
		g.result(!has("move container:0->cursor:0 minecraft:diamond"), "止めた動きの after は出ない")
		chat(fmt.Sprintf("!count %d %d %d", cx, fy, fz))
		g.result(seen(fmt.Sprintf("count %d 0=minecraft:diamondx5,1=minecraft:emeraldx3", cx)), "チェストのダイヤは残る")
		setMark()
		id = take(win, 1, 3)
		g.result(seen("moveB container:1->cursor:0 minecraft:emeraldx3 minecraft:chest cancel=false"), "containerItemMove の before（エメラルド・止めない）")
		g.result(seen("move container:1->cursor:0 minecraft:emeraldx3 minecraft:chest"), "karo.afterEvents.containerItemMove（エメラルド 3）")
		g.wait(2, func() bool { _, ok := status(id); return ok })
		st, ok = status(id)
		g.result(ok && st == protocol.ItemStackResponseStatusOK, "止めない要求は通る")
		chat(fmt.Sprintf("!count %d %d %d", cx, fy, fz))
		g.result(seen(fmt.Sprintf("count %d 0=minecraft:diamondx5", cx)) && !has("1=minecraft:emerald"), "チェストからエメラルドが出た")
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: win})
		g.sleep(0.5)

		// ---- hopperItemMove: 範囲の中（A）だけ出る・ダイヤは止める。範囲の外（B）は動くが出ない ----
		ax, hx, hz := fx+6, fx+10, fz+3
		chat(fmt.Sprintf("!hreg %d %d %d %d %d %d", ax, fy, hz, ax+1, fy+1, hz+1))
		g.result(seen("hreg hop"), "karo.regions に hop（ホッパー A だけ）")
		setMark()
		g.try(fmt.Sprintf("/setblock %d %d %d chest", ax, fy+1, hz))
		g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 emerald 2", ax, fy+1, hz))
		g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 1 diamond 2", ax, fy+1, hz))
		g.try(fmt.Sprintf("/setblock %d %d %d chest", hx, fy+1, hz))
		g.try(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 emerald 2", hx, fy+1, hz))
		g.try(fmt.Sprintf("/setblock %d %d %d hopper", ax, fy, hz))
		g.try(fmt.Sprintf("/setblock %d %d %d hopper", hx, fy, hz))
		g.result(seenIn(6, fmt.Sprintf("hop %d block@%d->block@%d minecraft:emeraldx1 [hop]", ax, ax, ax)), "karo.afterEvents.hopperItemMove（範囲の中のホッパー A がチェストから取った・regionIds）")
		g.result(seenIn(6, fmt.Sprintf("hopB %d block@%d->block@%d minecraft:diamondx1 cancel=true", ax, ax, ax)), "hopperItemMove の before（ダイヤ・cancel）")
		g.sleep(2)
		chat(fmt.Sprintf("!count %d %d %d", ax, fy, hz))
		g.result(seen(fmt.Sprintf("count %d 0=minecraft:emeraldx2", ax)) && !has(fmt.Sprintf("count %d 0=minecraft:emeraldx2,", ax)), "ホッパー A はエメラルド 2 だけ（ダイヤは動かない）")
		chat(fmt.Sprintf("!count %d %d %d", ax, fy+1, hz))
		g.result(seen(fmt.Sprintf("count %d 1=minecraft:diamondx2", ax)), "A の上のチェストにダイヤが残る")
		chat(fmt.Sprintf("!count %d %d %d", hx, fy, hz))
		g.result(seen(fmt.Sprintf("count %d 0=minecraft:emeraldx2", hx)), "範囲の外のホッパー B も動いた")
		g.result(!has(fmt.Sprintf("hop %d ", hx)) && !has(fmt.Sprintf("hopB %d ", hx)), "範囲の外のホッパー B のイベントは出ない")
	}()
}
