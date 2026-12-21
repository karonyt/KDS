package main

import "testing"

func TestXXH64(t *testing.T) {
	if v := xxh64(nil); v != 0xEF46DB3751D8E999 {
		t.Fatalf("empty %x", v)
	}
	if v := xxh64([]byte("abc")); v != 0x44BC2CF5AD770999 {
		t.Fatalf("abc %x", v)
	}
	b := make([]byte, 100)
	for i := range b {
		b[i] = byte(i)
	}
	t.Logf("100 bytes %x", xxh64(b))
}
