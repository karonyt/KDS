package main

// sapimiss: ScriptAPI の手で書いた missing の残りを埋めた分（12/13、ブランチ sapi-missing）を見る。
// 試験用パック（packetSend の cancel・SoundInstance の操作）を入れたサーバーへ入り、届いた SetTitle の文字・
// Handle 付きの PlaySound・ClientboundUpdateSoundData（gophertunnel が読めるか＝形が合っているか）を出す。

import (
	"fmt"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func sapimissTest(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	hooks = append(hooks, func(pk packet.Packet) {
		switch p := pk.(type) {
		case *packet.SetTitle:
			fmt.Printf("[%s] SM title type=%d text=%q\n", name, p.ActionType, p.Text)
		case *packet.PlaySound:
			h, ok := p.Handle.Value()
			fmt.Printf("[%s] SM play %s vol=%.2f pitch=%.2f handle=%d(%v)\n", name, p.SoundName, p.Volume, p.Pitch, h, ok)
		case *packet.ClientboundUpdateSoundData:
			u := p.Update
			fmt.Printf("[%s] SM upd handle=%d type=%d vol=%.2f pitch=%.2f dur=%.2f target=%.2f sec=%.2f\n", name, p.ServerSoundHandle, u.Type, u.Volume, u.Pitch, u.Duration, u.TargetVolume, u.Seconds)
		}
	})
}
