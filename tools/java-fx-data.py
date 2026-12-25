#!/usr/bin/env python3
"""Java の人へ統合版の音・パーティクルを読み替える表（src/java/fx.rs が読む）を作る。

    python3 -I tools/java-fx-data.py <bedrock-samples の resource_pack> <GeyserMC/mappings のフォルダ> <registries.sh の出力フォルダ> <出力フォルダ data/java/26.3>
    python3 -I tools/java-fx-data.py --cover <bedrock-samples の resource_pack> <出力フォルダ>   … 写る数を数える

入力:
- bedrock-samples（Mojang）の resource_pack/sounds.json・blocks.json・sounds/sound_definitions.json（定義名の全部。Geyser に無いものを埋める）: 統合版のクライアントが LevelSoundEvent（名前＋エンティティ／ブロック）から
  鳴らす音の定義名（mob.zombie.say・dig.stone など）を引く表。
- GeyserMC/mappings（MIT）の sounds.json・particles.json: Java の音 → 統合版の音の定義名（playsound_mapping）、Java の粒 → 統合版の粒。逆に引く。
- tools/java-check/registries.sh（server.jar 26.3 の BuiltInRegistries）: particle_types.tsv・sound_events.tsv（Java の番号）。

出力（すべて TSV）:
- particle_types.tsv・sound_events.tsv: そのまま写す（番号 名前）。
- fx_sounds.tsv:
    i <事象> <Java の音> <大きさ> <高さ>         … individual_event_sounds（エンティティもブロックも無いとき）
    e <エンティティ> <事象> <Java の音> <大きさ> <高さ>  … entity_sounds（minecraft: を外した名前）
    d <事象> <Java の音> <大きさ> <高さ>         … entity_sounds の defaults
    b <音の種類> <事象> <Java の音> <大きさ> <高さ>   … block_sounds と interactive_sounds（step・fall・land・jump）
    t <ブロック> <音の種類>                       … blocks.json の sound（minecraft: を外した名前）
    p <統合版の音の定義名> <Java の音>             … PlaySound（/playsound・スクリプトの playSound）の名前
  Java の音が引けないものは書かない（fx.rs は統合版の名前のまま custom で送る）。
- fx_particles.tsv: <統合版の粒の名前> <Java の粒> <数> <広がり> <速さ> <追加（block=… / color=RRGGBB / scale=… / item=…）>
  手で書いた表（下の PARTICLES）を先に、足りないものを Geyser の逆引きで埋める。
"""
import json
import re
import os
import sys


def mid(v, default=1.0):
    if v is None:
        return default
    if isinstance(v, list):
        return (float(v[0]) + float(v[-1])) / 2
    try:
        return float(v)
    except (TypeError, ValueError):
        return default


