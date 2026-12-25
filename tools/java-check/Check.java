// karo-server が送った Java 版の clientbound のパケット（KARO_JAVA_DUMP）を、server.jar 26.3 の本物のデコーダで 1 つずつ読む。
// 読み残し・読み過ぎ・例外を出す。設定の段階で届いたレジストリとタグから、クライアントと同じ道（RegistryDataLoader）でレジストリを作り、
// プレイの段階はそれで読む。
// 読めても、クライアントが当てはめる所で切れる物（エンティティの値の番号・型、体力の無い物への属性、無いボスバーの更新）も調べる。
// 使い方: tools/java-check/check.sh <ダンプ>（README.md）
import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import java.io.DataInputStream;
import java.io.EOFException;
import java.io.FileInputStream;
import java.io.BufferedInputStream;
import java.util.*;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.SharedConstants;
import net.minecraft.core.Registry;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.ProtocolInfo;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.common.ClientboundUpdateTagsPacket;
import net.minecraft.network.protocol.configuration.ClientboundRegistryDataPacket;
import net.minecraft.network.protocol.configuration.ConfigurationProtocols;
import net.minecraft.network.protocol.game.GameProtocols;
import net.minecraft.network.protocol.login.LoginProtocols;
import net.minecraft.network.protocol.status.StatusProtocols;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.tags.TagNetworkSerialization;

public class Check {
    record Rec(int phase, byte[] data) {}

    static int ng = 0;
    static Map<String, int[]> counts = new TreeMap<>();

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        List<Rec> recs = new ArrayList<>();
        try (DataInputStream in = new DataInputStream(new BufferedInputStream(new FileInputStream(args[0])))) {
            while (true) {
                int ph;
                try { ph = in.readUnsignedByte(); } catch (EOFException e) { break; }
                int n = in.readInt();
                byte[] b = new byte[n];
                in.readFully(b);
                recs.add(new Rec(ph, b));
            }
        }
        int max = args.length > 1 ? Integer.parseInt(args[1]) : Integer.MAX_VALUE;
        Map<ResourceKey<? extends Registry<?>>, List<net.minecraft.core.RegistrySynchronization.PackedRegistryEntry>> regs = new LinkedHashMap<>();
        Map<ResourceKey<? extends Registry<?>>, TagNetworkSerialization.NetworkPayload> tags = new HashMap<>();
        ProtocolInfo<?> play = null;
        int i = 0;
        for (Rec r : recs) {
            if (i++ >= max) break;
            ProtocolInfo<?> info;
            switch (r.phase) {
                case 0 -> info = LoginProtocols.CLIENTBOUND;
                case 1 -> info = ConfigurationProtocols.CLIENTBOUND;
                case 3 -> info = StatusProtocols.CLIENTBOUND;
                default -> {
                    if (play == null) play = bindPlay(regs, tags);
                    info = play;
                }
            }
            Packet<?> p = decode(info, r, i);
            if (p instanceof ClientboundRegistryDataPacket rd) regs.put(rd.registry(), rd.entries());
            if (p instanceof ClientboundUpdateTagsPacket ut && r.phase == 1) tags.putAll(ut.tags());
            if (p instanceof net.minecraft.network.protocol.game.ClientboundCommandsPacket cp) commands(cp);
            if (p != null && r.phase == 2) apply(p, i);
        }
        for (var e : counts.entrySet()) System.out.printf("  %-45s OK %d・NG %d%n", e.getKey(), e.getValue()[0], e.getValue()[1]);
        System.out.println("  エンティティの値を調べた種類: " + seen);
        System.out.println(ng == 0 ? "確認OK 全部のパケットを本物のデコーダで読めた（" + Math.min(i, recs.size()) + " 個）" : "確認NG " + ng + " 個");
        System.exit(ng == 0 ? 0 : 1);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static Packet<?> decode(ProtocolInfo<?> info, Rec r, int i) {
        ByteBuf buf = Unpooled.wrappedBuffer(r.data);
        int id = new FriendlyByteBuf(Unpooled.wrappedBuffer(r.data)).readVarInt();
        String name = "phase" + r.phase + "#" + id;
        try {
            Packet<?> p = (Packet<?>) ((net.minecraft.network.codec.StreamCodec) info.codec()).decode(buf);
            name = p.type().toString();
            if (buf.readableBytes() != 0) {
                ng++;
                System.out.printf("確認NG #%d %s: 読み残し %d バイト（全 %d）%n", i, name, buf.readableBytes(), r.data.length);
                counts.computeIfAbsent(name, k -> new int[2])[1]++;
            } else {
                counts.computeIfAbsent(name, k -> new int[2])[0]++;
            }
            return p;
        } catch (Throwable t) {
            ng++;
            counts.computeIfAbsent(name, k -> new int[2])[1]++;
            Throwable c = t;
            StringBuilder sb = new StringBuilder();
            while (c != null) { sb.append(" ← ").append(c.getClass().getSimpleName()).append(": ").append(c.getMessage()); c = c.getCause(); }
            System.out.printf("確認NG #%d %s（%d バイト・読んだ所 %d）%s%n", i, name, r.data.length, buf.readerIndex(), sb);
            return null;
        }
    }

