#!/usr/bin/env python3
"""BDS の behavior_packs（data/vanilla/<版>/bp）から、モブの表 mobs.json を作る。
使い方: python3 -I tools/mobs-from-bp.py data/vanilla/1.26.66

- entities/*.json: components に、湧いたとき（minecraft:entity_spawned）に足される component_groups を重ねる。
  randomize は重みのいちばん大きいもの、first_valid は条件の無いもの、sequence は条件の無いもの＋難しさ normal で通るものを選ぶ
  （大人・ふつうの変種になる）。
- loot_tables: モブが使う表（ドロップ・装備・毛刈り）を、中の loot_table の参照ごと入れる。
- spawn_rules/*.json: 湧く条件（地上/地下・明るさ・難しさ・重み・群れ・足元のブロック・バイオームのタグ・密度の上限）。
サーバーは起動時にこれだけを読む（生の JSON は持ち続けない）。
"""
import json, os, re, sys

d = sys.argv[1]
bp = os.path.join(d, "bp")

# BDS の古いアイテム名 → 今の名前（foods-from-bp.py と同じ）
RENAME = {
    "minecraft:muttonRaw": "minecraft:mutton",
    "minecraft:muttonCooked": "minecraft:cooked_mutton",
    "minecraft:fish": "minecraft:cod",
    "minecraft:cooked_fish": "minecraft:cooked_cod",
    "minecraft:clownfish": "minecraft:tropical_fish",
    "minecraft:carrotOnAStick": "minecraft:carrot_on_a_stick",
    "minecraft:appleEnchanted": "minecraft:enchanted_golden_apple",
    "minecraft:melon_block": "minecraft:melon_block",
    "minecraft:speckled_melon": "minecraft:glistering_melon_slice",
    "minecraft:turtle_shell_piece": "minecraft:turtle_scute",
    "minecraft:horsearmorleather": "minecraft:leather_horse_armor",
    "minecraft:horsearmoriron": "minecraft:iron_horse_armor",
    "minecraft:horsearmorgold": "minecraft:golden_horse_armor",
    "minecraft:horsearmordiamond": "minecraft:diamond_horse_armor",
    "minecraft:totem": "minecraft:totem_of_undying",
    "minecraft:fireball": "minecraft:fire_charge",
    "minecraft:netherStar": "minecraft:nether_star",
}


def common_families(groups):
    fams = [g["minecraft:type_family"].get("family", []) for g in groups.values() if "minecraft:type_family" in g]
    if not fams:
        return []
    return [f for f in fams[0] if all(f in x for x in fams[1:])]


def load(p):
    # BDS の一部（取引の表など）は BOM つきや UTF-16
    for enc in ("utf-8", "utf-8-sig", "utf-16"):
        try:
            return json.load(open(p, encoding=enc))
        except FileNotFoundError:
            return None
        except (UnicodeError, ValueError):
            continue
    return None


def difficulty_ok(f):
    """filters のうち is_difficulty だけを normal として評価する。ほかの条件は分からない（None）。"""
    if not f:
        return True
    if isinstance(f, list):
        f = {"all_of": f}
    if "all_of" in f or "AND" in f:
        r = [difficulty_ok(x) for x in f.get("all_of", f.get("AND", []))]
        return None if None in r else all(r)
    if "any_of" in f:
        r = [difficulty_ok(x) for x in f["any_of"]]
        return True if True in r else (None if None in r else False)
    if f.get("test") == "is_difficulty":
        eq = f.get("value") == "normal"
        return eq if f.get("operator", "==") in ("==", "equals") else not eq
    return None


def resolve(ev_name, events, groups, depth=0):
    """出来事から足される component_groups を集める。"""
    if depth > 8 or ev_name not in events:
        return []
    return walk(events[ev_name], events, groups, depth)


def walk(e, events, groups, depth):
    out = []
    if not isinstance(e, dict):
        return out
    if "filters" in e and difficulty_ok(e["filters"]) is not True:
        return out
    out += e.get("add", {}).get("component_groups", [])
    if "trigger" in e:
        t = e["trigger"]
        out += resolve(t if isinstance(t, str) else t.get("event"), events, groups, depth + 1)
    if "sequence" in e:
        for s in e["sequence"]:
            out += walk(s, events, groups, depth + 1)
    if "randomize" in e:
        best = max(e["randomize"], key=lambda x: x.get("weight", 1))
        out += walk(best, events, groups, depth + 1)
    if "first_valid" in e:
        for s in e["first_valid"]:
            if difficulty_ok(s.get("filters")) is True:
                out += walk(s, events, groups, depth + 1)
                break
    return out