# 統合版の粒 → Java の粒（数・広がり・速さ・追加）。Earth のアドオンで使っている名前を先に（使っている回数は fx.rs の説明）
PARTICLES = [
    ("minecraft:critical_hit_emitter", "crit", 8, 0.3, 0.3, ""),
    ("minecraft:basic_crit_particle", "crit", 1, 0.0, 0.0, ""),
    ("minecraft:magic_critical_hit_emitter", "enchanted_hit", 8, 0.3, 0.3, ""),
    ("minecraft:white_smoke_particle", "white_smoke", 1, 0.0, 0.0, ""),
    ("minecraft:basic_smoke_particle", "smoke", 1, 0.0, 0.0, ""),
    ("minecraft:campfire_smoke_particle", "campfire_cosy_smoke", 1, 0.0, 0.0, ""),
    ("minecraft:campfire_tall_smoke_particle", "campfire_signal_smoke", 1, 0.0, 0.0, ""),
    ("minecraft:falling_dust_gravel_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:gravel"),
    ("minecraft:falling_dust_sand_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:sand"),
    ("minecraft:falling_dust_red_sand_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:red_sand"),
    ("minecraft:falling_dust_top_snow_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:snow"),
    ("minecraft:falling_dust_scaffolding_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:scaffolding"),
    ("minecraft:falling_dust_dragon_egg_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:dragon_egg"),
    ("minecraft:falling_dust_concrete_powder_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:white_concrete_powder"),
    ("minecraft:falling_dust", "falling_dust", 1, 0.0, 0.0, "block=minecraft:sand"),
    ("minecraft:falling_border_dust_particle", "falling_dust", 1, 0.0, 0.0, "block=minecraft:sand"),
    ("minecraft:soul_particle", "soul", 1, 0.0, 0.0, ""),
    ("minecraft:sculk_soul_particle", "sculk_soul", 1, 0.0, 0.0, ""),
    ("minecraft:snowflake_particle", "snowflake", 1, 0.0, 0.0, ""),
    ("minecraft:basic_flame_particle", "flame", 1, 0.0, 0.0, ""),
    ("minecraft:mobflame_single", "flame", 1, 0.0, 0.0, ""),
    ("minecraft:small_flame_particle", "small_flame", 1, 0.0, 0.0, ""),
    ("minecraft:candle_flame_particle", "small_flame", 1, 0.0, 0.0, ""),
    ("minecraft:blue_flame_particle", "soul_fire_flame", 1, 0.0, 0.0, ""),
    ("minecraft:small_soul_fire_flame", "soul_fire_flame", 1, 0.0, 0.0, ""),
    ("minecraft:green_flame_particle", "copper_fire_flame", 1, 0.0, 0.0, ""),
    ("minecraft:colored_flame_particle", "flame", 1, 0.0, 0.0, ""),
    ("minecraft:lava_particle", "lava", 1, 0.0, 0.0, ""),
    ("minecraft:endrod", "end_rod", 1, 0.0, 0.0, ""),
    ("minecraft:electric_spark_particle", "electric_spark", 1, 0.0, 0.0, ""),
    ("minecraft:oozing_emitter", "item_slime", 6, 0.4, 0.0, ""),
    ("minecraft:glow_particle", "glow", 1, 0.0, 0.0, ""),
    ("minecraft:redstone_ore_dust_particle", "dust", 1, 0.0, 0.0, "color=ff0000,scale=1"),
    ("minecraft:redstone_wire_dust_particle", "dust", 1, 0.0, 0.0, "color=ff0000,scale=1"),
    ("minecraft:redstone_repeater_dust_particle", "dust", 1, 0.0, 0.0, "color=ff0000,scale=1"),
    ("minecraft:redstone_torch_dust_particle", "dust", 1, 0.0, 0.0, "color=ff0000,scale=1"),
    ("minecraft:obsidian_glow_dust_particle", "dust", 1, 0.0, 0.0, "color=8000ff,scale=1"),
    ("minecraft:wind_charged_emitter", "small_gust", 1, 0.0, 0.0, ""),
    ("minecraft:wind_explosion_emitter", "gust_emitter_small", 1, 0.0, 0.0, ""),
    ("minecraft:breeze_wind_explosion_emitter", "gust_emitter_large", 1, 0.0, 0.0, ""),
    ("minecraft:large_explosion", "explosion", 1, 0.0, 0.0, ""),
    ("minecraft:huge_explosion_emitter", "explosion_emitter", 1, 0.0, 0.0, ""),
    ("minecraft:huge_explosion_lab_misc_emitter", "explosion_emitter", 1, 0.0, 0.0, ""),
    ("minecraft:explosion_manual", "poof", 1, 0.0, 0.0, ""),
    ("minecraft:portal_reverse_particle", "reverse_portal", 1, 0.0, 0.0, ""),
    ("minecraft:portal_directional", "portal", 4, 0.3, 0.3, ""),
    ("minecraft:basic_portal_particle", "portal", 1, 0.0, 0.0, ""),
    ("minecraft:mob_portal", "portal", 8, 0.3, 0.5, ""),
    ("minecraft:water_drip_particle", "dripping_water", 1, 0.0, 0.0, ""),
    ("minecraft:stalactite_water_drip_particle", "dripping_dripstone_water", 1, 0.0, 0.0, ""),
    ("minecraft:lava_drip_particle", "dripping_lava", 1, 0.0, 0.0, ""),
    ("minecraft:totem_particle", "totem_of_undying", 1, 0.0, 0.0, ""),
    ("minecraft:phantom_trail_particle", "white_ash", 1, 0.0, 0.0, ""),
    ("minecraft:villager_angry", "angry_villager", 1, 0.0, 0.0, ""),
    ("minecraft:villager_happy", "happy_villager", 1, 0.0, 0.0, ""),
    ("minecraft:noxious_gas_particle", "noxious_gas", 1, 0.0, 0.0, ""),
    ("minecraft:enchanting_table_particle", "enchant", 1, 0.0, 0.0, ""),
    ("minecraft:knockback_roar_particle", "poof", 6, 0.5, 0.1, ""),
    ("minecraft:water_evaporation_bucket_emitter", "cloud", 6, 0.3, 0.02, ""),
    ("minecraft:ice_evaporation_emitter", "cloud", 4, 0.3, 0.02, ""),
    ("minecraft:water_evaporation_actor_emitter", "large_smoke", 4, 0.3, 0.02, ""),
    ("minecraft:weaving_emitter", "item_cobweb", 6, 0.3, 0.0, ""),
    ("minecraft:witchspell_emitter", "witch", 6, 0.3, 0.0, ""),
    ("minecraft:evoker_spell", "witch", 6, 0.3, 0.0, ""),
    ("minecraft:mobspell_emitter", "entity_effect", 6, 0.3, 0.0, "color=8080ff"),
    ("minecraft:splash_spell_emitter", "effect", 12, 0.6, 0.1, "color=385dc6"),
    ("minecraft:crop_growth_emitter", "happy_villager", 10, 0.4, 0.0, ""),
    ("minecraft:crop_growth_area_emitter", "happy_villager", 20, 1.2, 0.0, ""),
    ("minecraft:wax_particle", "wax_on", 1, 0.0, 0.0, ""),
    ("minecraft:squid_flee_particle", "squid_ink", 1, 0.0, 0.0, ""),
    ("minecraft:squid_ink_bubble", "squid_ink", 1, 0.0, 0.0, ""),
    ("minecraft:pale_oak_leaves_particle", "pale_oak_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:cherry_leaves_particle", "cherry_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:yellow_poplar_leaves_particle", "yellow_poplar_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:orange_poplar_leaves_particle", "orange_poplar_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:red_poplar_leaves_particle", "red_poplar_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:sparkler_emitter", "firework", 4, 0.1, 0.05, ""),
    ("minecraft:raid_omen_emitter", "raid_omen", 6, 0.4, 0.0, ""),
    ("minecraft:trial_omen_emitter", "trial_omen", 6, 0.4, 0.0, ""),
    ("minecraft:firefly_particle", "firefly", 1, 0.0, 0.0, ""),
    ("minecraft:spore_blossom_shower_particle", "falling_spore_blossom", 1, 0.0, 0.0, ""),
    ("minecraft:sculk_charge_pop_particle", "sculk_charge_pop", 1, 0.0, 0.0, ""),
    ("minecraft:mycelium_dust_particle", "mycelium", 1, 0.0, 0.0, ""),
    ("minecraft:sonic_explosion", "sonic_boom", 1, 0.0, 0.0, ""),
    ("minecraft:dragon_breath_trail", "dragon_breath", 1, 0.0, 0.0, "power=1"),
    ("minecraft:dragon_breath_lingering", "dragon_breath", 4, 0.5, 0.0, "power=1"),
    ("minecraft:shriek_particle", "shriek", 1, 0.0, 0.0, "delay=0"),
    ("minecraft:evocation_fang_particle", "crit", 4, 0.3, 0.0, ""),
    ("minecraft:heart_particle", "heart", 1, 0.0, 0.0, ""),
    ("minecraft:note_particle", "note", 1, 0.0, 0.0, ""),
    ("minecraft:llama_spit_smoke", "spit", 1, 0.0, 0.0, ""),
    ("minecraft:infested_emitter", "infested", 6, 0.3, 0.0, ""),
    ("minecraft:wither_boss_invulnerable", "entity_effect", 6, 0.5, 0.0, "color=7f7fff"),
    ("minecraft:bleach", "entity_effect", 4, 0.3, 0.0, "color=ffffff"),
    ("minecraft:dust_plume", "dust_plume", 1, 0.0, 0.0, ""),
    ("minecraft:glow_particle_manual", "glow", 1, 0.0, 0.0, ""),
    ("minecraft:basic_bubble_particle", "bubble", 1, 0.0, 0.0, ""),
    ("minecraft:basic_bubble_particle_manual", "bubble", 1, 0.0, 0.0, ""),
    ("minecraft:water_splash_particle", "splash", 1, 0.0, 0.0, ""),
    ("minecraft:water_splash_particle_manual", "splash", 1, 0.0, 0.0, ""),
    ("minecraft:rain_splash_particle", "rain", 1, 0.0, 0.0, ""),
    ("minecraft:ink_emitter", "squid_ink", 6, 0.3, 0.05, ""),
    ("minecraft:totem_manual", "totem_of_undying", 1, 0.0, 0.0, ""),
    ("minecraft:arrow_spell_emitter", "entity_effect", 1, 0.0, 0.0, "color=ffffff"),
    ("minecraft:balloon_gas_particle", "cloud", 1, 0.0, 0.0, ""),
    ("minecraft:block_destruct", "poof", 4, 0.3, 0.0, ""),
    ("minecraft:death_explosion_emitter", "poof", 10, 0.3, 0.02, ""),
    ("minecraft:egg_destroy_emitter", "item_snowball", 6, 0.2, 0.05, ""),
    ("minecraft:snowball_poof", "item_snowball", 6, 0.2, 0.05, ""),
    ("minecraft:knockback_roar_particle", "poof", 6, 0.5, 0.1, ""),
    ("minecraft:cauldron_explosion_emitter", "explosion", 1, 0.0, 0.0, ""),
    ("minecraft:dragon_death_explosion_emitter", "explosion_emitter", 1, 0.0, 0.0, ""),
    ("minecraft:dragon_destroy_block", "explosion", 1, 0.0, 0.0, ""),
    ("minecraft:dragon_dying_explosion", "explosion", 1, 0.0, 0.0, ""),
    ("minecraft:eyeofender_death_explode_particle", "portal", 20, 0.3, 0.3, ""),
    ("minecraft:mob_block_spawn_emitter", "poof", 10, 0.4, 0.02, ""),
    ("minecraft:enchanting_table_particle", "enchant", 1, 0.0, 0.0, ""),
    ("minecraft:conduit_particle", "nautilus", 1, 0.0, 0.0, ""),
    ("minecraft:conduit_attack_emitter", "nautilus", 6, 0.3, 0.0, ""),
    ("minecraft:honey_drip_particle", "dripping_honey", 1, 0.0, 0.0, ""),
    ("minecraft:nectar_drip_particle", "falling_nectar", 1, 0.0, 0.0, ""),
    ("minecraft:obsidian_tear_particle", "dripping_obsidian_tear", 1, 0.0, 0.0, ""),
    ("minecraft:stalactite_lava_drip_particle", "dripping_dripstone_lava", 1, 0.0, 0.0, ""),
    ("minecraft:sculk_sensor_redstone_particle", "dust", 1, 0.0, 0.0, "color=0f9cc2,scale=1"),
    ("minecraft:vibration_signal", "sculk_charge_pop", 1, 0.0, 0.0, ""),
    ("minecraft:ominous_spawning_particle", "ominous_spawning", 1, 0.0, 0.0, ""),
    ("minecraft:trial_spawner_detection", "trial_spawner_detection", 1, 0.0, 0.0, ""),
    ("minecraft:trial_spawner_detection_ominous", "trial_spawner_detection_ominous", 1, 0.0, 0.0, ""),
    ("minecraft:vault_connection_particle", "vault_connection", 1, 0.0, 0.0, ""),
    ("minecraft:smash_ground_particle", "dust_pillar", 1, 0.0, 0.0, "block=minecraft:stone"),
    ("minecraft:creaking_crumble_body", "block_crumble", 1, 0.0, 0.0, "block=minecraft:pale_oak_wood"),
    ("minecraft:sneeze", "sneeze", 1, 0.0, 0.0, ""),
    ("minecraft:stunned_emitter", "crit", 4, 0.3, 0.0, ""),
    ("minecraft:fish_hook_particle", "fishing", 1, 0.0, 0.0, ""),
    ("minecraft:fish_pos_particle", "fishing", 1, 0.0, 0.0, ""),
    ("minecraft:water_wake_particle", "fishing", 1, 0.0, 0.0, ""),
    ("minecraft:dolphin_move_particle", "dolphin", 1, 0.0, 0.0, ""),
    ("minecraft:bubble_column_up_particle", "bubble_column_up", 1, 0.0, 0.0, ""),
    ("minecraft:bubble_column_down_particle", "current_down", 1, 0.0, 0.0, ""),
    ("minecraft:bubble_column_bubble", "bubble_pop", 1, 0.0, 0.0, ""),
    ("minecraft:underwater_torch_particle", "bubble", 1, 0.0, 0.0, ""),
    ("minecraft:silverfish_grief_emitter", "poof", 6, 0.3, 0.0, ""),
    ("minecraft:spore_blossom_ambient_particle", "spore_blossom_air", 1, 0.0, 0.0, ""),
    ("minecraft:warped_spore_particle", "warped_spore", 1, 0.0, 0.0, ""),
    ("minecraft:crimson_spore_particle", "crimson_spore", 1, 0.0, 0.0, ""),
    ("minecraft:white_ash_particle", "white_ash", 1, 0.0, 0.0, ""),
    ("minecraft:ash_particle", "ash", 1, 0.0, 0.0, ""),
    ("minecraft:portal_east_west", "portal", 1, 0.0, 0.0, ""),
    ("minecraft:portal_north_south", "portal", 1, 0.0, 0.0, ""),
    ("minecraft:wax_on_particle", "wax_on", 1, 0.0, 0.0, ""),
    ("minecraft:wax_off_particle", "wax_off", 1, 0.0, 0.0, ""),
    ("minecraft:scrape_particle", "scrape", 1, 0.0, 0.0, ""),
    ("minecraft:electric_spark_particle", "electric_spark", 1, 0.0, 0.0, ""),
    ("minecraft:cherry_leaves_particle", "cherry_leaves", 1, 0.0, 0.0, ""),
    ("minecraft:sulfur_bubble_particle", "sulfur_bubbles", 1, 0.0, 0.0, ""),
    ("minecraft:pause_mob_growth", "pause_mob_growth", 1, 0.0, 0.0, ""),
    ("minecraft:reset_mob_growth", "reset_mob_growth", 1, 0.0, 0.0, ""),
]


