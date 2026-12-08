//! NetherNet: HTTP の合図（/v1/join）と WebRTC のデータチャンネルで運ぶ統合版の通信。
//! 参考: go-nethernet（MIT, df-mc）。
pub mod http;
pub mod identity;
pub mod segment;
pub mod server;
