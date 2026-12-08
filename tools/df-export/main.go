// df-export: dragonfly（MIT）が持っているバニラの振る舞いを表にして書き出す。
// BDS は壊したときのドロップ・硬さ・重ねられる数などをファイルで持たない（中に直に書いてある）ため、
// dragonfly の実装を「見本」として使う。
//
//	go run . <出力.json>
package main

import (
	"encoding/json"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/df-mc/dragonfly/server/block"
	"github.com/df-mc/dragonfly/server/block/cube"
	"github.com/df-mc/dragonfly/server/item"
	"github.com/df-mc/dragonfly/server/item/enchantment"
	"github.com/df-mc/dragonfly/server/world"
)

type stateVal struct {
	K string `json:"k"`
	T string `json:"t"` // byte / int / string
	V any    `json:"v"`
}

type drop struct {
	Name  string `json:"name"`
	Meta  int16  `json:"meta,omitempty"`
	Count int    `json:"count"`
}

// outcome: 1 回の結果と、そうなる割合
type outcome struct {
	Items []drop  `json:"items"`
	P     float64 `json:"p"`
}

type blockOut struct {
	Name        string     `json:"name"`
	States      []stateVal `json:"states"`
	Hardness    float64    `json:"hardness"`
	Blast       float64    `json:"blast"`
	Light       uint8      `json:"light,omitempty"`
	Diffuse     *uint8     `json:"diffuse,omitempty"`
	Flame       []int      `json:"flame,omitempty"` // encouragement, flammability, lava
	Replaceable bool       `json:"replaceable,omitempty"`
	// 道具の種類 → 掘れる最低の段（0 = 素手でよい、-1 = 掘れない）
	Harvest map[string]int `json:"harvest,omitempty"`
	// 早く掘れる道具の種類
	Effective []string `json:"effective,omitempty"`
	// ドロップ: "hand"（ふつう）・"silk"（シルクタッチ）・"shears"
	Drops map[string]int `json:"drops,omitempty"`
	XP    []int          `json:"xp,omitempty"`
	// 当たり判定の箱（周りが空気のとき）と、面が固いか（下・上・北・南・西・東）
	Boxes [][6]float64 `json:"boxes"`
	Solid [6]bool      `json:"solid"`
}

type airSource struct{}

func (airSource) Block(cube.Pos) world.Block { return block.Air{} }

type itemOut struct {
	Name       string `json:"name"`
	Meta       int16  `json:"meta,omitempty"`
	MaxCount   int    `json:"max_count"`
	Durability int    `json:"durability,omitempty"`
	ToolType   string `json:"tool,omitempty"`
	Tier       int    `json:"tier,omitempty"`
	Attack     int    `json:"attack,omitempty"`
	Food       int    `json:"food,omitempty"`
	Saturation float64 `json:"saturation,omitempty"`
	Armour     string `json:"armour,omitempty"`
	Defence    float64 `json:"defence,omitempty"`
}

var toolNames = map[item.ToolType]string{item.TypePickaxe: "pickaxe", item.TypeAxe: "axe", item.TypeShovel: "shovel", item.TypeHoe: "hoe", item.TypeShears: "shears", item.TypeSword: "sword"}

func tierTools(tier item.ToolTier) map[string]item.Tool {
	return map[string]item.Tool{
		"pickaxe": item.Pickaxe{Tier: tier},
		"axe":     item.Axe{Tier: tier},
		"shovel":  item.Shovel{Tier: tier},
		"hoe":     item.Hoe{Tier: tier},
		"sword":   item.Sword{Tier: tier},
	}
}

func encodeStates(p map[string]any) []stateVal {
	var out []stateVal
	for k, v := range p {
		switch x := v.(type) {
		case bool:
			b := 0
			if x {
				b = 1
			}
			out = append(out, stateVal{k, "byte", b})
		case uint8:
			out = append(out, stateVal{k, "byte", int(x)})
		case int32:
			out = append(out, stateVal{k, "int", int(x)})
		case string:
			out = append(out, stateVal{k, "string", x})
		default:
			panic(fmt.Sprintf("状態の型 %T", v))
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].K < out[j].K })
	return out
}

