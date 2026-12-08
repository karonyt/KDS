package main

// GT_CHUNKLOG=<ファイル> で、受け取ったチャンク（LevelChunk・SubChunk）とブロックの更新を時刻つきで書き出す（12/8 描画が遅い件で BDS と比べる）
import (
	"encoding/hex"
	"fmt"
	"os"
	"sync"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var (
	chunkLogOnce sync.Once
	chunkLogF    *os.File
	chunkLogT0   time.Time
)

func chunkLog(conn *minecraft.Conn, pk packet.Packet) {
	chunkLogOnce.Do(func() {
		if p := os.Getenv("GT_CHUNKLOG"); p != "" {
			chunkLogF, _ = os.Create(p)
			chunkLogT0 = time.Now()
		}
	})
	if chunkLogF == nil {
		return
	}
	ms := time.Since(chunkLogT0).Milliseconds()
	switch p := pk.(type) {
	case *packet.LevelChunk:
		// GT_SUBREQ=1: 要求方式のチャンクなら、中身を頼む（本物のクライアントのまね。下の端 -4 から limit 個）
		if v, ok := p.SubChunkLimit.Value(); ok && os.Getenv("GT_SUBREQ") != "" && conn != nil {
			var offs []protocol.SubChunkOffset
			for i := int32(0); i < v; i++ {
				offs = append(offs, protocol.SubChunkOffset{0, int8(i), 0})
			}
			if len(offs) > 0 {
				_ = conn.WritePacket(&packet.SubChunkRequest{Dimension: p.Dimension, Position: protocol.SubChunkPos{p.Position[0], -4, p.Position[1]}, Offsets: offs})
			}
		}
		if os.Getenv("GT_CHUNKDUMP") != "" && p.Position[0] >= -1 && p.Position[0] <= 1 && p.Position[1] >= -1 && p.Position[1] <= 1 {
			fmt.Fprintf(chunkLogF, "    B %d %d %s\n", p.Position[0], p.Position[1], hex.EncodeToString(p.RawPayload))
		}
		fmt.Fprintf(chunkLogF, "%d LC %d %d sub=%d limit=%v cache=%v blobs=%d len=%d\n", ms, p.Position[0], p.Position[1], int32(p.SubChunkCount), fmtLimit(p), p.CacheEnabled, len(p.BlobHashes), len(p.RawPayload))
	case *packet.SubChunk:
		fmt.Fprintf(chunkLogF, "%d SC %v n=%d cache=%v\n", ms, p.Position, len(p.SubChunkEntries), p.CacheEnabled)
		for _, e := range p.SubChunkEntries {
			pl, _ := e.RawPayload.Value()
			hm, hok := e.HeightMapData.Value()
			rm, rok := e.RenderHeightMapData.Value()
			fmt.Fprintf(chunkLogF, "  E %v res=%d len=%d hm=%d/%v rhm=%d/%v blob=%v\n", e.Offset, e.Result, len(pl), e.HeightMapType, hok, e.RenderHeightMapType, rok, e.BlobHash)
			// 中心近くの数個は中身も（karo と突き合わせる）
			if d := os.Getenv("GT_CHUNKDUMP"); d == "all" || d != "" && p.Position[0]+int32(e.Offset[0]) >= -1 && p.Position[0]+int32(e.Offset[0]) <= 1 && p.Position[2]+int32(e.Offset[2]) >= -1 && p.Position[2]+int32(e.Offset[2]) <= 1 {
				fmt.Fprintf(chunkLogF, "    P %s\n", hex.EncodeToString(pl))
				if hok {
					fmt.Fprintf(chunkLogF, "    H %v\n", hm)
				}
				if rok {
					fmt.Fprintf(chunkLogF, "    R %v\n", rm)
				}
			}
		}
	case *packet.NetworkChunkPublisherUpdate:
		fmt.Fprintf(chunkLogF, "%d NCPU %v r=%d saved=%d\n", ms, p.Position, p.Radius, len(p.SavedChunks))
	case *packet.UpdateBlock:
		fmt.Fprintf(chunkLogF, "%d UB %v %d\n", ms, p.Position, p.NewBlockRuntimeID)
	case *packet.UpdateSubChunkBlocks:
		fmt.Fprintf(chunkLogF, "%d USB %v n=%d\n", ms, p.Position, len(p.Blocks))
	}
}

func fmtLimit(p *packet.LevelChunk) string {
	if v, ok := p.SubChunkLimit.Value(); ok {
		return fmt.Sprint(v)
	}
	return "なし"
}
