// ldb-check: 別の実装（df-mc/goleveldb、dragonfly と同じ）で LevelDB を開き、件数と中身のハッシュを出す。
package main

import (
	"crypto/sha256"
	"encoding/binary"
	"fmt"
	"os"

	"github.com/df-mc/goleveldb/leveldb"
	"github.com/df-mc/goleveldb/leveldb/opt"
)

func main() {
	db, err := leveldb.OpenFile(os.Args[1], &opt.Options{ReadOnly: true, Compression: opt.FlateCompression})
	if err != nil {
		fmt.Println("開けない:", err)
		os.Exit(1)
	}
	defer db.Close()
	h := sha256.New()
	it := db.NewIterator(nil, nil)
	n := 0
	var l [4]byte
	for it.Next() {
		binary.LittleEndian.PutUint32(l[:], uint32(len(it.Key())))
		h.Write(l[:])
		h.Write(it.Key())
		binary.LittleEndian.PutUint32(l[:], uint32(len(it.Value())))
		h.Write(l[:])
		h.Write(it.Value())
		n++
	}
	if err := it.Error(); err != nil {
		fmt.Println("読み途中で失敗:", err)
		os.Exit(1)
	}
	fmt.Printf("%d %x\n", n, h.Sum(nil))
}
