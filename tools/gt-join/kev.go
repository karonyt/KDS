package main

// karo だけのイベント（globalThis.karo）の試験（script-pack/KaroScriptKEV を入れたワールドで）。
// パックは届いたイベントを「KE:A <名前> 欄=値 …」（after）・「KE:B <名前> …」（before）で返す。
// 購読・取消・書き換えは /scriptevent ke:sub|ke:cancel|ke:rw（パックの main.js の頭に書き方）。
//
// モード:
//
//	kevframe: itemFrameItemRemove（額縁から物を取る）。取消で物が残る・額縁も壊れない、外すと落ちて after も出る
//
// 最後に「kev試験 <モード>: … → OK/NG」を出す。

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/go-gl/mathgl/mgl32"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

// kev: 試験の道具（KE の文字・落ちた物・ブロックエンティティ・testforblock）
type kev struct {
	mu     sync.Mutex
	name   string
	conn   *minecraft.Conn
	cmd    func(string)
	names  map[int32]string
	msgs   []string
	drops  []string
	be     map[protocol.BlockPos]map[string]any
	cmdOK  []bool
	tick   uint64
	stand  mgl32.Vec3
	start  time.Time
	ok     map[string]bool
	order  []string
	inputs func(pk *packet.PlayerAuthInput)
}

func newKev(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string)) *kev {
	k := &kev{name: name, conn: conn, cmd: cmd, names: map[int32]string{}, be: map[protocol.BlockPos]map[string]any{}, tick: 5000, start: time.Now(), ok: map[string]bool{}}
	for _, it := range gd.Items {
		k.names[int32(it.RuntimeID)] = it.Name
	}
	hooks = append(hooks, func(pk packet.Packet) {
		k.mu.Lock()
		defer k.mu.Unlock()
		switch p := pk.(type) {
		case *packet.Text:
			if i := strings.Index(p.Message, "KE:"); i >= 0 {
				m := p.Message[i+3:]
				// rawtext の JSON で来たときは文字の終わりまで
				if j := strings.Index(m, "\"}"); j >= 0 {
					m = m[:j]
				}
				k.msgs = append(k.msgs, m)
				fmt.Printf("[%s] [KE %6d] %s\n", name, time.Since(k.start).Milliseconds(), m)
			}
		case *packet.AddItemActor:
			n := strings.TrimPrefix(k.names[p.Item.Stack.NetworkID], "minecraft:")
			k.drops = append(k.drops, n)
			fmt.Printf("[%s] [KE %6d] 落ちた %s×%d\n", name, time.Since(k.start).Milliseconds(), n, p.Item.Stack.Count)
		case *packet.BlockActorData:
			k.be[p.Position] = p.NBTData
		case *packet.CommandOutput:
			for _, m := range p.OutputMessages {
				if strings.Contains(m.Message, "testforblock") {
					k.cmdOK = append(k.cmdOK, m.Success)
				}
			}
		}
	})
	return k
}

