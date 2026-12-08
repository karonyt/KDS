package main

// "rs" モード: レッドストーンの試験。手順は cb モードと同じ（KARO_CB）。
// ブロックの変化（UpdateBlock・UpdateBlockSynced）・ブロックの動き（BlockEvent）・音などを、入ってからの ms つきで出す。
// 出力の「-> 数字」は karo-world names で名前と状態に直せる。

import (
	"fmt"
	"time"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func rsSeen(pk packet.Packet, t time.Time) bool {
	ms := time.Since(t).Milliseconds()
	switch p := pk.(type) {
	case *packet.UpdateBlock:
		fmt.Printf("[rs %6d] ブロック %v L%d f%d -> %d\n", ms, p.Position, p.Layer, p.Flags, p.NewBlockRuntimeID)
	case *packet.UpdateBlockSynced:
		fmt.Printf("[rs %6d] 同期ブロック %v L%d -> %d ent=%d type=%d\n", ms, p.Position, p.Layer, p.NewBlockRuntimeID, p.EntityUniqueID, p.TransitionType)
	case *packet.UpdateSubChunkBlocks:
		for _, b := range p.Blocks {
			fmt.Printf("[rs %6d] まとめ %v L0 f%d -> %d\n", ms, b.BlockPos, b.Flags, b.BlockRuntimeID)
		}
		for _, b := range p.Extra {
			fmt.Printf("[rs %6d] まとめ %v L1 f%d -> %d\n", ms, b.BlockPos, b.Flags, b.BlockRuntimeID)
		}
	case *packet.BlockEvent:
		fmt.Printf("[rs %6d] 動き %v type=%d data=%d\n", ms, p.Position, p.EventType, p.EventData)
	case *packet.LevelSoundEvent:
		fmt.Printf("[rs %6d] 音 %s %v\n", ms, p.SoundType, p.Position)
	case *packet.BlockActorData:
		fmt.Printf("[rs %6d] BE %v %v\n", ms, p.Position, p.NBTData)
	case *packet.LevelEvent:
		fmt.Printf("[rs %6d] 出来事 %d %v data=%d\n", ms, p.EventType, p.Position, p.EventData)
	case *packet.CommandOutput:
		for _, m := range p.OutputMessages {
			fmt.Printf("[rs %6d] 返事 ok=%v %s %v\n", ms, m.Success, m.Message, m.Parameters)
		}
	case *packet.Text:
		fmt.Printf("[rs %6d] 文字 %q %v\n", ms, p.Message, p.Parameters)
	case *packet.AddActor:
		fmt.Printf("[rs %6d] エンティティ %s %v\n", ms, p.EntityType, p.Position)
	case *packet.InventoryContent:
		n := 0
		for _, it := range p.Content {
			n += int(it.Stack.Count)
		}
		fmt.Printf("[rs %6d] 中身 窓=%d 数=%d\n", ms, p.WindowID, n)
	case *packet.ContainerOpen:
		fmt.Printf("[rs %6d] 開く 窓=%d %v\n", ms, p.WindowID, p.ContainerPosition)
	case *packet.ContainerClose:
		fmt.Printf("[rs %6d] 閉じる 窓=%d\n", ms, p.WindowID)
	case *packet.SetTime:
		fmt.Printf("[rs %6d] 時刻 %d\n", ms, p.Time)
	default:
		return false
	}
	return true
}

// rsLoadingScreen: BDS はスポーン後に ServerBoundLoadingScreen（開始→終わり）が来ないと操作を突き返す（cb・rs モードで送る）
func rsLoadingScreen(conn *minecraft.Conn) {
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeStart})
	_ = conn.WritePacket(&packet.ServerBoundLoadingScreen{Type: packet.LoadingScreenTypeEnd})
}
