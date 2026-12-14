package main

// 村人の取引（12/14）: UpdateTrade の中身を出し、!trade で実機と同じ形の ItemStackRequest を送る。
//   !trade <件> <ホットバーA> <数A> [<ホットバーB> <数B>] [to <ホットバー>]
//   1) 払う物を取引の場所（TradeTwoIngredientOne/Two・4/5）へ Place
//   2) CraftRecipe{netId,1}・Consume（4/5）・Take（出来上がり 50 → ホットバー）
import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"sync"

	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/nbt"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

var tradeMu sync.Mutex
var tradeNet []uint32
var tradeSell []byte
var tradeBuy [][2][2]any // 件 → [A,B] の (名前, 数)

func tradeSeen(name string, p *packet.UpdateTrade) {
	var offers map[string]any
	if err := nbt.UnmarshalEncoding(p.SerialisedOffers, &offers, nbt.NetworkLittleEndian); err != nil {
		fmt.Printf("[%s] 取引の画面: 読めない %v\n", name, err)
		return
	}
	rs, _ := offers["Recipes"].([]any)
	fmt.Printf("[%s] 取引の画面: window=%d type=%d 村人=%d 段=%d 件=%d\n", name, p.WindowID, p.WindowType, p.VillagerUniqueID, p.TradeTier, len(rs))
	tradeMu.Lock()
	tradeNet = tradeNet[:0]
	tradeSell = tradeSell[:0]
	tradeBuy = tradeBuy[:0]
	tradeMu.Unlock()
	for i, r := range rs {
		m, _ := r.(map[string]any)
		it := func(k string) string {
			x, ok := m[k].(map[string]any)
			if !ok {
				return "-"
			}
			return fmt.Sprintf("%v×%v", x["Name"], x["Count"])
		}
		var nid uint32
		switch v := m["netId"].(type) {
		case int32:
			nid = uint32(v)
		case int64:
			nid = uint32(v)
		}
		var sc byte = 1
		if x, ok := m["sell"].(map[string]any); ok {
			if c, ok := x["Count"].(byte); ok {
				sc = c
			}
		}
		tradeMu.Lock()
		tradeNet = append(tradeNet, nid)
		tradeSell = append(tradeSell, sc)
		var bb [2][2]any
		for j, k := range []string{"buyA", "buyB"} {
			if x, ok := m[k].(map[string]any); ok {
				bb[j] = [2]any{x["Name"], x["Count"]}
			}
		}
		tradeBuy = append(tradeBuy, bb)
		tradeMu.Unlock()
		fmt.Printf("[%s] 取引 %d: netId=%d A=%s(%v) B=%s(%v) 売=%s uses=%v/%v tier=%v mult=%v demand=%v xp=%v\n", name, i, nid, it("buyA"), m["buyCountA"], it("buyB"), m["buyCountB"], it("sell"), m["uses"], m["maxUses"], m["tier"], m["priceMultiplierA"], m["demand"], m["traderExp"])
	}
}

func tradeDo(conn *minecraft.Conn, name, line string, slotInfo func(c byte, slot byte) protocol.StackRequestSlotInfo, req *int32, items map[byte]protocol.ItemInstance) {
	f := strings.Fields(line)[1:]
	if len(f) >= 2 && f[0] == "auto" {
		// !trade auto <件> [to N]: 求められた物をホットバーから探す
		idx, _ := strconv.Atoi(f[1])
		tradeMu.Lock()
		if idx >= len(tradeBuy) {
			tradeMu.Unlock()
			fmt.Printf("[%s] !trade: 件 %d が無い\n", name, idx)
			return
		}
		bb := tradeBuy[idx]
		tradeMu.Unlock()
		nf := []string{f[1]}
		for _, b := range bb {
			if b[0] == nil {
				continue
			}
			want := fmt.Sprint(b[0])
			var rid int32
			for _, it := range conn.GameData().Items {
				if it.Name == want {
					rid = int32(it.RuntimeID)
				}
			}
			found := -1
			for k := byte(0); k < 9; k++ {
				if items[k].Stack.NetworkID == rid && rid != 0 {
					found = int(k)
					break
				}
			}
			if found < 0 {
				fmt.Printf("[%s] !trade: %s を持っていない\n", name, want)
				return
			}
			nf = append(nf, fmt.Sprint(found), fmt.Sprint(b[1]))
		}
		f = append(nf, f[2:]...)
	}
	to := byte(8)
	if len(f) >= 2 && f[len(f)-2] == "to" {
		n, _ := strconv.Atoi(f[len(f)-1])
		to = byte(n)
		f = f[:len(f)-2]
	}
	n := func(i int) int { v, _ := strconv.Atoi(f[i]); return v }
	if len(f) < 3 {
		fmt.Printf("[%s] !trade の引数が足りない\n", name)
		return
	}
	idx := n(0)
	tradeMu.Lock()
	if idx >= len(tradeNet) {
		tradeMu.Unlock()
		fmt.Printf("[%s] !trade: 件 %d が無い\n", name, idx)
		return
	}
	nid, sc := tradeNet[idx], tradeSell[idx]
	tradeMu.Unlock()
	type pay struct{ hb, cnt, c, slot byte }
	pays := []pay{{byte(n(1)), byte(n(2)), protocol.ContainerTradeTwoIngredientOne, 4}}
	if len(f) >= 5 {
		pays = append(pays, pay{byte(n(3)), byte(n(4)), protocol.ContainerTradeTwoIngredientTwo, 5})
	}
	var places []protocol.ItemStackRequest
	for _, p := range pays {
		a := &protocol.PlaceStackRequestAction{}
		a.Count, a.Source, a.Destination = p.cnt, slotInfo(protocol.ContainerHotBar, p.hb), protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: p.c}, Slot: p.slot}
		*req -= 2
		places = append(places, protocol.ItemStackRequest{RequestID: *req, Actions: []protocol.StackRequestAction{a}})
	}
	_ = conn.WritePacket(&packet.ItemStackRequest{Requests: places})
	_ = conn.Flush()
	acts := []protocol.StackRequestAction{&protocol.CraftRecipeStackRequestAction{RecipeNetworkID: nid, NumberOfCrafts: 1}}
	for i, p := range pays {
		if os.Getenv("KARO_TRADE_NOCONSUME") != "" {
			break
		}
		d := &protocol.ConsumeStackRequestAction{}
		// 置いた要求の番号（負）で指す
		d.Count, d.Source = p.cnt, protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: p.c}, Slot: p.slot, StackNetworkID: places[i].RequestID}
		acts = append(acts, d)
	}
	t := &protocol.TakeStackRequestAction{}
	*req -= 2
	t.Count = sc
	t.Source = protocol.StackRequestSlotInfo{Container: protocol.FullContainerName{ContainerID: protocol.ContainerCreatedOutput}, Slot: 50, StackNetworkID: *req}
	t.Destination = slotInfo(protocol.ContainerHotBar, to)
	acts = append(acts, t)
	_ = conn.WritePacket(&packet.ItemStackRequest{Requests: []protocol.ItemStackRequest{{RequestID: *req, Actions: acts}}})
	fmt.Printf("[%s] 取引 %d（netId=%d）を送った（要求=%d）\n", name, idx, nid, *req)
}
