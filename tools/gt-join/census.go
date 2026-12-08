package main

// census: 他鯖のパックを入れたサーバー（BDS / karo）に入り、読み込まれた独自の物を数える（12/8 「統合版のアドオンは全部動く」の表）。
// 独自ブロック（StartGame の CustomBlocks・名前空間が minecraft: 以外）・独自アイテム（ItemRegistry）・独自エンティティ（AvailableActorIdentifiers）・
// 入ってから KARO_CENSUS_SECS 秒（既定 20）に届いたフォームと文の数。最後に「CENSUS …」の 1 行と、名前の一覧を census-<名前>.txt に書く。

import (
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var censusMu sync.Mutex
var censusEnts []string

// main.go の読み取りから呼ぶ（AvailableActorIdentifiers は入る途中で届く）
func censusActors(b []byte) {
	var m map[string]any
	if err := nbt.UnmarshalEncoding(b, &m, nbt.NetworkLittleEndian); err != nil {
		fmt.Println("census: エンティティの一覧を読めない:", err)
		return
	}
	// NBT のリストは []any でも []map[string]any でも来る
	var l []map[string]any
	switch v := m["idlist"].(type) {
	case []map[string]any:
		l = v
	case []any:
		for _, e := range v {
			if em, ok := e.(map[string]any); ok {
				l = append(l, em)
			}
		}
	}
	censusMu.Lock()
	defer censusMu.Unlock()
	censusEnts = censusEnts[:0]
	for _, em := range l {
		if id, ok := em["id"].(string); ok && !strings.HasPrefix(id, "minecraft:") {
			censusEnts = append(censusEnts, id)
		}
	}
	if os.Getenv("KARO_CENSUS_DEBUG") != "" {
		fmt.Printf("census: idlist の型 %T・%d 件\n", m["idlist"], len(l))
		if f, err := os.Create("census-idlist.txt"); err == nil {
			for _, em := range l {
				fmt.Fprintln(f, em["id"], em["bid"], em["rid"])
			}
			f.Close()
		}
	}
}

func census(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	var mu sync.Mutex
	forms, texts := 0, 0
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.ModalFormRequest:
			forms++
			_ = conn.WritePacket(&packet.ModalFormResponse{FormID: p.FormID, CancelReason: protocol.Option[uint8](packet.ModalFormCancelReasonUserClosed)})
		case *packet.Text:
			texts++
		}
	})
	secs := 20
	if v, err := strconv.Atoi(os.Getenv("KARO_CENSUS_SECS")); err == nil {
		secs = v
	}
	// パケットの読み取り（hooks）はこの関数が戻ってから main で回る。数えるのは裏で待ってから（gt-join の秒数は secs より長くする）
	go censusReport(gd, name, secs, &mu, &forms, &texts)
}

func censusReport(gd minecraft.GameData, name string, secs int, mu *sync.Mutex, formsP, textsP *int) {
	time.Sleep(time.Duration(secs) * time.Second)
	var blocks, items []string
	for _, b := range gd.CustomBlocks {
		if !strings.HasPrefix(b.Name, "minecraft:") {
			blocks = append(blocks, b.Name)
		}
	}
	for _, it := range gd.Items {
		if !strings.HasPrefix(it.Name, "minecraft:") {
			items = append(items, it.Name)
		}
	}
	censusMu.Lock()
	ents := append([]string(nil), censusEnts...)
	censusMu.Unlock()
	sort.Strings(blocks)
	sort.Strings(items)
	sort.Strings(ents)
	mu.Lock()
	fmt.Printf("CENSUS %s blocks=%d items=%d entities=%d forms=%d texts=%d\n", name, len(blocks), len(items), len(ents), *formsP, *textsP)
	mu.Unlock()
	if f, err := os.Create("census-" + name + ".txt"); err == nil {
		for _, s := range blocks {
			fmt.Fprintln(f, "block", s)
		}
		for _, s := range items {
			fmt.Fprintln(f, "item", s)
		}
		for _, s := range ents {
			fmt.Fprintln(f, "entity", s)
		}
		f.Close()
	}
}
