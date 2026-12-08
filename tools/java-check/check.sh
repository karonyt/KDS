#!/bin/sh
# 使い方: tools/java-check/check.sh <KARO_JAVA_DUMP のファイル> [最大の数]
# 要るもの（README.md）: JDK 25（JAVA_HOME）、server.jar 26.3 の中の本体（SERVER_JAR）とライブラリ（LIBS: META-INF/libraries を展開した所）。
set -e
D=$(cd "$(dirname "$0")" && pwd)
JAVA_HOME=${JAVA_HOME:-/srv/bulk/work/agent-java/jdk-dl/jdk-25.0.5.1+2}
SERVER_JAR=${SERVER_JAR:-/srv/bulk/work/agent-java/dl/inner/META-INF/versions/26.3/server-26.3.jar}
LIBS=${LIBS:-/srv/bulk/work/agent-java/lib/META-INF/libraries}
OUT=${OUT:-/srv/bulk/work/agent-java/check-classes}
CP="$SERVER_JAR:$(find "$LIBS" -name '*.jar' | tr '\n' ':')"
mkdir -p "$OUT"
if [ ! -f "$OUT/Check.class" ] || [ "$D/Check.java" -nt "$OUT/Check.class" ]; then
  "$JAVA_HOME/bin/javac" -nowarn -cp "$CP" -d "$OUT" "$D/Check.java"
fi
exec "$JAVA_HOME/bin/java" -Xmx768m -cp "$OUT:$CP" Check "$@"
