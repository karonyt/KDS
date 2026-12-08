package main

// プレイヤーの client_sync プロパティを setProperty したときに来るパケットを書き出す（12/8 sapi2）。
// 本人と他人へ来る SetActorData（メタデータの番号・プロパティ・tick）と、AddPlayer の中のプロパティ、SyncActorProperty。
import (
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func propcapInit(conn *minecraft.Conn, gd minecraft.GameData, name string) {
	t0 := time.Now()
	self := gd.EntityRuntimeID
	players := map[uint64]string{self: name + "(self)"}
	props := func(p protocol.EntityProperties) string {
		s := ""
		for _, x := range p.IntegerProperties {
			s += fmt.Sprintf(" i%d=%d", x.Index, x.Value)
		}
		for _, x := range p.FloatProperties {
			s += fmt.Sprintf(" f%d=%g", x.Index, x.Value)
		}
		return s
	}
	keys := func(m protocol.EntityMetadata) string {
		var k []int
		for x := range m {
			k = append(k, int(x))
		}
		sort.Ints(k)
		return fmt.Sprint(k)
	}
	fmt.Printf("PC %s self rid=%d\n", name, self)
	// BDS はプレイヤーを、クライアントの入力（PlayerAuthInput）が来たときに進める。来ないと書いたプロパティも入らない
	go func() {
		var tick uint64
		for {
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: gd.PlayerPosition, Tick: tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)})
			time.Sleep(50 * time.Millisecond)
		}
	}()
	hooks = append(hooks, func(pk packet.Packet) {
		ms := time.Since(t0).Milliseconds()
		switch p := pk.(type) {
		case *packet.AddPlayer:
			players[p.EntityRuntimeID] = p.Username
			fmt.Printf("PC %s %dms AddPlayer rid=%d name=%s metaN=%d props=[%s]\n", name, ms, p.EntityRuntimeID, p.Username, len(p.EntityMetadata), props(p.EntityProperties))
		case *packet.SetActorData:
			if who, ok := players[p.EntityRuntimeID]; ok {
				fmt.Printf("PC %s %dms SetActorData to-see=%s metaN=%d meta=%s props=[%s] tick=%d\n", name, ms, who, len(p.EntityMetadata), keys(p.EntityMetadata), props(p.EntityProperties), p.Tick)
			}
		case *packet.SyncActorProperty:
			if t, ok := p.PropertyData["type"]; ok && t == "minecraft:player" {
				fmt.Printf("PC %s %dms SyncActorProperty player %v\n", name, ms, p.PropertyData)
			}
		case *packet.Text:
			if strings.Contains(p.Message, "PP ") {
				fmt.Printf("PC %s %dms chat %s\n", name, ms, p.Message)
			}
		}
	})
}