LOOK = (("minecraft:variant", "variant"), ("minecraft:mark_variant", "mark_variant"), ("minecraft:color", "color"), ("minecraft:color2", "color2"))


def look_of(names, groups):
    out = {}
    for g in names:
        for k, name in LOOK:
            v = (groups.get(g) or {}).get(k)
            if isinstance(v, dict) and isinstance(v.get("value"), int):
                out[name] = v["value"]
    return out


def look_fixed(e, events, groups, depth=0):
    """湧いたときに必ず足される成分の見た目の値（シュルカーの色 16 など。乱数の分岐の中は look_sets）。"""
    out = {}
    if not isinstance(e, dict) or depth > 8:
        return out
    if "filters" in e and difficulty_ok(e["filters"]) is not True:
        return out
    out.update(look_of(e.get("add", {}).get("component_groups", []), groups))
    if "trigger" in e:
        t = e["trigger"]
        out.update(look_fixed(events.get(t if isinstance(t, str) else t.get("event")), events, groups, depth + 1))
    for x in e.get("sequence", []):
        out.update(look_fixed(x, events, groups, depth + 1))
    return out


def baby_chance(e, depth=0):
    """湧いたときに子供になる確率（entity_spawned の randomize で、名前に baby の付く成分・出来事を選ぶ重みの割合）。"""
    if not isinstance(e, dict) or depth > 8:
        return 0
    for x in e.get("sequence", []):
        r = baby_chance(x, depth + 1)
        if r:
            return r
    if "randomize" in e:
        total = sum(o.get("weight", 1) for o in e["randomize"])
        baby = sum(o.get("weight", 1) for o in e["randomize"] if any("baby" in g for g in o.get("add", {}).get("component_groups", [])) or "baby" in str(o.get("trigger", "")))
        if baby and total:
            return round(baby / total, 4)
    return 0


def look_sets(e, events, groups, depth=0):
    """湧いたときの randomize のうち、見た目の値を選ぶもの。[[{w, variant?, mark_variant?, color?, color2?}, …], …]（組ごとに 1 つ選ぶ）。"""
    out = []
    if not isinstance(e, dict) or depth > 8:
        return out
    if "trigger" in e:
        t = e["trigger"]
        out += look_sets(events.get(t if isinstance(t, str) else t.get("event")), events, groups, depth + 1)
    for x in e.get("sequence", []):
        out += look_sets(x, events, groups, depth + 1)
    if "randomize" in e:
        one = []
        for x in e["randomize"]:
            one.append({"w": x.get("weight", 1), **look_of(x.get("add", {}).get("component_groups", []), groups)})
            # 分岐の先の randomize（ラマは大人・子供の先で色を選ぶ）。同じ組は 1 回だけ
            for s in look_sets({k: v for k, v in x.items() if k in ("trigger", "sequence")}, events, groups, depth + 1):
                if s not in out:
                    out.append(s)
        looks = [{k: v for k, v in o.items() if k != "w"} for o in one]
        if any(looks) and any(l != looks[0] for l in looks):
            out.append(one)
    return out


# BDS 1.26.70.3 が送る種類（定義に書かれていない。tools/use-cmp/mobmeta.py で測った）
FIXED_VARIANT = {"minecraft:stray": 2, "minecraft:bogged": 3, "minecraft:parched": 4, "minecraft:wither_skeleton": 1}
# 種類をコードで決めているモブ（職業・大きさ・バイオーム・武器）
LOOK_IN_CODE = {"minecraft:villager", "minecraft:villager_v2", "minecraft:zombie_villager", "minecraft:zombie_villager_v2", "minecraft:slime", "minecraft:magma_cube",
                "minecraft:sulfur_cube", "minecraft:piglin", "minecraft:rabbit", "minecraft:cat", "minecraft:parrot"}


