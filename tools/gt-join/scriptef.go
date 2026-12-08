package main

// ScriptAPI の通信・管理・UI・コマンドの試験（karo-server の src/script、担当 E/F）。
//   scriptef: 試験用パック（tools/gt-join/script-pack/KaroScriptEF）を入れたワールドで、パックが「KE:」で返す結果を確かめる。
//             期待する値の多くは BDS 1.26.66 で同じパックの写し（KefProbe）を動かして撮ったもの。
//             回し方は tools/gt-join/script-pack/run-ef.sh（偽の Core・偽の WS・見張りを立てる）。
// 最後に「確認OK/確認NG: …」を出す。

import (
	"encoding/json"
	"fmt"
	"reflect"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// BDS 1.26.66 が送ったフォームの JSON（KefProbe・12/7 に撮った）
var bdsForms = map[string]string{
	"AT":   `{"content":"AB","elements":[{"text":"AH","type":"header"},{"text":"AL","type":"label"},{"text":"","type":"divider"},{"image":null,"text":"B1","type":"button"},{"image":{"data":"textures/items/diamond","type":"path"},"text":"B2","type":"button"},{"image":{"data":"https://example.invalid/x.png","type":"path"},"text":{"rawtext":[{"text":"B3"}]},"type":"button"},{"text":{"rawtext":[{"translate":"kef.key"}]},"type":"label"}],"title":"AT","type":"form"}`,
	"MT":   `{"content":[{"text":"ML","type":"label"},{"text":"MH","type":"header"},{"text":"","type":"divider"},{"default":"DV","placeholder":"PH","text":"TF","tooltip":"TT","type":"input"},{"default":true,"text":"TG","tooltip":"TGT","type":"toggle"},{"default":4,"max":10.0,"min":0.0,"step":2.0,"text":"SL","timeout":100.0,"tooltip":"SLT","type":"slider"},{"default":1,"options":["a",{"rawtext":[{"text":"b"}]}],"text":"DD","tooltip":"DDT","type":"dropdown"}],"icon":null,"submit":"GO","title":"MT","type":"custom_form"}`,
	"M2":   `{"content":[{"placeholder":"p","text":"t","type":"input"},{"max":5.0,"min":1.0,"step":1.0,"text":"s","timeout":100.0,"type":"slider"},{"options":["x"],"text":"d","type":"dropdown"},{"text":"g","type":"toggle"}],"icon":null,"title":"M2","type":"custom_form"}`,
	"GT":   `{"button1":"Y","button2":"N","content":"GB","title":"GT","type":"modal"}`,
	"":     `{"content":"","elements":null,"title":"","type":"form"}`,
}

func scriptEFTest(conn *minecraft.Conn, name string) {
	var mu sync.Mutex
	var texts []string
	var cmds *packet.AvailableCommands
	formJSON := map[string]string{}
	closeForm := 0
	busySent := 0
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.Text:
			if strings.HasPrefix(p.Message, "KE:") {
				mu.Lock()
				texts = append(texts, p.Message)
				mu.Unlock()
				fmt.Printf("[%s] %s\n", name, trunc(p.Message, 400))
			}
		case *packet.AvailableCommands:
			mu.Lock()
			cmds = p
			mu.Unlock()
		case *packet.ClientBoundCloseForm:
			mu.Lock()
			closeForm++
			mu.Unlock()
			fmt.Printf("[%s] フォームを閉じる（ClientBoundCloseForm）\n", name)
		case *packet.ModalFormRequest:
			var j map[string]any
			_ = json.Unmarshal(p.FormData, &j)
			title, _ := j["title"].(string)
			mu.Lock()
			if _, ok := formJSON[title]; !ok {
				formJSON[title] = string(p.FormData)
			}
			mu.Unlock()
			fmt.Printf("[%s] フォーム %d: %s\n", name, p.FormID, trunc(string(p.FormData), 300))
			var resp []byte
			cancel := uint8(packet.ModalFormCancelReasonUserClosed)
			switch title {
			case "AT":
				resp = []byte("2")
			case "MT":
				resp = []byte(`[null,null,null,"abc",false,6,0]`)
			case "M2":
				resp = []byte(`["t2",3,0,true]`)
			case "GT":
				resp = []byte("false")
			case "busy":
				mu.Lock()
				busySent++
				n := busySent
				mu.Unlock()
				if n <= 2 {
					cancel = packet.ModalFormCancelReasonUserBusy
				} else {
					resp = []byte("0")
				}
			case "toclose":
				// サーバーが閉じるのを待ってから「閉じた」と返す
				go func(id uint32) {
					for i := 0; i < 50; i++ {
						mu.Lock()
						c := closeForm
						mu.Unlock()
						if c > 0 {
							break
						}
						time.Sleep(100 * time.Millisecond)
					}
					_ = conn.WritePacket(&packet.ModalFormResponse{FormID: id, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
				}(p.FormID)
				return
			}
			if resp != nil {
				_ = conn.WritePacket(&packet.ModalFormResponse{FormID: p.FormID, ResponseData: protocol.Option(resp)})
			} else {
				_ = conn.WritePacket(&packet.ModalFormResponse{FormID: p.FormID, CancelReason: protocol.Option(cancel)})
			}
		}
	})
	has := func(sub string) bool {
		mu.Lock()
		defer mu.Unlock()
		for _, t := range texts {
			if strings.Contains(t, sub) {
				return true
			}
		}
		return false
	}
	wait := func(sub string, secs int) bool {
		for i := 0; i < secs*10; i++ {
			if has(sub) {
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
		// 登録（BDS と同じ失敗）
		check(wait(`KE:reg.enum {}`, 5) && has(`KE:reg.types {}`) && has(`KE:reg.types2 {}`) && has(`KE:reg.fail {}`), "registerEnum・registerCommand（全部の型）")
		check(has(`KE:reg.enum.nons {"err":{"name":"NamespaceNameError","message":"There was an error with name 'color2': string must be prefixed with a namespace (eg. namespace:value).","reason":"NoNamespace","keys":["name","message"]}}`), "registerEnum の名前空間なし → NamespaceNameError（BDS と同じ文）")
		check(has(`KE:reg.nons {"err":{"name":"NamespaceNameError","message":"There was an error with name 'nonamespace': string must be prefixed with a namespace (eg. namespace:value).","reason":"NoNamespace"`), "registerCommand の名前空間なし")
		check(has(`KE:reg.dup {"err":{"name":"CustomCommandError","message":"Custom Command 'kef:gd' was already registered.","reason":"AlreadyRegistered"`), "二重の登録 → AlreadyRegistered")
		check(has(`KE:reg.missingenum {"err":{"name":"CustomCommandError","message":"Custom Command depends on one or more unknown enums [kef:nosuch].","reason":"EnumDependencyMissing"`), "無い列挙 → EnumDependencyMissing")
		check(has(`KE:reg.mc {"err":{"name":"NamespaceNameError","message":"There was an error with name 'minecraft:kefx': string has invalid namespace (minecraft).","reason":"DisallowedNamespace"`), "minecraft: → DisallowedNamespace")
		check(has(`KE:reg.limit {"err":{"name":"CustomCommandError","message":"Custom Command 'kef:many' has '9' parameters, the limit is '8'.","reason":"ParameterLimit"`), "引数 9 個 → ParameterLimit")
		// runCommand（BDS と同じ: 読めないものは CommandError、当たらないものは 0）
		check(has(`KE:rc.say {"ok":1}`) && has(`KE:rc.slash {"ok":1}`), "Dimension.runCommand（/ 付きも）")
		check(has(`KE:rc.unknown {"err":{"name":"CommandError","message":"Error occurred with parsing command params: Syntax error: Unexpected \"nosuchcmd\": at \">>nosuchcmd<< 1 2\"\n","keys":["name","message"]}}`), "知らないコマンド → CommandError（BDS と同じ文）")
		check(has(`KE:rc.nomatch {"ok":0}`), "セレクタが空 → successCount 0")
		check(has(`KE:rc.custom.fail {"ok":0}`) && has(`KE:rc.custom.throw {"ok":0}`), "独自コマンドの Failure・例外 → 0")
		check(has(`KE:cb.types2 {"src":"Server","bt":"minecraft:stone","it":"minecraft:diamond","et":"minecraft:pig","c":"light_green","n":5,"rest":"rest"}`) && has(`KE:rc.custom2 {"ok":1}`), "独自コマンドの BlockType・ItemType・EntityType・Enum・Integer・String")
		check(has(`KE:rc.custom.extra {"err":{"name":"CommandError","message":"Error occurred with parsing command params: Syntax error: Unexpected \"of\": at \"ed 5 rest >>of<< it\"\n"`), "String は 1 語（余りは Syntax error。BDS と同じ文）")
		check(has(`"c":"purple"`) && has(`KE:rc.custom.softenum {"ok":1}`), "Enum は動的な列挙（知らない値も通る。BDS と同じ）")
		check(has(`KE:rc.custom.badint {"err":{"name":"CommandError","message":"Error occurred with parsing command params: Syntax error: Unexpected \"1.5\": at \"kef:types >>1.5<< 2 true 1 \"\n"`), "Integer に 1.5 → Syntax error（BDS と同じ文）")
		check(has(`KE:rc.custom.missing {"err":{"name":"CommandError","message":"Error occurred with parsing command params: Syntax error: Unexpected \"\": at \"ef:types 1>><<\"\n"`), "引数が足りない → Syntax error（BDS と同じ文）")
		check(has(`KE:rc.custom.short {"ok":1}`), "名前空間を省いた独自コマンド")
		check(has(`KE:rc.custom.baditem {"err":{"name":"CommandError"`), "無いアイテム → CommandError")
		// scriptevent
		check(has(`KE:se {"id":"kef:a","message":"hello there","sourceType":"Server"}`) && has(`KE:rc.se {"ok":1}`), "runCommand の /scriptevent → scriptEventReceive")
		check(has(`KE:rc.se.nons {"ok":0}`), "/scriptevent の名前空間なし → 0（BDS と同じ）")
		check(has(`KE:se {"id":"kef:b","message":"msg b","sourceType":"Server"}`) && has(`KE:se.filtered "kefonly:c"`), "sendScriptEvent・namespaces で絞る")
		check(has(`KE:sse.nons {"err":{"name":"NamespaceNameError","message":"There was an error with name 'nons': string must be prefixed with a namespace (eg. namespace:value).","reason":"NoNamespace"`) &&
			has(`KE:sse.mc {"err":{"name":"NamespaceNameError","message":"There was an error with name 'minecraft:y': string has invalid namespace (minecraft).","reason":"DisallowedNamespace"`), "sendScriptEvent の名前空間 → NamespaceNameError")
		// server-admin
		check(has(`KE:vars.get {"ok":{"a":1}}`) && has(`KE:vars.none {"ok":true}`) && has(`"kt_value"`), "variables（偽の値のファイル）")
		check(has(`KE:secrets.names {"ok":["kef_secret"]}`) && has(`KE:secrets.get {"ok":{"s":"[object Object]","j":"{}","keys":[],"inst":true}}`) && has(`KE:secrets.none {"ok":true}`), "secrets（中身は見えない・BDS と同じ形）")
		check(wait(`KE:apj {"name":"`+name+`","pidType":"string","valid":true,"keys":["name","persistentId"],"waited":true,"valid2":true}`, 5), "beforeEvents.asyncPlayerJoin（10 tick 待たせてから入る）")
		// プレイヤーから
		check(wait(`KE:p.rc {"ok":1}`, 5) && has(`KE:p.rc.unknown {"err":{"name":"CommandError","message":"Error occurred with parsing command params: Syntax error: Unexpected \"nosuchcmd\": at \">>nosuchcmd<<\"\n"`), "Entity.runCommand")
		check(wait(`KE:se {"id":"kef:p","message":"from player","sourceType":"Entity","ent":"minecraft:player"}`, 3), "プレイヤーの /scriptevent（sourceEntity）")
		check(wait(`KE:cb.types {"src":"Entity","i":1,"f":2.5,"b":true,"loc":[`, 3) && has(`"pl":[true],"en":true}`) && has(`KE:p.rc.custom {"ok":1}`), "独自コマンドの Location（~）・PlayerSelector・EntitySelector")
		check(wait(`KE:cb.run {"name":"ReferenceError","message":"Native function [Entity::runCommand] cannot be used in restricted execution."`, 3), "独自コマンドの中の runCommand は ReferenceError（BDS と同じ）")
		// 通信
		check(wait(`KE:http.post {"status":200,"body":"{\"ok\":true,\"path\":\"/kef/post?x=1\",\"method\":\"POST\",\"body\":\"{\\\"a\\\":1}\"}"}`, 5), "http POST（偽の Core）")
		check(wait(`KE:http.put {"status":200`, 3) && has(`\"method\":\"PUT\",\"body\":\"pp\"`) && wait(`KE:http.get {"status":200`, 3), "http PUT・http.get")
		check(wait(`KE:http.blocked {"rej":{"name":"UriNotAllowedError"`, 3) && has(`"uriNA":true`) && wait(`KE:http.blocked2 {"rej":{"name":"UriNotAllowedError"`, 3), "許していない宛先の http → UriNotAllowedError")
		check(wait(`KE:http.refused {"rej":{"name":"InternalHttpRequestError","message":"Internal HTTP error occurred with message '0x80004005' and code -2147467259."`, 5), "届かない http → InternalHttpRequestError（BDS と同じ文）")
		check(has(`KE:http.bad {"rej":{"name":"MalformedUriError","message":"Supported URI schemes are 'https' and 'http', the value '' provided is invalid."`), "形の悪い URI → MalformedUriError（BDS と同じ文）")
		check(wait(`KE:http.secret {"sec":"FAKE-SECRET-EF","lit":"lit"}`, 3), "SecretString は見出しで相手に届く（スクリプトには見えない）")
		check(wait(`KE:ws.ok {"isOpen":true,"keys":["afterEvents"]}`, 5), "websocket.connect（偽の WS）")
		check(wait(`KE:ws.msgs ["echo:hello","push0","push1","push2"]`, 5), "WebSocket の送る・受ける（message イベント）")
		check(wait(`KE:ws.close {"reason":0,"isOpen":false}`, 5) && wait(`KE:ws.sendAfterClose {"err":{"name":"WebSocketNotConnectedError","message":"This web socket is not connected."`, 3), "相手が閉じた → close（reason 0）・閉じたあとの send は WebSocketNotConnectedError")
		check(wait(`KE:ws.self.after {"isOpen":false}`, 3) && wait(`KE:ws.self.close {"reason":1,"isOpen":false}`, 3) && has(`KE:ws.self.closeAgain {"err":{"name":"WebSocketNotConnectedError"`), "自分で閉じる → isOpen false・close（reason 1）")
		check(wait(`KE:ws.blocked {"rej":{"name":"UriNotAllowedError"`, 3), "許していない宛先の WebSocket → UriNotAllowedError")
		check(wait(`KE:ws.refused {"rej":{"name":"InternalWebSocketError","message":"Internal Web Socket error occurred with message '0x6f' and code 111."`, 5), "届かない WebSocket → InternalWebSocketError（BDS と同じ文）")
		check(has(`KE:ws.http {"rej":{"name":"MalformedUriError","message":"Supported URI schemes are 'wss' and 'ws', the value 'http' provided is invalid."`), "ws でない URI → MalformedUriError")
		// フォーム
		fmt.Printf("[%s] > チャット !forms\n", name)
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: "!forms"})
		check(wait(`KE:form.action {"canceled":false,"sel":2}`, 5), "ActionFormData（header・label・divider・画像つきボタン → selection）")
		check(wait(`KE:form.modal {"canceled":false,"vals":[null,null,null,"abc",false,6,0]}`, 5), "ModalFormData（label・header・divider・textField・toggle・slider・dropdown・submitButton）")
		check(wait(`KE:form.modal2 {"canceled":false,"vals":["t2",3,0,true]}`, 5), "ModalFormData（既定値なし）")
		check(wait(`KE:form.message {"canceled":false,"sel":1}`, 5), "MessageFormData（button2 → selection 1）")
		check(wait(`KE:form.busy {"tries":3,"canceled":false,"sel":0}`, 5), "FormCancelationReason.UserBusy（2 回断られて 3 回目に出せる）")
		check(wait(`KE:form.empty {"canceled":true,"reason":"UserClosed"}`, 5), "閉じた → UserClosed")
		check(wait(`KE:form.closed {"canceled":true,"reason":"UserClosed"}`, 5), "uiManager.closeAllForms（ClientBoundCloseForm → 閉じた返事）")
		mu.Lock()
		check(closeForm > 0, "ClientBoundCloseForm が届く")
		for title, want := range bdsForms {
			got, ok := formJSON[title]
			var a, b any
			_ = json.Unmarshal([]byte(want), &a)
			_ = json.Unmarshal([]byte(got), &b)
			check(ok && reflect.DeepEqual(a, b), fmt.Sprintf("フォーム %q の JSON が BDS と同じ", title))
			if ok && !reflect.DeepEqual(a, b) {
				fmt.Printf("[%s]   BDS : %s\n[%s]   karo: %s\n", name, want, name, got)
			}
		}
		// AvailableCommands（BDS と同じ型・列挙・権限）
		check(cmds != nil, "AvailableCommands が届く")
		if cmds != nil {
			got := describeCustom(cmds)
			want := map[string]string{
				"kef:types":  "any flags=0 aliases=[kef:types types] | i:arg1 f:arg3 b:enum(Boolean) loc:arg64 pl:arg8 en:arg8 s?:arg56",
				"kef:types2": "any flags=0 aliases=[kef:types2 types2] | bt:enum(Block)/2 it:enum(Item)/2 et:enum(EntityType) color:soft(kef:color=red,blue,light_green) n?:arg1 rest?:arg56",
				"kef:pick":   "any flags=0 aliases=[kef:pick pick] | c:soft(kef:color=red,blue,light_green)",
				"kef:fail":   "any flags=128 aliases=[kef:fail fail] |",
				"kef:gd":     "gamedirectors flags=0 aliases=[kef:gd gd] |",
			}
			for n, w := range want {
				check(got[n] == w, "AvailableCommands の "+n+"（BDS と同じ形）")
				if got[n] != w {
					fmt.Printf("[%s]   want: %s\n[%s]   got : %s\n", name, w, name, got[n])
				}
			}
			// karo は運営（Operator）を level 4 として扱うので owner まで届く（commands.rs の level_of）。権限で絞ること自体は with_custom
			_, ownerSeen := got["kef:owner"]
			check(ownerSeen, "権限の独自コマンド（owner）も運営には届く")
		}
		mu.Unlock()
		for _, r := range results {
			fmt.Printf("[%s] %s\n", name, r)
		}
	}()
}

