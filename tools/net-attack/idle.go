package main

// idlekick: 放置で切られるかを、何を「動いた」と数えるかごとに調べる（player-idle-timeout を短く 1 分にして使う）。
// どの人も本物のクライアントと同じく PlayerAuthInput を毎 tick 送る。違うのは中身だけ。
// NA_NET=raknet で RakNet（本物の BDS と比べるとき）。[数] 秒見る（既定 150）。
//
//	silent  何も送らない（本物のクライアントは毎 tick 送るので、比べ用）
//	still   何も変えない
//	look    視点を毎 tick 少し回す
//	look20  20 秒ごとに視点を 1 回だけ動かす
//	move    少しずつ歩く（位置が変わる）
//	wall    前へ進む入力（Up・MoveVector）だけ、位置は変わらない（重りで壁に押しつけ）
//	sneak   20 秒ごとにしゃがむ・立つ
//	jumpf   ジャンプの入力（Jumping・JumpDown）を押しっぱなし、位置は変わらない
//	swing   空振り（MissedSwing の印と Animate）を 1 秒ごと（重りで左クリック）
//	chat    20 秒ごとにチャット
//	hotbar  20 秒ごとに持ち物の欄を替える

import (
	"context"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func idleDial(ctx context.Context, name string) (*minecraft.Conn, error) {
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: name}}
	if os.Getenv("NA_NET") == "raknet" {
		return d.DialContext(ctx, "raknet", addr)
	}
	return d.DialContextNetwork(ctx, minecraft.NetherNet{}, "http://"+addr)
}

func idlekick(secs int, only string) {
	kinds := []string{"still", "look", "look20", "move", "wall", "sneak", "jumpf", "swing", "chat", "hotbar"}
	if only != "" {
		kinds = strings.Split(only, ",")
	}
	var wg sync.WaitGroup
	var mu sync.Mutex
	res := map[string]string{}
	for i, k := range kinds {
		wg.Add(1)
		go func(k string) {
			defer wg.Done()
			r := idleOne(k, secs)
			mu.Lock()
			res[k] = r
			mu.Unlock()
		}(k)
		_ = i
		time.Sleep(700 * time.Millisecond)
	}
	wg.Wait()
	for _, k := range kinds {
		fmt.Printf("idlekick %-7s %s\n", k, res[k])
	}
}

func idleOne(kind string, secs int) string {
	// 本物の BDS は重い機では入るまで 1 分を超えることがある
	ctx, cancel := context.WithTimeout(context.Background(), 180*time.Second)
	defer cancel()
	c, err := idleDial(ctx, "Idle"+kind)
	if err == nil {
		err = c.DoSpawnContext(ctx)
	}
	if err != nil {
		return "入れない: " + short(err)
	}
	defer c.Close()
	kicked := make(chan string, 1)
	go func() {
		for {
			pk, err := c.ReadPacket()
			if err != nil {
				kicked <- "閉じた: " + short(err)
				return
			}
			if d, ok := pk.(*packet.Disconnect); ok {
				kicked <- fmt.Sprintf("Disconnect reason=%d %q", d.Reason, d.Message)
				return
			}
		}
	}()
	pos := c.GameData().PlayerPosition
	rid := c.GameData().EntityRuntimeID
	yaw := float32(0)
	start := time.Now()
	tk := time.NewTicker(50 * time.Millisecond)
	defer tk.Stop()
	for tick := uint64(1); ; tick++ {
		select {
		case why := <-kicked:
			return fmt.Sprintf("%s 秒で切られた: %s", time.Since(start).Round(time.Second), why)
		case <-tk.C:
		}
		if time.Since(start) > time.Duration(secs)*time.Second {
			return fmt.Sprintf("%d 秒切られなかった", secs)
		}
		every20 := tick%400 == 0
		fl := protocol.NewInputFlags(packet.InputFlagCount)
		var mv mgl32.Vec2
		switch kind {
		case "look":
			yaw += 1
		case "look20":
			if every20 {
				yaw += 30
			}
		case "move":
			pos = pos.Add(mgl32.Vec3{0.05, 0, 0})
			fl.Set(packet.InputFlagUp)
			mv = mgl32.Vec2{0, 1}
		case "wall":
			fl.Set(packet.InputFlagUp)
			fl.Set(packet.InputFlagHorizontalCollision)
			mv = mgl32.Vec2{0, 1}
		case "sneak":
			if every20 {
				fl.Set(packet.InputFlagStartSneaking)
			}
			if tick%400 == 200 {
				fl.Set(packet.InputFlagStopSneaking)
			}
		case "jumpf":
			fl.Set(packet.InputFlagJumping)
			fl.Set(packet.InputFlagJumpDown)
			fl.Set(packet.InputFlagJumpCurrentRaw)
		case "swing":
			if tick%20 == 0 {
				fl.Set(packet.InputFlagMissedSwing)
				c.WritePacket(&packet.Animate{ActionType: packet.AnimateActionSwingArm, EntityRuntimeID: rid})
			}
		case "chat":
			if every20 {
				c.WritePacket(&packet.Text{TextType: packet.TextTypeChat, SourceName: "Idle" + kind, Message: fmt.Sprintf("idle %d", tick)})
			}
		case "hotbar":
			if every20 {
				c.WritePacket(&packet.MobEquipment{EntityRuntimeID: rid, HotBarSlot: byte(tick / 400 % 9), InventorySlot: byte(tick / 400 % 9), WindowID: 0})
			}
		}
		if kind == "silent" {
			continue
		}
		c.WritePacket(&packet.PlayerAuthInput{Position: pos, Yaw: yaw, HeadYaw: yaw, Tick: tick, MoveVector: mv, AnalogueMoveVector: mv, RawMoveVector: mv, InputData: fl, InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair})
		c.Flush()
	}
}
