package main

// コマンドの出力を集める試験（cmdcap）。BDS と karo-server に同じ一覧を流して、出力を突き合わせる。
//   KARO_CMDFILE: 1 行 1 コマンド。空行と「#」で始まる行は飛ばす。「@sleep ミリ秒」で待つ。
//   1 つ送るごとに、その RequestID の CommandOutput が来るまで（最大 KARO_CMD_WAIT ミリ秒、既定 2000）待ち、
//   そのあと 150ms の間に来たチャット（Text）・タイトル（SetTitle）も一緒に書く。
//   出力: 「### 番号 コマンド」に続けて「= ok/ng 文の鍵 [引数] n=成功数」「~ text ...」「~ title ...」。

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func cmdCapTest(conn *minecraft.Conn, name string) {
	data, err := os.ReadFile(os.Getenv("KARO_CMDFILE"))
	if err != nil {
		fmt.Println("NG KARO_CMDFILE:", err)
		return
	}
	wait := 2000
	if v := os.Getenv("KARO_CMD_WAIT"); v != "" {
		wait, _ = strconv.Atoi(v)
	}
	var mu sync.Mutex
	cur := ""
	got := make(chan struct{}, 8)
	var buf []string
	late := map[string][]string{}
	last := ""
	type rec struct {
		line  string
		texts []string
	}
	var recs []rec
	blockN := map[string]int{}
	gd := conn.GameData()
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.CommandOutput:
			// 返事は RequestID ごとに分けて持つ（BDS は give などで遅れて返すことがある）
			id := p.CommandOrigin.RequestID
			// BDS は RequestID を返さない（空）。そのときは今待っているコマンド（無ければ最後に送ったもの）の返事にする
			if id == "" {
				id = cur
				if id == "" {
					id = last
				}
			}
			if len(p.OutputMessages) == 0 {
				late[id] = append(late[id], fmt.Sprintf("  = (空) n=%d", p.SuccessCount))
			}
			for _, m := range p.OutputMessages {
				ok := "ng"
				if m.Success {
					ok = "ok"
				}
				late[id] = append(late[id], fmt.Sprintf("  = %s %q %q n=%d", ok, m.Message, m.Parameters, p.SuccessCount))
			}
			if id == cur {
				select {
				case got <- struct{}{}:
				default:
				}
			}
		case *packet.Text:
			buf = append(buf, fmt.Sprintf("  ~ text t=%d src=%q %q %q", p.TextType, p.SourceName, p.Message, p.Parameters))
		case *packet.SetTitle:
			buf = append(buf, fmt.Sprintf("  ~ title t=%d %q", p.ActionType, p.Text))
		case *packet.BlockActorData:
			buf = append(buf, fmt.Sprintf("  ~ bad %v %s", p.Position, nbtTypes(p.NBTData)))
		case *packet.ContainerOpen:
			buf = append(buf, fmt.Sprintf("  ~ open w=%d type=%d %v uid=%d", p.WindowID, p.ContainerType, p.ContainerPosition, p.ContainerEntityUniqueID))
		case *packet.StructureTemplateDataResponse:
			buf = append(buf, fmt.Sprintf("  ~ stdr %q ok=%v type=%d %s", p.StructureName, p.Success, p.ResponseType, sbTemplate(p.StructureTemplate)))
		case *packet.PacketViolationWarning:
			buf = append(buf, fmt.Sprintf("  ~ violation type=%d sev=%d pid=%d %q", p.Type, p.Severity, p.PacketID, p.ViolationContext))
			fmt.Println("!! violation", p.Type, p.Severity, p.PacketID, p.ViolationContext, "cur=", cur)
		case *rawCam:
			buf = append(buf, "  ~ cam "+rawCamDesc(p.b))
		case *packet.UpdateClientInputLocks:
			buf = append(buf, fmt.Sprintf("  ~ locks %d", p.Locks))
		case *packet.ClientBoundControlSchemeSet:
			buf = append(buf, fmt.Sprintf("  ~ scheme %d", p.ControlScheme))
		case *packet.Disconnect:
			buf = append(buf, fmt.Sprintf("  ~ disconnect %d %q", p.Reason, p.Message))
		case *packet.UpdateBlock:
			if cur != "" {
				blockN[cur]++
			}
		}
	})
	// BDS は読み込み画面の終わり（ServerBoundLoadingScreen 1→2）が来るまで、操作や一部のコマンドを突き返す
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
	go func() {
		time.Sleep(2500 * time.Millisecond)
		i := 0
		for _, line := range strings.Split(string(data), "\n") {
			line = strings.TrimSpace(line)
			if line == "" || strings.HasPrefix(line, "#") {
				continue
			}
			if strings.HasPrefix(line, "@sleep ") {
				n, _ := strconv.Atoi(strings.TrimPrefix(line, "@sleep "))
				time.Sleep(time.Duration(n) * time.Millisecond)
				continue
			}
			i++
			mu.Lock()
			cur = strconv.Itoa(i)
			last = cur
			buf = nil
			mu.Unlock()
			for len(got) > 0 {
				<-got
			}
			if strings.HasPrefix(line, "!") {
				// パケットを直に送る（ストラクチャーブロックなど。sbcap.go）
				sbSend(conn, gd, line[1:])
				time.Sleep(time.Duration(wait/2) * time.Millisecond)
			} else {
				_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: cur}, Version: "latest"})
				select {
				case <-got:
				case <-time.After(time.Duration(wait) * time.Millisecond):
				}
			}
			time.Sleep(150 * time.Millisecond)
			mu.Lock()
			out := buf
			buf = nil
			cur = ""
			mu.Unlock()
			recs = append(recs, rec{line, out})
			fmt.Printf("#> %d %s\n", i, line)
		}
		// 最後に少し待って、遅れた返事も拾ってから書く
		time.Sleep(time.Duration(wait) * time.Millisecond)
		mu.Lock()
		for k, r := range recs {
			id := strconv.Itoa(k + 1)
			fmt.Printf("### %d %s\n", k+1, r.line)
			if len(r.texts) == 0 && len(late[id]) == 0 && blockN[id] == 0 {
				fmt.Println("  = (返事なし)")
			}
			for _, s := range r.texts {
				fmt.Println(s)
			}
			if n := blockN[id]; n > 0 {
				fmt.Printf("  ~ UpdateBlock %d 個\n", n)
			}
			for _, s := range late[id] {
				fmt.Println(s)
			}
		}
		mu.Unlock()
		fmt.Println("### 終わり")
		os.Exit(0)
	}()
}