def xp_of(expr):
    """on_death の式 → [最小, 最大]（プレイヤーが倒したとき・大人）。"""
    if not isinstance(expr, str):
        return [int(expr), int(expr)] if isinstance(expr, (int, float)) else [0, 0]
    # 条件: last_hit_by_player（と「子供でない」。イカ・オウムガイ）
    m = re.match(r"\s*(?:!query\.is_baby\s*&&\s*)?query\.last_hit_by_player(?:\s*&&\s*!query\.is_baby)?\s*\?\s*(.*?)\s*:\s*0\s*$", expr)
    body = m.group(1) if m else expr
    # (query.is_baby ? 12 : 5) + … → 大人の値（略奪者・ヴィンディケーター・ウィッチ）
    body = re.sub(r"\(\s*query\.is_baby\s*\?\s*\d+\s*:\s*(\d+)\s*\)", r"\1", body)
    r = re.fullmatch(r"\(?\s*Math\.[Rr]andom(?:_integer)?\(\s*(\d+)\s*,\s*(\d+)\s*\)\s*\)?", body)
    if r:
        return [int(r.group(1)), int(r.group(2))]
    n = re.match(r"\s*(\d+)", body)
    if n:
        v = int(n.group(1))
        return [v, v]
    return [0, 0]


def xp_equip_of(expr):
    """装備 1 つごとに足す経験値の範囲（5 + equipment_count * Math.Random(1,3)・Math.die_roll(equipment_count,1,3)）。無ければ None。"""
    if not isinstance(expr, str) or "equipment_count" not in expr:
        return None
    r = re.search(r"equipment_count\s*\*\s*Math\.[Rr]andom\(\s*(\d+)\s*,\s*(\d+)\s*\)", expr) or re.search(r"die_roll\(\s*query\.equipment_count\s*,\s*(\d+)\s*,\s*(\d+)\s*\)", expr)
    return [int(r.group(1)), int(r.group(2))] if r else None


def xp_expr(c, groups):
    """経験値の式: 湧いたときの成分に無ければ、大人の成分（名前に baby の無い物）から（ストライダー・ゾンビ村人）。"""
    e = comp(c, "minecraft:experience_reward").get("on_death")
    if e is None:
        for g, gc in groups.items():
            if "baby" not in g and isinstance(gc.get("minecraft:experience_reward"), dict) and "on_death" in gc["minecraft:experience_reward"]:
                return gc["minecraft:experience_reward"]["on_death"]
    return 0 if e is None else e


def comp(c, k):
    """component を dict で（数だけの書き方 "minecraft:follow_range": 16 は {"value": 16}）。"""
    v = c.get(k, {})
    return v if isinstance(v, dict) else {"value": v}


def targets_player(c):
    t = c.get("minecraft:behavior.nearest_attackable_target")
    return bool(t) and '"player"' in json.dumps(t.get("entity_types", []))


