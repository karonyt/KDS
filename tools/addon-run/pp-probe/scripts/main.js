// Earth の player.json（client_sync の 3 つ）で setProperty したときのパケットを gt-join propcap で見る。出力は "PP "（チャットと警告）。
import { world, system } from "@minecraft/server";
const say = (m) => { const s = `PP t=${system.currentTick} ${m}`; console.warn(s); world.sendMessage(s); };
const g = (p) => ["karoearth:sl_bow_has_ammo", "mc:katana_drawn", "mc:katana_stance"].map((k) => p.getProperty(k));
let A, B;
world.afterEvents.playerSpawn.subscribe(({ player: p, initialSpawn }) => {
    if (!initialSpawn) return;
    if (!A) {
        A = p;
        system.runTimeout(() => {
            say(`A set drawn=true (get before ${JSON.stringify(g(A))})`);
            A.setProperty("mc:katana_drawn", true);
            say(`A same tick get ${JSON.stringify(g(A))}`);
            system.runTimeout(() => {
                say("A set drawn=true again (no change)");
                A.setProperty("mc:katana_drawn", true);
                say("A set stance=1 and stance=2 in one tick");
                A.setProperty("mc:katana_stance", 1);
                A.setProperty("mc:katana_stance", 2);
            }, 10);
        }, 40);
    } else if (!B) {
        B = p;
        system.runTimeout(() => {
            say(`B joined; A ${JSON.stringify(g(A))} B ${JSON.stringify(g(B))}`);
            say("A set stance=0; B set bow=true");
            A.setProperty("mc:katana_stance", 0);
            B.setProperty("karoearth:sl_bow_has_ammo", true);
            system.runTimeout(() => {
                say("A reset drawn");
                A.resetProperty("mc:katana_drawn");
                system.runTimeout(() => { say("A set float? none; DONE"); }, 10);
            }, 20);
        }, 40);
    }
});
