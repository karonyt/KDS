// capture-bds: 本物の BDS（online-mode=false）へ入って、入室時に届くパケットをそのまま保存する。
// バニラのデータ（バイオーム・エンティティ・レシピ・コマンド・アイテムなど）を版ごとに写し取るための道具。
//
//	capture-bds <host:port> <出力フォルダ> [待つ秒]
package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func main() {
	if len(os.Args) == 3 && os.Args[1] == "decode" {
		decode(os.Args[2])
		return
	}
	if len(os.Args) >= 3 && os.Args[1] == "dump" {
		prefix := ""
		if len(os.Args) > 3 {
			prefix = os.Args[3]
		}
		dump(os.Args[2], prefix)
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "ddblocks" {
		ddblocks(os.Args[2], os.Args[3])
		return
	}
	if len(os.Args) == 3 && os.Args[1] == "commands" {
		decodeCommands(os.Args[2])
		return
	}
	if len(os.Args) < 3 {
		fmt.Println("使い方: capture-bds <host:port> <出力フォルダ> [待つ秒]")
		os.Exit(2)
	}
	addr, out := os.Args[1], os.Args[2]
	wait := 10
	if len(os.Args) > 3 {
		wait, _ = strconv.Atoi(os.Args[3])
	}
	_ = os.MkdirAll(out, 0o755)
	pool := packet.NewServerPool()
	var mu sync.Mutex
	counts := map[uint32]int{}
	names := map[uint32]string{}
	var order []uint32
	local := ""
	all := map[uint32]bool{}
	for _, s := range strings.Split(os.Getenv("CAPTURE_ALL"), ",") {
		if n, err := strconv.Atoi(strings.TrimSpace(s)); err == nil {
			all[uint32(n)] = true
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	// http:// で始まれば NetherNet（karo-server）、それ以外は RakNet（BDS）
	dial := func(d minecraft.Dialer) (*minecraft.Conn, error) {
		if strings.HasPrefix(addr, "http://") {
			return d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
		}
		return d.DialContext(ctx, "raknet", addr)
	}
	conn, err := dial(minecraft.Dialer{
		ErrorLog:     slog.New(slog.NewTextHandler(os.Stderr, nil)),
		IdentityData: login.IdentityData{DisplayName: "karocapture"},
		PacketFunc: func(h packet.Header, payload []byte, src, dst net.Addr) {
			mu.Lock()
			defer mu.Unlock()
			// 最初に送るのは自分（RequestNetworkSettings）。その送り元を自分として除く
			if local == "" {
				local = src.String()
			}
			if src.String() == local {
				return
			}
			name := strconv.Itoa(int(h.PacketID))
			if f, ok := pool[h.PacketID]; ok {
				name = reflect.TypeOf(f()).Elem().Name()
			}
			if counts[h.PacketID] == 0 {
				order = append(order, h.PacketID)
				names[h.PacketID] = name
				_ = os.WriteFile(filepath.Join(out, fmt.Sprintf("%03d_%s.bin", h.PacketID, name)), payload, 0o644)
			}
			// CAPTURE_ALL=165,13 のように並べた番号は、届いたものを全部 <番号>_<名前>_<何個目>.bin に残す
			if all[h.PacketID] {
				_ = os.WriteFile(filepath.Join(out, fmt.Sprintf("%03d_%s_%04d.bin", h.PacketID, name, counts[h.PacketID])), payload, 0o644)
			}
			counts[h.PacketID]++
		},
	})
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	gd := conn.GameData()
	if b, err := json.MarshalIndent(gd, "", " "); err == nil {
		_ = os.WriteFile(filepath.Join(out, "game_data.json"), b, 0o644)
	}
	go func() {
		for {
			if _, err := conn.ReadPacket(); err != nil {
				return
			}
		}
	}()
	time.Sleep(time.Duration(wait) * time.Second)
	_ = conn.Close()
	mu.Lock()
	defer mu.Unlock()
	f, _ := os.Create(filepath.Join(out, "index.txt"))
	defer f.Close()
	for _, id := range order {
		fmt.Fprintf(f, "%d\t%s\t%d\n", id, names[id], counts[id])
		fmt.Printf("%3d %-36s %d\n", id, names[id], counts[id])
	}
}


// decode: 写したパケットのうち、サーバーが中身を使うもの（レシピ）を JSON にする。
func decode(dir string) {
	b, err := os.ReadFile(filepath.Join(dir, "052_CraftingData.bin"))
	if err != nil {
		fmt.Println("NG:", err)
		os.Exit(1)
	}
	var pk packet.CraftingData
	func() {
		defer func() {
			if r := recover(); r != nil {
				fmt.Println("NG 読めない:", r)
				os.Exit(1)
			}
		}()
		pk.Marshal(protocol.NewReader(bytes.NewReader(b), 0, false))
	}()
	out, _ := json.MarshalIndent(map[string]any{
		"shaped":              pk.ShapedRecipes,
		"shapeless":           pk.ShapelessRecipes,
		"multi":               pk.MultiRecipes,
		"user_data_shapeless": pk.UserDataShapelessRecipes,
		"shapeless_chemistry": pk.ShapelessChemistryRecipes,
		"shaped_chemistry":    pk.ShapedChemistryRecipes,
		"smithing_transform":  pk.SmithingTransformRecipes,
		"smithing_trim":       pk.SmithingTrimRecipes,
		"potion":              pk.PotionRecipes,
		"potion_container":    pk.PotionContainerChangeRecipes,
	}, "", " ")
	_ = os.WriteFile(filepath.Join(dir, "recipes.json"), out, 0o644)
	fmt.Printf("recipes.json: 形あり %d・形なし %d・multi %d・鍛冶 %d/%d・醸造 %d/%d\n", len(pk.ShapedRecipes), len(pk.ShapelessRecipes), len(pk.MultiRecipes),
		len(pk.SmithingTransformRecipes), len(pk.SmithingTrimRecipes), len(pk.PotionRecipes), len(pk.PotionContainerChangeRecipes))
}

// decodeCommands: BDS の AvailableCommands を、コマンドの形の一覧（commands.json）にする。
func decodeCommands(dir string) {
	b, err := os.ReadFile(filepath.Join(dir, "076_AvailableCommands.bin"))
	if err != nil {
		fmt.Println("NG:", err)
		os.Exit(1)
	}
	var pk packet.AvailableCommands
	pk.Marshal(protocol.NewReader(bytes.NewReader(b), 0, false))
	type param struct {
		Name     string `json:"name"`
		Type     string `json:"type"`
		Optional bool   `json:"optional,omitempty"`
	}
	type cmd struct {
		Name        string    `json:"name"`
		Description string    `json:"description"`
		Permission  byte      `json:"permission"`
		Aliases     []string  `json:"aliases,omitempty"`
		Overloads   [][]param `json:"overloads"`
	}
	var out []cmd
	for _, c := range pk.Commands {
		o := cmd{Name: c.Name, Description: c.Description, Permission: c.PermissionLevel}
		if c.AliasesOffset != 0xffffffff && int(c.AliasesOffset) < len(pk.Enums) {
			for _, i := range pk.Enums[c.AliasesOffset].ValueIndices {
				o.Aliases = append(o.Aliases, pk.EnumValues[i])
			}
		}
		for _, ov := range c.Overloads {
			var ps []param
			for _, p := range ov.Parameters {
				t := fmt.Sprintf("arg:%d", p.Type&0xffff)
				if p.Type&protocol.CommandArgEnum != 0 {
					e := pk.Enums[p.Type&0xffff]
					t = "enum:" + e.Type
				} else if p.Type&protocol.CommandArgSoftEnum != 0 {
					t = "soft:" + pk.DynamicEnums[p.Type&0xffff].Type
				} else if p.Type&protocol.CommandArgSuffixed != 0 {
					t = "suffix:" + pk.Suffixes[p.Type&0xffff]
				}
				ps = append(ps, param{p.Name, t, p.Optional})
			}
			o.Overloads = append(o.Overloads, ps)
		}
		out = append(out, o)
	}
	enums := map[string][]string{}
	for _, e := range pk.Enums {
		var vs []string
		for _, i := range e.ValueIndices {
			vs = append(vs, pk.EnumValues[i])
		}
		enums[e.Type] = vs
	}
	j, _ := json.MarshalIndent(map[string]any{"commands": out, "enums": enums}, "", " ")
	_ = os.WriteFile(filepath.Join(dir, "commands.json"), j, 0o644)
	fmt.Printf("コマンド %d 個\n", len(out))
}
