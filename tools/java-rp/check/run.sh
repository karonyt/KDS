#!/bin/sh
# 本物のクライアントの読み込みで RP を検査する（MCheck.java）。
# 使い方: sh run.sh <client.jar> <ライブラリの置き場（26.3.json の libraries の jar。linux の natives 込み）> <karo-java-rp.zip> <karo-java-rp.map.json>
# 要るもの: JDK 25（JAVA_HOME か PATH の javac/java）。メモリ 4GB ほど・数分
set -e
JAR=$1; LIBS=$2; ZIP=$3; MAP=$4
D=$(mktemp -d)
CP="$JAR:$(ls "$LIBS"/*.jar | tr '\n' ':')"
J=${JAVA_HOME:+$JAVA_HOME/bin/}
${J}javac -nowarn -cp "$CP" -d "$D" "$(dirname "$0")/MCheck.java"
${J}java -Xmx4g -cp "$D:$CP" MCheck "$JAR" "$ZIP" "$MAP" > "$D/log" 2>&1 || true
if ! grep -q "割り当て\|item model" "$D/log"; then
  echo "検査が最後まで行かなかった（メモリの上限で止められた・例外など）: $D/log"; tail -5 "$D/log"; exit 1
fi
grep -E "STDOUT\]: " "$D/log" | sed 's/.*STDOUT\]: //'
echo "Rejecting block model（アトラス違いで捨てられたモデル）: $(grep -c 'Rejecting block model' "$D/log")"
echo "ログ: $D/log"
