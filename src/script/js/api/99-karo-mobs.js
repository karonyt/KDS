// ScriptAPI の JS 側の一部（99-karo-mobs.js）。karo だけの API: モブの狙う相手を決める（karo.mobs）。99-karo-blocks.js の後ろ。
// Rust: src/script/host/entity.rs（N.mobtarget）。型は docs/karo-mobs.d.ts。
    {
        const mobs = Object.freeze({
            // setTarget(entity, player | undefined): 狙う人を決める・外す。できたら true
            setTarget(entity, player) {
                if (!(entity instanceof Entity)) throw new TypeError("karo.mobs.setTarget: entity は Entity");
                if (player !== undefined && player !== null && !(player instanceof Player)) throw new TypeError("karo.mobs.setTarget: player は Player か undefined");
                entity._need();
                player?._need();
                return N.mobtarget(entity._r(), player ? player._r() : -1) === true;
            },
        });
        g.karo = Object.freeze({ ...g.karo, mobs });
    }
