package main

// karo だけのイベントの担当 D（文字・コマンド）の試験。
//   kevtext: 試験用パック（tools/gt-join/script-pack/KaroScriptKD）を入れたワールドで、看板の文字（signChange）・
//            本と羽ペン（bookEdit）・コマンド（commandRun）を起こし、パックが「KT:kd」で返す文字を確かめる。
//   走らせ方: script-pack/run.sh 40 kevtext pack:d14d898e-43ab-4721-ac0b-e103bcdbf828

import (
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kevTextTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	g := newGx(conn, gd, name)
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
	// 「KT:kd」で始まり subs を全部含む文字（mark より後。g.mu を持って呼ぶ）
	has := func(subs ...string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:kd") {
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
	// KT:kd でない文字（/say の返事など）に s があるか
	plain := func(s string) bool {
		for _, t := range g.texts[mark:] {
			if !strings.Contains(t, "KT:kd") && strings.Contains(t, s) {
				return true
			}
		}
		return false
	}
	seen := func(subs ...string) bool { return g.wait(4, func() bool { return has(subs...) }) }
	never := func(secs float64, f func() bool) bool { g.sleep(secs); g.mu.Lock(); defer g.mu.Unlock(); return !f() }

	go func() {
		defer g.done()
		g.result(g.wait(10, func() bool { return has("ready function function function") }), "karo.beforeEvents の signChange・bookEdit・commandRun がある")
		feet := gd.PlayerPosition.Sub([3]float32{0, 1.62, 0})
		fx, fy, fz := int32(math.Floor(float64(feet[0]))), int32(math.Floor(float64(feet[1]))), int32(math.Floor(float64(feet[2])))
		g.stand(feet)
		g.try("/gamemode creative @s")
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d stone", fx-3, fy-1, fz-3, fx+3, fy-1, fz+3))
		g.try(fmt.Sprintf("/fill %d %d %d %d %d %d air", fx-3, fy, fz-3, fx+3, fy+3, fz+3))
		g.try("/clear @s")

		// ---- 看板 ----
		sx, sy, sz := fx+2, fy, fz
		g.try(fmt.Sprintf("/setblock %d %d %d standing_sign", sx, sy, sz))
		sign := func(text string) {
			fmt.Printf("[%s] > 看板に %q\n", name, text)
			_ = conn.WritePacket(&packet.BlockActorData{Position: protocol.BlockPos{sx, sy, sz}, NBTData: map[string]any{
				"id": "Sign", "FrontText": map[string]any{"Text": text}, "BackText": map[string]any{"Text": ""},
			}})
		}
		setMark()
		sign("hello")
		g.result(seen("signB Front minecraft:standing_sign prev= cancel=false"), "karo.beforeEvents.signChange（面・ブロック・前の文字）")
		g.result(seen("signA Front hello prev= by="+name), "karo.afterEvents.signChange（書いた文字）")
		setMark()
		sign("rewrite")
		g.result(seen("signA Front REWRITTEN prev=hello"), "signChange の before で text を書き換えた（rewrite → REWRITTEN）")
		setMark()
		sign("deny")
		g.result(seen("signB Front", "cancel=true"), "signChange の before で cancel")
		g.result(never(1, func() bool { return has("signA Front deny") }), "止めたら after が出ない")
		chat(fmt.Sprintf("!sign %d %d %d", sx, sy, sz))
		g.result(seen("sign REWRITTEN"), "止めたら看板は元の文字のまま")

		// ---- 本と羽ペン ----
		g.try("/give @s writable_book 1")
		g.sleep(0.5)
		book := func(act uint32, page int32, text string) {
			fmt.Printf("[%s] > 本 %d %d %q\n", name, act, page, text)
			_ = conn.WritePacket(&packet.BookEdit{InventorySlot: 0, ActionType: act, PageNumber: page, Text: text})
		}
		setMark()
		book(packet.BookActionReplacePage, 0, "hello")
		g.result(seen("bookB slot=0 sign=false cancel=false"), "karo.beforeEvents.bookEdit")
		g.result(seen("bookA hello prev= sign=false"), "karo.afterEvents.bookEdit（書いたあとの全ページ）")
		setMark()
		book(packet.BookActionReplacePage, 0, "rewrite")
		g.result(seen("bookA REWRITTEN prev=hello"), "bookEdit の before で pages を書き換えた")
		setMark()
		book(packet.BookActionReplacePage, 0, "deny")
		g.result(seen("bookB", "cancel=true"), "bookEdit の before で cancel")
		g.result(never(1, func() bool { return has("bookA deny") }), "止めたら after が出ない")
		chat("!book")
		g.result(seen("book minecraft:writable_book REWRITTEN"), "止めたら本は前のまま")
		setMark()
		_ = conn.WritePacket(&packet.BookEdit{InventorySlot: 0, ActionType: packet.BookActionSign, Title: "T", Author: name, XUID: ""})
		g.result(seen("bookA REWRITTEN", "sign=true title=T2"), "署名（isSigning・before で title を書き換えた）")
		chat("!book")
		g.result(seen("book minecraft:written_book REWRITTEN"), "署名して記入済みの本になった")

		// ---- コマンド ----
		setMark()
		g.try("/say kd_hello")
		g.result(seen("cmdB Player say kd_hello src=minecraft:player cancel=false"), "karo.beforeEvents.commandRun（Player・source・commandLine）")
		g.result(seen("cmdA Player say kd_hello n=1"), "karo.afterEvents.commandRun（成功の数）")
		setMark()
		g.cmd("/say kd_deny")
		g.result(seen("cmdB Player say kd_deny", "cancel=true"), "commandRun の before で cancel")
		g.result(never(1, func() bool { return plain("kd_deny") || has("cmdA Player say kd_deny") }), "止めたら /say が動かない・after も出ない")
		setMark()
		g.try("/say kd_a")
		g.result(g.wait(3, func() bool { return plain("kd_b") }), "commandLine の書き換えが効く（/say kd_a → kd_b）")
		g.result(seen("cmdA Player say kd_b n=1"), "after は書き換えたあとの行")
		g.result(never(0.5, func() bool { return plain("kd_a") }), "元の /say kd_a は動かない")
		setMark()
		chat("!run")
		g.result(seen("cmdA Script say kd_script n=1"), "スクリプトの runCommand は after に Script で出る")
		g.result(never(0.5, func() bool { return has("cmdB Script") }), "スクリプトの runCommand では before は呼ばれない（入れ子）")
	}()
	time.Sleep(1 * time.Second)
}
