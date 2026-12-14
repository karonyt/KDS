package main

// !book <枠> <動作> ...: 本と羽ペンの BookEdit を送る（12/14 本の書き込みを BDS と比べる）
//   !book 0 replace <ページ> <文字>   !book 0 add <ページ> <文字>   !book 0 delete <ページ>
//   !book 0 swap <ページ> <ページ>    !book 0 sign <題> <書いた人>
// 文字の中の {あ*300} は「あ」を 300 回に、\s は空白に、\n は改行に置き換える。

import (
	"regexp"
	"strconv"
	"strings"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var bookRep = regexp.MustCompile(`\{([^*{}]+)\*(\d+)\}`)

func bookText(s string) string {
	s = bookRep.ReplaceAllStringFunc(s, func(m string) string {
		g := bookRep.FindStringSubmatch(m)
		n, _ := strconv.Atoi(g[2])
		return strings.Repeat(g[1], n)
	})
	s = strings.ReplaceAll(s, `\s`, " ")
	return strings.ReplaceAll(s, `\n`, "\n")
}

func bookEdit(conn *minecraft.Conn, line string) {
	f := strings.SplitN(line, " ", 5)
	if len(f) < 3 {
		return
	}
	slot, _ := strconv.Atoi(f[1])
	pk := &packet.BookEdit{InventorySlot: int32(slot)}
	arg := func(i int) string {
		if i < len(f) {
			return f[i]
		}
		return ""
	}
	num := func(i int) int32 { n, _ := strconv.Atoi(arg(i)); return int32(n) }
	switch f[2] {
	case "replace", "add":
		pk.ActionType = packet.BookActionReplacePage
		if f[2] == "add" {
			pk.ActionType = packet.BookActionAddPage
		}
		pk.PageNumber = num(3)
		pk.Text = bookText(arg(4))
	case "delete":
		pk.ActionType = packet.BookActionDeletePage
		pk.PageNumber = num(3)
	case "swap":
		pk.ActionType = packet.BookActionSwapPages
		pk.PageNumber = num(3)
		pk.SecondaryPageNumber = num(4)
	case "sign":
		pk.ActionType = packet.BookActionSign
		pk.Title = bookText(arg(3))
		pk.Author = bookText(arg(4))
		pk.XUID = ""
	}
	_ = conn.WritePacket(pk)
}
