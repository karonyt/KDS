package main

// devices: 機種ごとの client data（DeviceOS・入力方式・UI・GUI の大きさ・機種名・PlatformOnlineId）で入り、
// スポーンしてチャットが返り、入力方式（PlayerAuthInput の InputMode）を変えても切られないかを見る。

import (
	"context"
	"fmt"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type device struct {
	name            string
	os              protocol.DeviceOS
	input, defInput int
	ui, gui         int
	model, onlineID string
	authMode        uint32
	interM          int32
}

func devices() {
	list := []device{
		{"Switch", protocol.DeviceNX, 3, 3, 0, -1, "Nintendo Switch", "8936482048235452", packet.InputModeGamePad, packet.InteractionModelCrosshair},
		{"PS", protocol.DeviceOrbis, 3, 3, 0, 0, "PlayStation 5", "1234567890123456789", packet.InputModeGamePad, packet.InteractionModelCrosshair},
		{"Xbox", protocol.DeviceXBOX, 3, 3, 0, 0, "Xbox Series X", "", packet.InputModeGamePad, packet.InteractionModelCrosshair},
		{"Android", protocol.DeviceAndroid, 2, 2, 1, -2, "SAMSUNG SM-G991B", "", packet.InputModeTouch, packet.InteractionModelTouch},
		{"iOS", protocol.DeviceIOS, 2, 2, 1, -1, "iPhone14,2", "", packet.InputModeTouch, packet.InteractionModelClassic},
		{"Win", protocol.DeviceWin32, 1, 1, 0, 0, "", "", packet.InputModeMouse, packet.InteractionModelCrosshair},
		{"FireOS", protocol.DeviceFireOS, 2, 2, 1, 0, "KFTRWI", "", packet.InputModeTouch, packet.InteractionModelTouch},
		{"MotionCtl", protocol.DeviceWin32, 4, 1, 0, 0, "", "", packet.InputModeMotionController, packet.InteractionModelCrosshair},
	}
	for _, d := range list {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		cd := login.ClientData{DeviceOS: d.os, CurrentInputMode: d.input, DefaultInputMode: d.defInput, UIProfile: d.ui, GUIScale: d.gui, DeviceModel: d.model, PlatformOnlineID: d.onlineID}
		dl := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: "Dev" + d.name}, ClientData: cd}
		c, err := dl.DialContextNetwork(ctx, minecraft.NetherNet{}, "http://"+addr)
		if err == nil {
			err = c.DoSpawnContext(ctx)
		}
		if err != nil {
			fmt.Printf("devices: %-9s NG 入れない: %s\n", d.name, short(err))
			cancel()
			continue
		}
		pos := c.GameData().PlayerPosition
		for t := uint64(1); t <= 40; t++ {
			mode := d.authMode
			if t > 20 { // 途中で入力方式を変える（コントローラーをつなぐ・外すなど）
				mode = packet.InputModeGamePad
			}
			c.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: t, InputMode: mode, PlayMode: packet.PlayModeNormal, InteractionModel: d.interM})
			c.Flush()
			time.Sleep(50 * time.Millisecond)
		}
		msg := "dev-" + d.name
		c.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: "Dev" + d.name, Message: msg, XUID: ""})
		c.Flush()
		got := ""
		deadline := time.Now().Add(5 * time.Second)
		for time.Now().Before(deadline) && got == "" {
			c.SetReadDeadline(deadline)
			pk, err := c.ReadPacket()
			if err != nil {
				break
			}
			if t, ok := pk.(*packet.Text); ok && t.Message == msg {
				got = fmt.Sprintf("チャットが返った（xuid=%q platformChatId=%q）", t.XUID, t.PlatformChatID)
			}
		}
		if got == "" {
			got = "チャットが返らない"
		}
		select {
		case <-c.Context().Done():
			fmt.Printf("devices: %-9s NG 切られた\n", d.name)
		default:
			fmt.Printf("devices: %-9s OK 入れた・入力方式を変えても残る・%s\n", d.name, got)
		}
		_ = mgl32.Vec3{}
		c.Close()
		cancel()
		time.Sleep(300 * time.Millisecond)
	}
}
