//! N.* の エンティティ・プレイヤー（読む・書く・タグ・文字・タイトル・コマンド・移動・探す）。登録は host/mod.rs の PARTS。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // 入っている人 [[id, 名前], ...]（dim が 0 以上ならその次元だけ）
    o.set(
        "players",
        Function::new(ctx.clone(), |dim: f64| -> String {
            with_w(|w| {
                let mut v: Vec<(ConnId, u64, String, i32)> =
                    w.sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&c, s)| (c, s.runtime_id, s.identity.display_name.clone(), s.dim)).collect();
                v.sort_by_key(|x| x.0);
                let list: Vec<serde_json::Value> = v
                    .into_iter()
                    .filter(|x| dim < 0.0 || x.3 == dim as i32)
                    .filter_map(|(_, rid, name, _)| st(|s| s.id_of.get(&rid).cloned()).flatten().map(|id| serde_json::json!([id, name])))
                    .collect();
                serde_json::Value::Array(list).to_string()
            })
            .unwrap_or_else(|| "[]".into())
        })?,
    )?;

    // fogSettings: 積みを丸ごと置き換えて送る（[[tag, 霧], ...]。/fog と同じ s.extra.fog）
    o.set(
        "fog_set",
        Function::new(ctx.clone(), move |id: String, json: String| {
            let stack: Vec<(String, String)> = serde_json::from_str(&json).unwrap_or_default();
            with_w(|w| {
                if let Some(Ent::Player(cn)) = target(w, &id) {
                    if let Some(s) = w.sessions.get_mut(&cn) {
                        s.extra.fog = stack;
                        let ids: Vec<String> = s.extra.fog.iter().map(|f| f.1.clone()).collect();
                        s.queue(crate::proto::packets_cmd::player_fog(&ids));
                    }
                }
            });
        })?,
    )?;
    o.set(
        "eget",
        Function::new(ctx.clone(), move |c: Ctx<'js>, id: String, field: String| -> Result<Value<'js>> {
            let r = with_w(|w| -> Result<Value<'js>> {
                let e = target(w, &id);
                if field == "valid" {
                    return e.is_some().into_js(&c);
                }
                let Some(e) = e else { return Ok(undef(&c)) };
                let sess = match e {
                    Ent::Player(cn) => w.sessions.get(&cn),
                    _ => None,
                };
                match field.as_str() {
                    "type" => w.type_id(e).into_js(&c),
                    "loc" => {
                        let f = w.feet(e).unwrap_or_default();
                        vec![f[0], f[1], f[2]].into_js(&c)
                    }
                    "head" => {
                        let f = w.feet(e).unwrap_or_default();
                        // BDS 1.26.66 の getHeadLocation は立っている人で足もと + 1.52（12/8 ent-probe で撮った）
                        let h = match e {
                            Ent::Player(cn) => w.sessions.get(&cn).map(|s| crate::game::survival::eye_pos(s, w.shared)[1] - s.position[1] + 1.52).unwrap_or(1.52),
                            Ent::Mob(r) => w.ents.mobs.list.get(&r).map(|m| m.head()).unwrap_or(1.0),
                            // 落ちるブロックは箱の真ん中（BDS 1.26.70.3 12/23・bp/OpVa）
                            Ent::Proj(r) if w.ents.mobs.falling.contains_key(&r) => 0.49,
                            // 落ちている物・飛び道具は足もとと同じ（BDS 1.26.70.3）
                            _ => 0.0,
                        };
                        vec![f[0], f[1] + h as f64, f[2]].into_js(&c)
                    }
                    "rot" => {
                        let r = w.rot(e);
                        vec![r[1] as f64, r[0] as f64].into_js(&c)
                    }
                    "dim" => w.dim_of(e).into_js(&c),
                    "name" => w.name(e).into_js(&c),
                    "nametag" => match e {
                        Ent::Player(cn) => {
                            let rid = w.sessions.get(&cn).map(|s| s.runtime_id).unwrap_or(0);
                            NAMETAGS.with(|m| m.borrow().get(&rid).cloned()).unwrap_or_else(|| w.name(e)).into_js(&c)
                        }
                        Ent::Mob(r) => w.ents.mobs.list.get(&r).and_then(|m| m.name.clone()).unwrap_or_default().into_js(&c),
                        Ent::Item(_) | Ent::Proj(_) => "".into_js(&c),
                    },
                    "tags" => js_str(&c, &serde_json::to_string(&w.tags(e)).unwrap_or_default()),
                    "slot" => sess.map(|s| s.inv.held_slot as i32).unwrap_or(0).into_js(&c),
                    // Player.getPing（ms。BDS 1.26.66 は数）・persistentId（PlayFab の ID、admin の asyncPlayerJoin と同じ）・fogSettings の積み（[[tag, 霧], ...]）
                    "ping" => sess.map(|s| s.ping_ms.map(|v| v.round() as i32).unwrap_or(0)).unwrap_or(0).into_js(&c),
                    "pfid" => sess.map(|s| s.client.raw["PlayFabId"].as_str().unwrap_or("").to_ascii_lowercase()).unwrap_or_default().into_js(&c),
                    "fog" => js_str(&c, &serde_json::to_string(&sess.map(|s| s.extra.fog.clone()).unwrap_or_default()).unwrap_or_default()),
                    "gamemode" => sess
                        .map(|s| match s.game_mode {
                            1 => 1,
                            2 => 2,
                            3 | 6 => 3,
                            _ => 0,
                        })
                        .unwrap_or(0)
                        .into_js(&c),
                    "level" => sess.map(|s| if s.permission == crate::config::Permission::Operator { 2 } else { 0 }).unwrap_or(0).into_js(&c),
                    "perm" => sess
                        .map(|s| match s.permission {
                            crate::config::Permission::Visitor => 0,
                            crate::config::Permission::Member => 1,
                            crate::config::Permission::Operator => 2,
                        })
                        .unwrap_or(1)
                        .into_js(&c),
                    "health" => match e {
                        Ent::Player(_) => sess.map(|s| s.health as f64).unwrap_or(20.0).into_js(&c),
                        Ent::Mob(r) => w.ents.mobs.list.get(&r).map(|m| m.health as f64).unwrap_or(0.0).into_js(&c),
                        Ent::Item(_) => 5.0f64.into_js(&c),
                        Ent::Proj(_) => Ok(undef(&c)),
                    },
                    // Java の人は "ja_jp" の形で来る（CLIENT_INFORMATION）。統合版と同じ "ja_JP" の形にする（アドオンが locale を比べる）
                    "locale" => sess.map(|s| locale_bedrock(&s.client.language_code)).filter(|l| !l.is_empty()).unwrap_or_else(|| "en_US".into()).into_js(&c),
                    // ClientSystemInfo: ログインの client data の MemoryTier（0〜4）・MaxViewDistance（チャンク）
                    "memtier" => sess.and_then(|s| s.client.raw["MemoryTier"].as_f64()).unwrap_or(4.0).into_js(&c),
                    "maxview" => sess.and_then(|s| s.client.raw["MaxViewDistance"].as_f64()).filter(|&v| v > 0.0).unwrap_or(32.0).into_js(&c),
                    "platform" => sess
                        .map(|s| match s.client.device_os {
                            // Java の人（device_os は統合版の人に見せるため 1 にしている。java/play.rs join）は PC
                            _ if s.client.game_version.starts_with("java ") => "Desktop",
                            1 | 2 | 4 | 14 => "Mobile",
                            11 | 12 | 13 => "Console",
                            _ => "Desktop",
                        })
                        .unwrap_or("Desktop")
                        .into_js(&c),
                    "flying" => sess.map(|s| s.body.flying).unwrap_or(false).into_js(&c),
                    _ => {
                        missing(&format!("Entity.{field}"));
                        Ok(undef(&c))
                    }
                }
            });
            r.unwrap_or_else(|| Ok(undef(&c)))
        })?,
    )?;

    o.set(
        "eset",
        Function::new(ctx.clone(), move |id: String, field: String, v: Value<'js>| {
            with_w(|w| {
                let Some(e) = target(w, &id) else { return };
                match (field.as_str(), e) {
                    ("slot", Ent::Player(cn)) => {
                        let slot = v.as_number().unwrap_or(0.0) as u8;
                        if slot < 9 {
                            if let Some(s) = w.sessions.get_mut(&cn) {
                                s.inv.held_slot = slot;
                            }
                            w.out.push(cn, crate::proto::packets::player_hotbar(slot as u32));
                        }
                    }
                    ("nametag" | "health" | "onfire", _) => {
                        let r = match e {
                            Ent::Player(cn) => w.sessions.get(&cn).map(|s| s.runtime_id).unwrap_or(0),
                            Ent::Mob(r) | Ent::Item(r) | Ent::Proj(r) => r,
                        };
                        let num = v.as_number().or_else(|| v.as_int().map(|i| i as f64)).unwrap_or(0.0);
                        let text = v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_default();
                        set_field(w, r, &field, num, text);
                    }
                    // setRotation（[x=縦, y=横]）。モブは向きだけ変え、次の動きの知らせで届く。プレイヤーはその場へ向きつきで送り直す
                    ("rot", e) => {
                        let a: Vec<f64> = v.into_array().map(|a| a.iter::<f64>().filter_map(|x| x.ok()).collect()).unwrap_or_default();
                        let (Some(&x), Some(&y)) = (a.first(), a.get(1)) else { return };
                        let (yaw, pitch) = (y as f32, (x as f32).clamp(-90.0, 90.0));
                        match e {
                            Ent::Mob(r) => {
                                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                                    m.yaw = yaw;
                                    m.head_yaw = yaw;
                                    m.pitch = pitch;
                                }
                            }
                            Ent::Player(_) => {
                                let _dim = crate::game::dim::enter(w.dim_of(e));
                                let f = w.feet(e).unwrap_or_default();
                                w.move_to(e, f, Some([yaw, pitch]));
                            }
                            Ent::Item(_) | Ent::Proj(_) => {}
                        }
                    }
                    _ => missing(&format!("Entity.{field}=")),
                }
            });
        })?,
    )?;

    o.set(
        "tag",
        Function::new(ctx.clone(), |id: String, op: f64, tag: String| -> bool {
            with_w(|w| {
                let Some(e) = target(w, &id) else { return false };
                let op = op as i32;
                let edit = |v: &mut Vec<String>| -> bool {
                    match op {
                        0 => v.contains(&tag),
                        1 => {
                            if v.contains(&tag) {
                                false
                            } else {
                                v.push(tag.clone());
                                true
                            }
                        }
                        _ => {
                            let n = v.len();
                            v.retain(|t| *t != tag);
                            v.len() != n
                        }
                    }
                };
                match e {
                    Ent::Player(cn) => w.sessions.get_mut(&cn).map(|s| edit(&mut s.extra.tags)).unwrap_or(false),
                    Ent::Mob(r) | Ent::Item(r) | Ent::Proj(r) => {
                        let mut m = w.shared.ws.entity_tags.lock().unwrap();
                        let v = m.entry(r).or_default();
                        let res = edit(v);
                        if v.is_empty() {
                            m.remove(&r);
                        } else {
                            w.ents.orbs.list.mark(r);
                        }
                        if op != 0 && res {
                            w.shared.ws.mark_dirty();
                        }
                        res
                    }
                }
            })
            .unwrap_or(false)
        })?,
    )?;

    // 文字を送る（id が空なら全員）。kind 0 = そのまま、1 = rawtext の JSON
    o.set(
        "msg",
        Function::new(ctx.clone(), |id: String, kind: f64, text: String| {
            with_w(|w| {
                let to: Vec<ConnId> = if id.is_empty() { w.players() } else { player_conn(w, &id).into_iter().collect() };
                for cn in to {
                    let p = if kind as i32 == 1 {
                        let sctx = server_ctx(0);
                        match commands::rawtext(w, &sctx, &text, Some(Ent::Player(cn))) {
                            Ok(j) => crate::proto::packets_cmd::text_object(10, &j),
                            Err((k, _)) => {
                                eprintln!("script: rawtext を読めない（{k}）: {text}");
                                continue;
                            }
                        }
                    } else {
                        crate::proto::packets::text_raw(&text)
                    };
                    w.out.push(cn, p);
                }
            });
        })?,
    )?;

    o.set(
        "title",
        Function::new(ctx.clone(), |id: String, action: f64, text: String, fi: f64, stay: f64, fo: f64, json: bool| {
            with_w(|w| {
                let Some(cn) = player_conn(w, &id) else { return };
                let action = action as i32;
                let p = if action == 5 {
                    crate::proto::packets_cmd::set_title(5, "", [fi as i32, stay as i32, fo as i32])
                } else if json {
                    match commands::rawtext(w, &server_ctx(0), &text, Some(Ent::Player(cn))) {
                        Ok(j) => crate::proto::packets_cmd::set_title(action + 4, &j, [0, 0, 0]),
                        Err(_) => return,
                    }
                } else {
                    crate::proto::packets_cmd::set_title(action, &text, [0, 0, 0])
                };
                w.out.push(cn, p);
            });
        })?,
    )?;

    // コマンド（id があればそのエンティティとして、無ければ dim の次元でサーバーとして）。成功の数を返す
    o.set(
        "cmd",
        Function::new(ctx.clone(), |c: Ctx<'js>, id: String, dim: f64, line: String| -> f64 {
            crate::script::events::nested(&c, || with_w(|w| {
                let cctx = if id.is_empty() {
                    server_ctx(dim.max(0.0) as i32)
                } else {
                    match target(w, &id) {
                        Some(e) => ent_ctx(w, e),
                        None => return 0.0,
                    }
                };
                let mut o = commands::Out::default();
                commands::run_line(w, &cctx, &line, &mut o);
                if std::env::var_os("KARO_DEBUG").is_some() || (o.success == 0 && std::env::var_os("KARO_SCRIPT_CMDLOG").is_some()) {
                    eprintln!("script: runCommand /{line} → {} {:?}", o.success, o.msgs.iter().map(|m| &m.0).collect::<Vec<_>>());
                }
                o.success as f64
            }))
            .unwrap_or(0.0)
        })?,
    )?;

    o.set(
        "tp",
        Function::new(ctx.clone(), |id: String, x: f64, y: f64, z: f64, dim: f64, yaw: f64, pitch: f64| {
            // 有限でない・世界の外は動かさない（JS の teleport が先に例外にする。12/13 Earth）
            if !crate::game::world_state::sane_pos([x as f32, y as f32, z as f32]) {
                return;
            }
            with_w(|w| {
                let Some(e) = target(w, &id) else { return };
                let d = if dim >= 0.0 { dim as i32 } else { w.dim_of(e) };
                let _dim = crate::game::dim::enter(d);
                let rot = (!yaw.is_nan() && !pitch.is_nan()).then_some([yaw as f32, pitch as f32]);
                w.move_to(e, [x, y, z], rot);
            });
        })?,
    )?;

    // その次元のエンティティ [[1=プレイヤー/0, id, x, y, z], ...]
    o.set(
        "entities",
        Function::new(ctx.clone(), |dim: f64, players_only: f64| -> String {
            with_w(|w| {
                let d = dim as i32;
                let mut v: Vec<serde_json::Value> = vec![];
                for s in w.sessions.values().filter(|s| s.state == State::InGame && s.dim == d) {
                    if let Some(id) = st(|x| x.id_of.get(&s.runtime_id).cloned()).flatten() {
                        v.push(serde_json::json!([1, id, s.position[0], s.position[1] - 1.62, s.position[2]]));
                    }
                }
                if players_only == 0.0 {
                    for m in w.ents.mobs.list.values().filter(|m| m.dim == d && m.dead.is_none()) {
                        v.push(serde_json::json!([0, m.rid.to_string(), m.pos[0], m.pos[1] - m.base_off(), m.pos[2]]));
                    }
                    for i in w.ents.items.values().filter(|i| i.dim == d) {
                        v.push(serde_json::json!([0, i.rid.to_string(), i.pos[0], i.pos[1] - crate::game::entities::ITEM_HALF, i.pos[2]]));
                    }
                }
                serde_json::Value::Array(v).to_string()
            })
            .unwrap_or_else(|| "[]".into())
        })?,
    )?;
    register_b(ctx, o)
}

