// karo-server が送った Java 版の clientbound のパケット（KARO_JAVA_DUMP）を、server.jar 26.3 の本物のデコーダで 1 つずつ読む。
// 読み残し・読み過ぎ・例外を出す。設定の段階で届いたレジストリとタグから、クライアントと同じ道（RegistryDataLoader）でレジストリを作り、
// プレイの段階はそれで読む。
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
        }
        for (var e : counts.entrySet()) System.out.printf("  %-45s OK %d・NG %d%n", e.getKey(), e.getValue()[0], e.getValue()[1]);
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
