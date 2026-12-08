package main

// ScriptAPI の C 持ち物・アイテム／D 次元・ブロックの試験（試験用パック tools/gt-join/script-pack/KaroScriptTestCD）。
//   scd    : チャット「?cd」でパックが試験を全部走らせ、「KTCD:ok/ng 名前」「KTCD:done 合格/全部」を返す。それを 確認OK/NG に直す。
//   scdperf: 「?cdperf」で getBlock・getEntities・getItem を多く呼んだ時間を返す。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func scdTest(conn *minecraft.Conn, mode, name string) {
	var mu sync.Mutex
	lines := []string{}
	done := make(chan struct{}, 1)
	hooks = append(hooks, func(pk packet.Packet) {
		if p, ok := pk.(*packet.Text); ok && strings.HasPrefix(p.Message, "KTCD:") {
			mu.Lock()
			lines = append(lines, strings.TrimPrefix(p.Message, "KTCD:"))
			mu.Unlock()
			fmt.Printf("[%s] %s\n", name, p.Message)
			if strings.HasPrefix(p.Message, "KTCD:done") || strings.HasPrefix(p.Message, "KTCD:perf") {
				select {
				case done <- struct{}{}:
				default:
				}
			}
		}
	})
	go func() {
		time.Sleep(2 * time.Second)
		msg := "?cd"
		if mode == "scdperf" {
			msg = "?cdperf"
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