def mob(path):
    j = load(path)
    if not j or "minecraft:entity" not in j:
        return None
    e = j["minecraft:entity"]
    desc = e.get("description", {})
    groups = e.get("component_groups") or {}
    events = e.get("events") or {}
    c = dict(e.get("components") or {})
    added = resolve("minecraft:entity_spawned", events, groups)
    for g in added:
        c.update(groups.get(g, {}))
    if "minecraft:health" not in c:
        return None
    ident = desc["identifier"]
    name = ident.split(":")[1]
    m = {
        "id": ident,
        "category": desc.get("spawn_category", ""),
        "summonable": bool(desc.get("is_summonable", False)),
        "spawnable": bool(desc.get("is_spawnable", False)),
        # 出たときのかたまりで決まらない（職業を選ぶゾンビ村人など）ときは、家族を書いたかたまりすべてに共通の家族
        "families": comp(c, "minecraft:type_family").get("family", []) or common_families(groups),
        "health": c["minecraft:health"].get("max", c["minecraft:health"].get("value", 10)),
        "speed": comp(c, "minecraft:movement").get("value", 0.25),
        "width": comp(c, "minecraft:collision_box").get("width", 0.6),
        "height": comp(c, "minecraft:collision_box").get("height", 1.8),
        "attack": comp(c, "minecraft:attack").get("damage", 0),
        "xp": xp_of(xp_expr(c, groups)),
        "burns": "minecraft:burns_in_daylight" in c,
        "fire_immune": "minecraft:fire_immune" in c,
        "kb_resist": comp(c, "minecraft:knockback_resistance").get("value", 0),
        "follow": comp(c, "minecraft:follow_range").get("value", 16),
        "stroll": comp(c, "minecraft:behavior.random_stroll").get("speed_multiplier", 0) if "minecraft:behavior.random_stroll" in c else 0,
        "panic": comp(c, "minecraft:behavior.panic").get("speed_multiplier", 1.25) if "minecraft:behavior.panic" in c else 0,
        "hostile": targets_player(c),
        "breathes_water": comp(c, "minecraft:breathable").get("breathes_water", False),
        "avoid_water": comp(c, "minecraft:navigation.walk").get("avoid_water", False),
    }
    if m["attack"] and isinstance(m["attack"], dict):
        m["attack"] = (m["attack"].get("range_min", 0) + m["attack"].get("range_max", 0)) / 2
    t = comp(c, "minecraft:behavior.nearest_attackable_target")
    if t.get("within_radius"):
        m["follow"] = min(m["follow"], t["within_radius"]) if "minecraft:follow_range" in c else t["within_radius"]
    for k in ("minecraft:behavior.melee_box_attack", "minecraft:behavior.melee_attack"):
        if k in c:
            m["melee"] = c[k].get("speed_multiplier", 1)
    if "minecraft:shooter" in c and "minecraft:behavior.ranged_attack" in c:
        r = c["minecraft:behavior.ranged_attack"]
        iv = r.get("attack_interval", {})
        if isinstance(iv, dict):
            iv = [iv.get("min", 1), iv.get("max", 1)]
        elif not isinstance(iv, list):
            iv = [r.get("attack_interval_min", iv), r.get("attack_interval_max", iv)]
        rng = r.get("attack_range", 15)
        if isinstance(rng, dict):
            rng = rng.get("max", 15)
        m["ranged"] = {"projectile": c["minecraft:shooter"].get("def", ""), "interval": iv, "range": rng, "speed": r.get("speed_multiplier", 1)}
    loot = comp(c, "minecraft:loot").get("table")
    if not loot:
        # 湧いたときの出来事からたどれないモブ（ストライダーは大人の成分にだけドロップ表がある）: 大人の成分の表を使う
        for g, gc in groups.items():
            if g.endswith("_adult") and isinstance(gc.get("minecraft:loot"), dict) and gc["minecraft:loot"].get("table"):
                loot = gc["minecraft:loot"]["table"]
                break
    if loot:
        m["loot"] = loot
    if xp_equip_of(xp_expr(c, groups)):
        m["xp_equip"] = xp_equip_of(xp_expr(c, groups))
    # 見た目: 決まった値（大人の大きさ・種類・模様）と、湧いたときに乱数で決まる値（馬の色と模様・熱帯魚・ラマ・ウーパールーパー）
    look_base = e.get("components") or {}
    look_sc = comp(look_base, "minecraft:scale").get("value")
    if look_sc is None:
        # 大人の成分の大きさ（ネコ 0.8・ウサギ 0.6）
        for look_g, look_gc in groups.items():
            if look_g.endswith("adult") and isinstance(look_gc.get("minecraft:scale"), dict):
                look_sc = look_gc["minecraft:scale"].get("value")
    if isinstance(look_sc, (int, float)) and look_sc != 1:
        m["scale"] = look_sc
    for look_k, look_name in (("minecraft:variant", "variant"), ("minecraft:mark_variant", "mark_variant")):
        look_v = comp(look_base, look_k).get("value")
        if isinstance(look_v, int) and look_v != 0:
            m[look_name] = look_v
    for look_name, look_v in look_fixed(events.get("minecraft:entity_spawned"), events, groups).items():
        if look_v != 0 and look_name not in m:
            m[look_name] = look_v
    if ident in FIXED_VARIANT:
        m["variant"] = FIXED_VARIANT[ident]
    look_b = baby_chance(events.get("minecraft:entity_spawned"))
    if look_b:
        m["baby_spawn"] = look_b
    if ident not in LOOK_IN_CODE:
        look_s = look_sets(events.get("minecraft:entity_spawned"), events, groups)
        if look_s:
            m["spawn_random"] = look_s
    eq = comp(c, "minecraft:equipment").get("table")
    if eq:
        m["equipment"] = eq
    # 死んだときに落とす確率（場所ごと。書いていない場所は 0.085）
    sd = {x.get("slot"): x.get("drop_chance", 0.085) for x in comp(c, "minecraft:equipment").get("slot_drop_chance", []) if isinstance(x, dict)}
    if sd:
        m["slot_drop"] = sd
    # 落ちている物を拾って装備する（behavior.pickup_items と shareables の priority。手・防具に持つものだけ）
    pk = comp(c, "minecraft:behavior.pickup_items")
    if pk and pk.get("can_pickup_to_hand_or_equipment", True) and not pk.get("pickup_same_items_as_in_hand"):
        sh = comp(c, "minecraft:shareables")
        ex = []
        for x in pk.get("excluded_items", []):
            if isinstance(x, str):
                ex.append(norm_item(x))
            elif isinstance(x, dict) and "name" in x:
                ex.append(norm_item(x["name"]))
            elif isinstance(x, dict) and "is_spear" in str(x.get("tags", "")):
                ex.append("tag:is_spear")
        m["pickup"] = {
            "any": pk.get("can_pickup_any_item", False),
            "chance": pk.get("pickup_based_on_chance", False),
            "excluded": ex,
            "items": [[norm_item(x["item"]), x.get("priority", 0)] for x in sh.get("items", []) if not x.get("stored_in_inventory") and ":" in x.get("item", "")],
        }
    # 湧いたときに無くても、出来事で付く群（クリーパーの爆発・怒ったエンダーマン・毛を刈った後）
    for _, g in sorted(groups.items(), key=lambda kv: ("charged" in kv[0], "forced" in kv[0])):  # ふつうの爆発を先に（帯電は後）
        if "minecraft:explode" in g and "explode" not in m:
            x = g["minecraft:explode"]
            m["explode"] = {"power": x.get("power", 3), "fuse": x.get("fuse_length", 1.5) if not isinstance(x.get("fuse_length"), dict) else x["fuse_length"].get("max", 1.5), "griefing": x.get("destroy_affected_by_griefing", False), "fire": x.get("causes_fire", False)}
    if "minecraft:behavior.swell" in c:
        s = c["minecraft:behavior.swell"]
        m["swell"] = [s.get("start_distance", 2.5), s.get("stop_distance", 6)]
    if "minecraft:teleport" in c:
        m["teleport"] = True
    if name == "enderman":
        ang = groups.get("minecraft:enderman_angry", {})
        m["angry_speed"] = ang.get("minecraft:movement", {}).get("value", m["speed"])
        m["melee"] = 1
    if name == "spider":
        ang = groups.get("minecraft:spider_angry", {})
        if "minecraft:behavior.melee_box_attack" in ang:
            m["melee"] = ang["minecraft:behavior.melee_box_attack"].get("speed_multiplier", 1)
        m["hostile"] = True
    if "minecraft:on_sheared" in events:
        st = f"loot_tables/entities/{name}_shear.json"
        if os.path.exists(os.path.join(bp, st)):
            m["shear"] = st
        for g in events["minecraft:on_sheared"].get("add", {}).get("component_groups", []):
            lt = groups.get(g, {}).get("minecraft:loot", {}).get("table")
            if lt:
                m["sheared_loot"] = lt
    se = comp(c, "minecraft:spawn_entity").get("entities")
    if isinstance(se, dict):
        se = [se]
    if se:
        x = se[0]
        if x.get("spawn_item"):
            m["lays"] = {"item": "minecraft:" + x["spawn_item"], "min": x.get("min_wait_time", 300), "max": x.get("max_wait_time", 600)}
    col = comp(c, "minecraft:color").get("value")
    if col is not None:
        m["color"] = col
    life(m, c, groups)
    return m