    // ---- クライアントの世界に当てはめる所（読めるのに切れる物）----
    // 12/24: アドオンの粒（item_display）の明るさを 4 バイトで書いていて、読み終えることはできるのに次の番号が 240 になり、
    // クライアントが「Index 240 out of bounds for length 25」で切れた（SynchedEntityData.assignValues）。
    // 番号と型を、種類ごとの表（クラスの static な EntityDataAccessor。親まで）と見比べる
    static Map<Integer, net.minecraft.world.entity.EntityType<?>> world = new HashMap<>();
    static Map<net.minecraft.world.entity.EntityType<?>, Class<?>> classes;
    static Map<Class<?>, Map<Integer, net.minecraft.network.syncher.EntityDataAccessor<?>>> tables = new HashMap<>();
    static Map<String, Integer> seen = new TreeMap<>();
    static Set<UUID> bars = new HashSet<>();
    static int me = -1;

    static Class<?> raw(java.lang.reflect.Type t) {
        if (t instanceof Class<?> c) return c;
        if (t instanceof java.lang.reflect.ParameterizedType p) return raw(p.getRawType());
        if (t instanceof java.lang.reflect.WildcardType w) return raw(w.getUpperBounds()[0]);
        return null;
    }

    // EntityType<X> の X（static な項目の型から）
    static Class<?> classOf(net.minecraft.world.entity.EntityType<?> t) {
        if (classes == null) {
            classes = new HashMap<>();
            for (String n : new String[] {"net.minecraft.world.entity.EntityType", "net.minecraft.world.entity.EntityTypes"}) {
                Class<?> k;
                try { k = Class.forName(n); } catch (ClassNotFoundException e) { continue; }
                for (var f : k.getDeclaredFields()) {
                    if (!java.lang.reflect.Modifier.isStatic(f.getModifiers()) || !net.minecraft.world.entity.EntityType.class.isAssignableFrom(f.getType())) continue;
                    f.setAccessible(true);
                    try {
                        if (f.getGenericType() instanceof java.lang.reflect.ParameterizedType p) classes.put((net.minecraft.world.entity.EntityType<?>) f.get(null), raw(p.getActualTypeArguments()[0]));
                    } catch (IllegalAccessException e) { throw new RuntimeException(e); }
                }
            }
        }
        return classes.get(t);
    }

    static Map<Integer, net.minecraft.network.syncher.EntityDataAccessor<?>> table(Class<?> c) {
        return tables.computeIfAbsent(c, x -> {
            Map<Integer, net.minecraft.network.syncher.EntityDataAccessor<?>> m = new HashMap<>();
            for (Class<?> k = c; k != null && k != Object.class; k = k.getSuperclass())
                for (var f : k.getDeclaredFields())
                    if (java.lang.reflect.Modifier.isStatic(f.getModifiers()) && f.getType() == net.minecraft.network.syncher.EntityDataAccessor.class) {
                        f.setAccessible(true);
                        try { var a = (net.minecraft.network.syncher.EntityDataAccessor<?>) f.get(null); m.put(a.id(), a); } catch (IllegalAccessException e) { throw new RuntimeException(e); }
                    }
            return m;
        });
    }