# Geyser の表に無い統合版の音の定義名 → Java の音（12/8 に数えて埋めた。tools/java-fx-data.py --cover で数える）
MANUAL = {
    "block.itemframe.add_item": "entity.item_frame.add_item",
    "block.itemframe.break": "entity.item_frame.break",
    "block.itemframe.place": "entity.item_frame.place",
    "block.itemframe.remove_item": "entity.item_frame.remove_item",
    "block.itemframe.rotate_item": "entity.item_frame.rotate_item",
    "block.click": "block.dispenser.dispense",
    "block.bowhit": "entity.arrow.hit",
    "block.mob_spawner.place": "block.spawner.place",
    "block.scaffolding.climb": "block.scaffolding.step",
    "block.sweet_berry_bush.pick": "block.sweet_berry_bush.pick_berries",
    "block.resin.hit": "block.resin.step",
    "block.shelf.open": "block.shelf.activate",
    "block.poplar_leaves.jump": "block.grass.step",
    "block.poplar_leaves.land": "block.grass.fall",
    "block.weeping_vines.jump": "block.weeping_vines.step",
    "block.weeping_vines.land": "block.weeping_vines.fall",
    "block.weeping_vines.use": "block.weeping_vines.step",
    "block.straw_bed.jump": "block.grass.step",
    "block.straw_bed.land": "block.grass.fall",
    "block.shelf_mushroom.land": "block.shelf_mushroom.fall",
    "brush_completed.suspicious_gravel": "item.brush.brushing.gravel.complete",
    "brush_completed.suspicious_sand": "item.brush.brushing.sand.complete",
    "insert_enchanted.chiseled_bookshelf": "block.chiseled_bookshelf.insert.enchanted",
    "pickup_enchanted.chiseled_bookshelf": "block.chiseled_bookshelf.pickup.enchanted",
    "crafter.disable_slot": "block.crafter.fail",
    "cauldron.fillwater": "item.bucket.empty",
    "cauldron.takewater": "item.bucket.fill",
    "cauldron.fillpotion": "item.bottle.empty",
    "cauldron.takepotion": "item.bottle.fill",
    "cauldron.adddye": "entity.generic.splash",
    "cauldron.dyearmor": "entity.generic.splash",
    "cauldron.cleanarmor": "entity.generic.splash",
    "cauldron.cleanbanner": "entity.generic.splash",
    "cauldron.explode": "entity.generic.explode",
    "hit.coral": "block.coral_block.hit",
    "liquid.lavapop": "block.lava.pop",
    "note.bassattack": "block.note_block.bass",
    "random.door_close": "block.wooden_door.close",
    "random.pop2": "entity.item.pickup",
    "random.stone_click": "block.stone_button.click_on",
    "trial_spawner.place": "block.trial_spawner.place",
    "vault.place": "block.vault.place",
    "place.web": "block.cobweb.place",
    "place.slime.big": "entity.slime.squish",
    "item.spear.attack_miss": "item.spear.attack",
    "item.wooden_spear.attack_miss": "item.spear_wood.attack",
    "item.wooden_spear.attack_hit": "item.spear_wood.hit",
    "item.wooden_spear.hit": "item.spear_wood.hit",
    "item.wooden_spear.use": "item.spear_wood.use",
    "ambient.underwater.additions": "ambient.underwater.loop.additions",
    "mob.baby_wolf.bark": "entity.baby_wolf.ambient",
    "mob.baby_wolf.shake": "entity.wolf.shake",
    "mob.cat.beg": "entity.cat.beg_for_food",
    "mob.dolphin.blowhole": "entity.dolphin.ambient_water",
    "mob.dolphin.idle": "entity.dolphin.ambient",
    "mob.fish.death": "entity.cod.death",
    "mob.fish.flop": "entity.cod.flop",
    "mob.fish.hurt": "entity.cod.hurt",
    "mob.ghast.fireball": "entity.ghast.shoot",
    "mob.hoglin.howl": "entity.hoglin.angry",
    "mob.horse.skeleton.hit": "entity.skeleton_horse.hurt",
    "mob.panda_baby.idle": "entity.panda.ambient",
    "mob.pig.boost": "entity.pig.saddle",
    "mob.shulker.close.hurt": "entity.shulker.hurt_closed",
    "mob.slime.big": "entity.slime.squish",
    "mob.strider.tempt": "entity.strider.happy",
    "mob.zombie.woodbreak": "entity.zombie.break_wooden_door",
    "mob.parrot.imitate_creaking": "entity.parrot.imitate.creaking",
    "mob.nautilus.saddle": "item.nautilus_saddle_equip",
    "mob.nautilus.nautilus_saddle": "item.nautilus_saddle_equip",
    "mob.nautilus.saddle_underwater": "item.nautilus_saddle_underwater_equip",
    # Java のオウムはまねしなくなった（音が無い）ので、そのモブの声にする（統合版も高くしたそのモブの声）
    "imitate.fuse": "entity.parrot.imitate.creeper",
    "mob.imitate.endermen": "entity.enderman.ambient",
    "mob.imitate.happy_ghast": "entity.happy_ghast.ambient",
    "mob.imitate.polarbear": "entity.polar_bear.ambient",
    "mob.imitate.wolf": "entity.wolf.ambient",
    "mob.imitate.zombiepig": "entity.zombified_piglin.ambient",
    "music.game.nether": "music.nether.nether_wastes",
    "music.game.soulsand_valley": "music.nether.soul_sand_valley",
    "music.overworld.swamp_music": "music.overworld.swamp",
    "music.overworld.jungle_edge": "music.overworld.sparse_jungle",
}
# オウムのまね（統合版の mob.imitate.<名前> → Java の entity.parrot.imitate.<名前>）で名前が違うもの
IMITATE = {"enderdragon": "ender_dragon", "endermen": "enderman", "evocation_illager": "evoker", "magmacube": "magma_cube",
           "polarbear": "polar_bear", "zombiepig": "zombified_piglin"}