def items_of(v):
    """"wheat" / ["wheat"] / [{"item": "wheat", ...}] → 名前の並び。"""
    if isinstance(v, (str, dict)):
        v = [v]
    out = []
    for x in v or []:
        n = x.get("item", "") if isinstance(x, dict) else x
        n = n.split(":")[0] if n.count(":") == 0 else (":".join(n.split(":")[:2]) if not n.split(":")[-1].isdigit() else ":".join(n.split(":")[:-1]))
        if n:
            out.append(norm_item(n))
    return out


def life(m, c, groups):
    """繁殖・子供・誘う食べ物・乗る（どの群に入っていても拾う。大人・飼い慣らし後の群にあるため）。"""
    allg = [c] + list(groups.values())
    for g in allg:
        b = g.get("minecraft:breedable")
        if b and "breed" not in m:
            bw = b.get("breeds_with", {})
            mates = list(bw.keys()) if isinstance(bw, dict) else [x.get("mate_type") for x in (bw if isinstance(bw, list) else [bw]) if isinstance(x, dict)]
            m["breed"] = {"items": items_of(b.get("breed_items")), "with": [x for x in mates if x], "tame": bool(b.get("require_tame", False))}
        if "minecraft:is_baby" in g and "baby" not in m:
            a = g.get("minecraft:ageable", {})
            feed = []
            fi = a.get("feed_items")
            for x in ([fi] if isinstance(fi, (str, dict)) else (fi or [])):
                n = items_of([x])
                if n:
                    feed.append([n[0], x.get("growth", 0.1) if isinstance(x, dict) else 0.1])
            m["baby"] = {"scale": comp(g, "minecraft:scale").get("value", 0.5), "duration": a.get("duration", 1200), "feed": feed}
        t = g.get("minecraft:behavior.tempt")
        if t and "tempt" not in m:
            m["tempt"] = {"items": items_of(t.get("items")), "speed": t.get("speed_multiplier", 1.0)}
        r = g.get("minecraft:rideable")
        if r and "player" in json.dumps(r.get("family_types", [])) and "ride" not in m:
            seats = r.get("seats", {})
            seat = seats[0] if isinstance(seats, list) and seats else (seats if isinstance(seats, dict) else {})
            m["ride"] = {"seat": seat.get("position", [0, 1, 0])}
        tm = g.get("minecraft:tameable")
        if tm and "tame" not in m:
            m["tame"] = {"items": items_of(tm.get("tame_items")), "chance": tm.get("probability", 1.0)}
        tr = g.get("minecraft:economy_trade_table") or g.get("minecraft:trade_table")
        if tr and tr.get("table"):
            m.setdefault("trades", []).append({"variant": comp(g, "minecraft:variant").get("value", 0), "table": tr["table"], "name": tr.get("display_name", "")})
    if "ride" in m:
        if any("minecraft:input_ground_controlled" in g for g in allg):
            m["ride"]["control"] = "ground"
        elif any("minecraft:item_controllable" in g for g in allg):
            m["ride"]["control"] = "item:" + items_of([next(g["minecraft:item_controllable"].get("control_items") for g in allg if "minecraft:item_controllable" in g)])[0]
        else:
            m["ride"]["control"] = "none"
        m["ride"]["saddle"] = any("minecraft:is_saddled" in g for g in allg)


