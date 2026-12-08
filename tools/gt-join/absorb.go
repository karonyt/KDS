package main

// 12/8 アイテムの minecraft:damage_absorption（Earth の運営用の防具 mc:mod_* が使う）を BDS と karo で比べる（KARO_MODE=bpabsorb）。
// 頭に t:absorb（耐久なし）・t:absorb_dur（耐久 50）・t:absorb_fall（落下だけ・耐久 50）・鉄のヘルメットを被り、
// /damage で 4 ずつ（entity_attack と fall）受けて、体力と頭の物の Damage を出す。
// BDS は読み込み画面を閉じる（ServerBoundLoadingScreen 1→2）まで /damage などを突き返すので、先に送る（wt-combat の cmbcap.go と同じ）。

import (
	"fmt"
	"strings"
	"sync"

	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var (
	absMu     sync.Mutex
	absHealth float32 = -1
	absHead   string
	absFood   float32
	absSat    float32
)

func bpAbsorb(g *gx) {
	// BDS は入力（PlayerAuthInput）が来ないと人の tick（自然回復など）を進めないので、初めから送り続ける
	capTicker(g)
	_ = g.conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
	_ = g.conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
	hooks = append(hooks, func(pk packet.Packet) {
		absMu.Lock()
		defer absMu.Unlock()
		switch p := pk.(type) {
		case *packet.UpdateAttributes:
			if p.EntityRuntimeID != g.gd.EntityRuntimeID {
				return
			}
			for _, a := range p.Attributes {
				switch a.Name {
				case "minecraft:health":
					absHealth = a.Value
				case "minecraft:player.hunger":
					absFood = a.Value
				case "minecraft:player.saturation":
					absSat = a.Value
				}
			}
		case *packet.InventorySlot:
			if p.WindowID == 120 && p.Slot == 0 {
				absHead = fmt.Sprintf("%s dmg=%v", itemName(g, p.NewItem.Stack), p.NewItem.Stack.NBTData["Damage"])
			}
		case *packet.InventoryContent:
			if p.WindowID == 120 && len(p.Content) > 0 {
				absHead = fmt.Sprintf("%s dmg=%v", itemName(g, p.Content[0].Stack), p.Content[0].Stack.NBTData["Damage"])
			}
		}
	})
	g.cmd("/gamerule sendcommandfeedback true")
	g.cmd("/gamerule domobspawning false")
	g.cmd("/difficulty normal")
	g.cmd("/gamemode survival")
	g.sleep(1)
	state := func() (float32, string) {
		absMu.Lock()
		defer absMu.Unlock()
		return absHealth, absHead
	}
	for _, helm := range []string{"air", "iron_helmet", "t:absorb", "t:absorb_dur", "t:absorb_fall"} {
		for _, cause := range []string{"entity_attack", "fall"} {
			g.cmd("/effect @s instant_health 1 10 true")
			g.cmd(fmt.Sprintf("/replaceitem entity @s slot.armor.head 0 %s", helm))
			g.sleep(1.5)
			h0, _ := state()
			g.cmd(fmt.Sprintf("/damage @s 4 %s", cause))
			g.sleep(1.5)
			h1, head := state()
			capf("absorb %s %s health %.1f -> %.1f head %s", helm, cause, h0, h1, head)
		}
	}
	// 自然回復の速さ（満腹・隠し満腹度あり）: 6 受けて 0.5 秒ごとに 8 秒間の体力と満腹度
	g.cmd("/replaceitem entity @s slot.armor.head 0 air")
	g.cmd("/effect @s instant_health 1 10 true")
	g.sleep(1.5)
	g.cmd("/damage @s 6 entity_attack")
	tr := []string{}
	for i := 0; i < 16; i++ {
		g.sleep(0.5)
		h, _ := state()
		absMu.Lock()
		tr = append(tr, fmt.Sprintf("%.1f/%.0f/%.1f", h, absFood, absSat))
		absMu.Unlock()
	}
	capf("absorb regen %s", strings.Join(tr, " "))
	capf("absorb end")
}
