// blobcap: クライアントのキャッシュ（blob）を有効にして入り、LevelChunk・SubChunk・ClientCacheMissResponse の形を数える（12/21）。
// BDS と KDS の形を突き合わせ、KDS の blob が正しい（xxhash64 が合う・届いた blob で中身が組み立てられる）かを見る。
//
//	blobcap http://host:port 名前 秒 [cache.json]
//	BLOB_RAKNET=1 で raknet。cache.json があれば、前に受け取った blob の番号を「持っている」として答える（2 回目の入り）
package main

import (
	"context"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"math/bits"
	"os"
	"strconv"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol"
	"github.com/sandertv/gophertunnel/minecraft/protocol/login"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

const (
	p1 uint64 = 11400714785074694791
	p2 uint64 = 14029467366897019727
	p3 uint64 = 1609587929392839161
	p4 uint64 = 9650029242287828579
	p5 uint64 = 2870177450012600261
)

func round(acc, in uint64) uint64 { acc += in * p2; acc = bits.RotateLeft64(acc, 31); return acc * p1 }
func merge(acc, v uint64) uint64  { v = round(0, v); acc ^= v; return acc*p1 + p4 }

// xxh64（seed 0）
func xxh64(b []byte) uint64 {
	n := len(b)
	var h uint64
	i := 0
	if n >= 32 {
		var P1, P2 = p1, p2
		v1, v2, v3, v4 := P1+P2, P2, uint64(0), 0-P1
		for ; i+32 <= n; i += 32 {
			v1 = round(v1, binary.LittleEndian.Uint64(b[i:]))
			v2 = round(v2, binary.LittleEndian.Uint64(b[i+8:]))
			v3 = round(v3, binary.LittleEndian.Uint64(b[i+16:]))
			v4 = round(v4, binary.LittleEndian.Uint64(b[i+24:]))
		}
		h = bits.RotateLeft64(v1, 1) + bits.RotateLeft64(v2, 7) + bits.RotateLeft64(v3, 12) + bits.RotateLeft64(v4, 18)
		h = merge(h, v1)
		h = merge(h, v2)
		h = merge(h, v3)
		h = merge(h, v4)
	} else {
		h = p5
	}
	h += uint64(n)
	for ; i+8 <= n; i += 8 {
		h ^= round(0, binary.LittleEndian.Uint64(b[i:]))
		h = bits.RotateLeft64(h, 27)*p1 + p4
	}
	for ; i+4 <= n; i += 4 {
		h ^= uint64(binary.LittleEndian.Uint32(b[i:])) * p1
		h = bits.RotateLeft64(h, 23)*p2 + p3
	}
	for ; i < n; i++ {
		h ^= uint64(b[i]) * p5
		h = bits.RotateLeft64(h, 11) * p1
	}
	h ^= h >> 33
	h *= p2
	h ^= h >> 29
	h *= p3
	h ^= h >> 32
	return h
}

func main() {
	addr, name := os.Args[1], os.Args[2]
	secs, _ := strconv.Atoi(os.Args[3])
	have := map[uint64]bool{}
	if len(os.Args) > 4 {
		if b, err := os.ReadFile(os.Args[4]); err == nil {
			var l []string
			_ = json.Unmarshal(b, &l)
			for _, s := range l {
				v, _ := strconv.ParseUint(s, 10, 64)
				have[v] = true
			}
		}
	}
	fmt.Printf("持っている blob %d 個\n", len(have))
	d := minecraft.Dialer{IdentityData: login.IdentityData{DisplayName: name}, EnableClientCache: true}
	d.IdentityData.Identity = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test:"+name)).String()
	d.ClientData.SelfSignedID = uuid.NewMD5(uuid.NameSpaceOID, []byte("karo-test-ss:"+name)).String()
	d.DownloadResourcePack = func(uuid.UUID, string, int, int) bool { return false }
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	var conn *minecraft.Conn
	var err error
	if os.Getenv("BLOB_RAKNET") != "" {
		conn, err = d.DialContext(ctx, "raknet", addr)
	} else {
		conn, err = d.DialContextNetwork(ctx, minecraft.NetherNet{}, addr)
	}
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	defer conn.Close()
	if err := conn.DoSpawn(); err != nil {
		fmt.Println("NG spawn:", err)
		os.Exit(1)
	}
	_ = conn.WritePacket(&packet.RequestChunkRadius{ChunkRadius: 20, MaxChunkRadius: 20})
	t0 := time.Now()
	marks := map[int]time.Duration{}
	subDone := 0
	var mu sync.Mutex
	got := map[uint64][]byte{} // 受け取った blob
	// BLOB_DUMP=ファイル: 区切りごとに「位置 中身」（キャッシュなら blob＋中身を組み立てた物）。前の送り方と突き合わせる
	type pend struct {
		key string
		h   uint64
		pl  []byte
	}
	var pends []pend
	var dumpF *os.File
	if p := os.Getenv("BLOB_DUMP"); p != "" {
		dumpF, _ = os.Create(p)
	}
	want := map[uint64]bool{}  // 番号だけ来た blob
	st := map[string]int{}
	bad := 0
	example := ""
	go func() {
		for {
			pk, err := conn.ReadPacket()
			if err != nil {
				return
			}
			mu.Lock()
			switch p := pk.(type) {
			case *packet.LevelChunk:
				st["LevelChunk"]++
				for _, m := range []int{50, 200, 500, 800, 1000, 1200} {
					if st["LevelChunk"] == m {
						marks[m] = time.Since(t0)
					}
				}
				if p.CacheEnabled {
					st["LevelChunk.cache"]++
					st["LevelChunk.blobs"] += len(p.BlobHashes)
					for _, h := range p.BlobHashes {
						want[h] = true
					}
				}
				st["LevelChunk.bytes"] += len(p.RawPayload)
				if example == "" {
					example = fmt.Sprintf("LevelChunk 例: cache=%v blobs=%d payload=%x", p.CacheEnabled, len(p.BlobHashes), p.RawPayload[:min(len(p.RawPayload), 24)])
				}
				if v, ok := p.SubChunkLimit.Value(); ok {
					var offs []protocol.SubChunkOffset
					for i := int32(0); i < v; i++ {
						offs = append(offs, protocol.SubChunkOffset{0, int8(i), 0})
					}
					if len(offs) > 0 {
						_ = conn.WritePacket(&packet.SubChunkRequest{Dimension: p.Dimension, Position: protocol.SubChunkPos{p.Position[0], -4, p.Position[1]}, Offsets: offs})
					}
				}
			case *packet.SubChunk:
				st["SubChunk"]++
				subDone = st["SubChunk"]
				for _, m := range []int{50, 200, 500, 800, 1000, 1200} {
					if st["SubChunk"] == m {
						marks[-m] = time.Since(t0)
					}
				}
				if p.CacheEnabled {
					st["SubChunk.cache"]++
				}
				var miss, hit []uint64
				for _, e := range p.SubChunkEntries {
					st[fmt.Sprintf("entry.res%d", e.Result)]++
					pl, plok := e.RawPayload.Value()
					key := fmt.Sprintf("%d,%d,%d", p.Position[0]+int32(e.Offset[0]), p.Position[1]+int32(e.Offset[1]), p.Position[2]+int32(e.Offset[2]))
					if dumpF != nil && e.Result == 1 {
						if h, ok := e.BlobHash.Value(); ok {
							pends = append(pends, pend{key, h, append([]byte(nil), pl...)})
						} else {
							fmt.Fprintf(dumpF, "%s %x\n", key, pl)
						}
					}
					st[fmt.Sprintf("entry.res%d.payload=%v.blob=%v", e.Result, plok, e.BlobHash != (protocol.Optional[uint64]{}))]++
					st["entry.payload.bytes"] += len(pl)
					if len(pl) > 0 {
						st["entry.payload.nonempty"]++
					}
					if h, ok := e.BlobHash.Value(); ok {
						st["entry.blob"]++
						if have[h] {
							hit = append(hit, h)
						} else {
							miss = append(miss, h)
							want[h] = true
						}
					}
				}
				if len(miss)+len(hit) > 0 {
					st["BlobStatus.sent"]++
					_ = conn.WritePacket(&packet.ClientCacheBlobStatus{MissHashes: miss, HitHashes: hit})
				}
			case *packet.ClientCacheMissResponse:
				st["MissResponse"]++
				for _, b := range p.Blobs {
					st["blob.recv"]++
					st["blob.bytes"] += len(b.Payload)
					if xxh64(b.Payload) != b.Hash {
						bad++
					}
					got[b.Hash] = b.Payload
				}
			}
			mu.Unlock()
		}
	}()
	// LevelChunk の blob（バイオーム）も頼む: 1 秒ごとにまとめて
	for t := 0; t < secs; t++ {
		time.Sleep(time.Second)
		mu.Lock()
		var miss, hit []uint64
		for h := range want {
			if _, ok := got[h]; ok {
				continue
			}
			if have[h] {
				hit = append(hit, h)
				delete(want, h)
				continue
			}
			if !st2[h] {
				miss = append(miss, h)
				st2[h] = true
			}
		}
		mu.Unlock()
		if len(miss)+len(hit) > 0 {
			_ = conn.WritePacket(&packet.ClientCacheBlobStatus{MissHashes: miss, HitHashes: hit})
		}
	}
	mu.Lock()
	missing := 0
	for h := range want {
		if _, ok := got[h]; !ok && !have[h] {
			missing++
		}
	}
	for _, pd := range pends {
		b, ok := got[pd.h]
		if !ok {
			fmt.Fprintf(dumpF, "%s MISSING\n", pd.key)
			continue
		}
		fmt.Fprintf(dumpF, "%s %x%x\n", pd.key, b, pd.pl)
	}
	if dumpF != nil {
		dumpF.Close()
	}
	for _, m := range []int{50, 200, 500, 800, 1000, 1200} {
		fmt.Printf("チャンク %d 個: 枠 %v・中身 %v\n", m, marks[m].Round(10*time.Millisecond), marks[-m].Round(10*time.Millisecond))
	}
	fmt.Println("中身まで届いた数", subDone)
	fmt.Println(example)
	fmt.Printf("数: %v\n", st)
	fmt.Printf("blob: 番号 %d・受け取り %d・届かない %d・xxhash が合わない %d\n", len(want), len(got), missing, bad)
	if len(os.Args) > 4 {
		var l []string
		for h := range have {
			l = append(l, strconv.FormatUint(h, 10))
		}
		for h := range got {
			l = append(l, strconv.FormatUint(h, 10))
		}
		b, _ := json.Marshal(l)
		_ = os.WriteFile(os.Args[4], b, 0o644)
	}
	mu.Unlock()
}

var st2 = map[uint64]bool{}
