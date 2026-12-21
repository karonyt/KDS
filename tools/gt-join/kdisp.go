package main

// "kdisp" モード: karo.display（その人にだけ見せる表示。karo-server の src/script/kdisplay.rs）の試験。
// 試験用パック script-pack/KaroScriptDisp を入れたワールドで、/scriptevent kd:<段> を順に送り、
// 届いたパケット（Text・ToastRequest・BossEvent・AddActor・RemoveActor・SetDisplayObjective・SetScore・RemoveObjective・
// SetTitle・NPCDialogue・ServerSettingsResponse）の中身と、パックが「KD:」で返す文字を確かめる。
// NPC の会話は NPCRequest（ボタン・閉じた）を、設定画面は ServerSettingsRequest → ModalFormResponse を送り返す。
// 最後に「karo.display 試験: 確認OK/確認NG …」を出す。

import (
	"encoding/json"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func kdispTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) {
	var mu sync.Mutex
	var log []string // 届いたもの（1 行ずつ）
	var kd []string  // パックの「KD:」
	actors := map[int64]string{}
	var npcPk *packet.NPCDialogue
	var ssPk *packet.ServerSettingsResponse
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }
	add := func(s string) {
		log = append(log, s)
		fmt.Printf("[%s] [KD %6d] %s\n", name, ms(), s)
	}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.Text:
			msg := p.Message
			var rt struct {
				Rawtext []struct {
					Text string `json:"text"`
				} `json:"rawtext"`
			}
			if json.Unmarshal([]byte(strings.TrimSpace(msg)), &rt) == nil && len(rt.Rawtext) > 0 {
				msg = ""
				for _, r := range rt.Rawtext {
					msg += r.Text
				}
			}
			if i := strings.Index(msg, "KD:"); i >= 0 {
				m := strings.TrimSpace(msg[i+3:])
				kd = append(kd, m)
				fmt.Printf("[%s] [KD %6d] パック: %s\n", name, ms(), m)
				return
			}
			if p.TextType >= 3 && p.TextType <= 6 {
				add(fmt.Sprintf("text type=%d tr=%v msg=%q params=%q queue=%v", p.TextType, p.NeedsTranslation, p.Message, p.Parameters, p.Queue))
			}
		case *packet.ToastRequest:
			add(fmt.Sprintf("toast title=%q msg=%q", p.Title, p.Message))
		case *packet.BossEvent:
			add(fmt.Sprintf("boss id=%d ev=%d title=%q pct=%.2f color=%d overlay=%d actor=%q", p.BossEntityUniqueID, p.EventType, p.BossBarTitle, p.HealthPercentage, p.Colour, p.Overlay, actors[p.BossEntityUniqueID]))
		case *packet.AddActor:
			if p.EntityType == "minecraft:slime" || p.EntityType == "minecraft:npc" {
				actors[p.EntityUniqueID] = p.EntityType
				keys := []string{}
				for k, v := range p.EntityMetadata {
					keys = append(keys, fmt.Sprintf("%d=%v", k, v))
				}
				add(fmt.Sprintf("addactor id=%d rid=%d type=%s meta=%v", p.EntityUniqueID, p.EntityRuntimeID, p.EntityType, sortStrs(keys)))
			}
		case *packet.RemoveActor:
			if t, ok := actors[p.EntityUniqueID]; ok {
				add(fmt.Sprintf("removeactor id=%d (%s)", p.EntityUniqueID, t))
			}
		case *packet.MoveActorAbsolute:
			if _, ok := actors[int64(p.EntityRuntimeID)]; ok {
				add(fmt.Sprintf("moveactor id=%d pos=%.1f,%.1f,%.1f", p.EntityRuntimeID, p.Position[0], p.Position[1], p.Position[2]))
			}
		case *packet.SetDisplayObjective:
			add(fmt.Sprintf("display slot=%s obj=%s name=%q crit=%s sort=%d", p.DisplaySlot, p.ObjectiveName, p.DisplayName, p.CriteriaName, p.SortOrder))
		case *packet.SetScore:
			es := []string{}
			for _, e := range p.Entries {
				es = append(es, fmt.Sprintf("[%d %s id=%d %d %q uid=%d]", e.IdentityType, e.ObjectiveName, e.EntryID, e.Score, e.DisplayName, e.EntityUniqueID))
			}
			add("score " + strings.Join(es, " "))
		case *packet.RemoveObjective:
			add("removeobj " + p.ObjectiveName)
		case *packet.SetTitle:
			add(fmt.Sprintf("title act=%d text=%q times=%d,%d,%d", p.ActionType, p.Text, p.FadeInDuration, p.RemainDuration, p.FadeOutDuration))
		case *packet.NPCDialogue:
			c := *p
			npcPk = &c
			add(fmt.Sprintf("npc id=%d act=%d text=%q scene=%q name=%q json=%s actor=%q", p.EntityUniqueID, p.ActionType, p.Dialogue, p.SceneName, p.NPCName, p.ActionJSON, actors[int64(p.EntityUniqueID)]))
		case *packet.ServerSettingsResponse:
			c := *p
			ssPk = &c
			add(fmt.Sprintf("serversettings form=%d data=%s", p.FormID, p.FormData))
		}
	})
	mark := func() (int, int) { mu.Lock(); defer mu.Unlock(); return len(log), len(kd) }
	since := func(a, b int) ([]string, []string) {
		mu.Lock()
		defer mu.Unlock()
		return append([]string(nil), log[a:]...), append([]string(nil), kd[b:]...)
	}
	step := func(ev string, wait time.Duration) ([]string, []string) {
		a, b := mark()
		cmd("/scriptevent " + ev)
		time.Sleep(wait)
		return since(a, b)
	}
	var ok, ng []string
	check := func(what string, cond bool, detail ...any) {
		if cond {
			ok = append(ok, what)
		} else {
			ng = append(ng, what)
			fmt.Printf("[%s] NG %s %v\n", name, what, detail)
		}
	}
	has := func(l []string, sub ...string) bool {
	next:
		for _, s := range l {
			for _, x := range sub {
				if !strings.Contains(s, x) {
					continue next
				}
			}
			return true
		}
		return false
	}
	count := func(l []string, sub string) int {
		n := 0
		for _, s := range l {
			if strings.Contains(s, sub) {
				n++
			}
		}
		return n
	}
	go func() {
		time.Sleep(3 * time.Second)
		// 1. 文字
		l, k := step("kd:text", 1500*time.Millisecond)
		check("popup", has(l, "type=3 tr=false msg=\"P1\"", "queue=false"), l)
		check("popup 翻訳+引数", has(l, "type=3 tr=true msg=\"k.p\" params=[\"a\" \"b\"]"), l)
		check("jukebox", has(l, "type=4 tr=false msg=\"J1\""), l)
		check("tip", has(l, "type=5 tr=false msg=\"T1\""), l)
		check("system", has(l, "type=6 tr=false msg=\"S1\""), l)
		check("system 翻訳", has(l, "type=6 tr=true msg=\"k.s\""), l)
		check("tip 引数は断る", has(k, "tipBad err TypeError"), k)
		check("引数 5 つは断る", has(k, "popupMany err TypeError"), k)
		check("空は断る", has(k, "empty err TypeError"), k)
		check("文字は 6 つだけ", count(l, "text type=") == 6, l)
		// 2. トースト
		l, _ = step("kd:toast", time.Second)
		check("toast", has(l, "toast title=\"題\" msg=\"本文\""), l)
		// 3. ボスバー
		l, k = step("kd:bar1", 1500*time.Millisecond)
		check("bar 仮のエンティティ", count(l, "addactor") == 2 && has(l, "type=minecraft:slime", "0=196640"), l)
		check("bar A 出す", has(l, "ev=0 title=\"A\" pct=0.50 color=2 overlay=2 actor=\"minecraft:slime\""), l)
		check("bar A 割合・題・色", has(l, "ev=4 title=\"A\" pct=0.50") && has(l, "ev=5 title=\"A\"") && has(l, "ev=6 title=\"A\""), l)
		check("bar B 出す（既定 紫・Progress）", has(l, "ev=0 title=\"B\" pct=1.00 color=5 overlay=0"), l)
		check("bar の返事", has(k, "barA true") && has(k, "barB true"), k)
		l, k = step("kd:bar2", 1500*time.Millisecond)
		check("bar A 割合を変える", has(l, "ev=4 title=\"A\" pct=0.25"), l)
		check("bar A 題を変える", has(l, "ev=5 title=\"A2\""), l)
		check("bar B を消す", has(l, "ev=2 title=\"B\"") && has(l, "removeactor"), l)
		check("bar getAll", has(k, `barAll [{"id":"a","title":"A2","percent":0.25,"color":"Red","style":"Notched10"}]`), k)
		check("bar 出し直し（1 秒ごとの 0）", has(l, "ev=0 title=\"A2\" pct=0.25"), l)
		l, k = step("kd:bar3", time.Second)
		check("bar clear", has(l, "ev=2 title=\"A2\"") && has(l, "removeactor") && has(k, "barAll2 []"), l, k)
		// 4. スコア
		l, _ = step("kd:sb1", time.Second)
		check("共通の sidebar", has(l, "display slot=sidebar obj=common"), l)
		l, k = step("kd:sb2", time.Second)
		check("上書き sidebar", has(l, "display slot=sidebar obj=karo:pp_sidebar name=\"Mine\" crit=dummy sort=0"), l)
		check("上書きの行（名前・プレイヤー）", has(l, "score", "[3 karo:pp_sidebar", "3 \"行1\"", "[1 karo:pp_sidebar", " 5 \"\" uid="), l)
		check("上書き belowname", has(l, "display slot=belowname obj=karo:pp_belowname name=\"HP\"") && has(l, "\"名前\""), l)
		l, k = step("kd:sb3", time.Second)
		check("上書き中は共通の表示が来ない", !has(l, "display slot=sidebar obj=common"), l)
		check("行を足す", has(l, "score", "karo:pp_sidebar", "7 \"行2\""), l)
		check("行を消す", has(l, "score [0 karo:pp_sidebar"), l)
		check("getSlot", has(k, `sbGet {"displayName":"Mine","sortOrder":0,"scores":[["`+name+`",5],["行2",7]]}`), k)
		check("上書きしていない枠は false", has(k, "sbNo false"), k)
		l, k = step("kd:sb4", time.Second)
		check("外すと仮の目的を消す", has(l, "removeobj karo:pp_sidebar") && has(l, "removeobj karo:pp_belowname"), l)
		check("外すと共通の表示へ戻る", has(l, "display slot=sidebar obj=common", "sort=0") && has(l, "score", "common", "\"x\""), l)
		check("外したあと getSlot は無い", has(k, "sbGet2 null") && has(k, "sbClear true") && has(k, "sbClearAll true"), k)
		// 5. タイトル
		l, _ = step("kd:title", time.Second)
		check("title clear・reset・times", has(l, "title act=0") && has(l, "title act=1") && has(l, "title act=5 text=\"\" times=1,2,3"), l)
		// 6. NPC の会話（ボタン）
		l, k = step("kd:npc1", time.Second)
		check("npc 仮の NPC", has(l, "addactor", "type=minecraft:npc", "39=1"), l)
		check("npc 開く", has(l, "npc ", "act=0 text=\"どれ？\"", "name=\"案内\"", `"button_name":"はい"`, `"button_name":"いいえ"`, "actor=\"minecraft:npc\""), l)
		mu.Lock()
		np := npcPk
		mu.Unlock()
		if np != nil {
			a, b := mark()
			_ = conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: np.EntityUniqueID, RequestType: packet.NPCRequestActionExecuteOpeningCommands})
			_ = conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: np.EntityUniqueID, RequestType: packet.NPCRequestActionExecuteAction, ActionType: 1})
			time.Sleep(time.Second)
			l, k = since(a, b)
			check("npc ボタンで閉じる・消す", has(l, "act=1") && has(l, "removeactor", "minecraft:npc"), l)
			check("npc ボタンの返事", has(k, "npcres "+name+" id=q1 canceled=false sel=1"), k)
		} else {
			check("npc 開く（パケットが来ない）", false)
		}
		// 閉じた（Esc）
		l, _ = step("kd:npc2", time.Second)
		mu.Lock()
		np = npcPk
		mu.Unlock()
		if np != nil && has(l, "name=\"案内2\"") {
			a, b := mark()
			_ = conn.WritePacket(&packet.NPCRequest{EntityRuntimeID: np.EntityUniqueID, RequestType: packet.NPCRequestActionExecuteClosingCommands})
			time.Sleep(time.Second)
			l, k = since(a, b)
			check("npc 閉じた", has(k, "npcres "+name+" id=q2 canceled=true sel=undefined") && has(l, "removeactor"), l, k)
		} else {
			check("npc2 開く", false, l)
		}
		// サーバーが閉じる
		l, k = step("kd:npc3", 2*time.Second)
		check("npc サーバーが閉じる", has(l, "act=1") && has(k, "npcClose true") && has(k, "npcres "+name+" id=q3 canceled=true"), l, k)
		// 7. 設定画面
		_, k = step("kd:ss", time.Second)
		check("ss set", has(k, "ss true"), k)
		a, b := mark()
		_ = conn.WritePacket(&packet.ServerSettingsRequest{})
		time.Sleep(time.Second)
		l, _ = since(a, b)
		mu.Lock()
		sp := ssPk
		mu.Unlock()
		if sp != nil {
			var f map[string]any
			_ = json.Unmarshal(sp.FormData, &f)
			check("ss フォーム", f["type"] == "custom_form" && f["title"] == "設定" && has(l, `"icon":{"data":"textures/items/apple","type":"path"}`), l)
			a, b = mark()
			_ = conn.WritePacket(&packet.ModalFormResponse{FormID: sp.FormID, ResponseData: protocol.Option([]byte(`[false,null,3]`))})
			time.Sleep(time.Second)
			_, k = since(a, b)
			check("ss 返事", has(k, "ssres "+name+" id=s1 canceled=false values=[false,null,3]"), k)
		} else {
			check("ss フォームが来ない", false, l)
		}
		// 8. duration（tick）: 文字は送り直し、ずっと出る物は時間が来たら消す
		l, k = step("kd:dur", 7*time.Second)
		check("popup 50 tick = 3 回（0・20・40）", count(l, `msg="PD"`) == 3, count(l, `msg="PD"`))
		check("tip 30 tick = 2 回", count(l, `msg="TD"`) == 2, count(l, `msg="TD"`))
		check("system は送り直さない", count(l, `msg="SD"`) == 1, count(l, `msg="SD"`))
		check("bar duration で消える", has(l, "ev=2 title=\"T\""), l)
		check("スコア duration で外れる", has(l, "removeobj karo:pp_list"), l)
		check("npc duration で閉じる", has(l, "name=\"\"", "act=1") || has(k, "npcres "+name+" id=qd canceled=true"), k)
		check("npc duration の返事", has(k, "npcres "+name+" id=qd canceled=true"), k)
		check("duration が負は断る", has(k, "durBad err TypeError"), k)
		// 9. 次元を移るとバーを作り直す
		l, _ = step("kd:dim", time.Second)
		check("bar D", has(l, "ev=0 title=\"D\""), l)
		a, b = mark()
		cmd("/execute in nether run tp @s 0 80 0")
		time.Sleep(10 * time.Second)
		l, _ = since(a, b)
		check("次元のあと作り直す", has(l, "removeactor") && has(l, "addactor", "type=minecraft:slime") && has(l, "ev=0 title=\"D\""), l)
		fmt.Printf("[%s] karo.display 試験: 確認OK %d 件 %v\n", name, len(ok), ok)
		if len(ng) > 0 {
			fmt.Printf("[%s] karo.display 試験: 確認NG %d 件 %v\n", name, len(ng), ng)
		} else {
			fmt.Printf("[%s] karo.display 試験: 確認NG 0 件\n", name)
		}
	}()
}

func sortStrs(v []string) []string {
	for i := 1; i < len(v); i++ {
		for j := i; j > 0 && v[j] < v[j-1]; j-- {
			v[j], v[j-1] = v[j-1], v[j]
		}
	}
	return v
}
