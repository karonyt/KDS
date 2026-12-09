package main

// dump: 写したパケット（StartGame・ItemRegistry・CreativeContent）を、比べやすい 1 行 1 件の文字にする。
// NBT は型つき・キー順（順番の違いはクライアントに関係ないので見ない）。
//
//	capture-bds dump <フォルダ> [前置き]
//	→ <フォルダ>/dump-blocks.txt（StartGame の BlockProperties: 名前 TAB NBT）
//	   <フォルダ>/dump-items.txt（ItemRegistry: 名前 TAB 番号 TAB component_based TAB 版 TAB NBT）
//	   <フォルダ>/dump-creative.txt（CreativeContent: グループと、アイテムを名前で）
//	前置きを付けると、その前置きで始まる名前だけ（例: mc:）。

import (
	"bytes"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strconv"
	"strings"

	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func canon(v any) string {
	switch x := v.(type) {
	case map[string]any:
		ks := make([]string, 0, len(x))
		for k := range x {
			ks = append(ks, k)
		}
		sort.Strings(ks)
		var b strings.Builder
		b.WriteString("{")
		for i, k := range ks {
			if i > 0 {
				b.WriteString(",")
			}
			b.WriteString(strconv.Quote(k))
			b.WriteString(":")
			b.WriteString(canon(x[k]))
		}
		b.WriteString("}")
		return b.String()
	case []any:
		var b strings.Builder
		b.WriteString("[")
		for i, e := range x {
			if i > 0 {
				b.WriteString(",")
			}
			b.WriteString(canon(e))
		}
		b.WriteString("]")
		return b.String()
	case []map[string]any:
		var b strings.Builder
		b.WriteString("[")
		for i, e := range x {
			if i > 0 {
				b.WriteString(",")
			}
			b.WriteString(canon(e))
		}
		b.WriteString("]")
		return b.String()
	case string:
		return "s" + strconv.Quote(x)
	case uint8:
		return fmt.Sprintf("b%d", x)
	case int16:
		return fmt.Sprintf("h%d", x)
	case int32:
		return fmt.Sprintf("i%d", x)
	case int64:
		return fmt.Sprintf("l%d", x)
	case float32:
		if math.IsNaN(float64(x)) {
			return "fNaN"
		}
		return "f" + strconv.FormatFloat(float64(x), 'g', -1, 32)
	case float64:
		return "d" + strconv.FormatFloat(x, 'g', -1, 64)
	case nil:
		return "nil"
	default:
		// 型の決まったスライス（List）は中身を同じ書き方で。配列（[N]int32 = IntArray など）は型名つき
		rv := reflect.ValueOf(x)
		if rv.Kind() == reflect.Slice {
			var b strings.Builder
			b.WriteString("[")
			for i := 0; i < rv.Len(); i++ {
				if i > 0 {
					b.WriteString(",")
				}
				b.WriteString(canon(rv.Index(i).Interface()))
			}
			b.WriteString("]")
			return b.String()
		}
		return fmt.Sprintf("%T%v", x, x)
	}
}

func dump(dir, prefix string) {
	rd := func(f string) []byte {
		b, err := os.ReadFile(filepath.Join(dir, f))
		if err != nil {
			fmt.Println("NG:", err)
			os.Exit(1)
		}
		return b
	}
	keep := func(n string) bool { return prefix == "" || strings.HasPrefix(n, prefix) }
	// ItemRegistry（盾の番号を先に知る）
	var ir packet.ItemRegistry
	ir.Marshal(protocol.NewReader(bytes.NewReader(rd("162_ItemRegistry.bin")), 0, false))
	shield := int32(0)
	names := map[int32]string{}
	var items strings.Builder
	for _, it := range ir.Items {
		names[int32(it.RuntimeID)] = it.Name
		if it.Name == "minecraft:shield" {
			shield = int32(it.RuntimeID)
		}
		if keep(it.Name) {
			fmt.Fprintf(&items, "%s\t%d\t%v\t%d\t%s\n", it.Name, it.RuntimeID, it.ComponentBased, it.Version, canon(it.Data))
		}
	}
	_ = os.WriteFile(filepath.Join(dir, "dump-items.txt"), []byte(items.String()), 0o644)
	// StartGame
	var sg packet.StartGame
	sg.Marshal(protocol.NewReader(bytes.NewReader(rd("011_StartGame.bin")), shield, false))
	var blocks strings.Builder
	nb := 0
	for _, b := range sg.Blocks {
		if keep(b.Name) {
			nb++
			fmt.Fprintf(&blocks, "%s\t%s\n", b.Name, canon(b.Properties))
		}
	}
	_ = os.WriteFile(filepath.Join(dir, "dump-blocks.txt"), []byte(blocks.String()), 0o644)
	// CreativeContent
	var cc packet.CreativeContent
	cc.Marshal(protocol.NewReader(bytes.NewReader(rd("145_CreativeContent.bin")), shield, false))
	var cr strings.Builder
	stack := func(s protocol.ItemStack) string {
		return fmt.Sprintf("%s meta=%d n=%d brid=%d nbt=%s", names[s.NetworkID], s.MetadataValue, s.Count, s.BlockRuntimeID, canon(s.NBTData))
	}
	for i, g := range cc.Groups {
		fmt.Fprintf(&cr, "G%d\t%d\t%s\t%s\n", i, g.Category, g.Name, stack(g.Icon))
	}
	for _, it := range cc.Items {
		fmt.Fprintf(&cr, "I%d\tg=%d\t%s\n", it.CreativeItemNetworkID, it.GroupIndex, stack(it.Item))
	}
	_ = os.WriteFile(filepath.Join(dir, "dump-creative.txt"), []byte(cr.String()), 0o644)
	// CraftingData（レシピ ID → 出来上がりのアイテム名。番号は名前に直す）
	var cd packet.CraftingData
	cd.Marshal(protocol.NewReader(bytes.NewReader(rd("052_CraftingData.bin")), shield, false))
	var rc strings.Builder
	outs := func(id string, l []protocol.ItemStack) {
		var b strings.Builder
		for _, s := range l {
			fmt.Fprintf(&b, " %s:%d*%d", names[s.NetworkID], s.MetadataValue, s.Count)
		}
		fmt.Fprintf(&rc, "%s\t%s\n", id, b.String())
	}
	for _, r := range cd.ShapedRecipes {
		outs(r.RecipeID, r.Output)
	}
	for _, r := range cd.ShapelessRecipes {
		outs(r.RecipeID, r.Output)
	}
	for _, r := range cd.SmithingTransformRecipes {
		outs(r.RecipeID, []protocol.ItemStack{r.Result})
	}
	for _, r := range cd.PotionRecipes {
		fmt.Fprintf(&rc, "potion\t%s:%d %s:%d %s:%d\n", names[r.InputPotionID], r.InputPotionMetadata, names[r.ReagentItemID], r.ReagentItemMetadata, names[r.OutputPotionID], r.OutputPotionMetadata)
	}
	for _, r := range cd.PotionContainerChangeRecipes {
		fmt.Fprintf(&rc, "container\t%s %s %s\n", names[r.InputItemID], names[r.ReagentItemID], names[r.OutputItemID])
	}
	_ = os.WriteFile(filepath.Join(dir, "dump-recipes.txt"), []byte(rc.String()), 0o644)
	fmt.Printf("ブロック %d/%d・アイテム %d・クリエイティブ グループ %d アイテム %d・レシピ %d\n", nb, len(sg.Blocks), len(ir.Items), len(cc.Groups), len(cc.Items), len(cd.ShapedRecipes)+len(cd.ShapelessRecipes))
}

// ddblocks: StartGame の BlockProperties（データで定義されたバニラのブロック）を、dragonfly の data_driven_blocks.nbt と同じ形
// （リトルエンディアンの NBT: {blocks: [{name, components}]}）で書く。dragonfly がまだ追いついていない版の BDS 用。
func ddblocks(dir, out string) {
	b, err := os.ReadFile(filepath.Join(dir, "011_StartGame.bin"))
	if err != nil {
		fmt.Println("NG:", err)
		os.Exit(1)
	}
	var sg packet.StartGame
	// 末尾の欄は写しに無いことがある（EOF で panic する）。ブロックの表はその前にあるので、読めた所までを使う
	func() {
		defer func() { _ = recover() }()
		sg.Marshal(protocol.NewReader(bytes.NewReader(b), 0, false))
	}()
	if len(sg.Blocks) == 0 {
		fmt.Println("NG: StartGame からブロックの表を読めない")
		os.Exit(1)
	}
	list := make([]any, 0, len(sg.Blocks))
	for _, e := range sg.Blocks {
		list = append(list, map[string]any{"name": e.Name, "components": e.Properties})
	}
	enc, err := nbt.MarshalEncoding(map[string]any{"blocks": list}, nbt.LittleEndian)
	if err != nil {
		fmt.Println("NG:", err)
		os.Exit(1)
	}
	if err := os.WriteFile(out, enc, 0o644); err != nil {
		fmt.Println("NG:", err)
		os.Exit(1)
	}
	fmt.Printf("データで定義されたブロック %d 個 → %s\n", len(list), out)
}
