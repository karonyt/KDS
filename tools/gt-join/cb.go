package main

// "cb" モード: コマンドブロックの試験。KARO_CB に手順を「|」で区切って書く。
//
//	cmd:/setblock 1 50 15016 command_block   コマンドを送る
//	upd:x,y,z,mode,redstone,cond,delay,track,first,名前,コマンド   CommandBlockUpdate（mode 0=インパルス 1=リピート 2=チェーン、真偽は 0/1）
//	use:x,y,z,face[,item]   ブロックを右クリック（item は持つ物の名前。空なら素手）
//	pos:x,y,z   動く（目の高さ）
//	wait:ms
//
// KARO_RAKNET=1 で RakNet で入る（本物の BDS と比べるとき）。

import (
	"fmt"
	"sort"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func cbTest(conn *minecraft.Conn, gd minecraft.GameData) {
	ids := map[string]int32{}
	for _, it := range gd.Items {
		ids[it.Name] = int32(it.RuntimeID)
	}
	atoi := func(s string) int32 {
		n, _ := strconv.Atoi(strings.TrimSpace(s))
		return int32(n)
	}
	pos := gd.PlayerPosition
	tick := uint64(500)
	if os.Getenv("KARO_NO_LOADSCREEN") == "" {
		rsLoadingScreen(conn)
	}
	time.Sleep(1500 * time.Millisecond)
	for i, step := range strings.Split(os.Getenv("KARO_CB"), "|") {
		kind, rest, _ := strings.Cut(step, ":")
		fmt.Printf("[cb] 手順 %d: %s\n", i, step)
		switch kind {
		case "cmd":
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: rest, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: strconv.Itoa(i)}, Version: "latest"})
			time.Sleep(300 * time.Millisecond)
		case "cmdq":
			// 待たずに送る（同じ tick に入れたいとき）
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: rest, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer, RequestID: strconv.Itoa(i)}, Version: "latest"})
		case "upd":
			f := strings.SplitN(rest, ",", 11)
			if len(f) < 11 {
				fmt.Println("[cb] upd の項目が足りない")
				continue
			}
			_ = conn.WritePacket(&packet.CommandBlockUpdate{
				Block: true, Position: protocol.BlockPos{atoi(f[0]), atoi(f[1]), atoi(f[2])}, Mode: uint32(atoi(f[3])),
				NeedsRedstone: f[4] == "1", Conditional: f[5] == "1", TickDelay: uint32(atoi(f[6])), ShouldTrackOutput: f[7] == "1",
				ExecuteOnFirstTick: f[8] == "1", Name: f[9], Command: f[10],
			})
			time.Sleep(300 * time.Millisecond)
		case "use":
			f := strings.Split(rest, ",")
			var nid int32
			if len(f) > 4 && f[4] != "" {
				nid = ids["minecraft:"+f[4]]
			}
			p := protocol.BlockPos{atoi(f[0]), atoi(f[1]), atoi(f[2])}
			_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
				ActionType: protocol.UseItemActionClickBlock, BlockPosition: p, BlockFace: atoi(f[3]),
				ClickedPosition: mgl32.Vec3{0.5, 0.5, 0.5}, Position: pos,
				TriggerType: protocol.TriggerTypePlayerInput, ClientPrediction: protocol.ClientPredictionSuccess,
				HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: nid}, Count: 1}},
			}})
			time.Sleep(300 * time.Millisecond)
		case "pos":
			f := strings.Split(rest, ",")
			for k := 0; k < 3 && k < len(f); k++ {
				v, _ := strconv.ParseFloat(strings.TrimSpace(f[k]), 32)
				pos[k] = float32(v)
			}
			tick++
			_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Tick: tick})
			time.Sleep(200 * time.Millisecond)
		case "sbu":
			// sbu:x,y,z,種類(1 保存 2 読み込み 3 角 4 データ),名前,ox,oy,oz,sx,sy,sz,押す(0/1)  StructureBlockUpdate
			f := strings.Split(rest, ",")
			if len(f) < 12 {
				fmt.Println("[cb] sbu の項目が足りない")
				continue
			}
			_ = conn.WritePacket(&packet.StructureBlockUpdate{
				Position: protocol.BlockPos{atoi(f[0]), atoi(f[1]), atoi(f[2])}, StructureName: f[4], ShowBoundingBox: true, StructureBlockType: atoi(f[3]),
				Settings: protocol.StructureSettings{PaletteName: "default", Offset: protocol.BlockPos{atoi(f[5]), atoi(f[6]), atoi(f[7])}, Size: protocol.BlockPos{atoi(f[8]), atoi(f[9]), atoi(f[10])}, Integrity: 100, AnimationMode: 0},
				ShouldTrigger: f[11] == "1",
			})
			time.Sleep(300 * time.Millisecond)
		case "wait":
			time.Sleep(time.Duration(atoi(rest)) * time.Millisecond)
		}
	}
}

// NBT を型つきで（キー順）
func nbtTypes(m map[string]any) string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	var b strings.Builder
	for _, k := range keys {
		fmt.Fprintf(&b, "%s:%T=%v ", k, m[k], m[k])
	}
	return b.String()
}