def norm_item(n):
    if not n.startswith("minecraft:") and ":" not in n:
        n = "minecraft:" + n
    return RENAME.get(n, n)


def fix_table(t):
    for p in t.get("pools", []):
        for e in p.get("entries", []):
            if e.get("type") == "item" and "name" in e:
                e["name"] = norm_item(e["name"])
    return t


mobs = {}
for f in sorted(os.listdir(os.path.join(bp, "entities"))):
    m = mob(os.path.join(bp, "entities", f))
    if m:
        mobs[m["id"]] = m

# ドロップ表（参照をたどる）
tables = {}
todo = [v for m in mobs.values() for k in ("loot", "equipment", "shear", "sheared_loot") if (v := m.get(k))]
# 湧くときに別の component_group で決まる装備の表（entity の components には出ない）:
# ドラウンドの投げる型（as_ranged_*）の drowned_ranged_equipment.json（トライデント。mobs/mod.rs の spawn_ex が使う）
todo.append("loot_tables/entities/drowned_ranged_equipment.json")
while todo:
    p = todo.pop()
    if p in tables:
        continue
    t = load(os.path.join(bp, p))
    if t is None:
        print("ドロップ表が無い:", p, file=sys.stderr)
        continue
    tables[p] = fix_table(t)
    for pool in t.get("pools", []):
        for e in pool.get("entries", []):
            if e.get("type") == "loot_table":
                todo.append(e["name"])