// n tick 立っている
func (k *kev) at(n int) {
	for i := 0; i < n; i++ {
		k.tick++
		pk := &packet.PlayerAuthInput{Position: k.stand, Tick: k.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
		if k.inputs != nil {
			k.inputs(pk)
		}
		_ = k.conn.WritePacket(pk)
		time.Sleep(50 * time.Millisecond)
	}
}

// ブロックの操作（PlayerAuthInput の BlockActions）
func (k *kev) act(a int32, bp protocol.BlockPos, face int32) {
	k.tick++
	pk := &packet.PlayerAuthInput{Position: k.stand, Tick: k.tick, InputData: protocol.NewInputFlags(packet.InputFlagCount)}
	pk.InputData.Set(packet.InputFlagPerformBlockActions)
	pk.BlockActions = protocol.Option([]protocol.PlayerBlockAction{{Action: a, BlockPos: bp, Face: face}})
	_ = k.conn.WritePacket(pk)
	time.Sleep(50 * time.Millisecond)
}

// ブロックを右クリック
func (k *kev) click(bp protocol.BlockPos, face int32, netID int32, slot int32) {
	_ = k.conn.WritePacket(&packet.InventoryTransaction{TransactionData: &protocol.UseItemTransactionData{
		ActionType: protocol.UseItemActionClickBlock, BlockPosition: bp, BlockFace: face, HotBarSlot: slot, Position: k.stand,
		HeldItem: protocol.ItemInstance{Stack: protocol.ItemStack{ItemType: protocol.ItemType{NetworkID: netID}, Count: 1}},
	}})
	k.at(3)
}

func (k *kev) test(bp protocol.BlockPos, b string) bool {
	k.mu.Lock()
	n := len(k.cmdOK)
	k.mu.Unlock()
	k.cmd(fmt.Sprintf("/testforblock %d %d %d %s", bp.X(), bp.Y(), bp.Z(), b))
	k.at(6)
	k.mu.Lock()
	defer k.mu.Unlock()
	return len(k.cmdOK) > n && k.cmdOK[len(k.cmdOK)-1]
}

func (k *kev) mark() (int, int) { k.mu.Lock(); defer k.mu.Unlock(); return len(k.msgs), len(k.drops) }
func (k *kev) msgsSince(i int) []string {
	k.mu.Lock()
	defer k.mu.Unlock()
	return append([]string(nil), k.msgs[i:]...)
}
func (k *kev) dropsSince(i int) []string {
	k.mu.Lock()
	defer k.mu.Unlock()
	return append([]string(nil), k.drops[i:]...)
}
func (k *kev) beAt(bp protocol.BlockPos) map[string]any {
	k.mu.Lock()
	defer k.mu.Unlock()
	return k.be[bp]
}

// 前置きが pre で、全部の部分文字列を含む最初の文字（無ければ ""）
func kevFind(l []string, pre string, subs ...string) string {
next:
	for _, m := range l {
		if !strings.HasPrefix(m, pre) {
			continue
		}
		for _, s := range subs {
			if !strings.Contains(m, s) {
				continue next
			}
		}
		return m
	}
	return ""
}

// パックへ命令（/scriptevent）して返事を待つ
func (k *kev) pack(id, msg string) {
	k.cmd(fmt.Sprintf("/scriptevent %s %s", id, msg))
	k.at(4)
}

func (k *kev) check(label string, v bool) {
	if _, dup := k.ok[label]; !dup {
		k.order = append(k.order, label)
	}
	k.ok[label] = v
	fmt.Printf("[%s] kev %s → %v\n", k.name, label, v)
}

func (k *kev) report(mode string) {
	var line []string
	all := true
	for _, l := range k.order {
		line = append(line, fmt.Sprintf("%s=%v", l, k.ok[l]))
		all = all && k.ok[l]
	}
	fmt.Printf("[%s] kev試験 %s: %s → %s\n", k.name, mode, strings.Join(line, " "), map[bool]string{true: "OK", false: "NG"}[all])
}

// 空の上（y 120 の石の床・まわり 121〜126 は空気）へ移ってサバイバルにする。足場は x 0〜10・z 140〜152
func (k *kev) setup() {
	k.cmd("/gamerule sendcommandfeedback true")
	k.cmd("/gamerule domobspawning false")
	k.cmd("/gamemode survival")
	k.cmd("/clear")
	k.cmd("/fill 0 120 140 10 120 152 stone")
	k.cmd("/fill 0 121 140 10 126 152 air")
	k.cmd(fmt.Sprintf("/tp @s %.1f %.1f %.1f", k.stand[0], k.stand[1]-1.62, k.stand[2]))
	time.Sleep(1500 * time.Millisecond)
	k.at(10)
}

func itemNameOf(m map[string]any) string {
	if it, ok := m["Item"].(map[string]any); ok {
		n, _ := it["Name"].(string)
		return n
	}
	return ""
}

// kevframe: 額縁から物を取る（itemFrameItemRemove）
func kevFrameTest(conn *minecraft.Conn, gd minecraft.GameData, name string, cmd func(string), hold func(byte), itemID func(string) int32) {
	k := newKev(conn, gd, name, cmd)
	k.stand = mgl32.Vec3{4.5, 121 + 1.62, 145.5}
	time.Sleep(1500 * time.Millisecond)
	k.setup()
	cmd("/setblock 4 121 148 stone")
	time.Sleep(800 * time.Millisecond)
	cmd("/give @s frame 2")
	cmd("/give @s diamond 3")
	k.at(10)
	hold(0)
	k.at(2)
	fp := protocol.BlockPos{4, 121, 147}
	k.click(protocol.BlockPos{4, 121, 148}, 2, itemID("minecraft:frame"), 0)
	hold(1)
	k.at(2)
	k.click(fp, 2, itemID("minecraft:diamond"), 1)
	k.check("置いてダイヤを入れた", itemNameOf(k.beAt(fp)) == "minecraft:diamond")
	k.pack("ke:sub", "itemFrameItemRemove")
	k.pack("ke:cancel", "itemFrameItemRemove on")
	// 1: 取消 → 叩く: before は出る・after は出ない・落ちない・ダイヤは残る
	m0, d0 := k.mark()
	k.act(protocol.PlayerActionStartBreak, fp, 2)
	k.at(1)
	k.act(protocol.PlayerActionAbortBreak, fp, 2)
	k.at(10)
	ms := k.msgsSince(m0)
	k.check("1 取消: before が出る（欄）", kevFind(ms, "B itemFrameItemRemove", "player="+name, "block=minecraft:frame@4,121,147", "dimension=minecraft:overworld", "itemStack=minecraft:diamondx1", "frameType=minecraft:frame") != "")
	k.check("1 取消: after は出ない・落ちない", kevFind(ms, "A itemFrameItemRemove") == "" && len(k.dropsSince(d0)) == 0)
	k.check("1 取消: 額縁にダイヤが残る", k.test(fp, "frame") && itemNameOf(k.beAt(fp)) == "minecraft:diamond")
	// 2: 取消のまま壊す（統合版の壊す）: 額縁もダイヤも残る
	m0, d0 = k.mark()
	k.act(protocol.PlayerActionStartBreak, fp, 2)
	k.at(12)
	k.act(protocol.PlayerActionPredictDestroyBlock, fp, 2)
	k.at(8)
	ms = k.msgsSince(m0)
	k.check("2 取消: 壊しても額縁と物が残る", k.test(fp, "frame") && len(k.dropsSince(d0)) == 0 && kevFind(ms, "A itemFrameItemRemove") == "")
	// 3: 取消を外して叩く: before と after・ダイヤが落ちる
	k.pack("ke:cancel", "itemFrameItemRemove off")
	k.at(8)
	m0, d0 = k.mark()
	k.act(protocol.PlayerActionStartBreak, fp, 2)
	k.at(1)
	k.act(protocol.PlayerActionAbortBreak, fp, 2)
	k.at(10)
	ms = k.msgsSince(m0)
	k.check("3 外す: before と after", kevFind(ms, "B itemFrameItemRemove", "itemStack=minecraft:diamondx1") != "" && kevFind(ms, "A itemFrameItemRemove", "itemStack=minecraft:diamondx1", "frameType=minecraft:frame") != "")
	k.check("3 外す: ダイヤが落ちて額縁は残る", strings.Join(k.dropsSince(d0), ",") == "diamond" && k.test(fp, "frame"))
	// 4: 購読を外すと出ない
	k.pack("ke:unsub", "itemFrameItemRemove")
	hold(1)
	k.at(2)
	k.click(fp, 2, itemID("minecraft:diamond"), 1)
	m0, _ = k.mark()
	k.act(protocol.PlayerActionStartBreak, fp, 2)
	k.at(1)
	k.act(protocol.PlayerActionAbortBreak, fp, 2)
	k.at(10)
	k.check("4 購読を外すと出ない", kevFind(k.msgsSince(m0), "B itemFrameItemRemove") == "" && kevFind(k.msgsSince(m0), "A itemFrameItemRemove") == "")
	k.report("kevframe")
}
