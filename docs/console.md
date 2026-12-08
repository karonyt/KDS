# コンソールとログ（BDS と同じ運用の口）

karo-server は、運用の道具（bds_enhancer・systemd の ExecStop・bds-safestop.sh・Ops パネル・見張り・cron のバックアップ）から見て
BDS 1.26.66 と同じに振る舞う。道具の側は直さない。実装は `src/console.rs`。

## 標準入力（コンソール）
- 1 行 = 1 コマンド。BDS のコンソールと同じ権限（段 4・名前 `Server`・出どころはワールドの出現地点）。
- 返事は en_US.lang の英文（`data/vanilla/1.26.66/en_US.lang.gz`）で、1 件のログにまとめる。成功が 1 つでもあれば INFO、無ければ ERROR。
- `stop`: `Server stop requested.` → 保存 → `Stopping server...` → `Quit correctly`（時刻なし）で終わる。
- `listd`: `There are N/M players online:`・名前・`###* {"command":"listd","result":[…]}`・` *###`。
  `id` はスクリプトの `Player.id` と同じ数、`deviceSessionId` はクライアントの DeviceId。bds_enhancer の getplayer → `system:playerinfo` がこれを読む。
- `querytarget`、`save hold/query/resume`、`list`、`kick`、`transfer`、`tellraw`、`scriptevent`、`execute`、`reload` などはゲームのコマンドと同じ処理。
  コンソールで知らないコマンドは `Unknown command: X. Please check …`（ゲームの中は構文の誤り）。
- 標準入力が閉じても（/dev/null・パイプ切れ）止まらない。SIGTERM・SIGINT・SIGHUP（tmux を消された）でも保存してから終わる。

## ログ
- `KARO_LOG_STYLE=bds`（既定）: 標準出力へ `[YYYY-MM-DD HH:MM:SS:mmm INFO] …`（地方時）。最初の行だけ `NO LOG FILE! - ` が付く（BDS をパイプにつないだときと同じ）。
  - 出来事: `Server started.`、`Player connected: 名前, xuid: N`、`Player Spawned: 名前 xuid: N, pfid: X`、`Player disconnected: 名前, xuid: N, pfid: X`、`Kicked 名前 from the game: '理由'`。
  - スクリプトの `console.log/info/warn/error`: `[時刻 INFO|WARN|ERROR] [Scripting] 本文` と空の行（BDS と同じ）。bds_enhancer は `[Scripting] bds_enhancer:{json}` を読む。
  - karo 自身の診断（今までの日本語の行）: 標準エラーをパイプで受けて `[時刻 INFO] [karo] …` にして同じ標準出力へ。panic は `[時刻 ERROR] [karo] panic…` をその場で書く。
- `KARO_LOG_STYLE=karo`: 今までどおり標準エラーへ日本語のログ。BDS の出来事の行は出さない（コンソールの返事だけ標準出力）。

## 一覧（/v1/join・RakNet の MOTD）
`server-name`・`max-players`（/setmaxplayers で変えた値）・`level-name`・`gamemode` を使う（12/8 まで決め打ちだった）。

## 本番で BDS から切り替えるとき（運営の判断 12/8）
1. karo の実行ファイルを **`bedrock_server` という名前**でサーバーのフォルダに置く（BDS の本体は別名で残す）。
   見張り（`bds-*-watch.sh`）・`bds-safestop.sh`・`bds-local-snapshot.sh` などは `/proc/<pid>/cwd` と実行ファイルの名前
   （`bedrock_server*`）でプロセスを見つけるので、名前が違うと「止まっている」と判断して起こし直す。
2. `bds_enhancer` はそのまま使う（作業フォルダの `bedrock_server` を子として起こし、標準入出力をつなぐ）。unit・ExecStop・safestop も変えない。
3. 環境（unit の drop-in に Environment=）: `KARO_WORLD=<KWF のフォルダ>`、`KARO_PORT`（または server.properties の server-port）、必要なら `KARO_SCRIPTS=1`。`KARO_LOG_STYLE` は付けない（既定の bds）。
4. `bedrock_server` の名前で起こしても困らないことは確かめてある:
   - argv[0] に頼る所は本体の入れ替え（SIGUSR1 → exec）だけ。起動時に本体の場所を決めておく（`/` の無い名前なら作業フォルダの同じ名前、無ければ `/proc/self/exe`）ので、PATH を探さない。
   - `/proc/self/exe` は名前を見ない。ログの名前（`karo-server:` の行）は固定の文字で、実行ファイルの名前は出さない。
5. 違いとして残るもの: ワールドは KWF（`region/`・`globals.kwg`）で LevelDB（`db/`）ではない。
   `bds-local-snapshot.sh`・`pve2-world-backup.sh` は `db/` を前提にしているので、karo のワールドには効かない（12/8 運営判断で KWF のまま。LevelDB の写しは作らない）。
   `save query` のファイル一覧は `ワールドのフォルダ名/region/r.0.0.kwr:大きさ` の形。

## BDS と比べた撮り方
`bdsslot.sh` で BDS 1.26.66.1 を通信を切った名前空間で起こし、gt-join で 3 人入れて、同じコマンドを標準入力へ流して出力を比べる
（作業場の scratchpad `con/`: `bds-run.sh`・`karo-run.sh`・`t-cmds.sh`・`cmds.txt`）。