    static void apply(Packet<?> p, int i) {
        var player = net.minecraft.world.entity.EntityTypes.PLAYER;
        if (p instanceof net.minecraft.network.protocol.game.ClientboundLoginPacket l) { world.clear(); me = l.playerId(); world.put(me, player); }
        if (p instanceof net.minecraft.network.protocol.game.ClientboundRespawnPacket) { world.clear(); world.put(me, player); }
        if (p instanceof net.minecraft.network.protocol.game.ClientboundAddEntityPacket a) world.put(a.getId(), a.getType());
        if (p instanceof net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket r) r.entityIds().forEach((int id) -> world.remove(id));
        if (p instanceof net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket d) {
            var t = world.get(d.id());
            if (t == null) return; // クライアントは黙って捨てる
            String name = BuiltInRegistries.ENTITY_TYPE.getKey(t).getPath();
            seen.merge(name, 1, Integer::sum);
            Class<?> c = classOf(t);
            if (c == null) { ng++; System.out.println("確認NG #" + i + " " + name + " のクラスが分からない"); return; }
            var m = table(c);
            for (var v : d.packedItems()) {
                var a = m.get(v.id());
                if (a == null) { ng++; System.out.printf("確認NG #%d %s: 値の番号 %d は無い（0〜%d）。クライアントは切れる%n", i, name, v.id(), m.size() - 1); }
                else if (a.serializer() != v.serializer()) { ng++; System.out.printf("確認NG #%d %s: 値の番号 %d の型が違う（%d ではなく %d）。クライアントは切れる%n", i, name, v.id(), net.minecraft.network.syncher.EntityDataSerializers.getSerializedId(v.serializer()), net.minecraft.network.syncher.EntityDataSerializers.getSerializedId(a.serializer())); }
            }
        }
        if (p instanceof net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket u) {
            var t = world.get(u.getEntityId());
            Class<?> c = t == null ? null : classOf(t);
            if (c != null && !net.minecraft.world.entity.LivingEntity.class.isAssignableFrom(c)) { ng++; System.out.printf("確認NG #%d %s: 体力の無い物に属性を送った。クライアントは切れる%n", i, BuiltInRegistries.ENTITY_TYPE.getKey(t).getPath()); }
        }
        if (p instanceof net.minecraft.network.protocol.game.ClientboundBossEventPacket b) {
            b.dispatch(new net.minecraft.network.protocol.game.ClientboundBossEventPacket.Handler() {
                void need(UUID id, String what) { if (!bars.contains(id)) { ng++; System.out.printf("確認NG #%d 無いボスバーの%sを変えた。クライアントは切れる%n", i, what); } }
                public void add(UUID id, net.minecraft.network.chat.Component name, float progress, net.minecraft.world.BossEvent.BossBarColor color, net.minecraft.world.BossEvent.BossBarOverlay overlay, boolean darken, boolean music, boolean fog) { bars.add(id); }
                public void remove(UUID id) { bars.remove(id); }
                public void updateProgress(UUID id, float progress) { need(id, "割合"); }
                public void updateName(UUID id, net.minecraft.network.chat.Component name) { need(id, "名前"); }
                public void updateStyle(UUID id, net.minecraft.world.BossEvent.BossBarColor color, net.minecraft.world.BossEvent.BossBarOverlay overlay) { need(id, "色"); }
                public void updateProperties(UUID id, boolean darken, boolean music, boolean fog) { need(id, "性質"); }
            });
        }
    }

    static RegistryAccess playAccess;

