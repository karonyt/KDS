package main

// "kevdrops" モード: karo.beforeEvents/afterEvents.blockDrops（壊したブロックのドロップ）の試験。
// 試験用パック script-pack/KaroScriptDrops を入れたワールドで、サバイバルでブロックを壊し、パックの「KE:…」と落ちた物を見る。
//
//	1 そのまま: 鉄鉱石 → before・after が出て、生の鉄が 1 つ
//	2 double: 生の鉄が 2 つ（drops の書き換え）
//	3 cancel: 何も落ちない・after は出ない・ブロックは壊れる
//	4 double でチェスト（中にダイヤ）: drops はチェストだけ・チェストが 2 つ・ダイヤは 1 つ（中身は入らない）

import (
	"fmt"
	"strings"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
)

func kevDropsTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte)) {
	k := newKev(conn, gd, name, cmd)
	k.stand = mgl32.Vec3{4.5, 121 + 1.62, 145.5}
	time.Sleep(1500 * time.Millisecond)
	k.setup()
	bp := protocol.BlockPos{4, 121, 147}
	brk := func(wait int) {
		k.act(protocol.PlayerActionStartBreak, bp, 2)
		k.at(wait)
		k.act(protocol.PlayerActionPredictDestroyBlock, bp, 2)
		k.at(10)
	}
	count := func(l []string, n string) int {
		c := 0
		for _, d := range l {
			if d == n {
				c++
			}
		}
		return c
	}
	cmd("/give @s iron_pickaxe")
	k.at(6)
	hold(0)
	k.at(4)
	ore := func() {
		cmd(fmt.Sprintf("/setblock %d %d %d iron_ore", bp.X(), bp.Y(), bp.Z()))
		k.at(6)
	}
	// 1
	ore()
	m0, d0 := k.mark()
	brk(30)
	ms := k.msgsSince(m0)
	k.check("1 before の欄", kevFind(ms, "B blockDrops", "player="+name, "block=minecraft:iron_ore@4,121,147", "dimension=minecraft:overworld", "item=minecraft:iron_pickaxe", "drops=minecraft:raw_ironx1") != "")
	k.check("1 after が出る", kevFind(ms, "A blockDrops", "drops=minecraft:raw_ironx1") != "")
	k.check("1 生の鉄が 1 つ", count(k.dropsSince(d0), "raw_iron") == 1)
	// 2
	k.pack("kd:mode", "double")
	ore()
	m0, d0 = k.mark()
	brk(30)
	ms = k.msgsSince(m0)
	k.check("2 double: 生の鉄が 2 つ", count(k.dropsSince(d0), "raw_iron") == 2)
	k.check("2 double: after は 2 つ", kevFind(ms, "A blockDrops", "drops=minecraft:raw_ironx1,minecraft:raw_ironx1") != "")
	// 3
	k.pack("kd:mode", "cancel")
	ore()
	m0, d0 = k.mark()
	brk(30)
	ms = k.msgsSince(m0)
	k.check("3 cancel: 落ちない", len(k.dropsSince(d0)) == 0)
	k.check("3 cancel: before は出て after は出ない", kevFind(ms, "B blockDrops") != "" && kevFind(ms, "A blockDrops") == "")
	k.check("3 cancel: ブロックは壊れる", k.test(bp, "air"))
	// 4
	k.pack("kd:mode", "double")
	cmd(fmt.Sprintf("/setblock %d %d %d chest", bp.X(), bp.Y(), bp.Z()))
	k.at(6)
	cmd(fmt.Sprintf("/replaceitem block %d %d %d slot.container 0 diamond 1", bp.X(), bp.Y(), bp.Z()))
	k.at(6)
	m0, d0 = k.mark()
	brk(90)
	ms = k.msgsSince(m0)
	got := k.dropsSince(d0)
	k.check("4 chest: drops はチェストだけ", kevFind(ms, "B blockDrops", "block=minecraft:chest", "drops=minecraft:chestx1 ") != "")
	k.check("4 chest: チェスト 2・ダイヤ 1", count(got, "chest") == 2 && count(got, "diamond") == 1)
	fmt.Printf("[%s] 落ちた物: %s\n", name, strings.Join(got, ","))
	k.report("kevdrops")
}
