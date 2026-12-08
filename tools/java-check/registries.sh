#!/bin/sh
# 使い方: tools/java-check/registries.sh <出力フォルダ>（particle_types.tsv・sound_events.tsv・mob_effects.tsv を書く）。要るものは check.sh と同じ。
set -e
D=$(cd "$(dirname "$0")" && pwd)
JAVA_HOME=${JAVA_HOME:-/srv/bulk/work/agent-java/jdk-dl/jdk-25.0.5.1+2}
SERVER_JAR=${SERVER_JAR:-/srv/bulk/work/agent-java/dl/inner/META-INF/versions/26.3/server-26.3.jar}
LIBS=${LIBS:-/srv/bulk/work/agent-java/lib/META-INF/libraries}
OUT=${OUT:-/srv/bulk/work/agent-java/check-classes}
CP="$SERVER_JAR:$(find "$LIBS" -name '*.jar' | tr '\n' ':')"
mkdir -p "$OUT"
"$JAVA_HOME/bin/javac" -nowarn -cp "$CP" -d "$OUT" "$D/Registries.java"
exec "$JAVA_HOME/bin/java" -Xmx768m -cp "$OUT:$CP" Registries "$1"
