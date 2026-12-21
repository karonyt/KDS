// nearcheck: 2 人で入り、B を遠くへ移してから A の足もとでブロックを置き、ブロックの更新がだれに届くかを数える（12/21）
//
//	nearcheck http://host:port
package main

import (
	"context"
	"fmt"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

type bot struct {
	armor  atomic.Int64
	ev     atomic.Int64
	pos    atomic.Value
	c      *minecraft.Conn
	upd    atomic.Int64
	msgs   []string
	mu     sync.Mutex
	listen atomic.Bool
}

func join(addr, name string) *bot {
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: name}}
	d.IdentityData.Identity = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test:"+name)).String()
	d.ClientData.SelfSignedID = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test-ss:"+name)).String()
	d.DownloadResourcePack = func(uuid.UUID, string, int, int) bool { return false }
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	c, err := d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	if err != nil {
		fmt.Println("NG 接続", name, err)
		os.Exit(1)
	}
	if err := c.DoSpawn(); err != nil {
		fmt.Println("NG spawn", name, err)
		os.Exit(1)
	}
	b := &bot{c: c}
	b.pos.Store(c.GameData().PlayerPosition)
	rid := c.GameData().EntityRuntimeID
	go func() {
		var tick uint64
		for {
			time.Sleep(50 * time.Millisecond)
			tick++
			p := b.pos.Load().(mgl32.Vec3)
			if err := c.WritePacket(&packet.PlayerAuthInput{Position: p, Tick: tick, InputMode: packet.InputModeMouse, PlayMode: packet.PlayModeNormal, InteractionModel: packet.InteractionModelCrosshair}); err != nil {
				return
			}
		}
	}()
	go func() {
		for {
			pk, err := c.ReadPacket()
			if err != nil {
				return
			}
			switch p := pk.(type) {
			case *packet.MovePlayer:
				if p.EntityRuntimeID == rid {
					b.pos.Store(p.Position)
				}
			case *packet.UpdateBlock:
				if b.listen.Load() && p.Position[0] > -100 && p.Position[0] < 100 && p.Position[2] > -100 && p.Position[2] < 100 {
					b.upd.Add(1)
				}
			case *packet.LevelEvent:
				if b.listen.Load() && p.Position[0] > -100 && p.Position[0] < 100 && p.Position[2] > -100 && p.Position[2] < 100 {
					b.ev.Add(1)
					if name == "Bfar" {
						fmt.Println("B LevelEvent", p.EventType, p.Position)
					}
				}
			case *packet.MobArmourEquipment:
				if b.listen.Load() {
					b.armor.Add(1)
				}
			case *packet.BlockEvent:
				if b.listen.Load() && p.Position[0] > -100 && p.Position[0] < 100 {
					b.ev.Add(1)
				}
			case *packet.LevelSoundEvent:
				if b.listen.Load() && p.Position[0] > -100 && p.Position[0] < 100 && p.Position[2] > -100 && p.Position[2] < 100 {
					b.ev.Add(1)
					if name == "Bfar" {
						fmt.Println("B LevelSoundEvent", p.SoundType, p.Position, p.DisableRelativeVolume)
					}
				}
			case *packet.UpdateSubChunkBlocks:
				if b.listen.Load() {
					if p.Position[0] > -100 && p.Position[0] < 100 && p.Position[2] > -100 && p.Position[2] < 100 {
						b.upd.Add(1)
					}
				}
			case *packet.Text:
				b.mu.Lock()
				b.msgs = append(b.msgs, p.Message)
				b.mu.Unlock()
			case *packet.CommandOutput:
				b.mu.Lock()
				for _, m := range p.OutputMessages {
					b.msgs = append(b.msgs, fmt.Sprintf("%s %v ok=%v", m.Message, m.Parameters, m.Success))
				}
				b.mu.Unlock()
			}
		}
	}()
	return b
}

func (b *bot) cmd(s string) {
	_ = b.c.WritePacket(&packet.CommandRequest{CommandLine: s, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, UUID: uuid.New()}})
}

func main() {
	addr := os.Args[1]
	a := join(addr, "Anear")
	b := join(addr, "Bfar")
	c := join(addr, "Cnear")
	time.Sleep(3 * time.Second)
	a.cmd("/tp @s 2 6 5")
	c.cmd("/tp @s 3 6 6")
	b.cmd("/tp @s 3000 10 3000")
	time.Sleep(8 * time.Second)
	a.listen.Store(true)
	b.listen.Store(true)
	c.listen.Store(true)
	for i := 0; i < 5; i++ {
		a.cmd(fmt.Sprintf("/setblock %d 3 5 gold_block", i))
		time.Sleep(300 * time.Millisecond)
	}
	a.cmd("/fill 0 4 8 6 4 14 diamond_block")
	time.Sleep(2 * time.Second)
	fmt.Printf("コマンドの後: 近い A=%d・近い C=%d・遠い B=%d\n", a.upd.Load(), c.upd.Load(), b.upd.Load())
	a.upd.Store(0)
	b.upd.Store(0)
	c.upd.Store(0)
	// 水を流す（流れの更新は tick の処理から送る）
	a.cmd("/setblock 3 5 11 water")
	time.Sleep(6 * time.Second)
	a.ev.Store(0)
	b.ev.Store(0)
	c.ev.Store(0)
	a.cmd("/summon tnt 20 4 20")
	a.cmd("/setblock 5 4 5 noteblock")
	a.cmd("/setblock 6 4 5 lever")
	time.Sleep(6 * time.Second)
	fmt.Printf("音符（ブロックの動き・音）: 近い A=%d・近い C=%d・遠い B=%d\n", a.ev.Load(), c.ev.Load(), b.ev.Load())
	a.armor.Store(0)
	b.armor.Store(0)
	c.armor.Store(0)
	a.cmd("/replaceitem entity @s slot.armor.head 0 diamond_helmet")
	time.Sleep(time.Second)
	fmt.Printf("防具を着た: 近い C=%d・遠い B=%d\n", c.armor.Load(), b.armor.Load())
	c.armor.Store(0)
	for i := 0; i < 5; i++ {
		a.cmd("/replaceitem entity @s slot.armor.head 0 diamond_helmet")
		time.Sleep(300 * time.Millisecond)
	}
	time.Sleep(6 * time.Second)
	fmt.Printf("同じ防具を 5 回＋6 秒待つ: 近い C=%d\n", c.armor.Load())
	c.armor.Store(0)
	a.cmd("/replaceitem entity @s slot.armor.head 0 golden_helmet")
	time.Sleep(time.Second)
	fmt.Printf("別の防具: 近い C=%d\n", c.armor.Load())
	fmt.Printf("水の流れ: 近い A=%d・近い C=%d・遠い B=%d\n", a.upd.Load(), c.upd.Load(), b.upd.Load())
	// B を戻して、置いた所が見えるか（サーバーの状態）
	b.cmd("/tp @s 2 6 5")
	time.Sleep(4 * time.Second)
	b.cmd("/testforblock 2 3 5 gold_block")
	time.Sleep(2 * time.Second)
	b.mu.Lock()
	for _, m := range b.msgs {
		fmt.Println("B:", m)
	}
	b.mu.Unlock()
	a.c.Close()
	b.c.Close()
	c.c.Close()
}