// camDesc: CameraInstruction を 1 行に（Optional は有るものだけ）
func camDesc(p *packet.CameraInstruction) string {
	var out []string
	if v, ok := p.Set.Value(); ok {
		s := fmt.Sprintf("set preset=%d", v.Preset)
		if e, ok := v.Ease.Value(); ok {
			s += fmt.Sprintf(" ease=%d/%.3g", e.Type, e.Duration)
		}
		if x, ok := v.Position.Value(); ok {
			s += fmt.Sprintf(" pos=%.4g,%.4g,%.4g", x[0], x[1], x[2])
		}
		if x, ok := v.Rotation.Value(); ok {
			s += fmt.Sprintf(" rot=%.4g,%.4g", x[0], x[1])
		}
		if x, ok := v.Facing.Value(); ok {
			s += fmt.Sprintf(" facing=%.4g,%.4g,%.4g", x[0], x[1], x[2])
		}
		if x, ok := v.ViewOffset.Value(); ok {
			s += fmt.Sprintf(" view=%.4g,%.4g", x[0], x[1])
		}
		if x, ok := v.EntityOffset.Value(); ok {
			s += fmt.Sprintf(" entoff=%.4g,%.4g,%.4g", x[0], x[1], x[2])
		}
		if x, ok := v.Default.Value(); ok {
			s += fmt.Sprintf(" default=%v", x)
		}
		s += fmt.Sprintf(" ignoreStart=%v", v.IgnoreStartingValuesComponent)
		out = append(out, s)
	}
	if v, ok := p.Clear.Value(); ok {
		out = append(out, fmt.Sprintf("clear=%v", v))
	}
	if v, ok := p.Fade.Value(); ok {
		s := "fade"
		if t, ok := v.TimeData.Value(); ok {
			s += fmt.Sprintf(" time=%.3g,%.3g,%.3g", t.FadeInDuration, t.WaitDuration, t.FadeOutDuration)
		}
		if c, ok := v.Colour.Value(); ok {
			s += fmt.Sprintf(" rgb=%d,%d,%d,%d", c.R, c.G, c.B, c.A)
		}
		out = append(out, s)
	}
	if v, ok := p.Target.Value(); ok {
		s := "target"
		if c, ok := v.CenterOffset.Value(); ok {
			s += fmt.Sprintf(" off=%.4g,%.4g,%.4g", c[0], c[1], c[2])
		}
		s += fmt.Sprintf(" uidset=%v", v.EntityUniqueID != 0)
		out = append(out, s)
	}
	if v, ok := p.RemoveTarget.Value(); ok {
		out = append(out, fmt.Sprintf("removeTarget=%v", v))
	}
	if v, ok := p.FieldOfView.Value(); ok {
		out = append(out, fmt.Sprintf("fov=%.4g time=%.4g ease=%d clear=%v", v.FieldOfView, v.EaseTime, v.EaseType, v.Clear))
	}
	if _, ok := p.Spline.Value(); ok {
		out = append(out, "spline")
	}
	if v, ok := p.AttachToEntity.Value(); ok {
		out = append(out, fmt.Sprintf("attach uidset=%v", v != 0))
	}
	if v, ok := p.DetachFromEntity.Value(); ok {
		out = append(out, fmt.Sprintf("detach=%v", v))
	}
	return strings.Join(out, " ")
}
