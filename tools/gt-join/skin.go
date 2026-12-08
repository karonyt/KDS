package main

// 肌の橋渡しの試験（KARO の src/game/skins_bridge.rs・src/java/skins.rs）。
//   skin       : 届いた PlayerList（追加）と PlayerSkin の肌を表示する（「肌: 名前 skin_id 幅x高さ 腕 マント 形」）。
//   skinchange : skin と同じに表示しつつ、2 秒後に PlayerSkin を 3 回すばやく送る（青→緑→赤。ほかの人には最後の赤だけ届くはず）。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func skinLine(kind, who string, s protocol.Skin) string {
	arm := "wide"
	if s.ArmSize == protocol.ArmSizeSlim {
		arm = "slim"
	}
	geo := "custom"
	if strings.Contains(string(s.SkinResourcePatch), "customSlim") {
		geo = "customSlim"
	}
	// 頭の前（8,8）の色
	px := ""
	if i := (8*int(s.SkinImageWidth) + 8) * 4; i+4 <= len(s.SkinData) {
		px = fmt.Sprintf("%02x%02x%02x%02x", s.SkinData[i], s.SkinData[i+1], s.SkinData[i+2], s.SkinData[i+3])
	}
	// 本物の統合版の検査に効く欄を全部（BDS と karo の送るものを 1 欄ずつ並べるため）
	geoIDs := strings.Count(string(s.SkinGeometry), "\"identifier\"")
	full := fmt.Sprintf(" 欄[patch=%q geo=%dB(形%d) engine=%q anim=%d animdata=%dB cape_id=%q full_id=%q colour=%v premium=%v persona=%v capeOnClassic=%v primary=%v override=%v pieces=%d profile=%q]",
		strings.Join(strings.Fields(string(s.SkinResourcePatch)), ""), len(s.SkinGeometry), geoIDs, string(s.GeometryDataEngineVersion), len(s.Animations), len(s.AnimationData),
		s.CapeID, s.FullID, s.SkinColour, s.PremiumSkin, s.PersonaSkin, s.PersonaCapeOnClassicSkin, s.PrimaryUser, s.OverrideAppearance, len(s.PersonaPieces), s.ProfileHash)
	return fmt.Sprintf("肌: %s %s %s %dx%d %s マント%dx%d %s 頭%s", kind, who, s.SkinID, s.SkinImageWidth, s.SkinImageHeight, arm, s.CapeImageWidth, s.CapeImageHeight, geo, px) + full
}

func skinTest(conn *minecraft.Conn, gd minecraft.GameData, mode, name string) {
	var mu sync.Mutex
	names := map[uuid.UUID]string{}
	hooks = append(hooks, func(pk packet.Packet) {
		mu.Lock()
		defer mu.Unlock()
		switch p := pk.(type) {
		case *packet.PlayerList:
			for _, e := range p.Entries {
				if e.ActionType != protocol.PlayerListActionAdd {
					fmt.Printf("[%s] 一覧から消す %s\n", name, names[e.UUID])
					continue
				}
				names[e.UUID] = e.Username
				fmt.Printf("[%s] %s trusted=%v xuid=%q playfab=%q chat=%q platform=%d colour=%v\n", name, skinLine("一覧", e.Username, e.Skin), e.Skin.Trusted, e.XUID, e.PlayFabID, e.PlatformChatID, e.BuildPlatform, e.PlayerColour)
			}
		case *packet.PlayerSkin:
			fmt.Printf("[%s] %s new=%q old=%q\n", name, skinLine("着替え", names[p.UUID], p.Skin), p.NewSkinName, p.OldSkinName)
		}
	})
	if mode != "skinchange" {
		return
	}
	go func() {
		time.Sleep(2 * time.Second)
		for i, c := range [][4]byte{{0, 0, 255, 255}, {0, 255, 0, 255}, {255, 0, 0, 255}} {
			data := make([]byte, 64*64*4)
			for j := 0; j < len(data); j += 4 {
				copy(data[j:], c[:])
			}
			id := []string{"karo-test-blue", "karo-test-green", "karo-test-red"}[i]
			_ = conn.WritePacket(&packet.PlayerSkin{UUID: uuid.MustParse(conn.IdentityData().Identity), Skin: protocol.Skin{
				SkinID: id, FullID: id, SkinResourcePatch: []byte(`{"geometry":{"default":"geometry.humanoid.custom"}}`),
				SkinImageWidth: 64, SkinImageHeight: 64, SkinData: data, SkinGeometry: []byte("{}"), ArmSize: protocol.ArmSizeWide,
				GeometryDataEngineVersion: []byte("1.26.60"),
			}, NewSkinName: id})
			fmt.Printf("[%s] 着替えを送った %s\n", name, id)
			time.Sleep(200 * time.Millisecond)
		}
	}()
}