def fill_missing(inv, js, rp):
    """Geyser の表に無い統合版の音の定義名を埋める。
    jump/land/use/place.<種類> は、同じ種類の step.<種類> が写る Java の block.<Y>.step から block.<Y>.step/fall/place を引く。"""
    path = os.path.join(rp, "sounds", "sound_definitions.json")
    if not os.path.exists(path):
        return
    defs = json.load(open(path))["sound_definitions"]
    step = {pm[5:]: j[:-5] for pm, j in inv.items() if pm.startswith("step.") and j.startswith("block.") and j.endswith(".step")}
    want = {"jump": ("step",), "land": ("fall", "step"), "use": ("step",), "place": ("place", "step")}

    def put(pm, j):
        if pm not in inv and j in js:
            inv[pm] = j
            return True
        return False

    for pm in sorted(defs):
        if pm in inv:
            continue
        if pm in MANUAL:
            if not put(pm, MANUAL[pm]):
                print(f"Java に無い音: {MANUAL[pm]}（{pm}）", file=sys.stderr)
            continue
        kind, _, x = pm.partition(".")
        if kind in want and x in step:
            any(put(pm, f"{step[x]}.{suf}") for suf in want[kind])
        elif pm.startswith("mob.imitate."):
            put(pm, "entity.parrot.imitate." + IMITATE.get(x[8:], x[8:]))
        elif pm.startswith("music.game."):
            n = pm[11:]
            any(put(pm, f"music.{w}.{n}") for w in ("overworld", "nether"))
        elif m := re.fullmatch(r"mob\.(\w+)\.(ambient|death|hurt)\.in\.water", pm):
            put(pm, f"entity.{m[1]}.{m[2]}")