    // コマンドの木（COMMANDS）をクライアントと同じく組み、KARO_CMD_SAMPLES（| 区切り）の文を本物の brigadier で読む。
    // クライアントは読めない文（引数の区切りがない・型に合わない）を送らないので、ここで読めなければ打てない。
    @SuppressWarnings({"unchecked", "rawtypes"})
    static void commands(net.minecraft.network.protocol.game.ClientboundCommandsPacket cp) {
        String samples = System.getenv("KARO_CMD_SAMPLES");
        if (samples == null || samples.isEmpty() || playAccess == null) return;
        var ctx = net.minecraft.commands.CommandBuildContext.simple(playAccess, net.minecraft.world.flag.FeatureFlags.REGISTRY.allFlags());
        var root = cp.getRoot(ctx, new net.minecraft.network.protocol.game.ClientboundCommandsPacket.NodeBuilder<Object>() {
            public com.mojang.brigadier.builder.ArgumentBuilder<Object, ?> createLiteral(String n) { return com.mojang.brigadier.builder.LiteralArgumentBuilder.literal(n); }
            public com.mojang.brigadier.builder.ArgumentBuilder<Object, ?> createArgument(String n, com.mojang.brigadier.arguments.ArgumentType<?> t, net.minecraft.resources.Identifier s) { return com.mojang.brigadier.builder.RequiredArgumentBuilder.argument(n, (com.mojang.brigadier.arguments.ArgumentType) t); }
            public com.mojang.brigadier.builder.ArgumentBuilder<Object, ?> configure(com.mojang.brigadier.builder.ArgumentBuilder<Object, ?> b, boolean exec, boolean restricted) { if (exec) b.executes(c -> 1); return b; }
        });
        var d = new com.mojang.brigadier.CommandDispatcher<Object>((com.mojang.brigadier.tree.RootCommandNode<Object>) root);
        for (String line : samples.split("\\|")) {
            String name = line.split(" ")[0];
            if (root.getChild(name) == null) { System.out.println("  コマンド " + name + " は木に無い（権限）: " + line); continue; }
            var pr = d.parse(line, new Object());
            String why = null;
            if (pr.getReader().canRead()) why = pr.getExceptions().isEmpty() ? "読み残し「" + pr.getReader().getRemaining() + "」" : pr.getExceptions().values().iterator().next().getMessage();
            else if (pr.getContext().getCommand() == null) why = "実行できる所で終わらない";
            if (why == null) System.out.println("確認OK コマンドを本物の brigadier で読めた: /" + line);
            else { ng++; System.out.println("確認NG コマンド /" + line + " を読めない: " + why); }
        }
    }

    static <T> HolderLookup.RegistryLookup<T> pendingLookup(Registry<T> reg, TagNetworkSerialization.NetworkPayload pl) {
        return reg.prepareTagReload(pl.resolve(reg)).lookup();
    }

    static ProtocolInfo<?> bindPlay(Map<ResourceKey<? extends Registry<?>>, List<net.minecraft.core.RegistrySynchronization.PackedRegistryEntry>> regs,
                                    Map<ResourceKey<? extends Registry<?>>, TagNetworkSerialization.NetworkPayload> tags) {
        RegistryAccess.Frozen stat = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
        RegistryAccess access = stat;
        try {
            Map<ResourceKey<? extends Registry<?>>, RegistryDataLoader.NetworkedRegistryData> net = new HashMap<>();
            for (var e : regs.entrySet()) net.put(e.getKey(), new RegistryDataLoader.NetworkedRegistryData(e.getValue(), tags.getOrDefault(e.getKey(), TagNetworkSerialization.NetworkPayload.EMPTY)));
            var rm = new MultiPackResourceManager(PackType.SERVER_DATA, List.of(ServerPacksSource.createVanillaPackSource().fullResources()));
            List<HolderLookup.RegistryLookup<?>> ctx = new ArrayList<>();
            // 固定のレジストリ（block・item など）のタグは、クライアントと同じく届いたものを prepareTagReload で付けて引けるようにする
            stat.registries().forEach(re -> {
                var pl = tags.get(re.key());
                if (pl != null && !regs.containsKey(re.key())) ctx.add(pendingLookup(re.value(), pl));
                else ctx.add(re.value());
            });
            RegistryAccess.Frozen dyn = RegistryDataLoader.load(net, rm, ctx, RegistryDataLoader.SYNCHRONIZED_REGISTRIES, Runnable::run).join();
            List<Registry<?>> all = new ArrayList<>();
            stat.registries().forEach(re -> all.add(re.value()));
            dyn.registries().forEach(re -> all.add(re.value()));
            access = new RegistryAccess.ImmutableRegistryAccess(all).freeze();
            // 物の部品（DataComponents）をクライアントと同じく、作ったレジストリで組んで付ける（付けないと物の入ったパケットが読めない）
            BuiltInRegistries.DATA_COMPONENT_INITIALIZERS.build(access).forEach(pc -> pc.apply());
            System.out.println("  レジストリ: 届いた " + regs.size() + " 個からクライアントと同じ道で作れた");
        } catch (Throwable t) {
            ng++;
            System.out.println("確認NG 届いたレジストリ・タグからレジストリを作れない（本物のクライアントも同じ所で止まる）: " + t);
            Throwable c = t.getCause();
            while (c != null) { System.out.println("   ← " + c); c = c.getCause(); }
        }
        playAccess = access;
        return GameProtocols.CLIENTBOUND_TEMPLATE.bind(RegistryFriendlyByteBuf.decorator(access));
    }
}
