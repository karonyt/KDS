package main

// ScriptAPI の試験（karo-server の src/script）。
//   script : 試験用パック（tools/gt-join/script-pack/KaroScriptTest）を入れたワールドで、チャットの「!〜」・独自コマンド・フォーム・
//            動的プロパティ・http（偽の Core）・system.run の類・scriptevent・スコアボード・持ち物を確かめる。結果はパックが「KT:」で返す。
//   script2: 起こし直したあと。動的プロパティが残っている（joins=2・boots=2）。
//   earth  : Earth の 5 パックを入れたワールドで、入ってからのエラーの数をサーバーのログで見る（ここでは返事が来るか）。
//            /money（MakeCountry の独自コマンド）の返事・/menu などのフォームが届くか・チャットが返ってくるか。
// 最後に「確認OK/確認NG: …」を出す。

import (
	"encoding/json"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type scriptState struct {
	mu      sync.Mutex
	texts   []string // 文字（raw・json・翻訳のキー）
	chats   []string // チャット（名前: 本文）
	forms   []*packet.ModalFormRequest
	outputs []string // コマンドの返事（ok=…）
	answer  func(f *packet.ModalFormRequest) []byte
}

func scriptTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	st := &scriptState{}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.Text:
			st.mu.Lock()
			if p.TextType == packet.TextTypeChat {
				st.chats = append(st.chats, p.SourceName+": "+p.Message)
			} else {
				st.texts = append(st.texts, p.Message+" "+strings.Join(p.Parameters, ","))
				// BDS は sendMessage("文字") も rawtext の JSON で送る（12/8）。text だけのものは、ほどいた文字も並べる
				var rt struct {
					Rawtext []struct {
						Text *string `json:"text"`
					} `json:"rawtext"`
				}
				if json.Unmarshal([]byte(strings.TrimSpace(p.Message)), &rt) == nil && len(rt.Rawtext) > 0 {
					plain, ok := "", true
					for _, r := range rt.Rawtext {
						if r.Text == nil {
							ok = false
							break
						}
						plain += *r.Text
					}
					if ok {
						st.texts = append(st.texts, plain)
					}
				}
			}
			st.mu.Unlock()
			if strings.HasPrefix(p.Message, "KT:") || mode == "earth" {
				fmt.Printf("[%s] 文字 %d: %s %v\n", name, p.TextType, trunc(p.Message, 300), p.Parameters)
			}
		case *packet.ModalFormRequest:
			st.mu.Lock()
			st.forms = append(st.forms, p)
			ans := st.answer
			st.mu.Unlock()
			fmt.Printf("[%s] フォーム %d: %s\n", name, p.FormID, trunc(string(p.FormData), 400))
			if ans != nil {
				if b := ans(p); b != nil {
					_ = conn.WritePacket(&packet.ModalFormResponse{FormID: p.FormID, ResponseData: protocol.Option(b)})
				} else {
					_ = conn.WritePacket(&packet.ModalFormResponse{FormID: p.FormID, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
				}
			}
		case *packet.CommandOutput:
			st.mu.Lock()
			for _, m := range p.OutputMessages {
				st.outputs = append(st.outputs, fmt.Sprintf("ok=%v %s %v", m.Success, m.Message, m.Parameters))
			}
			st.mu.Unlock()
		}
	})
	chat := func(msg string) {
		fmt.Printf("[%s] > チャット %s\n", name, msg)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg, XUID: ""})
		time.Sleep(250 * time.Millisecond)
	}
	cmd := func(line string) {
		fmt.Printf("[%s] > %s\n", name, line)
		_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
		time.Sleep(300 * time.Millisecond)
	}
	has := func(list func() []string, sub string) bool {
		st.mu.Lock()
		defer st.mu.Unlock()
		for _, t := range list() {
			if strings.Contains(t, sub) {
				return true
			}
		}
		return false
	}
	texts := func() []string { return st.texts }
	chats := func() []string { return st.chats }
	outs := func() []string { return st.outputs }
	// 待って確かめる（最大 3 秒）
	wait := func(list func() []string, sub string) bool {
		for i := 0; i < 30; i++ {
			if has(list, sub) {
				return true
			}
			time.Sleep(100 * time.Millisecond)
		}
		return false
	}
	results := []string{}
	check := func(ok bool, what string) {
		if ok {
			results = append(results, "確認OK: "+what)
		} else {
			results = append(results, "確認NG: "+what)
		}
	}
	go func() {
		time.Sleep(1500 * time.Millisecond)
		switch mode {
		case "script", "script2":
			n := "1"
			if mode == "script2" {
				n = "2"
			}
			check(wait(texts, "KT:spawn true joins="+n+" boots="+n+" loaded=true isPlayer=true name="+name), "playerSpawn（initialSpawn・動的プロパティ "+n+" 回目・worldLoad の後・Player）")
			if mode == "script2" {
				chat("!dp")
				check(wait(texts, "KT:dp joins=2 where=1,2,3 ids=boots,leaves,where"), "起こし直しても動的プロパティ（ワールド・プレイヤー・Vector3・playerLeave で足したもの）が残る")
				break
			}
			chat("!ping")
			check(wait(texts, "KT:pong"), "beforeEvents.chatSend（!ping → pong）")
			check(!has(chats, "!ping"), "cancel したチャットは配られない")
			chat("hello world")
			check(wait(chats, "hello world"), "cancel しないチャットは配られる")
			chat("!dp")
			check(wait(texts, "KT:dp joins=1 where=1,2,3 ids=boots,where"), "動的プロパティ（ワールド・プレイヤー・Vector3・getDynamicPropertyIds）")
			chat("!http")
			check(wait(texts, `KT:http 200 {"ok":true,"path":"/kt/hello?x=1","method":"POST","body":"{\"hello\":\"`+name+`\"}"}`), "server-net http（POST・偽の Core へ・Promise）")
			chat("!cmd")
			check(wait(texts, "KT:cmd 1 score=12 objs=kt"), "runCommand（scoreboard）・ScoreboardObjective.addScore/getScore")
			chat("!timeout")
			check(wait(texts, "KT:timeout dt=10"), "system.runTimeout（10 tick）")
			chat("!interval")
			check(wait(texts, "KT:interval n=3 dt=15"), "system.runInterval（5 tick × 3・clearRun）")
			chat("!job")
			check(wait(texts, "KT:job steps=3"), "system.runJob（ジェネレーター）")
			chat("!wait")
			check(wait(texts, "KT:wait dt=4"), "system.waitTicks（await）")
			chat("!item")
			check(wait(texts, "KT:item minecraft:diamond 3 KTダイヤ 一行目"), "持ち物 setItem/getItem（名前・説明文）")
			chat("!loc")
			check(wait(texts, "KT:loc true dim=minecraft:overworld players=1 near=1"), "location・dimension・getPlayers・getEntities")
			chat("!event")
			check(wait(texts, "KT:scriptevent kt:echo hi server"), "system.sendScriptEvent → scriptEventReceive")
			cmd("/scriptevent kt:cmd hello there")
			check(wait(texts, "KT:scriptevent kt:cmd hello there player"), "/scriptevent → scriptEventReceive（打った人）")
			chat("!var")
			check(wait(texts, `KT:var {"a":1}`), "server-admin variables（config/default/variables.json）")
			chat("!tag")
			check(wait(texts, "KT:tag true true"), "addTag/hasTag/getTags")
			chat("!title")
			check(wait(texts, "KT:title sent"), "onScreenDisplay.setActionBar（落ちない）")
			chat("!inv")
			check(wait(texts, "KT:invchange 5 minecraft:emerald 2 Hotbar before=none"), "playerInventoryItemChange（setItem の次の tick・枠・種類）")
			chat("!nametag")
			check(wait(texts, "KT:nametag KT名札 locale=string back=true"), "Player.nameTag の書き込みと戻し・clientSystemInfo.locale")
			cmd("/gamerule sendcommandfeedback true")
			cmd("/karotest:add 41 メモです")
			check(wait(texts, "KT:add 42 メモです"), "独自コマンド（Integer と String の引数）")
			check(wait(outs, "added 41"), "独自コマンドの返事（CustomCommandResult.message）")
			cmd("/add 1")
			check(wait(texts, "KT:add 2"), "独自コマンドを名前空間なしで")
			st.mu.Lock()
			st.answer = func(f *packet.ModalFormRequest) []byte {
				var j map[string]any
				_ = json.Unmarshal(f.FormData, &j)
				switch j["type"] {
				case "form":
					return []byte("1")
				case "custom_form":
					return []byte(`[null,"abc",false,7,1]`)
				case "modal":
					return []byte("true")
				}
				return nil
			}
			st.mu.Unlock()
			cmd("/karotest:form")
			check(wait(texts, "KT:action 1"), "ActionFormData（ModalFormRequest → 返事 1 → selection 1）")
			st.mu.Lock()
			okForm := false
			for _, f := range st.forms {
				var j map[string]any
				if json.Unmarshal(f.FormData, &j) == nil && j["type"] == "form" && j["title"] == "試験" {
					// BDS 1.26.66 は "elements"（ボタンは type=button）。12/7 に BDS で撮って確かめた（scriptef.go）
					n := 0
					if b, ok := j["elements"].([]any); ok {
						for _, e := range b {
							if m, ok := e.(map[string]any); ok && m["type"] == "button" {
								n++
							}
						}
					}
					okForm = okForm || n == 2
				}
			}
			st.mu.Unlock()
			check(okForm, "ActionFormData の JSON（type=form・title・elements にボタン 2 つ）")
			cmd("/karotest:modal")
			check(wait(texts, `KT:modal [null,"abc",false,7,1]`), "ModalFormData（label・textField・toggle・slider・dropdown → formValues）")
			check(wait(texts, "KT:message 0"), "MessageFormData（はい → selection 0）")
			cmd("/nosuchcommand")
			// BDS 1.26.66 は知らないコマンドを構文の誤りで返す（["" "nosuchcommand" ""]。/srv/bulk/work/agent-cmds/bds-*.raw の 162 行目、fb5a0dc で合わせた）
			check(wait(outs, "ok=false commands.generic.syntax [ nosuchcommand ]"), "無いコマンドは構文の誤り（BDS と同じ）")
		case "earth":
			check(wait(texts, ""), "何か文字が届く")
			time.Sleep(3 * time.Second)
			cmd("/money")
			check(wait(texts, "command.money.result.message"), "MakeCountry の /money（独自コマンド → sendMessage の翻訳キー）")
			st.mu.Lock()
			st.answer = func(f *packet.ModalFormRequest) []byte { return nil }
			nf := len(st.forms)
			st.mu.Unlock()
			for _, c := range strings.Split(os.Getenv("KARO_EARTH_FORMS"), "|") {
				if c != "" {
					cmd(c)
				}
			}
			time.Sleep(2 * time.Second)
			st.mu.Lock()
			got := len(st.forms) - nf
			st.mu.Unlock()
			check(got > 0, fmt.Sprintf("フォームが届く（%s → %d 個）", os.Getenv("KARO_EARTH_FORMS"), got))
			chat("こんにちは karo-server")
			time.Sleep(2 * time.Second)
			st.mu.Lock()
			seen := false
			for _, t := range append(append([]string{}, st.texts...), st.chats...) {
				if strings.Contains(t, "こんにちは karo-server") {
					seen = true
				}
			}
			st.mu.Unlock()
			check(seen, "チャットが MakeCountry の chatSend を通って返ってくる")
		}
		for _, r := range results {
			fmt.Printf("[%s] %s\n", name, r)
		}
	}()
}

func trunc(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n] + "…"
}