def biome_tags(f, out):
    """biome_filter から has_biome_tag の条件を [(タグ, 要る?)] で集める（all_of と 1 つだけ。any_of は先頭）。"""
    if isinstance(f, list):
        for x in f:
            biome_tags(x, out)
        return
    if not isinstance(f, dict):
        return
    for k in ("all_of", "AND"):
        if k in f:
            biome_tags(f[k], out)
    if "any_of" in f and f["any_of"]:
        out.append(("any:" + ",".join(x.get("value", "") for x in f["any_of"] if isinstance(x, dict) and x.get("test") == "has_biome_tag"), True))
    if f.get("test") == "has_biome_tag":
        out.append((f.get("value", ""), f.get("operator", "==") in ("==", "equals")))


rules = {}
for f in sorted(os.listdir(os.path.join(bp, "spawn_rules"))):
    j = load(os.path.join(bp, "spawn_rules", f))
    if not j:
        continue
    s = j["minecraft:spawn_rules"]
    ident = s["description"]["identifier"]
    conds = []
    for c in s.get("conditions", []):
        tags = []
        biome_tags(c.get("minecraft:biome_filter", {}), tags)
        b = comp(c, "minecraft:brightness_filter")
        df = comp(c, "minecraft:difficulty_filter")
        on = c.get("minecraft:spawns_on_block_filter")
        if isinstance(on, str):
            on = [on]
        elif isinstance(on, dict):
            on = [on.get("name", "")]
        herd = c.get("minecraft:herd", {})
        if isinstance(herd, list):
            herd = herd[0] if herd else {}
        dl = comp(c, "minecraft:density_limit")
        conds.append({
            "surface": "minecraft:spawns_on_surface" in c,
            "underground": "minecraft:spawns_underground" in c,
            "water": "minecraft:spawns_underwater" in c,
            "light": [b.get("min", 0), b.get("max", 15)] if b else None,
            "difficulty": [df.get("min", "peaceful"), df.get("max", "hard")] if df else None,
            "weight": comp(c, "minecraft:weight").get("default", 0),
            "herd": [herd.get("min_size", 1), herd.get("max_size", 1)],
            "on": [norm_item(x if isinstance(x, str) else x.get("name", "")) for x in on] if on else [],
            "tags": [[t, req] for t, req in tags],
            "density": [dl.get("surface", -1), dl.get("underground", -1)],
            "y": [c["minecraft:height_filter"].get("min", -64), c["minecraft:height_filter"].get("max", 320)] if "minecraft:height_filter" in c else None,
        })
    rules[ident] = {"population": s["description"].get("population_control", ""), "conditions": conds}

# 取引の表（村人の職業ごと。trading/economy_trades/*.json そのまま）
def tr(w, wq, g, gq, xp, uses):
    return {"wants": [{"item": w, "quantity": wq, "price_multiplier": 0.05}], "gives": [{"item": g, "quantity": gq}], "trader_exp": xp, "max_uses": uses, "reward_exp": True}


def tiers(*ts):
    return {"tiers": [{"total_exp_required": need, "groups": [{"num_to_select": len(g), "trades": g}]} for need, g in zip((0, 10, 70, 150, 250), ts)]}


