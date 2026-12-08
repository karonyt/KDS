package main

// ScriptAPI の受け持ち 1 のワールド側の試験（試験用パック tools/gt-join/script-pack/KaroScriptW1）。
//   sw1: チャット「?w1」でパックが試験を全部走らせ、「KTW1:ok/ng 名前」「KTW1:done 合格/全部」を返す。それを 確認OK/NG に直す。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func sw1Test(conn *minecraft.Conn, mode, name string) {
	var mu sync.Mutex
	lines := []string{}
	done := make(chan struct{}, 1)
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.Text); ok && strings.HasPrefix(p.Message, "KTW1:") {
			mu.Lock()
			lines = append(lines, strings.TrimPrefix(p.Message, "KTW1:"))
			mu.Unlock()
			fmt.Printf("[%s] %s\n", name, p.Message)
			if strings.HasPrefix(p.Message, "KTW1:done") || strings.HasPrefix(p.Message, "KTW1:perf") {
				select {
				case done <- struct{}{}:
				default:
				}
			}
		}
	})
	go func() {
		time.Sleep(2 * time.Second)
		msg := "?w1"
		if mode == "sw1perf" {
			msg = "?w1perf"
		}
		_ = conn.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: name, Message: msg})
		select {
		case <-done:
		case <-time.After(30 * time.Second):
			fmt.Printf("[%s] 確認NG: KTCD の返事が来ない\n", name)
			return
		}
		mu.Lock()
		defer mu.Unlock()
		for _, l := range lines {
			switch {
			case strings.HasPrefix(l, "ok "):
				fmt.Printf("[%s] 確認OK: %s\n", name, l[3:])
			case strings.HasPrefix(l, "ng "):
				fmt.Printf("[%s] 確認NG: %s\n", name, l[3:])
			case strings.HasPrefix(l, "perf "):
				fmt.Printf("[%s] 確認OK: %s\n", name, l)
			}
		}
	}()
}