def cover(rp, out):
    """統合版の LevelSoundEvent の名前と PlaySound の定義名が、Java の音へ写るかを数える（out は作った fx_sounds.tsv のフォルダ）。"""
    rows = [l.rstrip("\n").split("\t") for l in open(os.path.join(out, "fx_sounds.tsv"))]
    inv = {r[1]: r[2] for r in rows if r[0] == "p"}
    snd = json.load(open(os.path.join(rp, "sounds.json")))
    defs = json.load(open(os.path.join(rp, "sounds", "sound_definitions.json")))["sound_definitions"]
    js = {l.rstrip("\n").split("\t")[1] for l in open(os.path.join(out, "sound_events.tsv"))}

    def ok(n):
        return n in inv or n in js

    ctx = {}

    def nm(v):
        return v if isinstance(v, str) else v.get("sound", "") if isinstance(v, dict) else ""

    for e, v in snd["individual_event_sounds"]["events"].items():
        ctx.setdefault(e, []).append(nm(v))
    es = snd["entity_sounds"]
    for e, v in es["defaults"]["events"].items():
        ctx.setdefault(e, []).append(nm(v))
    for dv in es["entities"].values():
        for e, v in dv.get("events", {}).items():
            ctx.setdefault(e, []).append(nm(v))
    for sec in (snd["block_sounds"], snd["interactive_sounds"]["block_sounds"]):
        for dv in sec.values():
            for e, v in dv.get("events", {}).items():
                ctx.setdefault(e, []).append(nm(v))
    full = part = none = silent = 0
    nl, pl = [], []
    for e in sorted(ctx):
        ss = [s for s in ctx[e] if s and s != "missing.legacyref"]  # 統合版の置き場（鳴らない）
        if not ss:
            silent += 1
            continue
        k = sum(ok(s) for s in ss)
        if k == len(ss):
            full += 1
        elif k:
            part += 1
            pl.append(f"{e}({len(ss) - k}/{len(ss)})")
        else:
            none += 1
            nl.append(e)
    print(f"LevelSoundEvent {len(ctx)} 種: 全部写る {full}・一部 {part}・写らない {none}・統合版でも鳴らない（missing.legacyref だけ）{silent}")
    print("  写らない: " + " ".join(nl))
    print("  一部（写らない数/全部）: " + " ".join(pl))
    miss = sorted(d for d in defs if not ok(d))
    print(f"PlaySound の定義名 {len(defs)}: 写る {len(defs) - len(miss)}・写らない {len(miss)}")
    print("  写らない: " + " ".join(miss))


