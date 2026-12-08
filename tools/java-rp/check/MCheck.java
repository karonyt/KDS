import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.*;
import net.minecraft.server.packs.repository.*;
import net.minecraft.server.packs.resources.*;
import net.minecraft.client.resources.model.*;
import net.minecraft.client.resources.model.sprite.*;
import net.minecraft.client.renderer.texture.*;
import net.minecraft.client.renderer.block.dispatch.*;
import net.minecraft.client.model.geom.EntityModelSet;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.network.chat.Component;
import com.google.gson.*;
import java.util.*;
import java.util.concurrent.*;
import java.lang.reflect.*;
import java.nio.file.*;
// 本物のクライアント（client.jar 26.3）のモデル読み込みを手元で流す（ModelManager と同じ順: blockstates → items → models → アトラス → 焼き）。
// 出すもの: 欠けたテクスチャ（missingSprites・missingReferences）・割り当て表（map.json の blocks）の各状態が missing のモデル/黒紫（missingno）/面 0 でないか・
// map.json の item model（独自アイテム・ブロックの物・フォームの絵）が作れるか。「Rejecting block model」（アトラス違い）はログの WARN に出る。
// 使い方: tools/java-rp/check/run.sh <client.jar> <libs の置き場> <karo-java-rp.zip> <map.json>
public class MCheck {
  static PackResources open(String p, String id) {
    PackLocationInfo info = new PackLocationInfo(id, Component.literal(id), PackSource.DEFAULT, Optional.empty());
    return new FilePackResources.FileResourcesSupplier(Path.of(p)).openResources(info, new Pack.Metadata(Component.literal(id), PackCompatibility.COMPATIBLE, net.minecraft.world.flag.FeatureFlagSet.of(), List.of())).findFirst().get();
  }
  // SpriteLoader.stitch は Minecraft の設定（options）が要るので、絵の読み込みまでを本物で行い、並べる所は手で（場所は使わない）
  static SpriteLoader.Preparations atlas(ResourceManager rm, Identifier id, String tex) {
    var loaders = net.minecraft.client.renderer.texture.atlas.SpriteSourceList.load(rm, id).list(rm);
    var srl = net.minecraft.client.renderer.texture.atlas.SpriteResourceLoader.create(Set.of());
    Map<Identifier, TextureAtlasSprite> m = new HashMap<>();
    Identifier loc = Identifier.withDefaultNamespace(tex);
    int fail = 0; long area = 0; int maxSide = 0;
    for (var l : loaders) {
      SpriteContents c = null;
      try { c = l.get(srl); } catch (Exception e) { System.out.println("絵の読み込みで例外 " + e); }
      if (c == null) { fail++; continue; }
      area += (long) c.width() * c.height(); maxSide = Math.max(maxSide, Math.max(c.width(), c.height()));
      m.put(c.name(), new TextureAtlasSprite(loc, c, 16, 16, 0, 0, 0) {});
    }
    var miss = new TextureAtlasSprite(loc, MissingTextureAtlasSprite.create(), 16, 16, 0, 0, 0) {};
    System.out.println("アトラス " + id + ": 絵 " + m.size() + "・読めない " + fail + "・面積 " + area + " 画素（" + (long) Math.ceil(Math.sqrt(area)) + " 角相当）・最大の辺 " + maxSide);
    return new SpriteLoader.Preparations(16, 16, 0, miss, m, CompletableFuture.completedFuture(null));
  }
  public static void main(String[] a) throws Exception {
    SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
    net.minecraft.client.renderer.item.ItemModels.bootstrap(); net.minecraft.client.renderer.special.SpecialModelRenderers.bootstrap(); net.minecraft.client.color.item.ItemTintSources.bootstrap(); net.minecraft.client.renderer.item.properties.select.SelectItemModelProperties.bootstrap(); net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperties.bootstrap(); net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperties.bootstrap(); net.minecraft.client.renderer.texture.atlas.SpriteSources.bootstrap();
    ExecutorService ex = Executors.newFixedThreadPool(2);
    List<PackResources> packs = new ArrayList<>();
    packs.add(open(a[0], "vanilla"));
    if (!a[1].equals("-")) packs.add(open(a[1], "karo"));
    MultiPackResourceManager rm = new MultiPackResourceManager(PackType.CLIENT_RESOURCES, packs);
    var bs = BlockStateModelLoader.loadBlockStates(rm, ex).join();
    var items = ClientItemInfoLoader.scheduleLoad(rm, ex).join();
    Method lbm = ModelManager.class.getDeclaredMethod("loadBlockModels", ResourceManager.class, Executor.class); lbm.setAccessible(true);
    @SuppressWarnings("unchecked") Map<Identifier, UnbakedModel> models = ((CompletableFuture<Map<Identifier, UnbakedModel>>) lbm.invoke(null, rm, ex)).join();
    Method dmd = ModelManager.class.getDeclaredMethod("discoverModelDependencies", Map.class, BlockStateModelLoader.LoadedModels.class, ClientItemInfoLoader.LoadedClientInfos.class); dmd.setAccessible(true);
    Object resolved = dmd.invoke(null, models, bs, items);
    Method rmm = resolved.getClass().getDeclaredMethod("models"); rmm.setAccessible(true);
    Method rmiss = resolved.getClass().getDeclaredMethod("missing"); rmiss.setAccessible(true);
    @SuppressWarnings("unchecked") Map<Identifier, ResolvedModel> rmodels = (Map<Identifier, ResolvedModel>) rmm.invoke(resolved);
    ResolvedModel missing = (ResolvedModel) rmiss.invoke(resolved);
    var blk = atlas(rm, net.minecraft.data.AtlasIds.BLOCKS, "textures/atlas/blocks.png");
    var itm = atlas(rm, net.minecraft.data.AtlasIds.ITEMS, "textures/atlas/items.png");
    MaterialBaker mb = new MaterialBaker(blk, itm);
    SpriteGetter sg = id -> blk.getSprite(id.texture());
    ModelBakery bakery = new ModelBakery(EntityModelSet.EMPTY, sg, null, bs.models(), items.contents(), rmodels, missing);
    var res = bakery.bakeModels(mb, ex).join();
    // 欠けたテクスチャ
    for (String fn : new String[]{"missingSprites", "missingReferences"}) {
      Field f = MaterialBaker.class.getDeclaredField(fn); f.setAccessible(true);
      com.google.common.collect.Multimap<?, ?> mm = (com.google.common.collect.Multimap<?, ?>) f.get(mb);
      System.out.println(fn + " " + mm.size());
      int i = 0; for (var e : mm.entries()) { if (i++ < 30) System.out.println("  " + e.getKey() + " → " + e.getValue()); }
    }
    // 割り当て表: 各状態の焼いたモデルが missing でないか・使っているスプライト
    BlockStateModel miss = res.missingModels().block();
    if (a.length > 2) {
      JsonObject map = JsonParser.parseString(Files.readString(Path.of(a[2]))).getAsJsonObject();
      int ok = 0, bad = 0, missTex = 0;
      TextureAtlasSprite ms = blk.missing();
      for (var me : map.getAsJsonObject("blocks").entrySet()) {
        BlockState s = Block.BLOCK_STATE_REGISTRY.byId(me.getValue().getAsInt());
        BlockStateModel m = res.blockStateModels().get(s);
        if (m == null || m == miss) { bad++; if (bad < 20) System.out.println("NG missing モデル " + me.getKey() + " " + s); continue; }
        List<BlockStateModelPart> parts = new ArrayList<>(); m.collectParts(net.minecraft.util.RandomSource.create(0), parts);
        boolean mt = false; int quads = 0;
        for (var p : parts) { for (var d : net.minecraft.core.Direction.values()) for (var q : p.getQuads(d)) { quads++; if (q.materialInfo().sprite().contents().name().equals(ms.contents().name())) mt = true; } for (var q : p.getQuads(null)) { quads++; if (q.materialInfo().sprite().contents().name().equals(ms.contents().name())) mt = true; } }
        if (mt || quads == 0) { missTex++; if (missTex < 20) { String sn = ""; for (var p : parts) { for (var q : p.getQuads(null)) { sn += q.materialInfo().sprite().contents().name() + " "; break; } for (var d : net.minecraft.core.Direction.values()) for (var q : p.getQuads(d)) { sn += d + ":" + q.materialInfo().sprite().contents().name() + " "; break; } } System.out.println("NG " + (mt ? "黒紫" : "面 0") + " " + me.getKey() + " " + s + " parts " + parts.size() + " " + sn); } } else ok++;
      }
      System.out.println("割り当て " + (ok + bad + missTex) + ": 正常 " + ok + "・missing モデル " + bad + "・黒紫/面0 " + missTex);
      // item model（独自アイテム・ブロックのアイテム・フォームの絵）: 本物の ItemModel が作れたか（missing でないか）・使う絵が missingno でないか
      var ims = res.itemStackModels();
      Set<String> want = new TreeSet<>();
      for (var e : map.getAsJsonObject("items").entrySet()) { var m = e.getValue().getAsJsonObject().get("model"); if (m != null && !m.isJsonNull()) want.add(m.getAsString()); else want.add("(なし) " + e.getKey()); }
      for (String k : new String[]{"images", "icon_paths", "icon_ids"}) if (map.has(k)) for (var e : map.getAsJsonObject(k).entrySet()) want.add(e.getValue().getAsString());
      int iok = 0, ibad = 0, special = 0;
      for (String w : want) {
        Object im = w.startsWith("(なし)") ? null : ims.get(Identifier.parse(w));
        boolean bad2 = im == null || im instanceof net.minecraft.client.renderer.item.MissingItemModel;
        if (bad2 && w.startsWith("minecraft:")) {
          // バニラの特別な描き方（チェスト・頭・旗・シュルカー…）はエンティティのモデルが要り、この道具では焼けない。本物のクライアントでは出る
          var rr = rm.getResource(Identifier.parse(w).withPath(p -> "items/" + p + ".json"));
          try { if (rr.isPresent() && new String(rr.get().open().readAllBytes()).contains("minecraft:special")) { special++; continue; } } catch (Exception e) {}
        }
        if (bad2) { ibad++; if (ibad < 25) System.out.println("NG item model " + w); } else iok++;
      }
      System.out.println("item model " + want.size() + ": 正常 " + iok + "・無い/missing " + ibad + "（バニラの特別な描き方で道具では焼けないもの " + special + " は除く）");
    }
    ex.shutdown();
    System.exit(0);
  }
}
