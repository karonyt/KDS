コマンドの出力を BDS と karo-server で突き合わせる道具。
- lists/*.txt: 流すコマンド（1 行 1 つ。# は注釈、@sleep ミリ秒）。
- bds-run.sh <名>: BDS（/srv/bulk/work/agent-cmds-bds、ポート 39331）を新しいワールドの写しで起こし、gt-join cmdcap で流して bds-<名>.raw。止めるのは標準入力の stop。
- karo-run.sh <名>: karo-server（ポート 39321）を kwf-test の写しで起こして流す → karo-<名>.raw。
- cmp.py bds-<名>.raw karo-<名>.raw: コマンドごとに違うものだけ出す。
- gt-join の cmdcap モード（tools/gt-join/cmdcap.go）: 返事は RequestID ごとに集める（BDS は give などで遅れて返す）。
置き場所（D=/srv/bulk/work/agent-cmds）は各スクリプトの頭で直す。