// 独自コマンド（kef:）の形を 1 行に
func describeCustom(p *packet.AvailableCommands) map[string]string {
	out := map[string]string{}
	perm := []string{"any", "gamedirectors", "admin", "host", "owner"}
	for _, c := range p.Commands {
		if !strings.HasPrefix(c.Name, "kef:") {
			continue
		}
		var al []string
		if int(c.AliasesOffset) < len(p.Enums) {
			for _, i := range p.Enums[c.AliasesOffset].ValueIndices {
				al = append(al, p.EnumValues[i])
			}
		}
		pl := "?"
		if int(c.PermissionLevel) < len(perm) {
			pl = perm[c.PermissionLevel]
		}
		s := fmt.Sprintf("%s flags=%d aliases=%v |", pl, c.Flags, al)
		for _, ov := range c.Overloads {
			for _, a := range ov.Parameters {
				n := a.Name
				if a.Optional {
					n += "?"
				}
				t := fmt.Sprintf("arg%d", a.Type&0xffff)
				if a.Type&protocol.CommandArgSoftEnum != 0 {
					e := p.DynamicEnums[a.Type&0xffff]
					t = fmt.Sprintf("soft(%s=%s)", e.Type, strings.Join(e.Values, ","))
				} else if a.Type&protocol.CommandArgEnum != 0 {
					t = fmt.Sprintf("enum(%s)", p.Enums[a.Type&0xffff].Type)
				}
				if a.Options != 0 {
					t += fmt.Sprintf("/%d", a.Options)
				}
				s += " " + n + ":" + t
			}
		}
		out[c.Name] = s
	}
	return out
}