func main() {
	tiers := []item.ToolTier{item.ToolTierWood, item.ToolTierStone, item.ToolTierIron, item.ToolTierDiamond}
	dropTable := []([]outcome){}
	dropIndex := map[string]int{}
	addDrops := func(f func() []item.Stack) int {
		const n = 200
		counts := map[string]int{}
		samples := map[string][]drop{}
		for i := 0; i < n; i++ {
			var ds []drop
			for _, s := range f() {
				if s.Empty() {
					continue
				}
				name, meta := s.Item().EncodeItem()
				ds = append(ds, drop{name, meta, s.Count()})
			}
			sort.Slice(ds, func(a, b int) bool { return ds[a].Name < ds[b].Name || (ds[a].Name == ds[b].Name && ds[a].Count < ds[b].Count) })
			b, _ := json.Marshal(ds)
			counts[string(b)]++
			samples[string(b)] = ds
		}
		var oc []outcome
		keys := make([]string, 0, len(counts))
		for k := range counts {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			items := samples[k]
			if items == nil {
				items = []drop{}
			}
			oc = append(oc, outcome{items, float64(counts[k]) / n})
		}
		key, _ := json.Marshal(oc)
		if i, ok := dropIndex[string(key)]; ok {
			return i
		}
		dropTable = append(dropTable, oc)
		dropIndex[string(key)] = len(dropTable) - 1
		return len(dropTable) - 1
	}
	world.DefaultBlockRegistry.Finalize()
	var blocks []blockOut
	for _, b := range world.Blocks() {
		name, props := b.EncodeBlock()
		o := blockOut{Name: name, States: encodeStates(props), Boxes: [][6]float64{}}
		func() {
			defer func() { _ = recover() }()
			m := b.Model()
			for _, bb := range m.BBox(cube.Pos{}, airSource{}) {
				mn, mx := bb.Min(), bb.Max()
				o.Boxes = append(o.Boxes, [6]float64{mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]})
			}
			for i, f := range cube.Faces() {
				o.Solid[i] = m.FaceSolid(cube.Pos{}, f, airSource{})
			}
		}()
		if l, ok := b.(block.LightEmitter); ok {
			o.Light = l.LightEmissionLevel()
		}
		if d, ok := b.(block.LightDiffuser); ok {
			v := d.LightDiffusionLevel()
			o.Diffuse = &v
		}
		if f, ok := b.(block.Flammable); ok {
			fi := f.FlammabilityInfo()
			lava := 0
			if fi.LavaFlammable {
				lava = 1
			}
			o.Flame = []int{fi.Encouragement, fi.Flammability, lava}
		}
		if _, ok := b.(block.Replaceable); ok {
			o.Replaceable = true
		}
		br, ok := b.(block.Breakable)
		if !ok {
			o.Hardness = -1
			blocks = append(blocks, o)
			continue
		}
		bi := br.BreakInfo()
		o.Hardness, o.Blast = bi.Hardness, bi.BlastResistance
		o.XP = []int{bi.XPDrops[0], bi.XPDrops[1]}
		o.Harvest = map[string]int{}
		if bi.Harvestable(item.ToolNone{}) {
			o.Harvest["hand"] = 0
		}
		for ti, tier := range tiers {
			for tn, t := range tierTools(tier) {
				if _, done := o.Harvest[tn]; done {
					continue
				}
				if bi.Harvestable(t) {
					o.Harvest[tn] = ti + 1
				}
			}
		}
		if bi.Harvestable(item.Shears{}) {
			o.Harvest["shears"] = 0
		}
		for tn, t := range tierTools(item.ToolTierDiamond) {
			if bi.Effective != nil && bi.Effective(t) {
				o.Effective = append(o.Effective, tn)
			}
		}
		if bi.Effective != nil && bi.Effective(item.Shears{}) {
			o.Effective = append(o.Effective, "shears")
		}
		sort.Strings(o.Effective)
		// ふつうのドロップ: 掘れるいちばん弱い道具で（素手で掘れれば素手）
		var best item.Tool = item.ToolNone{}
		if _, ok := o.Harvest["hand"]; !ok {
			for _, tn := range []string{"pickaxe", "axe", "shovel", "hoe", "sword"} {
				if lv, ok := o.Harvest[tn]; ok {
					best = tierTools(tiers[lv-1])[tn]
					break
				}
			}
		}
		o.Drops = map[string]int{}
		if bi.Drops != nil {
			o.Drops["hand"] = addDrops(func() []item.Stack { return bi.Drops(best, nil) })
			silkTool := item.Tool(item.Pickaxe{Tier: item.ToolTierDiamond})
			for _, e := range o.Effective {
				if e != "pickaxe" && e != "shears" && e != "sword" {
					silkTool = tierTools(item.ToolTierDiamond)[e]
				}
			}
			silk := []item.Enchantment{item.NewEnchantment(enchantment.SilkTouch, 1)}
			o.Drops["silk"] = addDrops(func() []item.Stack { return bi.Drops(silkTool, silk) })
			o.Drops["shears"] = addDrops(func() []item.Stack { return bi.Drops(item.Shears{}, nil) })
		}
		blocks = append(blocks, o)
	}
	var items []itemOut
	for _, it := range world.Items() {
		name, meta := it.EncodeItem()
		s := item.NewStack(it, 1)
		o := itemOut{Name: name, Meta: meta, MaxCount: s.MaxCount(), Durability: s.MaxDurability()}
		if t, ok := it.(item.Tool); ok {
			if tn, ok := toolNames[t.ToolType()]; ok {
				o.ToolType = tn
				o.Tier = t.HarvestLevel()
			}
		}
		if w, ok := it.(interface{ AttackDamage() float64 }); ok {
			o.Attack = int(w.AttackDamage())
		}
		if a, ok := it.(item.Armour); ok {
			o.Defence = a.DefencePoints()
			switch it.(type) {
			case item.Helmet:
				o.Armour = "head"
			case item.Chestplate:
				o.Armour = "chest"
			case item.Leggings:
				o.Armour = "legs"
			case item.Boots:
				o.Armour = "feet"
			}
		}
		items = append(items, o)
	}
	sort.Slice(items, func(i, j int) bool { return items[i].Name < items[j].Name || (items[i].Name == items[j].Name && items[i].Meta < items[j].Meta) })
	out := map[string]any{"blocks": blocks, "drop_table": dropTable, "items": items}
	f, err := os.Create(os.Args[1])
	if err != nil {
		panic(err)
	}
	enc := json.NewEncoder(f)
	if err := enc.Encode(out); err != nil {
		panic(err)
	}
	f.Close()
	nd := 0
	for _, b := range blocks {
		if len(b.Drops) > 0 {
			nd++
		}
	}
	fmt.Printf("ブロック %d 状態（ドロップあり %d）・ドロップの型 %d・アイテム %d\n", len(blocks), nd, len(dropTable), len(items))
	_ = strings.ToLower
}