E = "minecraft:emerald"
# BDS の butcher・cleric・stone_mason の表は MCB という二進の形で読めないので、バニラの値（Minecraft Wiki の Bedrock の表）で代える
FALLBACK_TRADES = {
    "trading/economy_trades/butcher_trades.json": tiers(
        [tr("minecraft:chicken", 14, E, 1, 2, 16), tr("minecraft:porkchop", 7, E, 1, 2, 16), tr("minecraft:rabbit", 4, E, 1, 2, 16), tr(E, 1, "minecraft:rabbit_stew", 1, 1, 12)],
        [tr("minecraft:coal", 15, E, 1, 10, 16), tr(E, 1, "minecraft:cooked_porkchop", 5, 5, 16), tr(E, 1, "minecraft:cooked_chicken", 8, 5, 16)],
        [tr("minecraft:mutton", 7, E, 1, 20, 16), tr("minecraft:beef", 10, E, 1, 20, 16)],
        [tr("minecraft:dried_kelp_block", 10, E, 1, 30, 12)],
        [tr("minecraft:sweet_berries", 10, E, 1, 30, 12)],
    ),
    "trading/economy_trades/cleric_trades.json": tiers(
        [tr("minecraft:rotten_flesh", 32, E, 1, 2, 16), tr(E, 1, "minecraft:redstone", 2, 1, 12)],
        [tr("minecraft:gold_ingot", 3, E, 1, 10, 12), tr(E, 1, "minecraft:lapis_lazuli", 1, 5, 12)],
        [tr("minecraft:rabbit_foot", 2, E, 1, 20, 12), tr(E, 4, "minecraft:glowstone", 1, 10, 12)],
        [tr("minecraft:turtle_scute", 4, E, 1, 30, 12), tr("minecraft:glass_bottle", 9, E, 1, 30, 12), tr(E, 5, "minecraft:ender_pearl", 1, 15, 12)],
        [tr("minecraft:nether_wart", 22, E, 1, 30, 12), tr(E, 3, "minecraft:experience_bottle", 1, 30, 12)],
    ),
    "trading/economy_trades/stone_mason_trades.json": tiers(
        [tr("minecraft:clay_ball", 10, E, 1, 2, 16), tr(E, 1, "minecraft:brick", 10, 1, 16)],
        [tr("minecraft:stone", 20, E, 1, 10, 16), tr(E, 1, "minecraft:chiseled_stone_bricks", 4, 5, 16)],
        [tr("minecraft:granite", 16, E, 1, 20, 16), tr("minecraft:andesite", 16, E, 1, 20, 16), tr("minecraft:diorite", 16, E, 1, 20, 16), tr(E, 1, "minecraft:polished_andesite", 4, 10, 16), tr(E, 1, "minecraft:dripstone_block", 4, 10, 16)],
        [tr("minecraft:quartz", 12, E, 1, 30, 12), tr(E, 1, "minecraft:white_terracotta", 1, 15, 12), tr(E, 1, "minecraft:white_glazed_terracotta", 1, 15, 12)],
        [tr(E, 1, "minecraft:quartz_pillar", 1, 30, 12), tr(E, 1, "minecraft:quartz_block", 1, 30, 12)],
    ),
}
trades = {}
for m in mobs.values():
    for t in m.get("trades", []):
        j = load(os.path.join(bp, t["table"])) or FALLBACK_TRADES.get(t["table"])
        if j:
            trades[t["table"]] = j
        else:
            print("取引の表が読めない:", t["table"], file=sys.stderr)

# 乗り物（体力の無いエンティティなので上の表に入らない。BDS の当たり判定と席）
# チェスト・ホッパー・TNT・コマンドブロック付きのトロッコは乗れない（seat None）
for name, seat in (("boat", [0.0, -0.2, 0.0]), ("chest_boat", [0.0, -0.2, 0.0]), ("minecart", [0.0, -0.2, 0.0]),
                   ("chest_minecart", None), ("hopper_minecart", None), ("tnt_minecart", None), ("command_block_minecart", None)):
    j = load(os.path.join(bp, "entities", name + ".json"))
    if not j:
        continue
    c = j["minecraft:entity"]["components"]
    mobs["minecraft:" + name] = {
        "id": "minecraft:" + name, "category": "", "summonable": True, "spawnable": False,
        "families": comp(c, "minecraft:type_family").get("family", []),
        "health": 4, "speed": 0.0, "width": comp(c, "minecraft:collision_box").get("width", 1.4), "height": comp(c, "minecraft:collision_box").get("height", 0.455),
        "attack": 0, "xp": [0, 0], "burns": False, "fire_immune": False, "kb_resist": 1, "follow": 0, "stroll": 0, "panic": 0, "hostile": False,
        "breathes_water": True, "avoid_water": False, "vehicle": "minecart" if "minecart" in name else "boat",
    }
    if seat is not None:
        mobs["minecraft:" + name]["ride"] = {"seat": seat, "control": "vehicle", "saddle": False}

out = {"mobs": mobs, "loot_tables": tables, "spawn_rules": rules, "trade_tables": trades}
json.dump(out, open(os.path.join(d, "mobs.json"), "w"), ensure_ascii=False, separators=(",", ":"), sort_keys=True)
print(f"モブ {len(mobs)}・ドロップ表 {len(tables)}・湧き方 {len(rules)}")
