// transferPlayer({ netherNetId }) が出すパケットと、startup の中の独自の次元を BDS と karo で比べる（12/8）。gt-join は Transfer(85) を書く
import { world, system } from "@minecraft/server";
import { transferPlayer } from "@minecraft/server-admin";
const log = (s) => console.warn("TP " + s);
const S = (v) => { try { return JSON.stringify(v); } catch (e) { return String(v); } };
const T = (name, f) => { try { log(`${name} -> ${S(f())}`); } catch (err) { log(`${name} -> ERR ${String(err?.name ?? "")}|${String(err).replace(/\n/g, " ").slice(0, 240)}`); } };
system.beforeEvents.startup.subscribe((ev) => {
    T("dim reg", () => ev.dimensionRegistry?.registerCustomDimension("ccp:dim"));
    T("dim get in startup", () => world.getDimension("ccp:dim").id);
});
world.afterEvents.worldLoad.subscribe(() => T("dim get after load", () => world.getDimension("ccp:dim").id));
world.afterEvents.playerSpawn.subscribe((e) => {
    if (!e.initialSpawn) return;
    const p = e.player;
    system.runTimeout(() => {
        T("tp bad", () => transferPlayer(p, {}));
        T("tp empty nnid", () => transferPlayer(p, { netherNetId: "" }));
        T("tp nnid", () => transferPlayer(p, { netherNetId: "1234567890123456789" }));
        log("DONE");
    }, 260);
});
