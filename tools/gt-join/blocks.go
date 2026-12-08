package main

// "blk" モード: 置く向き・ドア・チェスト（組・開く・中身）・かまど・壊したときの中身を確かめる。
// 位置は KARO_BX（既定 1）,48,KARO_BZ（既定 15016）から東へ並べる。クリエイティブで動かす。

import (
	"fmt"
	"os"
	"strconv"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var (
	blkMu       sync.Mutex
	blkWindow   byte
	blkCreative = map[string]uint32{}
)

func envInt(k string, d int32) int32 {
	if v := os.Getenv(k); v != "" {
		n, _ := strconv.Atoi(v)
		return int32(n)
	}
	return d
}

// 受け取ったパケットのうち、blk モードで使うものを覚える。
func blkSeen(pk packet.Packet, items map[int16]string) {
	blkMu.Lock()
	defer blkMu.Unlock()
	switch p := pk.(type) {
	case *packet.ContainerOpen:
		blkWindow = p.WindowID
	case *packet.CreativeContent:
		for _, it := range p.Items {
			if n, ok := items[int16(it.Item.NetworkID)]; ok {
				if _, dup := blkCreative[n]; !dup {
					blkCreative[n] = it.CreativeItemNetworkID
				}
			}
		}
	}
}

func blockTest(conn *minecraft.Conn, gd minecraft.GameData) {
	ids := map[string]int32{}
	for _, it := range gd.Items {
		ids[it.Name] = int32(it.RuntimeID)
	}
	bx, by, bz := envInt("KARO_BX", 1), envInt("KARO_BY", 40), envInt("KARO_BZ", 15016)
	pos := mgl32.Vec3{float32(bx) + 10, float32(by) + 2.62, float32(bz) - 3}
	yaw := float32(envInt("KARO_YAW", -90)) // 東を向く
	tick := uint64(100)
	look := func() {
		tick++
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Yaw: yaw, HeadYaw: yaw, Tick: tick})
	}
	click := func(name string, x, y, z int32, face int32, cy float32) {
		look()
		time.Sleep(60 * time.Millisecond)
		var nid int32
		if name != "" {
			nid = ids["minecraft:"+name]
			if nid == 0 {
				fmt.Println("アイテムが無い:", name)
			}
		}
		_ = conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
			ActionType: protocol.UseItemActionClickBlock, BlockPosition: protocol.BlockPos{x, y, z}, BlockFace: face,
			ClickedPosition: mgl32.Vec3{0.5, cy, 0.5}, Position: pos,
			HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: nid}, Count: 1}},
		}})
		fmt.Printf("=> %s を (%d,%d,%d) 面%d に当てた\n", name, x, y, z, face)
		time.Sleep(250 * time.Millisecond)
	}
	brk := func(x, y, z int32) {
		_ = conn.WritePacket(&packet.PlayerAuthInput{Position: pos, Yaw: yaw, Tick: tick + 1,
			BlockActions: protocol.Option([]protocol.PlayerBlockAction{{Action: protocol.PlayerActionCreativePlayerDestroyBlock, BlockPos: protocol.BlockPos{x, y, z}, Face: 1}})})
		tick++
		fmt.Printf("=> (%d,%d,%d) を壊した\n", x, y, z)
		time.Sleep(300 * time.Millisecond)
	}
	reqID := int32(-10)
	// クリエイティブの物を入れ物（container）の slot へ
	give := func(name string, container byte, slot byte, count byte) {
		blkMu.Lock()
		cid, ok := blkCreative["minecraft:"+name]
		blkMu.Unlock()
		if !ok {
			fmt.Println("クリエイティブに無い:", name)
			return
		}
		src := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: reqID}
		dst := protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: container}, Slot: slot, StackNetworkID: 0}
		take := &protocol.TakeStackRequestAction{}
		take.Count, take.Source, take.Destination = count, src, dst
		_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: reqID, Actions: []protocol.StackRequestAction{
			&protocol.CraftCreativeStackRequestAction{CreativeItemNetworkID: cid, NumberOfCrafts: 1}, take,
		}}}})
		fmt.Printf("=> %s x%d を 入れ物%d/%d へ\n", name, count, container, slot)
		reqID -= 2
		time.Sleep(300 * time.Millisecond)
	}
	closeWin := func() {
		blkMu.Lock()
		w := blkWindow
		blkMu.Unlock()
		_ = conn.WritePacket(&packet.ContainerClose{WindowID: w})
		fmt.Printf("=> 窓 %d を閉じた\n", w)
		time.Sleep(200 * time.Millisecond)
	}
	time.Sleep(1500 * time.Millisecond)
	y := by
	x := bx
	switch os.Getenv("KARO_BLK") {
	case "bucket":
		// バケツと骨粉（src/game/ticking）: 台を作り、水を置いて汲む・溶岩を置く・麦に骨粉
		for _, line := range []string{
			fmt.Sprintf("fill %d %d %d %d %d %d stone", x-2, y, bz-2, x+6, y, bz+2),
			fmt.Sprintf("setblock %d %d %d farmland", x+4, y, bz),
			fmt.Sprintf("setblock %d %d %d wheat", x+4, y+1, bz),
		} {
			_ = conn.WritePacket(&packet.CommandRequest{CommandLine: line, CommandOrigin: protocol.CommandOrigin{Origin: protocol.CommandOriginPlayer}, Version: "latest"})
			time.Sleep(300 * time.Millisecond)
		}
		click("water_bucket", x, y, bz, 1, 1)
		time.Sleep(time.Second)
		click("bucket", x, y+1, bz, 1, 0.5)
		time.Sleep(time.Second)
		click("lava_bucket", x+2, y, bz, 1, 1)
		time.Sleep(time.Second)
		click("bone_meal", x+4, y+1, bz, 1, 0.5)
		time.Sleep(2 * time.Second)
		return
	case "furnace":
		click("furnace", x, y, bz, 1, 1)
		click("", x, y+1, bz, 1, 1)
		give("coal", protocol.ContainerFurnaceFuel, 1, 8)
		give("iron_ore", protocol.ContainerFurnaceIngredient, 0, 2)
		fmt.Println("=> 12 秒待つ（1 個 10 秒）")
		time.Sleep(12 * time.Second)
		closeWin()
		time.Sleep(10 * time.Second)
		brk(x, y+1, bz)
		return
	case "more":
		click("oak_sign", x, y, bz, 1, 1)
		_ = conn.WritePacket(&packet.BlockActorData{Position: protocol.BlockPos{x, y + 1, bz}, NBTData: map[string]any{
			"id": "Sign", "FrontText": map[string]any{"Text": "こんにちは\nkaro"}, "BackText": map[string]any{"Text": ""},
		}})
		time.Sleep(200 * time.Millisecond)
		click("trapdoor", x+1, y, bz, 1, 1)
		click("", x+1, y+1, bz, 1, 1)
		click("bed", x+2, y, bz, 1, 1)
		click("", x+2, y+1, bz, 1, 0.5)
		click("crafting_table", x+5, y, bz, 1, 1)
		click("", x+5, y+1, bz, 1, 1)
		closeWin()
		click("lever", x+8, y, bz, 1, 1)
		click("", x+8, y+1, bz, 1, 1)
		click("oak_stairs", x+9, y, bz, 1, 1) // 東向き
		yaw = 0                                // 南を向く
		click("oak_stairs", x+10, y, bz, 1, 1)
		click("oak_slab", x+10, y, bz+1, 1, 1)
		click("oak_slab", x+10, y+1, bz+1, 5, 0.8) // 横の面の上半分 → 上付き
		click("undyed_shulker_box", x+11, y, bz, 1, 1)
		click("", x+11, y+1, bz, 1, 1)
		give("diamond", protocol.ContainerShulkerBox, 3, 7)
		closeWin()
		click("sunflower", x+4, y, bz, 1, 1) // 2 マスの花は草の上だけ（板の上は置けない）
		brk(x+1, y, bz)                      // トラップドアの下を壊す（トラップドアは残る）
		brk(x+2, y+1, bz)                    // ベッドの足を壊す → 頭も消える
		return
	case "chest2":
		// 2 人目: 同じチェストを開いて待つ（KARO_DELAY ミリ秒待ってから）
		time.Sleep(time.Duration(envInt("KARO_DELAY", 0)) * time.Millisecond)
		click("", x+7, y+1, bz, 1, 1)
		time.Sleep(5 * time.Second)
		closeWin()
		return
	}
	click("oak_stairs", x, y, bz, 1, 1)         // 階段（東向き）
	click("oak_stairs", x, y, bz+1, 1, 1)       // 階段を横に並べる
	click("oak_stairs", x+1, y+1, bz+1, 4, 0.8) // 上半分の横面 → 逆さ
	click("oak_slab", x+2, y, bz, 1, 1)         // ハーフ（下）
	click("oak_slab", x+2, y+1, bz, 1, 1)       // 同じハーフの上 → 2 枚
	click("oak_log", x+3, y, bz, 1, 1)          // 原木（縦）
	click("oak_log", x+3, y+1, bz, 5, 0.5)      // 原木の東の面 → 横（x）
	click("torch", x+3, y+1, bz, 2, 0.5)        // 原木の北の面にたいまつ
	click("wooden_door", x+5, y, bz, 1, 1)      // ドア（2 段）
	click("", x+5, y+1, bz, 1, 0.5)             // ドアを開ける
	click("chest", x+7, y, bz, 1, 1)            // チェスト
	click("chest", x+7, y, bz+1, 1, 1)          // 隣にチェスト → ラージチェスト
	click("", x+7, y+1, bz, 1, 1)               // 開く
	if os.Getenv("KARO_WAIT2") != "" {
		time.Sleep(3 * time.Second) // 2 人目が開くのを待つ
	}
	give("diamond", protocol.ContainerLevelEntity, 0, 5)
	give("stone", protocol.ContainerLevelEntity, 30, 64)
	if os.Getenv("KARO_WAIT2") != "" {
		time.Sleep(3 * time.Second)
	}
	closeWin()
	click("oak_fence", x+9, y, bz, 1, 1)
	click("oak_fence", x+10, y, bz, 1, 1)
	click("cobblestone_wall", x+11, y, bz, 1, 1)
	click("glass_pane", x+9, y, bz+1, 1, 1)
	click("oak_sign", x+12, y, bz, 1, 1)
	click("trapdoor", x+13, y, bz, 1, 1)
	click("", x+13, y+1, bz, 1, 1)
	click("stone_button", x+3, y+1, bz, 3, 0.5)
	click("lever", x+3, y+2, bz, 1, 1)
	click("", x+3, y+3, bz, 1, 1)
	click("bed", x+15, y, bz, 1, 1)
	click("barrel", x+17, y, bz, 1, 1)
	click("fence_gate", x+18, y, bz, 1, 1)
	click("", x+18, y+1, bz, 1, 1)
	time.Sleep(1600 * time.Millisecond) // ボタンが戻る
	brk(x+7, y+1, bz)                     // チェストを壊す → 中身が落ちる
	brk(x+3, y+1, bz)                     // 原木を壊す → たいまつとボタンも落ちる
	brk(x+5, y+2, bz)                     // ドアの上を壊す → 下も消える
	click("crafting_table", x+20, y, bz, 1, 1)
	click("", x+20, y+1, bz, 1, 1)
	closeWin()
}
