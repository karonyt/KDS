# addoncompat（Java の人で Earth のアドオンの機能を 1 つずつ見る・12/20）

- JTest/: 試験だけの行動パック。`/scriptevent jt:<何>` でフォーム・タイトル・ボスバー・karo.display・カメラ・音・粒・名前・入力の許し などを 1 つずつ出し、
  結果を `[JTLOG]` のチャット（tellraw）と console.error に書く。出来事（itemUse・playerButtonInput など）も書く。本番には入れない。
- jbot.js: mineflayer の Java ボット。段（カンマ区切り）を順に動かし、段ごとに届いた Java のパケットを数えて主な中身を出す。
  `LOC=ko_kr NODE_PATH=<node_modules> node jbot.js <host> <port> <名前> plat,locale,money,menu,camera,pig`
  node_modules の 26.3 の当て方は ../README.md。加えて prismarine-registry の loadDimensionCodec が known pack（中身なしの registry_data）で落ちるので、
  中身の無い登録は捨てる（dimension_type だけバニラの高さで埋める）。
- run.sh: 試験 KDS（Earth の BP・text だけの RP・偽の Core・KaroKdsKeep）を起こす例。場所は書き換えて使う。
