package main

// cmdcap の「!」で始まる行: パケットを直に送る（ストラクチャーブロックの試験。12/8）
//
//	!sbu x,y,z key=value...   StructureBlockUpdate
//	    type=data|save|load|corner|export  name= data= players=0/1 bb=0/1 size=x,y,z off=x,y,z rot=0..3 mirror=0..3
//	    ent=0/1(含めない=1 ではなく「含める」) blocks=0/1 integ=100 seed=0 trig=0/1 rs=0/1(0 memory 1 disk) water=0/1 pivot=x,y,z anim=0 dur=0
//	!req x,y,z key=value...   StructureTemplateDataRequest（rt=1 save から書き出し・2 load から・3 保存済みを問う）
//	!use x,y,z,face[,item]    ブロックを右クリック
//	!pos x,y,z                動く

import (
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var sbTick uint64 = 1000

// 1.26.66 の StructureBlockUpdate: 絞った名前は「あるか(bool)+文字」（gophertunnel v1.63.0 はただの文字で、BDS が invalid string で切る。12/8）
type sbUpdate struct{ packet.StructureBlockUpdate }

func (pk *sbUpdate) Marshal(io protocol.IO) {
	io.BlockPos(&pk.Position)
	io.String(&pk.StructureName)
	// 26.70 の gophertunnel は Optional[string] で持つ
	protocol.OptionalFunc(io, &pk.FilteredStructureName, io.String)
	io.String(&pk.DataField)
	io.Bool(&pk.IncludePlayers)
	io.Bool(&pk.ShowBoundingBox)
	io.Varint32(&pk.StructureBlockType)
	protocol.Single(io, &pk.Settings)
	io.Uint8(&pk.RedstoneSaveMode)
	io.Bool(&pk.ShouldTrigger)
	io.Bool(&pk.Waterlogged)
}

func sbPos(s string) protocol.BlockPos {
	f := strings.Split(s, ",")
	var p protocol.BlockPos
	for i := 0; i < 3 && i < len(f); i++ {
		n, _ := strconv.Atoi(strings.TrimSpace(f[i]))
		p[i] = int32(n)
	}
	return p
}

func sbKV(fields []string) map[string]string {
	m := map[string]string{}
	for _, f := range fields {
		k, v, _ := strings.Cut(f, "=")
		m[k] = v
	}
	return m
}

func sbSettings(m map[string]string) protocol.StructureSettings {
	num := func(k string, d float64) float64 {
		if v, ok := m[k]; ok {
			f, _ := strconv.ParseFloat(v, 64)
			return f
		}
		return d
	}
	st := protocol.StructureSettings{
		PaletteName:               "default",
		IgnoreEntities:            m["ent"] == "0",
		IgnoreBlocks:              m["blocks"] == "0",
		Size:                      sbPos(m["size"]),
		Offset:                    sbPos(m["off"]),
		Rotation:                  byte(num("rot", 0)),
		Mirror:                    byte(num("mirror", 0)),
		AnimationMode:             byte(num("anim", 0)),
		AnimationDuration:         float32(num("dur", 0)),
		Integrity:                 float32(num("integ", 100)),
		Seed:                      uint32(num("seed", 0)),
		LastEditingPlayerUniqueID: -1,
	}
	if v, ok := m["pivot"]; ok {
		f := strings.Split(v, ",")
		for i := 0; i < 3 && i < len(f); i++ {
			x, _ := strconv.ParseFloat(f[i], 32)
			st.Pivot[i] = float32(x)
		}
	}
	return st
}

func sbSend(conn *minecraft.Conn, gd minecraft.GameData, line string) {
	parts := strings.Fields(line)
	if len(parts) < 2 {
		return
	}
	switch parts[0] {
	case "sbu":
		m := sbKV(parts[2:])
		types := map[string]int32{"data": 0, "save": 1, "load": 2, "corner": 3, "invalid": 4, "export": 5}
		rs, _ := strconv.Atoi(m["rs"])
		_ = conn.WritePacket(&sbUpdate{packet.StructureBlockUpdate{
			Position: sbPos(parts[1]), StructureName: m["name"], FilteredStructureName: protocol.Option(m["name"]), DataField: m["data"],
			IncludePlayers: m["players"] == "1", ShowBoundingBox: m["bb"] != "0", StructureBlockType: types[m["type"]],
			Settings: sbSettings(m), RedstoneSaveMode: uint8(rs), ShouldTrigger: m["trig"] == "1", Waterlogged: m["water"] == "1",
		}})
	case "req":
		m := sbKV(parts[2:])
		rt, _ := strconv.Atoi(m["rt"])
		_ = conn.WritePacket(&packet.StructureTemplateDataRequest{StructureName: m["name"], Position: sbPos(parts[1]), Settings: sbSettings(m), RequestType: byte(rt)})
	case "use":
		f := strings.Split(parts[1], ",")
		var nid int32
		if len(f) > 4 && f[4] != "" {
			for _, it := range gd.Items {
				if it.Name == "minecraft:"+f[4] {
					nid = int32(it.RuntimeID)
				}
			}
		}
		face, _ := strconv.Atoi(f[3])
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: sbPos(strings.Join(f[:3], ",")), BlockFace: int32(face),
			ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, Position: gd.PlayerPosition,
			TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: nid}, Count: 1}},
		}})
	case "pos":
		f := strings.Split(parts[1], ",")
		var v mgl32.Vec3
		for i := 0; i < 3 && i < len(f); i++ {
			x, _ := strconv.ParseFloat(f[i], 32)
			v[i] = float32(x)
		}
		sbTick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: v, Tick: sbTick})
	}
}

// 構造物の NBT を短く（大きさ・ブロックの数・パレットの名前）
func sbTemplate(m map[string]any) string {
	if m == nil {
		return ""
	}
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	var b strings.Builder
	fmt.Fprintf(&b, "keys=%v size=%v origin=%v", keys, m["size"], m["structure_world_origin"])
	if st, ok := m["structure"].(map[string]any); ok {
		sk := make([]string, 0)
		for k := range st {
			sk = append(sk, k)
		}
		sort.Strings(sk)
		fmt.Fprintf(&b, " structure=%v", sk)
		if bi, ok := st["block_indices"].([]any); ok && len(bi) > 0 {
			if l0, ok := bi[0].([]any); ok {
				fmt.Fprintf(&b, " idx0=%v", l0)
			} else {
				fmt.Fprintf(&b, " idx0=%T", bi[0])
			}
		}
		if pal, ok := st["palette"].(map[string]any); ok {
			if d, ok := pal["default"].(map[string]any); ok {
				if bp, ok := d["block_palette"].([]any); ok {
					names := []string{}
					for _, x := range bp {
						if c, ok := x.(map[string]any); ok {
							names = append(names, fmt.Sprint(c["name"]))
						}
					}
					fmt.Fprintf(&b, " palette=%v", names)
				}
				if bpd, ok := d["block_position_data"].(map[string]any); ok {
					fmt.Fprintf(&b, " posdata=%d", len(bpd))
				}
			}
		}
		if es, ok := st["entities"].([]any); ok {
			fmt.Fprintf(&b, " entities=%d", len(es))
		}
	}
	return b.String()
}
