/// KDS 独自のログ（日本語の診断。eprintln!）を出すか。server.properties の kds-log（KARO_KDS_LOG）で、既定は出さない。
/// 出さないときも、失敗・誤り・エラーの行と待ち受けの行は出す（12/12 かろん「KDS 固有のログを出すか設定で・既定オフ」）。
macro_rules! eprintln {
    ($($t:tt)*) => {{
        let __s = ::std::format!($($t)*);
        if $crate::console::kds_log_line(&__s) {
            ::std::eprintln!("{}", __s);
        }
    }};
}
pub mod config;
pub mod console;
pub mod data;
pub mod gate;
pub mod java;
pub mod game;
pub mod nethernet;
pub mod os;
pub mod plugins;
pub mod proto;
pub mod raknet;
pub mod script;
pub mod world;
pub mod worldgen;
