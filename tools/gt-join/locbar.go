package main

// ロケーターバー（LocatorBar パケット）を撮る。tools/addon-run/lb-probe が出す道しるべを、BDS と karo で並べて比べる（12/8）

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func locbarTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	fmt.Printf("[%s] LB 自分 unique=%d runtime=%d\n", name, gd.EntityUniqueID, gd.EntityRuntimeID)
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.LocatorBar:
			for _, x := range p.Waypoints {
				w := x.Waypoint
				o := map[string]any{"g": x.GroupHandle.String(), "act": x.Action, "flag": w.UpdateFlag}
				if v, ok := w.Visible.Value(); ok {
					o["vis"] = v
				}
				if v, ok := w.WorldPosition.Value(); ok {
					o["pos"] = []any{v.Position[0], v.Position[1], v.Position[2], v.DimensionID}
				}
				if v, ok := w.TexturePath.Value(); ok {
					o["tex"] = v
				}
				if v, ok := w.IconSize.Value(); ok {
					o["size"] = []float32{v[0], v[1]}
				}
				if v, ok := w.Colour.Value(); ok {
					o["col"] = fmt.Sprintf("%08x", uint32(v))
				}
				if v, ok := w.ClientPositionAuthority.Value(); ok {
					o["cpa"] = v
				}
				if v, ok := w.ActorUniqueID.Value(); ok {
					o["actor"] = v
				}
				b, _ := json.Marshal(o)
				fmt.Printf("[%s] LB %s\n", name, b)
			}
		case *packet.Text:
			if strings.Contains(p.Message, "LBS") {
				fmt.Printf("[%s] LB 段 %s\n", name, p.Message)
			}
		case *packet.AddActor:
			fmt.Printf("[%s] LB 実体 %s unique=%d\n", name, p.EntityType, p.EntityUniqueID)
		}
	})
}
