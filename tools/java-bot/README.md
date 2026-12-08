# java-bot（Java 版の入口の試験）

mineflayer 4.39 / minecraft-protocol 1.68 / minecraft-data 3.119 は 26.1 まで。26.3 で動かすために、入れたあと次を足す（/srv/bulk/work/agent-java/node_modules で済み）:

1. minecraft-data: `minecraft-data/data/pc/26.3` に minecraft-data PR #1345 の `data/pc/26.3` を置き、`dataPaths.json`・`data.js`・`pc/common/protocolVersions.json`・`versions.json` に 26.3 を足す。
   protocol.json の `*LightMask` は `ByteArray` のまま（jar の ByteBufCodecs.BIT_SET は BitSet.toByteArray を長さつきで書く。long の並びではない）。
   `SpawnInfo` の `gamemode` は varint、`previousGamemode` は varint（OPTIONAL_VAR_INT、0 = なし）に直す（PR は i8・u8 で、本物の 26.3 と違う。これで本物のクライアントだけが切れた）。
   PR の定義は手で書いた所があり、本物と違うことがある。迷ったら server.jar のクラス（STREAM_CODEC・write）を javap で見る。
2. minecraft-protocol: `src/version.js` に 26.3。`src/client/play.js` の select_known_packs の返事を `minecraft:core:26.3`（本物のクライアントと同じ）に。
3. mineflayer `lib/version.js`・prismarine-chunk `src/index.js`・prismarine-physics `lib/features.json`（proportionalLiquidGravity）に 26.3。

使い方: `NODE_PATH=<node_modules> nice -n 15 node tools/java-bot/test.js <host> <port> <ping|join|chunks|move|names|break|see:<名前>|all> [名前]`
確認OK / 確認NG を出す。統合版の人と一緒に見るときは gt-join を同時に動かす。
