// nn-echo: karo-server の NetherNet の層を試す。KARO_ECHO=1 KARO_ALLOW_ANON=1 で動かしたサーバーに
// つないで、いろいろな大きさのデータを送り、同じものが返ってくるか確かめる。
package main

import (
	"bytes"
	"context"
	"fmt"
	"math/rand/v2"
	"os"
	"time"

	"github.com/df-mc/go-nethernet"
	"github.com/df-mc/go-nethernet/endpoint"
)

func main() {
	url := os.Args[1]
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	conn, err := nethernet.Dialer{DisableTrickleICE: true}.DialContext(ctx, url, endpoint.NewClient())
	if err != nil {
		fmt.Println("NG 接続:", err)
		os.Exit(1)
	}
	defer conn.Close()
	fmt.Println("接続", conn.RemoteAddr())
	for _, n := range []int{1, 100, 9999, 10001, 262143, 262144, 600000, 3_000_000} {
		b := make([]byte, n)
		for i := range b {
			b[i] = byte(rand.IntN(256))
		}
		t := time.Now()
		if _, err := conn.Write(b); err != nil {
			fmt.Println("NG 送信", n, err)
			os.Exit(1)
		}
		got, err := conn.ReadPacket()
		if err != nil {
			fmt.Println("NG 受信", n, err)
			os.Exit(1)
		}
		fmt.Printf("%8d バイト 往復 %v 一致=%v\n", n, time.Since(t).Round(time.Millisecond), bytes.Equal(b, got))
		if !bytes.Equal(b, got) {
			os.Exit(1)
		}
	}
	fmt.Println("OK")
}
