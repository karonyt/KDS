// 入る流れの各段階の時刻を測る（faster-join・12/13）。jointime <addr> <名前> [半径]
// 実機のまねで、LevelChunk（要求方式）が来たら中身を SubChunkRequest で頼み、半径 1/2/4/r の中が揃った時刻を出す。
package main

import (
	"context"
	"fmt"
	"log/slog"
	"net"
	"os"
	"strconv"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var names = map[uint32]string{1: "Login", 2: "PlayStatus", 3: "ServerToClientHandshake", 6: "ResourcePacksInfo", 7: "ResourcePackStack", 8: "ResourcePackClientResponse", 11: "StartGame",
	162: "ItemRegistry", 69: "RequestChunkRadius", 70: "ChunkRadiusUpdated", 58: "LevelChunk", 174: "SubChunk", 175: "SubChunkRequest", 121: "NetworkChunkPublisherUpdate",
	113: "SetLocalPlayerAsInitialised", 76: "AvailableCommands", 122: "BiomeDefinitionList", 119: "AvailableActorIdentifiers", 52: "CraftingData", 143: "NetworkSettings", 193: "RequestNetworkSettings", 166: "CreativeContent"}

func main() {
	addr, name := os.Args[1], os.Args[2]
	radius := 7
	if len(os.Args) > 3 {
		radius, _ = strconv.Atoi(os.Args[3])
	}
	t0 := time.Now()
	ms := func() float64 { return float64(time.Since(t0).Microseconds()) / 1000 }
	var mu sync.Mutex
	type agg struct {
		first, last float64
		n, bytes int
	}
	stats := map[uint32]*agg{}
	order := []uint32{}
	d := minecraft.Dialer{ErrorLog: slog.New(slog.NewTextHandler(os.Stderr, nil)), IdentityData: protocol_identity(name)}
	if os.Getenv("KARO_NO_PACKS") != "" {
		d.DownloadResourcePack = func(uuid.UUID, string, int, int) bool { return false }
	}
	d.PacketFunc = func(h packet.Header, payload []byte, src, dst net.Addr) {
		mu.Lock()
		defer mu.Unlock()
		a := stats[h.PacketID]
		if a == nil {
			a = &agg{first: ms()}
			stats[h.PacketID] = a
			order = append(order, h.PacketID)
		}
		a.last = ms()
		a.n++
		a.bytes += len(payload)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	var conn *minecraft.Conn
	var err error
	if os.Getenv("KARO_RAKNET") != "" {
		conn, err = d.DialContext(ctx, "raknet", addr)
	} else {
		conn, err = d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	}
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	defer conn.Close()
	tLogin := ms()
	if err := conn.DoSpawnContext(ctx); err != nil {
		fmt.Println("NG スポーン:", err)
		os.Exit(1)
	}
	tSpawn := ms()
	pos := conn.GameData().PlayerPosition
	cx, cz := int32(pos[0])>>4, int32(pos[2])>>4
	if pos[0] < 0 {
		cx = int32(pos[0]-15) >> 4
	}
	if pos[2] < 0 {
		cz = int32(pos[2]-15) >> 4
	}
	// 届いたチャンク（LevelChunk）と、中身の返事が揃ったチャンク
	want := map[[2]int32]int{}
	done := map[[2]int32]bool{}
	rings := []int{1, 2, 4, radius}
	ringAt := map[int]float64{}
	check := func() {
		for _, r := range rings {
			if _, ok := ringAt[r]; ok {
				continue
			}
			all := true
			for dx := -r; dx <= r && all; dx++ {
				for dz := -r; dz <= r; dz++ {
					if dx*dx+dz*dz > r*r {
						continue
					}
					if !done[[2]int32{cx + int32(dx), cz + int32(dz)}] {
						all = false
						break
					}
				}
			}
			if all {
				ringAt[r] = ms()
			}
		}
	}
	deadline := time.Now().Add(30 * time.Second)
	for len(ringAt) < len(rings) && time.Now().Before(deadline) {
		_ = conn.SetReadDeadline(deadline)
		pk, err := conn.ReadPacket()
		if err != nil {
			fmt.Println("読む: 止まった", err, ms())
			break
		}
		switch p := pk.(type) {
		case *packet.LevelChunk:
			k := [2]int32{p.Position[0], p.Position[1]}
			if v, ok := p.SubChunkLimit.Value(); ok {
				var offs []protocol.SubChunkOffset
				for i := int32(0); i < int32(v); i++ {
					offs = append(offs, protocol.SubChunkOffset{0, int8(i), 0})
				}
				want[k] = len(offs)
				if len(offs) == 0 {
					done[k] = true
				} else {
					_ = conn.WritePacket(&packet.SubChunkRequest{Dimension: p.Dimension, Position: protocol.SubChunkPos{p.Position[0], -4, p.Position[1]}, Offsets: offs})
				}
			} else {
				done[k] = true
			}
		case *packet.SubChunk:
			for _, e := range p.SubChunkEntries {
				k := [2]int32{p.Position[0] + int32(e.Offset[0]), p.Position[2] + int32(e.Offset[2])}
				want[k]--
				if want[k] <= 0 {
					done[k] = true
				}
			}
		}
		check()
	}
	mu.Lock()
	fmt.Printf("ログイン完了(StartGame まで) %.0f ms・スポーン(PlayStatus spawn) %.0f ms・中心チャンク %d,%d\n", tLogin, tSpawn, cx, cz)
	for _, r := range rings {
		if v, ok := ringAt[r]; ok {
			fmt.Printf("半径 %d のチャンクが揃った %.0f ms\n", r, v)
		} else {
			fmt.Printf("半径 %d のチャンクは揃わなかった\n", r)
		}
	}
	for _, id := range order {
		a := stats[id]
		n := names[id]
		if n == "" {
			n = fmt.Sprint(id)
		}
		fmt.Printf("  %-28s 最初 %8.0f 最後 %8.0f ms・%5d 個・%9d B\n", n, a.first, a.last, a.n, a.bytes)
	}
}