// ---- B エンティティ（12/7〜）: 速く読む印・効果・傷・押す・消す・視線 ----

/// 物の runtime id（Entity.id から。プレイヤーは表、ほかは数字そのもの）
fn rid_of(id: &str) -> Option<u64> {
    if let Some(r) = st(|s| s.rid_of.get(id).copied()).flatten() {
        return Some(r);
    }
    id.parse().ok()
}

const CLIMB: &[&str] = &["minecraft:ladder", "minecraft:vine", "minecraft:scaffolding", "minecraft:twisting_vines", "minecraft:weeping_vines", "minecraft:cave_vines", "minecraft:cave_vines_body_with_berries", "minecraft:cave_vines_head_with_berries"];

fn block_name_at<'a>(w: &'a W<'_>, dim: i32, p: [f64; 3]) -> Option<&'a str> {
    let sh = w.shared;
    let wd = sh.world_in(dim)?;
    let rid = wd.block_at([p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32], &sh.blocks, sh.air, sh.fallback_block)?;
    sh.blocks.by_hash(rid).map(|b| b.name.as_str())
}

/// 速く読む印（割り当てを作らない。毎 tick 何千回も呼ばれるもの）。見つからなければ NaN
/// 0 地面 1 水 2 滑空 3 登る 4 泳ぐ 5 しゃがむ 6 走る 7 飛ぶ 8 落ちている 9 眠る 10 燃えている 11 体力 12 体力の最大
/// 23・24 移動の入力 x・y 25 ジャンプ中 26 移動の速さ 27 variant 28 mark_variant 29 誰かが乗っている 30 機種（device_os）
/// 13 レベル 14 経験値の合計 15 今のレベルで得た経験値 16 次のレベルまでの量 17 満腹度 18 次元 19 乗っている物の rid（-1） 20 手の場所 21 子供 22 飼われている
fn flag(w: &W, rid: u64, code: u32) -> f64 {
    let b = |x: bool| if x { 1.0 } else { 0.0 };
    if let Some(m) = w.ents.mobs.list.get(&rid) {
        let d = m.def();
        return match code {
            0 => b(m.on_ground),
            1 => b(block_name_at(w, m.dim, [m.pos[0] as f64, m.pos[1] as f64 + 0.1, m.pos[2] as f64]).is_some_and(|n| n.contains("water"))),
            3 => b(block_name_at(w, m.dim, [m.pos[0] as f64, m.pos[1] as f64, m.pos[2] as f64]).is_some_and(|n| CLIMB.contains(&n))),
            8 => b(!m.on_ground && m.vel[1] < 0.0),
            // isSleeping: ベッドで寝ている村人（BDS 1.26.70.3 で true・12/24 KaroBedV。前はいつも false だった）
            9 => b(crate::game::mobs::vlife::is_sleeping(m)),
            10 => b(m.fire_ticks > 0),
            11 => m.health as f64,
            // その個体の最大（馬の仲間は 15〜30 で個体ごと・ウィザー・小さい硫黄キューブ・体力増強。前は種類の値だった）
            12 => m.max_hp() as f64,
            18 => m.dim as f64,
            19 => -1.0,
            21 => b(m.is_baby()),
            // ラクダ・ラクダハスク・スケルトンホースは、生まれた時から minecraft:is_tamed を持つ
            22 => b(m.tamed || crate::game::mobs::ride::born_tame(d)),
            26 => m.shown_speed() as f64,
            43 => m.move_speed.map_or(-1.0, |v| v as f64),
            27 => m.variant as f64,
            28 => m.mark as f64,
            29 => b(m.rider.is_some()),
            32 => b(m.sheared),
            33 => b(m.saddled),
            34 => b(m.chested),
            35 => m.color as f64,
            36 => b(m.captain),
            37 => b(m.ai.fuse >= 0),
            38 => m.fire_ticks.max(0) as f64,
            // 子供は子供の大きさだけ（AddActor の 38 と同じ）
            39 => if m.is_baby() && d.custom.is_none() { m.scale() as f64 } else { (m.scale() * d.scale) as f64 },
            40 => if d.custom.is_some() { d.skin_id as f64 } else { m.skin as f64 },
            47 => b(m.charged),
            _ => 0.0,
        };
    }
    if let Some(i) = w.ents.items.get(&rid) {
        return match code {
            0 => b(i.on_ground),
            11 | 12 => 5.0,
            18 => i.dim as f64,
            19 => -1.0,
            _ => 0.0,
        };
    }
    let Some((_, s)) = sess_by_rid(w, rid) else {
        // 飛び道具（矢・投げた物など）
        return match w.ents.proj(rid) {
            Some(p) => match code {
                // isOnGround・isFalling（BDS 1.26.70.3 12/23・bp/OpVa: 雲とエンダーアイはいつも地面の上・落ちるブロックは落ちている）
                0 => b(w.ents.orbs.on_ground(rid) || matches!(p.ty, "minecraft:area_effect_cloud" | crate::game::mobs::eye::EYE_ID)),
                8 => b(p.ty == "minecraft:falling_block"),
                18 => p.dim as f64,
                19 => -1.0,
                _ => 0.0,
            },
            None => f64::NAN,
        };
    };
    let bd = &s.body;
    match code {
        0 => b(s.input_flags & (1u128 << crate::proto::packets::input::VERTICAL_COLLISION) != 0 && !s.falling()),
        1 => b(bd.in_water()),
        2 => b(bd.gliding),
        3 => b(block_name_at(w, s.dim, [s.position[0] as f64, s.position[1] as f64 - 1.62, s.position[2] as f64]).is_some_and(|n| CLIMB.contains(&n))),
        4 => b(bd.swimming),
        5 => b(bd.sneaking),
        6 => b(bd.sprinting),
        7 => b(bd.flying),
        8 => b(s.falling()),
        9 => b(bd.sleeping.is_some()),
        10 => b(bd.fire_ticks > 0),
        11 => s.health as f64,
        12 => bd.max_health() as f64,
        13 => bd.level().0 as f64,
        14 => bd.xp_total_f(),
        // 今のレベルで得た分（合計 − そのレベルまでの分。割合から戻すと大きいレベルで 1 ずれた）
        15 => bd.xp_earned as f64,
        16 => crate::game::xp::for_level(bd.level().0) as f64,
        17 => bd.food as f64,
        18 => s.dim as f64,
        19 => bd.riding.map(|r| r.0 as f64).unwrap_or(-1.0),
        20 => s.inv.held_slot as f64,
        23 => s.move_vec[0] as f64,
        24 => s.move_vec[1] as f64,
        25 => b(s.input_flags & (1u128 << crate::proto::packets::input::JUMPING) != 0),
        26 => 0.1,
        // InputInfo.getButtonState（ボタンを押しているか: JumpDown・SneakDown）・lastInputModeUsed（PlayerAuthInput の InputMode）
        44 => b(s.input_flags & (1u128 << crate::proto::packets::input::JUMP_DOWN) != 0),
        45 => b(s.input_flags & (1u128 << crate::proto::packets::input::SNEAK_DOWN) != 0),
        // Java の人は PlayerAuthInput が無く 0 のまま。機種（device_os）は統合版の人に見せるため 1（Android）にしているので、
        // 0 のままだと lastInputModeUsed が Touch になる。Java はキーボードとマウス（1）
        46 => if s.input_mode == 0 && s.client.game_version.starts_with("java ") { 1.0 } else { s.input_mode as f64 },
        // 今の速さ（minecraft:movement の currentValue。書き換えた値か、0.1 × 効果）
        43 => bd.effects.movement() as f64,
        30 => s.client.device_os as f64,
        31 => s.input_locks as f64,
        38 => bd.fire_ticks.max(0) as f64,
        39 => 1.0,
        41 => bd.saturation as f64,
        42 => bd.exhaustion as f64,
        _ => 0.0,
    }
}

