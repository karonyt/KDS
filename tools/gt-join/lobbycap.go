package main

// lobbycap: KARO_LOBBYCAP=1 のとき、ロビーの比べ（BDS / karo）に要るパケットを「CAP 種類|中身」の 1 行ずつで出す。
// earthplay の手順と一緒に使う（gt-join <addr> <名前> <秒> earthplay）。番号（ランタイム ID）は種類に置き換え、位置は 0.1 に丸める。
// 比べは CAP 行を sort して diff する（tools/gt-join/lobby-diff.py）。

import (
	"fmt"
	"os"
	"sort"
	"strings"
	"sync"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func lobbyCap(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	if os.Getenv("KARO_LOBBYCAP") == "" {
		return
	}
	var mu sync.Mutex
	types := map[uint64]string{}
	uniq := map[int64]string{}
	types[gd.EntityRuntimeID] = "self"
	uniq[gd.EntityUniqueID] = "self"
	v3 := func(p mgl32.Vec3) string { return fmt.Sprintf("%.1f,%.1f,%.1f", p[0], p[1], p[2]) }
	out := func(kind, s string) { fmt.Printf("CAP %s|%s\n", kind, s) }
	out("start", fmt.Sprintf("pos=%s yaw=%.0f mode=%d world=%q dim=%d diff=%d time=%d", v3(gd.PlayerPosition), gd.Yaw, gd.PlayerGameMode, gd.WorldName, gd.Dimension, gd.Difficulty, gd.Time))
	out("start", fmt.Sprintf("worldspawn=%v worldmode=%d perm=%d", gd.WorldSpawn, gd.WorldGameMode, gd.PlayerPermissions))
	rules := []string{}
	for _, r := range gd.GameRules {
		rules = append(rules, fmt.Sprintf("%s=%v", r.Name, r.Value))
	}
	sort.Strings(rules)
	out("gamerules", strings.Join(rules, " "))
	cd := conn.ClientData()
	fmt.Printf("CLIENT DeviceId=%s PlayFabId=%s SelfSignedId=%s\n", cd.DeviceID, cd.PlayFabID, cd.SelfSignedID)
	label := func(rid uint64) string {
		mu.Lock()
		defer mu.Unlock()
		if t, ok := types[rid]; ok {
			return t
		}
		return "?"
	}
	nameTag := func(m protocol.EntityMetadata) string {
		if v, ok := m[protocol.EntityDataKeyName]; ok {
			return fmt.Sprint(v)
		}
		return ""
	}
	props := func(p protocol.EntityProperties) string {
		s := []string{}
		for _, x := range p.IntegerProperties {
			s = append(s, fmt.Sprintf("i%d=%d", x.Index, x.Value))
		}
		for _, x := range p.FloatProperties {
			s = append(s, fmt.Sprintf("f%d=%.2f", x.Index, x.Value))
		}
		return strings.Join(s, " ")
	}
	soundCount := map[string]int{}
	itemNames := map[int32]string{}
	for _, it := range gd.Items {
		itemNames[int32(it.RuntimeID)] = it.Name
	}
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.AddActor:
			mu.Lock()
			types[p.EntityRuntimeID] = p.EntityType
			uniq[p.EntityUniqueID] = p.EntityType
			mu.Unlock()
			sc := ""
			if v, ok := p.EntityMetadata[protocol.EntityDataKeyScale]; ok {
				sc = fmt.Sprint(v)
			}
			out("actor", fmt.Sprintf("%s pos=%s yaw=%.0f tag=%q scale=%s props=[%s] links=%d", p.EntityType, v3(p.Position), p.Yaw, nameTag(p.EntityMetadata), sc, props(p.EntityProperties), len(p.EntityLinks)))
		case *packet.AddPlayer:
			mu.Lock()
			types[p.EntityRuntimeID] = "player:" + p.Username
			mu.Unlock()
			out("player", fmt.Sprintf("%s pos=%s", p.Username, v3(p.Position)))
		case *packet.AddItemActor:
			out("item-actor", v3(p.Position))
		case *packet.SetActorData:
			if t := nameTag(p.EntityMetadata); t != "" {
				out("actor-tag", fmt.Sprintf("%s tag=%q", label(p.EntityRuntimeID), t))
			}
			if s := props(p.EntityProperties); s != "" {
				out("actor-props", fmt.Sprintf("%s %s", label(p.EntityRuntimeID), s))
			}
		case *packet.SetActorLink:
			mu.Lock()
			a, b := uniq[p.EntityLink.RiddenEntityUniqueID], uniq[p.EntityLink.RiderEntityUniqueID]
			mu.Unlock()
			out("link", fmt.Sprintf("%s <- %s type=%d", a, b, p.EntityLink.Type))
		case *packet.AnimateEntity:
			out("animate", fmt.Sprintf("%s next=%s ctl=%s", p.Animation, p.NextState, p.Controller))
		case *packet.SetDisplayObjective:
			out("objective", fmt.Sprintf("slot=%s name=%s disp=%q crit=%s sort=%d", p.DisplaySlot, p.ObjectiveName, p.DisplayName, p.CriteriaName, p.SortOrder))
		case *packet.SetScore:
			for _, e := range p.Entries {
				out("score", fmt.Sprintf("id=%d obj=%s name=%q score=%d", e.IdentityType, e.ObjectiveName, e.DisplayName, e.Score))
			}
		case *packet.RemoveObjective:
			out("objective-rm", p.ObjectiveName)
		case *packet.SpawnParticleEffect:
			out("particle", p.ParticleName)
		case *packet.PlaySound:
			mu.Lock()
			soundCount[p.SoundName]++
			n := soundCount[p.SoundName]
			mu.Unlock()
			if n <= 3 {
				out("sound", fmt.Sprintf("%s vol=%.2f pitch=%.2f", p.SoundName, p.Volume, p.Pitch))
			}
		case *packet.LevelSoundEvent:
			out("lsound", p.SoundType)
		case *packet.BossEvent:
			out("boss", fmt.Sprintf("ev=%d title=%q hp=%.2f", p.EventType, p.BossBarTitle, p.HealthPercentage))
		case *packet.Transfer:
			out("transfer", fmt.Sprintf("%s:%d reload=%v", p.Address, p.Port, p.ReloadWorld))
		case *packet.SetTitle:
			out("title", fmt.Sprintf("%d %q", p.ActionType, p.Text))
		case *packet.Text:
			out("text", fmt.Sprintf("t=%d src=%q %q %v", p.TextType, p.SourceName, p.Message, p.Parameters))
		case *packet.ModalFormRequest:
			out("form", string(p.FormData))
		case *packet.ServerSettingsResponse:
			out("settings-form", string(p.FormData))
		case *packet.AvailableCommands:
			n := []string{}
			for _, c := range p.Commands {
				n = append(n, c.Name)
			}
			sort.Strings(n)
			out("commands", strings.Join(n, " "))
		case *packet.UpdateAbilities:
			out("abilities", fmt.Sprintf("perm=%d cmdperm=%d", p.AbilityData.PlayerPermissions, p.AbilityData.CommandPermissions))
		case *packet.SetPlayerGameType:
			out("gametype", fmt.Sprint(p.GameType))
		case *packet.GameRulesChanged:
			for _, r := range p.GameRules {
				out("gamerule", fmt.Sprintf("%s=%v", r.Name, r.Value))
			}
		case *packet.MobEffect:
			if p.EntityRuntimeID == gd.EntityRuntimeID {
				out("effect", fmt.Sprintf("op=%d id=%d amp=%d", p.Operation, p.EffectType, p.Amplifier))
			}
		case *packet.MobEquipment:
			out("equip", fmt.Sprintf("%s slot=%d id=%d", label(p.EntityRuntimeID), p.HotBarSlot, p.NewItem.Stack.NetworkID))
		case *packet.InventorySlot:
			if p.WindowID == 0 && p.NewItem.Stack.NetworkID != 0 {
				out("inv", fmt.Sprintf("slot=%d %s x%d", p.Slot, itemNames[p.NewItem.Stack.NetworkID], p.NewItem.Stack.Count))
			}
		case *packet.InventoryContent:
			if p.WindowID == 0 {
				for i, it := range p.Content {
					if it.Stack.NetworkID != 0 {
						out("inv", fmt.Sprintf("slot=%d %s x%d", i, itemNames[it.Stack.NetworkID], it.Stack.Count))
					}
				}
			}
		case *packet.ToastRequest:
			out("toast", p.Title+" / "+p.Message)
		case *packet.CameraInstruction:
			out("camera", "instruction")
		case *packet.ClientBoundDebugRenderer, *packet.ClientBoundMapItemData:
			out(fmt.Sprintf("%T", pk), "")
		case *packet.Disconnect:
			out("disconnect", p.Message)
		case *packet.ChangeDimension:
			out("dimension", fmt.Sprintf("%d %s", p.Dimension, v3(p.Position)))
		case *packet.MovePlayer:
			if p.EntityRuntimeID == gd.EntityRuntimeID && (p.Mode == packet.MoveModeTeleport || p.Mode == packet.MoveModeReset) {
				out("tp", v3(p.Position))
			}
		}
	})
}
