package main

// cmdget: AvailableCommands を受けて、名前（KARO_CMD、既定 makecountry:get）のコマンドの形を書き出す。
//   BDS と karo-server で同じ出力になるかを見比べる（権限・flags・別名・引数の型・列挙の値の数）。

import (
	"fmt"
	"os"
	"strings"

	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func cmdgetHook(name string) {
	want := os.Getenv("KARO_CMD")
	if want == "" {
		want = "makecountry:get"
	}
	hooks = append(hooks, func(pk packet.Packet) {
		switch q := pk.(type) {
		case *packet.UpdateAbilities:
			fmt.Printf("[%s] cmdget: UpdateAbilities 人の権限=%d コマンドの権限=%d\n", name, q.AbilityData.PlayerPermissions, q.AbilityData.CommandPermissions)
			for _, l := range q.AbilityData.Layers {
				fmt.Printf("[%s] cmdget:   層 type=%d abilities=0x%x values=0x%x fly=%.3f walk=%.3f vfly=%.3f\n", name, l.Type, l.Abilities, l.Values, l.FlySpeed, l.WalkSpeed, l.VerticalFlySpeed)
			}
		case *packet.ContainerOpen:
			fmt.Printf("[%s] cmdget: ContainerOpen window=%d type=%d pos=%v uid=%d\n", name, q.WindowID, q.ContainerType, q.ContainerPosition, q.ContainerEntityUniqueID)
		case *packet.BlockActorData:
			fmt.Printf("[%s] cmdget: BlockActorData %v %s\n", name, q.Position, nbtTypes(q.NBTData))
		case *packet.CommandOutput:
			for _, m := range q.OutputMessages {
				fmt.Printf("[%s] cmdget: CommandOutput %v %s %v\n", name, m.Success, m.Message, m.Parameters)
			}
		case *packet.Text:
			fmt.Printf("[%s] cmdget: Text %d %s %v\n", name, q.TextType, q.Message, q.Parameters)
		case *packet.UpdateBlock:
			fmt.Printf("[%s] cmdget: UpdateBlock %v rid=%d\n", name, q.Position, q.NewBlockRuntimeID)
		case *packet.SetCommandsEnabled:
			fmt.Printf("[%s] cmdget: SetCommandsEnabled %v\n", name, q.Enabled)
		case *packet.SetPlayerGameType:
			fmt.Printf("[%s] cmdget: SetPlayerGameType %d\n", name, q.GameType)
		case *packet.UpdateSoftEnum:
			head := q.Options
			if len(head) > 3 {
				head = head[:3]
			}
			fmt.Printf("[%s] cmdget: UpdateSoftEnum %s 操作=%d 値 %d 個 先頭 %v\n", name, q.EnumType, q.ActionType, len(q.Options), head)
		}
		p, ok := pk.(*packet.AvailableCommands)
		if !ok {
			return
		}
		fmt.Printf("[%s] cmdget: コマンド %d 個・値 %d 個・列挙 %d 個・動的な列挙 %d 個\n", name, len(p.Commands), len(p.EnumValues), len(p.Enums), len(p.DynamicEnums))
		found := false
		for _, c := range p.Commands {
			short := want[strings.Index(want, ":")+1:]
			if c.Name != want && c.Name != short {
				continue
			}
			found = true
			al := []string{}
			if int(c.AliasesOffset) < len(p.Enums) {
				e := p.Enums[c.AliasesOffset]
				for _, i := range e.ValueIndices {
					if int(i) < len(p.EnumValues) {
						al = append(al, p.EnumValues[i])
					}
				}
				al = append([]string{"列挙 " + e.Type + ":"}, al...)
			} else {
				al = append(al, fmt.Sprintf("なし(%#x)", c.AliasesOffset))
			}
			fmt.Printf("[%s] cmdget: %s flags=%#x 権限=%d 別名=%v 重ね=%d 説明=%q\n", name, c.Name, c.Flags, c.PermissionLevel, al, len(c.Overloads), c.Description)
			for oi, o := range c.Overloads {
				for _, a := range o.Parameters {
					extra := ""
					if a.Type&protocol.CommandArgSoftEnum != 0 {
						i := a.Type &^ (protocol.CommandArgSoftEnum | protocol.CommandArgValid)
						if int(i) < len(p.DynamicEnums) {
							d := p.DynamicEnums[i]
							head := d.Values
							if len(head) > 3 {
								head = head[:3]
							}
							extra = fmt.Sprintf(" 動的な列挙[%d] %s 値 %d 個 先頭 %v", i, d.Type, len(d.Values), head)
						} else {
							extra = fmt.Sprintf(" 動的な列挙[%d] 範囲外", i)
						}
					} else if a.Type&protocol.CommandArgEnum != 0 {
						i := a.Type &^ (protocol.CommandArgEnum | protocol.CommandArgValid)
						if int(i) < len(p.Enums) {
							extra = fmt.Sprintf(" 列挙[%d] %s 値 %d 個", i, p.Enums[i].Type, len(p.Enums[i].ValueIndices))
						}
					}
					fmt.Printf("[%s] cmdget:   重ね%d %s type=%#x optional=%v options=%d%s\n", name, oi, a.Name, a.Type, a.Optional, a.Options, extra)
				}
			}
		}
		if !found {
			fmt.Printf("[%s] cmdget: %s が無い\n", name, want)
		}
	})
}
