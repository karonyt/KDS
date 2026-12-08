// ScriptAPI の JS 側の一部（99-clock-tick.js）。64-clock.js の時計を毎 tick 進める（99-hooks.js が __karo_tick を作った後に包む）
    {
        const tick0 = g.__karo_tick;
        g.__karo_tick = function (tick, budget) {
            const r = tick0(tick, budget);
            clockTick();
            return r;
        };
    }