/// 効果の名前 → 番号（"minecraft:speed"・"speed"・EffectType の id）
fn effect_id(name: &str) -> Option<i32> {
    crate::game::effects::id_of(&name.to_ascii_lowercase())
}

fn register_b<'js>(ctx: &Ctx<'js>, o: &Object<'js>) -> Result<()> {
    // Entity.id → runtime id（JS の Entity が 1 度だけ聞いて覚える。無ければ -1）
    o.set(
        "erid",
        Function::new(ctx.clone(), |id: String| -> f64 {
            with_w(|w| {
                let r = rid_of(&id)?;
                (w.ents.mobs.list.contains_key(&r) || w.ents.items.contains_key(&r) || w.ents.proj(r).is_some() || sess_by_rid(w, r).is_some()).then_some(r as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    // 速く読む印（rid と番号。数で返す）
    o.set("ef", Function::new(ctx.clone(), |rid: f64, code: f64| -> f64 { with_w(|w| flag(w, rid as u64, code as u32)).unwrap_or(f64::NAN) })?)?;
    // 速さ [x, y, z]（モブ・落ちている物。プレイヤーは持っていないので 0）
    o.set(
        "evel",
        Function::new(ctx.clone(), |rid: f64| -> Vec<f64> {
            with_w(|w| {
                let r = rid as u64;
                if let Some(m) = w.ents.mobs.list.get(&r) {
                    // 地面に立っている間は 0（BDS 1.26.70.3 12/22。中では次の tick の重力ぶん −0.0784 を持っている）
                    let vy = if m.on_ground && (-0.0785..0.0).contains(&m.vel[1]) { 0.0 } else { m.vel[1] as f64 };
                    return vec![m.vel[0] as f64, vy, m.vel[2] as f64];
                }
                if let Some(i) = w.ents.items.get(&r) {
                    return vec![i.vel[0] as f64, i.vel[1] as f64, i.vel[2] as f64];
                }
                if let Some(p) = w.ents.proj(r) {
                    return vec![p.vel[0] as f64, p.vel[1] as f64, p.vel[2] as f64];
                }
                vec![0.0; 3]
            })
            .unwrap_or_else(|| vec![0.0; 3])
        })?,
    )?;
    // 付いている効果 [[名前, 強さ, 残り tick], ...]
    o.set(
        "effects",
        Function::new(ctx.clone(), |rid: f64| -> String {
            with_w(|w| {
                let r = rid as u64;
                let mut list = if let Some(m) = w.ents.mobs.list.get(&r) { m.effects.list.clone() } else { sess_by_rid(w, r).map(|(_, s)| s.body.effects.list.clone()).unwrap_or_default() };
                // BDS は効果の番号の順（付けた順ではない。12/11 BDS 1.26.70.3: 採掘速度上昇 → 移動速度上昇 の順で付けても 移動速度上昇 が先）
                list.sort_by_key(|e| e.id);
                let v: Vec<serde_json::Value> = list.iter().map(|e| serde_json::json!([crate::script::events::effect_name(e.id), e.amplifier, e.ticks])).collect();
                serde_json::Value::Array(v).to_string()
            })
            .unwrap_or_else(|| "[]".into())
        })?,
    )?;
    // 効果を付ける（ticks > 0）・消す（ticks = -2）。付いたら true
    o.set(
        "effect",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64, name: String, ticks: f64, amp: f64, particles: bool| -> bool {
            crate::script::events::nested(&c, || with_w(|w| {
                let Some(id) = effect_id(&name) else { return false };
                let r = rid as u64;
                let (t, a) = (ticks as i32, (amp as i32).clamp(0, 255));
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    return if t == -2 { m.remove_effect(id, w.out) } else { m.add_effect(id, a, t, particles, w.out) };
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                if t == -2 {
                    s.remove_effect(id)
                } else {
                    s.add_effect(id, a, t, particles)
                }
            }))
            .unwrap_or(false)
        })?,
    )?;
    // karo.mobs.setTarget: モブの狙う人を決める（番号が負なら外す）。モブでない・人がいない・別のディメンションなら false
    o.set(
        "mobtarget",
        Function::new(ctx.clone(), |rid: f64, player: f64| -> bool {
            with_w(|w| {
                let r = rid as u64;
                let to = if player < 0.0 {
                    None
                } else {
                    let Some((cn, _)) = sess_by_rid(w, player as u64) else { return false };
                    let dim = w.dim_of(Ent::Player(cn));
                    if w.ents.mobs.list.get(&r).is_none_or(|m| m.dim != dim) {
                        return false;
                    }
                    Some(cn)
                };
                let Some(m) = w.ents.mobs.list.get_mut(&r) else { return false };
                if m.ai.target == to && to.is_some() {
                    return true;
                }
                m.ai.target = to;
                if let Some(st) = m.bpx.as_mut() {
                    st.prey = None;
                }
                true
            })
            .unwrap_or(false)
        })?,
    )?;

    // 傷を与える（applyDamage）: 量・cause（EntityDamageCause）・相手の Entity.id（無ければ ""）。効いたら true
    o.set(
        "edmg",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64, amount: f64, cause: String, by: String| -> bool {
            // プレイヤーなら、先に beforeEvents.entityHurt（JS の中からでも出す。events::player_hurt_before_nested）
            // 防具の傷みは書き換える前の量で数える（BDS 1.26.70.3。#1595）
            let raw = amount as f32;
            let mut amount = amount;
            let pre = with_w(|w| {
                let r = rid as u64;
                if w.ents.mobs.list.contains_key(&r) || !(amount > 0.0) {
                    return None;
                }
                let (_, s) = sess_by_rid(w, r)?;
                let by_rid = (!by.is_empty()).then(|| rid_of(&by)).flatten();
                let by_desc = by_rid.and_then(|b| {
                    if let Some(m) = w.ents.mobs.list.get(&b) {
                        Some(crate::script::events::mdesc(m))
                    } else {
                        sess_by_rid(w, b).map(|(_, s)| crate::script::events::pdesc(s))
                    }
                });
                Some((crate::script::events::pdesc(s), by_desc))
            })
            .flatten();
            if let Some((hurt, by_desc)) = pre {
                match crate::script::events::player_hurt_before_nested(&c, hurt, amount as f32, &cause, by_desc.unwrap_or(serde_json::Value::Null)) {
                    Some(None) => return false,
                    Some(Some(d)) => amount = d as f64,
                    None => {}
                }
                if !(amount > 0.0) {
                    return false;
                }
            }
            with_w(|w| {
                let r = rid as u64;
                let by_rid = (!by.is_empty()).then(|| rid_of(&by)).flatten();
                let by_conn = by_rid.and_then(|b| sess_by_rid(w, b).map(|x| x.0));
                let by_desc = by_rid.and_then(|b| {
                    if let Some(m) = w.ents.mobs.list.get(&b) {
                        Some(crate::script::events::mdesc(m))
                    } else {
                        sess_by_rid(w, b).map(|(_, s)| crate::script::events::pdesc(s))
                    }
                });
                let snake = cause_snake(&cause);
                // 相手がいれば、傷の種類によらず吹き飛ぶ（横 0.4・縦 0.4。BDS 1.26.70.3 で 9 種の cause・飛び道具だけの形も同じ 12/22。前は飛ばなかった）
                let from = by_rid.filter(|b| *b != r).and_then(|b| {
                    let m = w.ents.mobs.list.get(&b).map(|m| m.pos);
                    m.or_else(|| sess_by_rid(w, b).map(|(_, s)| s.position)).or_else(|| w.ents.proj(b).map(|p| p.pos))
                });
                if w.ents.mobs.list.contains_key(&r) {
                    if let Some(d) = by_desc {
                        crate::script::events::damager(d, None);
                    }
                    let hit = crate::game::mobs::Hit { player: by_conn.map(|c| (c, 0)), fire: matches!(snake, "fire" | "fire_tick" | "lava"), from, kb: 0.0, cause: snake };
                    let m = w.ents.mobs.list.get_mut(&r).unwrap();
                    if snake == "suffocation" && crate::game::mobs::env::no_script_suffocation(&m.def().id) {
                        return false;
                    }
                    // 防具立て: 効果の毒・衰弱は効くが、同じ種類の applyDamage は効かない（BDS 1.26.70.3 12/24 bp/KaroAs2）
                    if m.stand.is_some() && matches!(snake, "magic" | "wither") {
                        return false;
                    }
                    if m.stand.is_some() && snake == "fire_tick" {
                        return crate::game::mobs::armor_stand::fire_tick(m, &w.shared.tables, w.out);
                    }
                    // BDS 1.26.66: 傷を受けない間（直前の傷の無敵）に当てても true（体力は減らない。12/8 ent-probe）
                    // 心臓から出たクリーキングも、傷つかないが true（BDS 1.26.70.3 12/24 bp/KaroCh1）
                    let iframe = m.dead.is_none() && (m.age < m.immune_until || crate::game::mobs::heart::guarded(m));
                    let dealt = crate::script::events::nested(&c, || m.hurt(amount as f32, &hit, w.out));
                    // 相手つきの傷は殴ったのと同じく怒らせる・逃げさせる（BDS 1.26.70.3: ゾンビピグリン・ウォーデン・オオカミ・ハチ・パンダ・
                    // ラマ・イルカ・ゴーレム・オウムガイが殴り返した。12/22 まで KDS はどれも怒らなかった）
                    if dealt > 0.0 {
                        let mut rng = crate::game::items::Rng::new();
                        if by_conn.is_some() {
                            m.anger(by_conn, &mut rng, w.out);
                        } else if let Some(b) = by_rid {
                            crate::game::mobs::mobfight::revenge(&mut w.ents.mobs, b, r, w.out, &mut rng);
                        }
                    }
                    return dealt > 0.0 || iframe;
                }
                let Some((conn, _)) = sess_by_rid(w, r) else { return false };
                let by_name = by_rid.and_then(|b| sess_by_rid(w, b).map(|(_, s)| s.identity.display_name.clone()));
                if let Some(d) = by_desc {
                    crate::script::events::damager(d, None);
                }
                let snake = script_cause(&cause);
                // 窒息は埋まっていなければ効かない（BDS 1.26.70.3: 何もない所の applyDamage suffocation は false）
                let s = w.sessions.get_mut(&conn).unwrap();
                if snake == "suffocation" && s.body.in_wall == 0 {
                    crate::script::events::clear_damager();
                    return false;
                }
                let (key, fire) = crate::game::commands::damage_cause(snake).unwrap_or(("death.attack.generic", false));
                let src = crate::game::survival::Source { key, armour: crate::game::survival::cause_armour(snake), resistance: crate::game::survival::cause_resisted(snake), fire, attacker: by_name };
                // 傷を受けない間に当てても・耐性 V で 0 になっても true（BDS 1.26.70.3。モブと同じ）
                let open = !s.dead && matches!(s.game_mode, 0 | 2) && amount > 0.0;
                let quiet = open && (s.body.age < s.body.immune_until || src.resistance && s.body.effects.level(crate::game::effects::RESISTANCE) >= 5);
                let dealt = crate::script::events::with_cause(cause_name(&cause), || crate::game::survival::hurt_raw(s, w.shared, amount as f32, raw, src));
                if let Some(f) = from.filter(|_| dealt > 0.0 && !s.dead) {
                    let (vx, vz) = (s.position[0] - f[0], s.position[2] - f[2]);
                    let l = (vx * vx + vz * vz).sqrt();
                    let dir = if l > 1e-3 { [vx / l, vz / l] } else { [0.0, 0.0] };
                    let v = crate::game::combat::knockback(dir, 0, false, crate::game::combat::kb_resist(s, w.shared));
                    w.out.push(conn, crate::proto::packets::set_actor_motion(r, v, 0));
                }
                dealt > 0.0 || quiet
            })
            .unwrap_or(false)
        })?,
    )?;
    // 押す（applyImpulse・applyKnockback）。add=true なら今の速さに足す
    o.set(
        "impulse",
        Function::new(ctx.clone(), |rid: f64, x: f64, y: f64, z: f64, add: bool| {
            with_w(|w| {
                let r = rid as u64;
                // 桁違いの値は、1 tick に動く範囲のブロックを全部見ることになって止まるので、ここで切る（数でない値は 0）
                let v = [x, y, z].map(|q| if q.is_finite() { q.clamp(-100.0, 100.0) as f32 } else { 0.0 });
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    // 地面にいたかは変えない（最初の tick は地面の摩擦が効く。BDS 1.26.70.3: 横 0.5 で 0.5→0.27→0.23）
                    m.vel = if add { [m.vel[0] + v[0], m.vel[1] + v[1], m.vel[2] + v[2]] } else { v };
                    return;
                }
                if let Some(i) = w.ents.items.get_mut(&r) {
                    i.vel = if add { [i.vel[0] + v[0], i.vel[1] + v[1], i.vel[2] + v[2]] } else { v };
                    i.on_ground = false;
                    return;
                }
                // 火のついた TNT（BDS 1.26.70.3 12/22: applyImpulse で落ちている物と同じだけ動く）
                if let Some(t) = w.ents.mobs.tnt.get_mut(&r) {
                    t.vel = if add { [t.vel[0] + v[0], t.vel[1] + v[1], t.vel[2] + v[2]] } else { v };
                    t.on_ground = false;
                    return;
                }
                if let Some(p) = w.ents.proj(r) {
                    let nv = if add { [p.vel[0] + v[0], p.vel[1] + v[1], p.vel[2] + v[2]] } else { v };
                    if !w.ents.mobs.proj_set_vel(r, nv) {
                        w.ents.orbs.set_vel(r, nv);
                    }
                    return;
                }
                if let Some((c, _)) = sess_by_rid(w, r) {
                    w.out.push(c, crate::proto::packets::set_actor_motion(r, v, 0));
                }
            });
        })?,
    )?;
    // applyKnockback（横の力 x・z と縦の力）。生き物でなければ false
    o.set(
        "knock",
        Function::new(ctx.clone(), |rid: f64, x: f64, z: f64, up: f64| -> bool {
            with_w(|w| {
                let r = rid as u64;
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    m.script_knock(x as f32, z as f32, up as f32);
                    return true;
                }
                let Some((c, s)) = sess_by_rid(w, r) else { return false };
                // 人も横は 0.4 倍（BDS 1.26.70.3 の模擬プレイヤー 12/22: (1, 0.4) で 横 0.4・縦 0.4）
                let k = 0.4 * (1.0 - crate::game::combat::kb_resist(s, w.shared)).max(0.0);
                let p = crate::proto::packets::set_actor_motion(r, [x as f32 * k, up as f32, z as f32 * k], 0);
                w.out.push(c, p);
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    // 倒す（kill）・消す（remove）。op 0 = kill、1 = remove
    o.set(
        "ekill",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64, op: f64| -> bool {
            with_w(|w| {
                let r = rid as u64;
                if w.ents.mobs.list.contains_key(&r) {
                    if op as i32 == 1 {
                        let sh = w.shared;
                        w.ents.mobs.remove(sh, r, w.out);
                        return true;
                    }
                    return crate::script::events::nested(&c, || crate::game::mobs::kill(w.ents, r));
                }
                if w.ents.items.contains_key(&r) {
                    w.ents.items.remove(&r);
                    crate::script::events::owner_gone(r);
                    let p = crate::proto::packets::remove_actor(r as i64);
                    w.broadcast(&p);
                    return true;
                }
                if w.ents.proj(r).is_some() {
                    return crate::script::events::nested(&c, || w.ents.proj_remove(w.sessions, w.out, r, op as i32 != 1));
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                if op as i32 == 1 {
                    return false;
                }
                let s = w.sessions.get_mut(&c).unwrap();
                s.damage(w.shared, f32::MAX / 4.0, "death.attack.generic") > 0.0
            })
            .unwrap_or(false)
        })?,
    )?;
    // server-net の packetReceive で見張るパケット（名前）
    o.set("net_watch", Function::new(ctx.clone(), |name: String| -> bool { crate::script::events::net_watch(&name) })?)?;
    // 飛び道具の撃った者 → [Entity.id, プレイヤーなら 1]（いなければ ""）
    o.set(
        "proj_owner",
        Function::new(ctx.clone(), |rid: f64| -> String {
            with_w(|w| {
                let p = w.ents.proj(rid as u64)?;
                if let Some(c) = p.owner_conn {
                    let r = w.sessions.get(&c)?.runtime_id;
                    let id = st(|s| s.id_of.get(&r).cloned()).flatten()?;
                    return Some(serde_json::json!([id, 1]).to_string());
                }
                p.owner_mob.map(|m| serde_json::json!([m.to_string(), 0]).to_string())
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // 飛び道具の撃った者を変える（owner の Entity.id。"" で無しに）
    o.set(
        "proj_set_owner",
        Function::new(ctx.clone(), |rid: f64, owner: String| -> bool {
            with_w(|w| {
                let r = rid as u64;
                match target(w, &owner) {
                    Some(Ent::Player(c)) => {
                        let s = &w.sessions[&c];
                        let who = (c, s.runtime_id, s.identity.display_name.clone());
                        w.ents.mobs.proj_set_owner(r, Some(who), None)
                    }
                    Some(Ent::Mob(m)) => {
                        let id = w.ents.mobs.list[&m].def().id.clone();
                        w.ents.mobs.proj_set_owner(r, None, Some((m, id)))
                    }
                    _ => w.ents.mobs.proj_set_owner(r, None, None),
                }
            })
            .unwrap_or(false)
        })?,
    )?;
    // 名札・体力を書く（Entity.nameTag=・EntityHealthComponent.setCurrentValue）
    o.set(
        "eset2",
        Function::new(ctx.clone(), |rid: f64, field: String, num: f64, text: String| -> bool { with_w(|w| set_field(w, rid as u64, &field, num, text)).unwrap_or(false) })?,
    )?;
    // モブの家族（type_family）・乗っている人・落ちている物の中身（JSON）
    o.set(
        "einfo",
        Function::new(ctx.clone(), |rid: f64, what: String| -> String {
            with_w(|w| {
                let r = rid as u64;
                match what.as_str() {
                    "families" => {
                        let f: Vec<String> = match w.ents.mobs.list.get(&r) {
                            Some(m) => m.families(),
                            None if sess_by_rid(w, r).is_some() => vec!["player".into(), "mob".into()],
                            None => vec![],
                        };
                        serde_json::to_string(&f).unwrap_or_default()
                    }
                    "riders" => {
                        let Some(m) = w.ents.mobs.list.get(&r) else { return "[]".into() };
                        let ids: Vec<String> = m
                            .people()
                            .map(|x| x.0)
                            .filter_map(|c| w.sessions.get(&c).and_then(|s| st(|x| x.id_of.get(&s.runtime_id).cloned()).flatten()))
                            .collect();
                        serde_json::to_string(&ids).unwrap_or_default()
                    }
                    "item" => w.ents.items.get(&r).map(|i| super::inventory::item_json(w, &i.stack).to_string()).unwrap_or_default(),
                    // 当たりの箱 [幅, 高さ]（モブは collision_box × 大きさ。人 0.6×1.8・落ちている物と飛び道具 0.25）
                    "size" => {
                        let (wd, ht) = match w.ents.mobs.list.get(&r) {
                            // シュルカーはくっついたマスの箱（BDS 1.26.70.3: 1 × 0.98）
                            Some(m) if m.def().id == crate::game::mobs::shulker::ID => (1.0, 0.98),
                            Some(m) => m.size(),
                            None if sess_by_rid(w, r).is_some() => (0.6, 1.8),
                            None => w.ents.proj(r).map(|p| p.body()).unwrap_or((0.25, 0.25)),
                        };
                        format!("[{wd},{ht}]")
                    }
                    _ => String::new(),
                }
            })
            .unwrap_or_default()
        })?,
    )?;
    // 視線の先のブロック: 目・向きから maxDist まで。flags 1 = 液体も 2 = 通れる物も。{d,p,t,s,face,fl} の JSON か ""
    o.set(
        "view_hit",
        Function::new(ctx.clone(), |rid: f64, max: f64, flags: f64| -> String {
            with_w(|w| view_hit(w, rid as u64, max, flags as u32)).flatten().unwrap_or_default()
        })?,
    )?;
    Ok(())
}

/// 名札・体力・火を書く（eset・eset2 から）
fn set_field(w: &mut W, r: u64, field: &str, num: f64, text: String) -> bool {
        match field {
            "nametag" => {
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    m.name = (!text.is_empty()).then_some(text);
                    m.meta_dirty = true;
                    return true;
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                player_nametag(w, c, r, text);
                true
            }
            // 移動の速さ（EntityMovementComponent.setCurrentValue。モブだけ。見ている人へ UpdateAttributes）
            "speed" => {
                let Some(m) = w.ents.mobs.list.get_mut(&r) else { return false };
                if !num.is_finite() {
                    return false;
                }
                let v = (num as f32).max(0.0);
                m.move_speed = Some(v);
                let p = m.speed_packet(v);
                for &c in &m.viewers {
                    w.out.push(c, &p);
                }
                true
            }
            "health" => {
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    if num <= 0.0 {
                        m.health = 0.0;
                    } else {
                        // 上限はその個体の最大（体力増強・馬の仲間。前は種類の体力で切っていて、体力増強の牛に 150 を入れても 10 だった）
                        m.health = (num as f32).min(m.max_hp().max(1.0));
                    }
                    return true;
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                if num <= 0.0 {
                    s.damage(w.shared, f32::MAX / 4.0, "death.attack.generic");
                } else {
                    crate::game::survival::set_health(s, num as f32);
                }
                true
            }
            "onfire" => {
                let t = num as i32;
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    m.fire_ticks = t;
                    m.meta_dirty = true;
                    return true;
                }
                // 矢: 火の矢になる（12/22 BDS: setOnFire した矢は焚き火・TNT に火をつける）
                if let Some(a) = w.ents.mobs.arrows.get_mut(&r) {
                    a.ex.flame = t > 0;
                    return true;
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                if t <= 0 {
                    s.body.fire_ticks = 0;
                } else {
                    crate::game::survival::set_on_fire(s, t);
                }
                true
            }
            "sneak" => {
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                s.body.sneaking = num != 0.0;
                s.body.mark_all_dirty();
                true
            }
            // 速さ（minecraft:movement の setCurrentValue）。プレイヤーは値そのもの、モブは種類の速さに対する比で持つ（effects.move_base）
            // 経験値（Player.resetLevel・addLevels・addExperience）
            "xp_reset" | "xp_levels" | "xp_add" => {
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                match field {
                    "xp_reset" => s.script_reset_level(),
                    "xp_levels" => s.script_add_levels(num as i32),
                    _ => s.script_add_experience(num as i32),
                }
                true
            }
            "movement" => {
                let v = (num as f32).max(0.0);
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    let base = m.def().speed.max(0.0001);
                    m.effects.move_base = Some(0.1 * v / base);
                    return true;
                }
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                s.body.effects.move_set = Some(v);
                let p = crate::game::survival::all_attributes(s);
                s.queue(p);
                true
            }
            // 水中・溶岩の中の速さ（プレイヤーだけ。動くのはクライアントなので属性を送る）。text は属性の名前
            "attr" => {
                // モブ: BDS は true を返して値が変わる（12/8 ent-probe）。karo は値を JS 側で覚えるだけで、モブの溶岩・水の中の動きには効かせていない
                let Some((c, _)) = sess_by_rid(w, r) else {
                    return w.ents.mobs.list.contains_key(&r) && matches!(text.as_str(), "minecraft:underwater_movement" | "minecraft:lava_movement");
                };
                if !matches!(text.as_str(), "minecraft:underwater_movement" | "minecraft:lava_movement") {
                    return false;
                }
                let s = w.sessions.get_mut(&c).unwrap();
                let v = (num as f32).max(0.0);
                let p = crate::proto::packets::update_attributes(s.runtime_id, &[crate::proto::packets::Attr { name: if text == "minecraft:lava_movement" { "minecraft:lava_movement" } else { "minecraft:underwater_movement" }, min: 0.0, max: f32::MAX, value: v, default: 0.02 }], s.tick);
                s.queue(p);
                true
            }
            "food" | "saturation" | "exhaustion" => {
                let Some((c, _)) = sess_by_rid(w, r) else { return false };
                let s = w.sessions.get_mut(&c).unwrap();
                let b = &mut s.body;
                match field {
                    "food" => b.food = (num as i32).clamp(0, 20),
                    "saturation" => b.saturation = (num as f32).clamp(0.0, b.food as f32),
                    _ => b.exhaustion = (num as f32).clamp(0.0, 40.0),
                }
                b.mark_all_dirty();
                true
            }
            _ => {
                missing(&format!("Entity.{field}="));
                false
            }
        }
}

fn cause_snake(c: &str) -> &'static str {
    match c {
        "entityAttack" => "entity_attack",
        "projectile" => "projectile",
        "fire" => "fire",
        "fireTick" => "fire_tick",
        "lava" => "lava",
        "fall" => "fall",
        "magic" => "magic",
        "wither" => "wither",
        "void" => "void",
        "drowning" => "drowning",
        "thorns" => "thorns",
        "lightning" => "lightning",
        "entityExplosion" => "entity_explosion",
        "blockExplosion" => "block_explosion",
        "contact" => "contact",
        "suffocation" => "suffocation",
        "starve" => "starve",
        "freezing" => "freezing",
        "selfDestruct" => "self_destruct",
        "none" => "none",
        // 防具で減る・減らない、火の効かないモブにマグマが効かない、を分けるため本当の名前で渡す（前はここから下が全部 override だった。
        // BDS 1.26.70.3 で 36 種 × 90 種のモブを比べた 12/22）
        "anvil" => "anvil",
        "campfire" => "campfire",
        "charging" => "charging",
        "fallingBlock" => "falling_block",
        "fireworks" => "fireworks",
        "flyIntoWall" => "fly_into_wall",
        "maceSmash" => "mace_smash",
        "magma" => "magma",
        "piston" => "piston",
        "ramAttack" => "ram_attack",
        "sonicBoom" => "sonic_boom",
        "soulCampfire" => "soul_campfire",
        "stalactite" => "stalactite",
        "stalagmite" => "stalagmite",
        "temperature" => "temperature",
        _ => "override",
    }
}

fn script_cause(c: &str) -> &'static str {
    crate::script::events::CAUSES.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or("none")
}

/// EntityDamageCause の名前（決まった文字列にする。知らない名前は none）
fn cause_name(c: &str) -> &'static str {
    crate::script::events::CAUSES.iter().find(|x| x.0 == c).map(|x| x.0).unwrap_or("none")
}

/// 視線の先のブロック（0.05 ずつ進めて、入ったブロックを順に見る）
fn view_hit(w: &W, rid: u64, max: f64, flags: u32) -> Option<String> {
    let (dim, eye, rot) = if let Some(m) = w.ents.mobs.list.get(&rid) {
        (m.dim, [m.pos[0] as f64, (m.pos[1] + m.head()) as f64, m.pos[2] as f64], [m.pitch, m.yaw])
    } else {
        let (_, s) = sess_by_rid(w, rid)?;
        (s.dim, [s.position[0] as f64, s.position[1] as f64, s.position[2] as f64], [s.pitch, s.yaw])
    };
    let (p, y) = ((rot[0] as f64).to_radians(), (rot[1] as f64).to_radians());
    let dir = [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let sh = w.shared;
    let wd = sh.world_in(dim)?;
    let step = 0.05;
    let n = ((max.clamp(0.0, 64.0)) / step) as i32;
    let mut last = [i32::MIN; 3];
    for i in 0..=n {
        let t = i as f64 * step;
        let q = [eye[0] + dir[0] * t, eye[1] + dir[1] * t, eye[2] + dir[2] * t];
        let bp = [q[0].floor() as i32, q[1].floor() as i32, q[2].floor() as i32];
        if bp == last {
            continue;
        }
        let prev = last;
        last = bp;
        let rid_b = wd.block_at(bp, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
        if rid_b == sh.air {
            continue;
        }
        let liquid = matches!(sh.body.kinds.get(&rid_b), Some(crate::game::survival::Kind::Water(_) | crate::game::survival::Kind::Lava));
        if liquid && flags & 1 == 0 {
            continue;
        }
        let passable = !liquid && sh.tables.blocks.get(&rid_b).is_some_and(|b| b.boxes.is_empty());
        if passable && flags & 2 == 0 {
            continue;
        }
        let b = sh.blocks.by_hash(rid_b)?;
        // 入ってきた面（前のブロックとの違い）。0 下 1 上 2 北 3 南 4 西 5 東
        let face = if prev[0] == i32::MIN {
            1
        } else if prev[1] < bp[1] {
            0
        } else if prev[1] > bp[1] {
            1
        } else if prev[2] < bp[2] {
            2
        } else if prev[2] > bp[2] {
            3
        } else if prev[0] < bp[0] {
            4
        } else {
            5
        };
        let fl = [q[0] - bp[0] as f64, q[1] - bp[1] as f64, q[2] - bp[2] as f64];
        return Some(serde_json::json!({ "d": dim, "p": bp, "r": rid_b, "t": b.name, "s": states_json(&b.states), "face": face, "fl": fl, "dist": t }).to_string());
    }
    None
}

thread_local! {
    /// スクリプトが変えたプレイヤーの名札（runtime id → 名前）。空にすると元の名前へ
    static NAMETAGS: std::cell::RefCell<std::collections::HashMap<u64, String>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// 名札（メタデータの 4 番・文字）だけの SetActorData
fn nametag_pk(rid: u64, name: &str) -> Vec<u8> {
    crate::proto::packets::packet(crate::proto::packets::id5::SET_ACTOR_DATA, |w| {
        w.varu64(rid);
        w.varu32(1);
        // 型は varu32 のあとに同じ値の u8（packets.rs の write_player_metadata_with と同じ）
        w.varu32(4).varu32(4).u8(4);
        w.string(name);
        w.varu32(0).varu32(0); // entity properties
        w.varu64(0);
    })
}

/// Player.nameTag = …（ほかの人の見える名札。自分には見えない）。空なら元の名前へ戻す
fn player_nametag(w: &mut W, conn: ConnId, rid: u64, text: String) {
    let Some(me) = w.sessions.get(&conn) else { return };
    let shown = if text.is_empty() { me.identity.display_name.clone() } else { text.clone() };
    let dim = me.dim;
    NAMETAGS.with(|m| {
        let mut m = m.borrow_mut();
        if text.is_empty() {
            m.remove(&rid);
        } else {
            m.insert(rid, text);
        }
    });
    let p = nametag_pk(rid, &shown);
    let lobby = true; // BDS は本人にも送る（前は KARO_BDS_ENHANCER=1 のときだけ。12/8 いつもに）
    let others: Vec<ConnId> = w.sessions.iter().filter(|(c, o)| (lobby || **c != conn) && o.state == State::InGame && o.dim == dim).map(|(&c, _)| c).collect();
    for c in others {
        w.out.push(c, p.clone());
    }
}

/// 入ってきた人・出し直した人に、変えてある名札を送り直す（mod.rs の on_join / on_respawn の後の tick から）
pub(crate) fn resend_nametags(w: &mut W, to: Option<ConnId>) {
    let tags: Vec<(u64, String)> = NAMETAGS.with(|m| m.borrow().iter().map(|(k, v)| (*k, v.clone())).collect());
    if tags.is_empty() {
        return;
    }
    let targets: Vec<ConnId> = match to {
        Some(c) => vec![c],
        None => w.sessions.iter().filter(|(_, o)| o.state == State::InGame).map(|(&c, _)| c).collect(),
    };
    for (rid, name) in tags {
        let p = nametag_pk(rid, &name);
        for &c in &targets {
            if w.sessions.get(&c).is_some_and(|s| s.runtime_id != rid) {
                w.out.push(c, p.clone());
            }
        }
    }
}

/// スクリプトが変えた名札（AddPlayer に入れる。視界に入り直した人・出し直した人にも最新を見せる）
pub(crate) fn custom_nametag(rid: u64) -> Option<String> {
    NAMETAGS.try_with(|m| m.borrow().get(&rid).cloned()).ok().flatten()
}

/// 出た人の名札を忘れる
pub(crate) fn forget_nametag(rid: u64) {
    let _ = NAMETAGS.try_with(|m| m.borrow_mut().remove(&rid));
}

/// 言語の名前を統合版の形に（"ja_jp" → "ja_JP"・"zh-tw" → "zh_TW"。統合版の "ja_JP" はそのまま）
pub(crate) fn locale_bedrock(l: &str) -> String {
    match l.split_once(['_', '-']) {
        Some((a, b)) if !a.is_empty() && b.len() == 2 && b.chars().all(|c| c.is_ascii_alphabetic()) => format!("{}_{}", a.to_ascii_lowercase(), b.to_ascii_uppercase()),
        _ => l.to_string(),
    }
}

#[cfg(test)]
mod locale_tests {
    #[test]
    fn locale_forms() {
        assert_eq!(super::locale_bedrock("ja_jp"), "ja_JP");
        assert_eq!(super::locale_bedrock("ja_JP"), "ja_JP");
        assert_eq!(super::locale_bedrock("zh_tw"), "zh_TW");
        assert_eq!(super::locale_bedrock("en-gb"), "en_GB");
        assert_eq!(super::locale_bedrock("lzh"), "lzh");
        assert_eq!(super::locale_bedrock(""), "");
    }
}