def main():
    if sys.argv[1] == "--cover":
        cover(sys.argv[2], sys.argv[3])
        return
    rp, geyser, reg, out = sys.argv[1:5]
    os.makedirs(out, exist_ok=True)
    jp = {}
    for line in open(os.path.join(reg, "particle_types.tsv")):
        i, n = line.rstrip("\n").split("\t")
        jp[n] = int(i)
    js = {}
    for line in open(os.path.join(reg, "sound_events.tsv")):
        i, n = line.rstrip("\n").split("\t")
        js[n] = int(i)
    for f in ("particle_types.tsv", "sound_events.tsv"):
        with open(os.path.join(reg, f)) as a, open(os.path.join(out, f), "w") as b:
            b.write(a.read())

    # 統合版の音の定義名 → Java の音（Geyser の playsound_mapping を逆に）
    gs = json.load(open(os.path.join(geyser, "sounds.json")))
    # 同じ定義名を指す Java の音が多い（dig.stone ← block.stone.break・block.glass.break…）。名前の言葉がいちばん重なるものを選ぶ
    syn = {"dig": "break", "say": "ambient", "idle": "ambient", "mob": "entity", "random": "", "game": ""}

    def words(n):
        return {syn.get(w, w) for w in re.split(r"[._]", n)} - {""}

    cands = {}
    for jname, v in gs.items():
        pm = v.get("playsound_mapping")
        if pm and jname in js:
            cands.setdefault(pm, []).append(jname)
    inv = {}
    for pm, lst in cands.items():
        bw = words(pm)
        inv[pm] = min(lst, key=lambda j: (-len(bw & words(j)), len(j), j))
    # 言葉の重なりで外れるもの（手で直す）
    inv.update({
        "random.pop": "entity.item.pickup",
        "random.door_open": "block.wooden_door.open",
        "random.door_close": "block.wooden_door.close",
        "dig.grass": "block.grass.break",
        "random.chestopen": "block.chest.open",
        "random.chestclosed": "block.chest.close",
        "random.explode": "entity.generic.explode",
        "random.levelup": "entity.player.levelup",
        "random.anvil_use": "block.anvil.use",
        "leashknot.break": "item.lead.break",
    })
    # 定義名と同じ名前の Java の音（ambient.cave など）
    for jname in js:
        inv.setdefault(jname, jname)
    fill_missing(inv, js, rp)

    snd = json.load(open(os.path.join(rp, "sounds.json")))
    rows = []

    def ev(v, vol0, pit0):
        if isinstance(v, str):
            return v, vol0, pit0
        if isinstance(v, dict):
            return v.get("sound", ""), mid(v.get("volume"), vol0), mid(v.get("pitch"), pit0)
        return "", vol0, pit0

    def add(prefix, v, vol0, pit0):
        name, vol, pit = ev(v, vol0, pit0)
        if not name or name not in inv:
            return
        rows.append(prefix + [inv[name], f"{vol:g}", f"{pit:g}"])

    for e, v in sorted(snd["individual_event_sounds"]["events"].items()):
        add(["i", e], v, 1.0, 1.0)
    es = snd["entity_sounds"]
    d = es["defaults"]
    for e, v in sorted(d["events"].items()):
        add(["d", e], v, mid(d.get("volume")), mid(d.get("pitch")))
    for ent, dv in sorted(es["entities"].items()):
        for e, v in sorted(dv.get("events", {}).items()):
            add(["e", ent, e], v, mid(dv.get("volume")), mid(dv.get("pitch")))
    # 統合版には音が無く、KDS が Java の人にだけ送る事象（フグがふくらむ・しぼむ・刺す: src/game/mobs/swim.rs の puff）
    for e in ("blow_out", "blow_up", "sting"):
        rows.append(["e", "pufferfish", e, "entity.puffer_fish." + e, "1", "1"])
    for ty, dv in sorted(snd["block_sounds"].items()):
        for e, v in sorted(dv.get("events", {}).items()):
            add(["b", ty, e], v, mid(dv.get("volume")), mid(dv.get("pitch")))
    for ty, dv in sorted(snd["interactive_sounds"]["block_sounds"].items()):
        for e, v in sorted(dv.get("events", {}).items()):
            add(["b", ty, e], v, mid(dv.get("volume")), mid(dv.get("pitch")))
    blocks = json.load(open(os.path.join(rp, "blocks.json")))
    for b, v in sorted(blocks.items()):
        if isinstance(v, dict) and isinstance(v.get("sound"), str):
            rows.append(["t", b, v["sound"]])
    for pm, jname in sorted(inv.items()):
        if pm != jname:
            rows.append(["p", pm, jname])
    with open(os.path.join(out, "fx_sounds.tsv"), "w") as f:
        for r in rows:
            f.write("\t".join(r) + "\n")

    # 粒
    seen = set()
    prow = []
    for (b, j, n, sp, spd, extra) in PARTICLES:
        if b in seen:
            continue
        if j not in jp:
            print(f"Java に無い粒: {j}（{b}）", file=sys.stderr)
            continue
        seen.add(b)
        prow.append([b, j, str(n), f"{sp:g}", f"{spd:g}", extra])
    gp = json.load(open(os.path.join(geyser, "particles.json")))
    for jname, v in sorted(gp.items()):
        bid = v.get("bedrock_id")
        j = jname.split(":", 1)[1]
        if not bid or bid.startswith("geyseropt:") or bid in seen or j not in jp:
            continue
        seen.add(bid)
        prow.append([bid, j, "1", "0", "0", ""])
    with open(os.path.join(out, "fx_particles.tsv"), "w") as f:
        for r in prow:
            f.write("\t".join(r) + "\n")
    print(f"音 {len(rows)} 行・粒 {len(prow)} 行")


if __name__ == "__main__":
    main()
