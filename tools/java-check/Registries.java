// server.jar 26.3 の組み込みレジストリ（パーティクル・音・効果）の番号を書き出す（tools/java-fx-data.py の入力）。
// 使い方: tools/java-check/registries.sh <出力フォルダ>
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.registries.BuiltInRegistries;
public class Registries {
  public static void main(String[] a) throws Exception {
    SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
    try (var p = new java.io.PrintWriter(a[0] + "/particle_types.tsv")) {
      for (var e : BuiltInRegistries.PARTICLE_TYPE) p.println(BuiltInRegistries.PARTICLE_TYPE.getId(e) + "\t" + BuiltInRegistries.PARTICLE_TYPE.getKey(e).getPath());
    }
    try (var p = new java.io.PrintWriter(a[0] + "/mob_effects.tsv")) {
      for (var e : BuiltInRegistries.MOB_EFFECT) p.println(BuiltInRegistries.MOB_EFFECT.getId(e) + "\t" + BuiltInRegistries.MOB_EFFECT.getKey(e).getPath() + "\t" + String.format("%06x", e.getColor() & 0xffffff));
    }
    try (var p = new java.io.PrintWriter(a[0] + "/sound_events.tsv")) {
      for (var e : BuiltInRegistries.SOUND_EVENT) p.println(BuiltInRegistries.SOUND_EVENT.getId(e) + "\t" + BuiltInRegistries.SOUND_EVENT.getKey(e).getPath());
    }
  }
}
