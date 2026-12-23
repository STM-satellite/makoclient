use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use glam::Vec3;
use mako_physics::{ClickEnv, ClickInput, Clicker, Pick, Player};
use mako_render::first_person::{HandPose, HandStyle, HandUse};
use mako_render::objects::{arrow_direction, tnt_flash, tnt_swell};
use mako_render::player_model::display_matrix;
use mako_render::{
    ARMOUR_SLOTS, CAPE_SEGMENTS, Camera, Cape, CapeSwing, CartTilt, CloudSettings, Dimension,
    FrameContent, HandArm, HeadItem, LabelStyle, Lighting, MAP_PIXELS, MapCard, MobInstance,
    MobKind, MobLook, PlayerInstance, PlayerPose, Renderer, SkyState, StandInstance, WeatherState,
    mesh_sections,
};

use crate::app::{
    PUMPKIN, apply_video_options, block_outline, collect_cracks, load_armour, load_atlas,
    load_cloud_texture, load_gui_atlas, load_mobs, load_panorama_textures, load_shadow_texture,
    load_skins, load_sky_textures, load_weather_textures,
};
use crate::chat::Translations;
use crate::containers::ContainerUi;
use crate::demo::{
    LIGHTING_SPAWN, MODEL_SCENES, SPAWN, demo_world, lighting_world, model_spawn, models_world,
    section_positions,
};
use crate::font::BitmapFont;
use crate::game_options::{Clouds, GameOptions, SmoothLighting};
use crate::gear;
use crate::hud::{Hud, HudInfo, gui_scale};
use crate::hud_mods::{self, HudFrame, Keys, PotionLine, SprintState};
use crate::items::ItemIcons;
use crate::mobs::Mobs;
use crate::mobs::Species;
use crate::mod_menu::{ModMenu, Page as ModPage, Viewport};
use crate::mods::Mods;
use crate::net::WindowUpdate;
use crate::options_menu::{OptionsMenu, Page};
use crate::particles::{ParticleEvent, Particles};
use crate::sim::Sim;
use crate::skins::Skins;
use crate::survival::{Mode as SurvivalMode, Rng, Survival};
use crate::weather::{FANCY_RADIUS, collect_columns};
use mako_world::{
    BlockState, Column, ColumnPos, EQUIPMENT_SLOTS, Effect, Effects, Entity, EntityKind, FixedPos,
    Inventory, ItemStack, Medium, SKIN_PARTS_ALL, SLOT_HELD, SLOT_HELMET, SkinModel, SkullOwner,
    World, Worn,
    inventory::HOTBAR_START,
    item_data::{ITEM_SKULL, PLAYER_SKULL},
};

pub struct Scene<'a> {
    pub name: Option<&'a str>,
    pub cursor: Option<(f32, f32)>,
    /// `--scroll N`: scrolls the list of an options page by N pixels, or a Statistics list by N notches.
    pub scroll: Option<f32>,
    pub skin: Option<&'a Path>,
    pub cape: Option<&'a Path>,
}

fn stack(item: u16, count: u8, damage: i16, ench: &[(i16, i16)]) -> Option<ItemStack> {
    let mut stack = ItemStack::new(item, count, damage);
    stack.enchantments = ench
        .iter()
        .map(|&(id, level)| mako_world::Enchantment { id, level })
        .collect();
    stack.tag_hash = u64::from(!ench.is_empty());
    Some(stack)
}

fn kit() -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 45];
    items[36] = stack(276, 1, 120, &[(16, 5), (20, 2)]);
    items[37] = stack(261, 1, 40, &[(48, 3)]);
    items[38] = stack(322, 3, 1, &[]);
    items[39] = stack(1, 64, 0, &[]);
    items[40] = stack(5, 32, 0, &[]);
    items[41] = stack(35, 16, 14, &[]);
    items[42] = stack(262, 64, 0, &[]);
    items[43] = stack(373, 1, 8226, &[]);
    items[44] = stack(364, 12, 0, &[]);
    items[5] = stack(310, 1, 20, &[(0, 4)]);
    items[6] = stack(311, 1, 0, &[]);
    items[9] = stack(2, 64, 0, &[]);
    items[10] = stack(17, 64, 1, &[]);
    items[11] = stack(54, 8, 0, &[]);
    items[12] = stack(61, 4, 0, &[]);
    items[13] = stack(263, 16, 0, &[]);
    items[14] = stack(351, 5, 4, &[]);
    items[15] = stack(264, 7, 0, &[]);
    items
}

fn chest(player: &[Option<ItemStack>]) -> Vec<Option<ItemStack>> {
    let mut items = vec![None; 63];
    items[0] = stack(1, 64, 0, &[]);
    items[1] = stack(4, 32, 0, &[]);
    items[2] = stack(267, 1, 0, &[]);
    items[3] = stack(260, 16, 0, &[]);
    items[9] = stack(368, 16, 0, &[]);
    items[10] = stack(332, 16, 0, &[]);
    items[11] = stack(276, 1, 0, &[(16, 2)]);
    items[12] = stack(35, 64, 3, &[]);
    items[13] = stack(95, 12, 5, &[]);
    items[14] = stack(44, 8, 3, &[]);
    items[26] = stack(138, 1, 0, &[]);
    items[27..54].clone_from_slice(&player[9..36]);
    items[54..63].clone_from_slice(&player[36..45]);
    items
}

fn snapshot_effects(scene: &Scene) -> Effects {
    let mut effects = Effects::default();
    if scene.name == Some("inventory-effects") {
        for (id, amplifier, duration) in [(1, 1, 1800), (10, 0, 900), (12, 0, 32767)] {
            effects.apply(Effect {
                id,
                amplifier,
                duration,
            });
        }
    }
    effects
}

const GREEN_GLINT: [f32; 3] = [0.1, 0.9, 0.3];

type GlintRow = (u16, i16, &'static [(i16, i16)]);

fn windows(scene: &Scene, inv: &mut Inventory, lang: &Translations) -> ContainerUi {
    let mut ui = ContainerUi::new();
    let mut player = kit();
    if matches!(
        scene.name,
        Some("player-head-skins" | "inventory-head-skins" | "skull-items")
    ) {
        player[5] = Some(head_sample(1));
        player[9] = Some(head_sample(0));
        player[10] = Some(head_sample(1));
        player[11] = stack(ITEM_SKULL, 1, i16::from(PLAYER_SKULL), &[]);
        player[36] = Some(head_sample(0));
        player[37] = Some(head_sample(1));
        player[38] = player[11].clone();
    }
    if scene.name == Some("skull-items") {
        let heads = [
            stack(ITEM_SKULL, 1, 0, &[]),
            stack(ITEM_SKULL, 1, 1, &[]),
            stack(ITEM_SKULL, 1, 2, &[]),
            stack(ITEM_SKULL, 1, i16::from(PLAYER_SKULL), &[]),
            stack(ITEM_SKULL, 1, 4, &[]),
            Some(head_sample(0)),
            Some(head_sample(1)),
        ];
        for (index, head) in heads.into_iter().enumerate() {
            player[9 + index] = head.clone();
            if index < 6 {
                player[36 + index] = head;
            }
        }
    }
    if scene.name == Some("tile-items") {
        for (slot, (item, damage)) in [
            (54, 0),
            (146, 0),
            (130, 0),
            (397, 0),
            (397, 1),
            (397, 2),
            (397, 3),
            (397, 4),
            (425, 1),
            (425, 4),
            (425, 11),
            (425, 15),
        ]
        .into_iter()
        .enumerate()
        {
            player[9 + slot] = stack(item, 1, damage, &[]);
        }
    }
    if matches!(scene.name, Some("item-glint" | "item-glint-green")) {
        let rows: [GlintRow; 19] = [
            (276, 0, &[(16, 5)]),
            (403, 0, &[]),
            (322, 1, &[]),
            (322, 0, &[]),
            (373, 8193, &[]),
            (373, 0, &[]),
            (384, 0, &[]),
            (399, 0, &[]),
            (261, 0, &[(48, 3)]),
            (310, 0, &[(0, 4)]),
            (1, 0, &[(0, 1)]),
            (54, 0, &[(0, 1)]),
            (298, 0, &[]),
            (299, 0, &[(0, 1)]),
            (383, 50, &[]),
            (383, 90, &[]),
            (383, 92, &[]),
            (345, 0, &[]),
            (347, 0, &[]),
        ];
        for (slot, (item, damage, ench)) in rows.into_iter().enumerate() {
            player[9 + slot] = stack(item, 1, damage, ench);
        }
        if let Some(helmet) = &mut player[9 + 12] {
            helmet.dye = Some(0x3c44aa);
        }
    }
    let mut updates = vec![WindowUpdate::Items {
        window_id: 0,
        items: player.clone(),
    }];
    match scene.name {
        Some("chest") => {
            updates.push(WindowUpdate::Open {
                id: 1,
                kind: "minecraft:container".into(),
                title: "{\"text\":\"Kit menu\"}".into(),
                slots: 27,
            });
            updates.push(WindowUpdate::Items {
                window_id: 1,
                items: chest(&player),
            });
        }
        Some(
            "inventory"
            | "inventory-effects"
            | "tile-items"
            | "item-glint"
            | "item-glint-green"
            | "inventory-head-skins"
            | "skull-items",
        ) => {
            ui.open_inventory(inv);
        }
        Some("creative" | "creative-search" | "creative-inventory") => {
            ui.set_creative(true, inv);
            ui.open_inventory(inv);
            match scene.name {
                Some("creative-search") => {
                    ui.set_creative_tab(mako_inventory::creative::SEARCH_TAB);
                    ui.set_creative_search("wool".into(), lang);
                }
                Some("creative-inventory") => {
                    ui.set_creative_tab(mako_inventory::creative::INVENTORY_TAB);
                }
                _ => {}
            }
        }
        Some(
            name @ ("furnace-progress" | "brewing-progress" | "anvil-cost" | "enchant-levels"),
        ) => {
            let (kind, title, slots, properties): (&str, &str, u8, &[i16]) = match name {
                "furnace-progress" => ("minecraft:furnace", "Furnace", 3, &[900, 1600, 120, 200]),
                "brewing-progress" => ("minecraft:brewing_stand", "Brewing Stand", 4, &[150]),
                "anvil-cost" => ("minecraft:anvil", "Repair & Name", 3, &[7]),
                _ => ("minecraft:enchanting_table", "Enchant", 2, &[8, 20, 30]),
            };
            updates.push(WindowUpdate::Open {
                id: 1,
                kind: kind.into(),
                title: format!("{{\"text\":\"{title}\"}}"),
                slots,
            });
            let mut items = vec![None; usize::from(slots)];
            match name {
                "furnace-progress" => {
                    items[0] = stack(4, 8, 0, &[]);
                    items[1] = stack(263, 3, 0, &[]);
                }
                "enchant-levels" => {
                    items[0] = stack(276, 1, 0, &[]);
                    items[1] = stack(351, 3, 4, &[]);
                }
                "anvil-cost" => {
                    items[0] = stack(276, 1, 0, &[]);
                    items[1] = stack(276, 1, 0, &[]);
                    items[2] = stack(276, 1, 0, &[(16, 2)]);
                }
                _ => {}
            }
            items.extend_from_slice(&player[9..45]);
            updates.push(WindowUpdate::Items {
                window_id: 1,
                items,
            });
            for (property, &value) in properties.iter().enumerate() {
                updates.push(WindowUpdate::Property {
                    window_id: 1,
                    property: property as i16,
                    value,
                });
            }
            ui.set_level(12);
        }
        _ => {}
    }
    ui.apply(inv, updates, lang);
    if let Some((x, y)) = scene.cursor {
        ui.mouse_moved(x, y);
    }
    ui
}

fn options_scene(scene: &Scene) -> Option<OptionsMenu> {
    let (page, in_game) = match scene.name? {
        "options" => (Page::Main, true),
        "options-title" => (Page::Main, false),
        "options-sound" => (Page::Sound, true),
        "options-video" => (Page::Video, true),
        "options-controls" => (Page::Controls, true),
        "options-skin" => (Page::Skin, true),
        "options-chat" => (Page::Chat, true),
        "options-language" => (Page::Language, true),
        _ => return None,
    };
    let mut menu = OptionsMenu::new();
    menu.open(in_game, Some(2));
    menu.show(page);
    if page == Page::Language {
        // The languages the installed assets list, like the real screen; three fixed rows without assets.
        let installed: Vec<_> = crate::language::available_languages()
            .into_iter()
            .map(|info| {
                let display = info.display();
                (info.code, display)
            })
            .collect();
        menu.set_languages(if installed.len() < 2 {
            vec![
                ("en_US".into(), "English (US)".into()),
                ("cs_CZ".into(), "Cestina (Cesko)".into()),
                ("de_DE".into(), "Deutsch (Deutschland)".into()),
            ]
        } else {
            installed
        });
    }
    if let Some(scroll) = scene.scroll {
        menu.set_scroll(scroll);
    }
    if let Some((x, y)) = scene.cursor {
        let mut options = GameOptions::default();
        let volumes = mako_audio::Volumes::default();
        menu.set_cursor(x, y, (0.0, 0.0), &mut options, &volumes);
    }
    Some(menu)
}

fn video_scene_options(name: Option<&str>) -> Option<GameOptions> {
    let mut options = GameOptions::default();
    match name? {
        "video-fancy" => {}
        "video-scale-50" => options.render_scale = 50,
        "video-fast" => {
            options.fancy_graphics = false;
            options.smooth_lighting = SmoothLighting::Off;
            options.clouds = Clouds::Fast;
            options.mipmap_levels = 0;
        }
        _ => return None,
    }
    Some(options)
}

const SKY_RENDER_DISTANCE: u32 = 6;
const CLOUD_RENDER_DISTANCE: u32 = 16;
const CLOUD_TICKS: f64 = 4000.0;

struct CloudScene {
    time: f64,
    yaw: f32,
    pitch: f32,
    lift: f32,
    fancy: bool,
}

fn cloud_scene(name: Option<&str>) -> Option<CloudScene> {
    let scene = |time, yaw, pitch, lift, fancy| CloudScene {
        time,
        yaw,
        pitch,
        lift,
        fancy,
    };
    match name? {
        "clouds-fast" => Some(scene(6000.0, 0.0, 0.45, 0.0, false)),
        "clouds-fancy" => Some(scene(6000.0, 0.0, 0.45, 0.0, true)),
        "clouds-sunset" => Some(scene(12300.0, std::f32::consts::FRAC_PI_2, 0.3, 0.0, true)),
        "clouds-night" => Some(scene(18000.0, 0.0, 0.45, 0.0, true)),
        "clouds-above" => Some(scene(6000.0, 0.0, -0.45, 125.0, true)),
        _ => None,
    }
}

struct WeatherScene {
    biome: u8,
    rain: f32,
    thunder: f32,
    strike: bool,
}

fn weather_scene(name: Option<&str>) -> Option<WeatherScene> {
    let (biome, rain, thunder, strike) = match name? {
        "weather-rain" => (1, 1.0, 0.0, false),
        "weather-snow" => (12, 1.0, 0.0, false),
        "weather-thunder" => (1, 1.0, 1.0, true),
        _ => return None,
    };
    Some(WeatherScene {
        biome,
        rain,
        thunder,
        strike,
    })
}

fn set_biome(world: &mut World, biome: u8) {
    let positions: Vec<ColumnPos> = world.columns().map(|(pos, _)| *pos).collect();
    for pos in positions {
        if let Some(mut column) = world.remove_column(pos) {
            column.biomes = Some(Box::new([biome; 256]));
            world.insert_column(pos, column);
        }
    }
}

fn scene_icon() -> mako_assets::Image {
    let size = crate::favicon::SIZE;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let border = x < 2 || y < 2 || x >= size - 2 || y >= size - 2;
            let pixel = if border {
                [0xe0, 0xf7, 0xfa, 0xff]
            } else if (x + y) / 10 % 2 == 0 {
                [0x2e, 0xc4, 0xb6, 0xff]
            } else {
                [0x0d, 0x1b, 0x2a, 0xff]
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    mako_assets::Image {
        width: size,
        height: size,
        rgba,
    }
}

fn scene_ping(
    motd: &str,
    online: i32,
    max: i32,
    millis: u128,
    lang: &Translations,
) -> crate::menu::Ping {
    let json = serde_json::json!({ "text": motd }).to_string();
    crate::menu::Ping::Online {
        motd: crate::chat::parse_with_base(&json, lang, mako_render::rgb(0x808080)),
        online: Some(online),
        max: Some(max),
        millis: Some(millis),
        version: Some("1.8.9".into()),
        protocol: Some(mako_protocol::PROTOCOL_VERSION),
        favicon: None,
    }
}

fn servers_scene(
    menu: &mut crate::menu::Menu,
    name: &str,
    size: (f32, f32),
    lang: &Arc<Translations>,
) {
    let entry = |name: &str, address: &str, icon: Option<String>| crate::menu::ServerEntry {
        name: name.into(),
        address: address.into(),
        icon,
        packs: Default::default(),
    };
    if name == "servers-long" {
        let names = [
            "Wrapped MOTD",
            "Centered MOTD",
            "Newer server",
            "Older server",
            "Offline",
            "Waiting",
        ];
        menu.servers = names
            .iter()
            .map(|n| entry(n, "play.example.net", None))
            .collect();
        let long = "\u{a7}6\u{a7}lBoxPvP Network \u{a7}7| \u{a7}f1.20+ \u{a7}c\u{a7}lRANDOM KITS SEASON 6 \u{a7}bplay now for free ranked rewards";
        let centered = "                \u{a7}aHypixel Network [1.8-26.3]     \u{a7}b SB MAGIC FIND, ACCESSORY BAG REWORK";
        menu.set_ping(0, scene_ping(long, 202, 600, 19, lang));
        menu.set_ping(1, scene_ping(centered, 26331, 200000, 119, lang));
        let mismatch = |version: &str, protocol: i32| {
            let ping = scene_ping("A Minecraft Server", 0, 20, 31, lang);
            match ping {
                crate::menu::Ping::Online {
                    motd,
                    online,
                    max,
                    millis,
                    favicon,
                    ..
                } => crate::menu::Ping::Online {
                    motd,
                    online,
                    max,
                    millis,
                    version: Some(version.into()),
                    protocol: Some(protocol),
                    favicon,
                },
                other => other,
            }
        };
        menu.set_ping(
            2,
            mismatch("Paper 1.21.11", mako_protocol::PROTOCOL_VERSION + 1),
        );
        menu.set_ping(3, mismatch("1.7.10", mako_protocol::PROTOCOL_VERSION - 1));
        menu.set_ping(
            4,
            crate::menu::Ping::Failed("could not resolve or connect".into()),
        );
        menu.page = crate::menu::Page::Servers { selected: None };
        let left = size.0 / 2.0 - 152.5;
        menu.set_cursor(left + 295.0, 32.0 + 36.0 * 2.0 + 4.0);
        return;
    }
    let icon = crate::favicon::data_url(&scene_icon()).unwrap_or_default();
    if matches!(
        name,
        "servers-compare"
            | "servers-direct"
            | "servers-add"
            | "servers-edit"
            | "servers-compare-lan"
    ) {
        // The two saved servers of tools/ui-servers-dat.py, as the real client shows them after
        // pinging tools/ui-fixture-server.py: one answers, the other port is closed. No selection.
        menu.servers = vec![
            entry("Local test server", "127.0.0.1:25581", Some(icon)),
            entry("Practice", "127.0.0.1:25999", None),
        ];
        menu.set_ping(0, scene_ping("Mako practice and duels", 12, 100, 2, lang));
        menu.set_ping(
            1,
            crate::menu::Ping::Failed("could not resolve or connect".into()),
        );
        if name == "servers-compare-lan" {
            // the game `tools/ui-fixture-server.py --lan` announces
            let address = std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(127, 0, 0, 1), 25565);
            menu.set_lan_games(vec![crate::lan::Game::new("My World", address)]);
        }
        menu.page = crate::menu::Page::Servers {
            selected: (name == "servers-edit").then_some(0),
        };
        // the three screens opened from the list: Direct Connect, Add Server and Edit Server
        let button = match name {
            "servers-direct" => Some("Direct Connect"),
            "servers-add" => Some("Add server"),
            "servers-edit" => Some("Edit"),
            _ => None,
        };
        if let Some((x, y)) = button.and_then(|label| menu.button_center(size, label)) {
            menu.set_cursor(x, y);
            menu.click(size, lang);
            menu.set_cursor(0.0, 0.0);
        }
        return;
    }
    let mut servers = vec![
        entry("Local test server", "127.0.0.1:25570", Some(icon)),
        entry("Practice", "practice.example.net", None),
    ];
    if name != "servers" {
        servers.push(entry("Duels", "duels.example.net", None));
    }
    menu.servers = servers;
    menu.set_ping(0, scene_ping("Mako practice and duels", 12, 100, 24, lang));
    menu.set_ping(1, scene_ping("Waiting for players", 3, 20, 180, lang));
    if name == "servers" {
        let address = std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(192, 168, 1, 42), 25565);
        menu.set_lan_games(vec![crate::lan::Game::new("My World", address)]);
    }
    menu.page = crate::menu::Page::Servers { selected: Some(0) };
    let left = size.0 / 2.0 - 152.5;
    match name {
        "servers-drag" => {
            menu.set_cursor(left + 150.0, 50.0);
            menu.click(size, lang);
            menu.set_cursor(left + 150.0, 122.0);
            menu.drag_move(size);
        }
        "servers-hover" => menu.set_cursor(left + 18.0, 86.0),
        _ => {}
    }
}

fn accounts_scene(
    menu: &mut crate::menu::Menu,
    name: &str,
    size: (f32, f32),
    lang: &Arc<Translations>,
) {
    use mako_auth::channel::{AccountInfo, AddProgress};
    let account = |uuid: &str, name: &str, active| AccountInfo {
        uuid: uuid.into(),
        name: name.into(),
        active,
    };
    menu.set_accounts_available(true);
    menu.open_accounts();
    menu.show_accounts(vec![
        account("069a79f444e94726a5befca90e38aaf5", "Mako_Dev", true),
        account("853c80ef3c3749fdaa49938b674adae6", "jeb_", false),
        account("61699b2ed3274a019f1e0ea8c3f06bc6", "Dinnerbone", false),
    ]);
    match name {
        "accounts-remove" => {
            let mut click = |x: f32, y: f32| {
                menu.set_cursor(x, y);
                menu.click(size, lang);
            };
            click(size.0 / 2.0 + 90.0, 76.0);
        }
        "accounts-adding" => {
            menu.set_cursor(size.0 / 2.0, 130.0);
            menu.click(size, lang);
            menu.add_progress(AddProgress::Browser);
        }
        "accounts-code" => {
            menu.set_cursor(size.0 / 2.0, 130.0);
            menu.click(size, lang);
            menu.add_progress(AddProgress::Code {
                user_code: "K7PQ-4MXD".into(),
                verification_uri: "https://www.microsoft.com/link".into(),
            });
        }
        _ => {}
    }
}

fn worlds_scene(
    menu: &mut crate::menu::Menu,
    name: &str,
    size: (f32, f32),
    lang: &Arc<Translations>,
) -> Result<tempfile::TempDir> {
    use mako_integrated_server::{GameMode, Saves};
    let guard = tempfile::tempdir().context("cannot create a scene folder")?;
    let root = guard.path().join("singleplayer");
    let saves = Saves::new(Some(root.clone()));
    let day = 86_400_000;
    let now = mako_integrated_server::now_ms();
    saves.create("Hills of Home", 1, GameMode::Survival, now - 2 * day)?;
    saves.create("Creative Build", 2, GameMode::Creative, now - 20 * day)?;
    let (broken, _) = saves.create("Old Save", 3, GameMode::Survival, now - 40 * day)?;
    std::fs::write(saves.dir(&broken)?.join("world.json"), "{ cut")?;
    menu.set_worlds_root(Some(root));
    menu.open_worlds();
    let click = |menu: &mut crate::menu::Menu, x: f32, y: f32| {
        menu.set_cursor(x, y);
        menu.click(size, lang);
    };
    let (w, h) = size;
    click(menu, w / 2.0, 60.0);
    match name {
        "worlds-create" => click(menu, w / 2.0 + 6.0, h - 50.0),
        "worlds-delete" => click(menu, w / 2.0 - 74.0, h - 26.0),
        _ => {}
    }
    Ok(guard)
}

const PANORAMA_SCENE_SECONDS: f64 = 12.5;

const LOD_SCENE_LIFT: f32 = 60.0;
const LOD_SCENE_PITCH: f32 = -0.12;
const HORIZON_EXACT: u8 = 16;
const HORIZON_REAL: u8 = 64;
const HORIZON_REAL_SUFFIX: &str = "-rd64";
const HORIZON_FAR: u32 = 1024;
const HORIZON_SEED: i64 = 0;

fn sky_scene(name: Option<&str>) -> Option<(f64, f32, f32)> {
    match name? {
        "sky-noon" => Some((6000.0, 0.0, 1.2)),
        "sky-sunset" => Some((12300.0, std::f32::consts::FRAC_PI_2, 0.2)),
        "sky-night" => Some((18000.0, 0.0, 1.2)),
        "sky-cold" | "sky-hot" => Some((6000.0, 0.0, 1.2)),
        "sky-custom-nebula" => Some((18000.0, 0.0, 0.45)),
        "sky-custom-sunset" => Some((12300.0, std::f32::consts::FRAC_PI_2, 0.3)),
        "sky-custom-clean" => Some((6000.0, 0.0, 0.45)),
        "sky-underwater" | "sky-underwater-respiration" | "sky-lava" | "sky-blind" => {
            Some((6000.0, std::f32::consts::FRAC_PI_2, 0.1))
        }
        _ => None,
    }
}

fn custom_sky_scene(name: Option<&str>) -> Option<mako_render::custom_sky::CustomSkyLook> {
    use mako_render::custom_sky::{BuiltinSky, CustomSkyLook, SkySource};
    let sky = match name? {
        "sky-custom-nebula" => BuiltinSky::Nebula,
        "sky-custom-sunset" => BuiltinSky::Sunset,
        "sky-custom-clean" => BuiltinSky::Clean,
        _ => return None,
    };
    Some(CustomSkyLook {
        source: SkySource::Builtin(sky),
        brightness: 1.0,
        speed: 0.0,
        sun: true,
        moon: true,
        stars: false,
    })
}

fn sky_extras(name: Option<&str>) -> SkyState {
    let mut state = SkyState::default();
    match name {
        Some("sky-cold") => state.temperature = mako_world::biome::biome_climate(30).temperature,
        Some("sky-hot") => state.temperature = mako_world::biome::biome_climate(2).temperature,
        Some("sky-underwater") => state.medium = Medium::Water,
        Some("sky-underwater-respiration") => {
            state.medium = Medium::Water;
            state.respiration = 3;
        }
        Some("sky-lava") => state.medium = Medium::Lava,
        Some("sky-blind") => state.blindness = 100,
        _ => {}
    }
    state
}

const OVERLAY_SCENES: [&str; 6] = [
    "overlay-fire",
    "overlay-pumpkin",
    "overlay-block",
    "overlay-vignette",
    "overlay-portal",
    "overlay-nausea",
];
const OVERLAY_FIRE_FRAME: u64 = 3;
const OVERLAY_PORTAL_FRAME: u64 = 5;
const OVERLAY_PORTAL_PROGRESS: f32 = 0.6;
const OVERLAY_NAUSEA_PROGRESS: f32 = 1.0;
const OVERLAY_WARP_TICKS: f32 = 14.0;
const OVERLAY_VIGNETTE: f32 = 0.9;
const STONE: u16 = 1;

fn overlay_scene(renderer: &mut Renderer, atlas: &mako_assets::BlockAtlas, name: &str) {
    use mako_render::first_person::nausea_warp;
    use mako_render::screen_overlay::{FIRE_ALPHA, FireView, OverlayView, PortalView};
    let images = mako_assets::MinecraftDir::locate()
        .and_then(|dir| dir.version("1.8.9"))
        .map(|mut jar| jar.screen_overlay_textures());
    match images {
        Ok(images) => renderer.set_screen_overlay_textures(&images),
        Err(error) => log::warn!("cannot load the overlay textures: {error}"),
    }
    let mut view = OverlayView::default();
    match name {
        "overlay-fire" => {
            view.fire = Some(FireView {
                frame: OVERLAY_FIRE_FRAME,
                drop: 0.0,
                alpha: FIRE_ALPHA,
            })
        }
        "overlay-pumpkin" => view.pumpkin = true,
        "overlay-block" => {
            view.block = mako_render::BlockTiles::new(atlas).rect(BlockState::new(STONE, 0))
        }
        "overlay-vignette" => view.vignette = Some(OVERLAY_VIGNETTE),
        "overlay-portal" => {
            view.portal = Some(PortalView {
                frame: OVERLAY_PORTAL_FRAME,
                alpha: mako_render::screen_overlay::portal_alpha(OVERLAY_PORTAL_PROGRESS),
            });
            renderer.set_view_warp(nausea_warp(
                OVERLAY_PORTAL_PROGRESS,
                OVERLAY_WARP_TICKS,
                false,
            ));
        }
        _ => renderer.set_view_warp(nausea_warp(
            OVERLAY_NAUSEA_PROGRESS,
            OVERLAY_WARP_TICKS,
            true,
        )),
    }
    renderer.set_screen_overlay(view);
}

fn biome_scene(name: Option<&str>) -> Option<u8> {
    match name? {
        "biome-desert" => Some(2),
        "biome-swamp" => Some(6),
        "biome-mesa" => Some(37),
        "biome-roofed" => Some(29),
        "biome-cold-taiga" => Some(30),
        "biome-jungle" => Some(21),
        _ => None,
    }
}

const SCENE_POTIONS: [PotionLine; 3] = [
    PotionLine {
        id: 1,
        amplifier: 1,
        ticks: 1780,
        sprite: None,
        name: None,
    },
    PotionLine {
        id: 5,
        amplifier: 0,
        ticks: 610,
        sprite: None,
        name: None,
    },
    PotionLine {
        id: 12,
        amplifier: 0,
        ticks: 5200,
        sprite: None,
        name: None,
    },
];

const SERVER_RULES: &[u8] = br#"{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"Freelook is not allowed in ranked games."},{"id":"coordinates","reason":"Coordinates are hidden during UHC."}]}"#;

fn peakstone_scene_mod(
    id: &str,
    name: &str,
    author: &str,
    summary: &str,
    categories: &[&str],
    (version, installed): (Option<&str>, Option<&str>),
    has_icon: bool,
) -> mako_peakstone::mods::ModView {
    mako_peakstone::mods::ModView {
        id: id.to_owned(),
        name: name.to_owned(),
        summary: summary.to_owned(),
        author: author.to_owned(),
        categories: categories.iter().map(|c| (*c).to_owned()).collect(),
        permissions: Vec::new(),
        version: version.map(str::to_owned),
        installed: installed.map(str::to_owned),
        local: false,
        has_icon,
    }
}

fn peakstone_scene_catalog() -> Vec<mako_peakstone::mods::ModView> {
    vec![
        peakstone_scene_mod(
            "nether-coords",
            "Nether Coords",
            "Peakstone",
            "Shows your Nether position next to your Overworld one.",
            &["HUD", "utility", "Hud"],
            (Some("1.2.0"), None),
            true,
        ),
        peakstone_scene_mod(
            "combo-sounds",
            "Combo Sounds",
            "mako_dev",
            "A soft click sound for every hit in a combo.",
            &["Audio", "PvP"],
            (Some("1.0.0"), Some("1.0.0")),
            true,
        ),
        peakstone_scene_mod(
            "potion-timer",
            "Potion Timer",
            "Peakstone",
            "Counts down every active potion effect, with a warning colour when it is about to run out and a sound.",
            &["HUD", "PvP", "Utility", "Extra"],
            (Some("1.1.0"), Some("1.0.0")),
            true,
        ),
        peakstone_scene_mod(
            "zoom-plus",
            "Zoom Plus",
            "Peakstone",
            "Smooth zoom with the scroll wheel.",
            &["Camera"],
            (Some("0.9.0"), None),
            false,
        ),
        peakstone_scene_mod(
            "old-radar",
            "Old Radar",
            "someone",
            "Made for another Minecraft version.",
            &["HUD"],
            (None, None),
            true,
        ),
        peakstone_scene_mod(
            "bare",
            "Bare Minimum",
            "",
            "",
            &[],
            (Some("1.0.0"), None),
            false,
        ),
    ]
}

fn peakstone_scene_icons() -> Vec<(String, mako_assets::Image)> {
    let size = mako_render::ui::ICON_SIZE;
    let tint = |base: [u8; 3], top: [u8; 3]| {
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let centre = size as i32 / 2;
                let diamond =
                    (x as i32 - centre).abs() + (y as i32 - centre).abs() < size as i32 / 4;
                let colour = if diamond { top } else { base };
                let fade = 255 - (y * 70 / size) as u8;
                rgba.extend_from_slice(&[
                    (u16::from(colour[0]) * u16::from(fade) / 255) as u8,
                    (u16::from(colour[1]) * u16::from(fade) / 255) as u8,
                    (u16::from(colour[2]) * u16::from(fade) / 255) as u8,
                    255,
                ]);
            }
        }
        mako_assets::Image {
            width: size,
            height: size,
            rgba,
        }
    };
    vec![
        (
            "nether-coords".to_owned(),
            tint([0x8e, 0x2b, 0x2b], [0xf5, 0xb0, 0x5a]),
        ),
        (
            "combo-sounds".to_owned(),
            tint([0x2b, 0x4e, 0x8e], [0x7d, 0xd3, 0xfc]),
        ),
        (
            "potion-timer".to_owned(),
            tint([0x3b, 0x7a, 0x3b], [0xd9, 0xf2, 0x9a]),
        ),
    ]
}

fn peakstone_scene_menu(menu: &mut ModMenu) {
    let view = menu.peakstone_view();
    view.reach = Some(mako_peakstone::mods::Reach::Fresh);
    view.catalog = peakstone_scene_catalog();
    view.installed = vec![crate::peakstone_mods::Status {
        id: "peakstone:combo-sounds".to_owned(),
        name: "Combo Sounds".to_owned(),
        version: "1.0.0".to_owned(),
        local: false,
        enabled: true,
        permissions: Vec::new(),
        problem: None,
        binds: Vec::new(),
    }];
}

fn stand_in_avatar() -> Vec<u8> {
    const SIZE: u32 = 64;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = fy / SIZE as f32;
            let mut pixel = [
                (0x3b as f32 + (0x8a - 0x3b) as f32 * t) as u8,
                (0x6f as f32 + (0x4f - 0x6f) as f32 * t) as u8,
                (0xd8 as f32 + (0xe0 - 0xd8) as f32 * t) as u8,
                255,
            ];
            let head = (fx - 32.0).powi(2) + (fy - 26.0).powi(2) <= 11.0 * 11.0;
            let body = ((fx - 32.0) / 22.0).powi(2) + ((fy - 64.0) / 22.0).powi(2) <= 1.0;
            if head || body {
                pixel = [0xf2, 0xf5, 0xff, 255];
            }
            rgba.extend_from_slice(&pixel);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, SIZE, SIZE);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(&rgba);
    }
    out
}

fn store_creators_catalog() {
    use crate::cosmetics::{Catalog, Collection, Creator, CreatorLinks};
    let picture: std::sync::Arc<[u8]> = stand_in_avatar().into();
    let creator = |id: &str, name: &str, avatar: Option<std::sync::Arc<[u8]>>| Creator {
        id: id.into(),
        name: name.into(),
        avatar,
        banner: None,
        links: CreatorLinks::default(),
        since: None,
        items: std::sync::Arc::from([std::sync::Arc::<str>::from("pizza_orbit")]),
    };
    crate::cosmetics::apply_catalog(Catalog {
        creators: vec![
            creator("neo", "M00nNeo", Some(picture)),
            creator("straw", "strawbariz", None),
        ],
        models: crate::model_cosmetics::items()
            .iter()
            .map(|item| (**item).clone())
            .collect(),
        collections: vec![Collection {
            id: "sample".into(),
            title: "Sample collection".into(),
            subtitle: "Only in this screenshot scene".into(),
            banner: None,
            items: std::sync::Arc::from(
                ["mako_beta", "hat_top_hat", "hat_halo"].map(std::sync::Arc::<str>::from),
            ),
            order: 0,
        }],
        ..Catalog::default()
    });
}

/// A signed-in player with some coins, so the Store shows its real states without a server.
fn store_wallet(scene: &str) {
    if scene == "store-signed-out" {
        return;
    }
    if scene.starts_with("store-offline") {
        crate::coins::set_signed_in();
        crate::coins::set_unreachable();
        return;
    }
    let daily = mako_auth::EarnRule {
        id: "daily".into(),
        coins: Some(25),
        max: Some(50),
        step: Some(5),
        every: Some("day".into()),
        per_minutes: None,
        max_per_day: None,
        via: None,
    };
    let playtime = mako_auth::EarnRule {
        id: "playtime".into(),
        coins: Some(10),
        max: None,
        step: None,
        every: None,
        per_minutes: Some(30),
        max_per_day: Some(60),
        via: None,
    };
    crate::coins::set_status(mako_auth::CoinStatus {
        balance: if scene == "store-short" { 455 } else { 1_240 },
        earned_today: 65,
        daily_cap: 60,
        streak: 3,
        daily_claimed: true,
        next_daily_at: 0,
        next_daily_coins: 40,
        earn: vec![daily, playtime],
    });
}

fn mods_scene(scene: &Scene) -> Option<(Mods, Option<ModMenu>)> {
    let name = scene.name?;
    let (name, help) = match name.strip_suffix("-help") {
        Some(base) => (base, true),
        None => (name, false),
    };
    let page = match name {
        "mods-hud" | "inventory-hud" | "mods-glass" => None,
        "peakstone-catalog" => Some(ModPage::Peakstone),
        "mods-hub" | "mods-menu" | "mods-menu-icons" | "mods-mixed" | "mods-hover"
        | "mods-server" | "mods-sakura" | "mods-sidebar" | "mods-profiles" => Some(ModPage::Mods),
        section if section.starts_with("settings-") => Some(ModPage::Settings),
        later if later.starts_with("mods-menu-icons-") => Some(ModPage::Mods),
        "crosshair-editor" | "crosshair-settings" => Some(ModPage::Mod(
            mako_mods::BUILTIN
                .iter()
                .position(|info| info.id == mako_mods::CUSTOM_CROSSHAIR)?,
        )),
        "mods-settings" => Some(ModPage::Mod(0)),
        "mods-custom-sky" | "mods-custom-sky-sunset" | "mods-custom-sky-pack" => {
            Some(ModPage::Mod(
                mako_mods::BUILTIN
                    .iter()
                    .position(|info| info.id == mako_mods::CUSTOM_SKY)?,
            ))
        }
        "mods-style" | "mods-picker" => Some(ModPage::Mod(
            mako_mods::BUILTIN
                .iter()
                .position(|info| info.id == mako_mods::FPS)?,
        )),
        "mods-keybind" => Some(ModPage::Mod(
            mako_mods::BUILTIN
                .iter()
                .position(|info| info.id == mako_mods::ZOOM)?,
        )),
        "mods-general" | "mods-general-sakura" | "themes-title" => Some(ModPage::Settings),
        "hud-editor"
        | "hud-editor-empty"
        | "hud-editor-resize"
        | "hud-editor-server"
        | "hud-editor-server-moved"
        | "inventory-hud-editor"
        | "hud-editor-sakura"
        | "hud-editor-doll"
        | "hud-editor-doll-large"
        | "hub-sakura" => Some(ModPage::HudEditor),
        "store" | "store-coins" | "store-explore" | "store-signed-out" | "store-offline" => {
            store_wallet(name);
            Some(ModPage::Store)
        }
        "store-item" | "store-confirm" | "store-short" | "store-earn" | "store-search"
        | "store-halo" | "store-nothing" | "store-offline-item" => {
            store_wallet(name);
            Some(ModPage::Store)
        }
        "store-collections" | "store-collection" => {
            store_wallet(name);
            store_creators_catalog();
            Some(ModPage::Store)
        }
        "store-creators" | "store-creator" => {
            store_wallet(name);
            store_creators_catalog();
            Some(ModPage::Store)
        }
        "store-owned" | "store-side" => {
            use crate::cosmetics::{CapeChoice, Claim, Owned, set, set_claim, set_owned};
            set_owned(Owned::from_items(["beta", "mako_beta"]));
            set(CapeChoice::from_item("mako_beta").unwrap_or_default());
            set_claim(Claim::Done("Claimed: Beta access, Mako Beta.".into()));
            store_wallet(name);
            Some(ModPage::Store)
        }
        "locker" | "locker-hats" | "locker-halo" => {
            crate::cosmetics::set(
                crate::cosmetics::CapeChoice::from_item("mako_beta").unwrap_or_default(),
            );
            if name != "locker" {
                use crate::cosmetics::{Owned, set_owned};
                set_owned(Owned::from_items(["mako_beta", "hat_top_hat", "hat_halo"]));
                crate::model_cosmetics::set_hat(Some(if name == "locker-halo" {
                    "hat_halo"
                } else {
                    "hat_top_hat"
                }));
            }
            Some(ModPage::Locker)
        }
        "import" | "import-plan" | "import-done" | "import-empty" => Some(ModPage::Settings),
        _ => {
            let wanted = name.strip_prefix("mod-")?;
            Some(ModPage::Mod(mako_mods::BUILTIN.iter().position(
                |info| {
                    info.id.len() == wanted.len()
                        && info
                            .id
                            .bytes()
                            .zip(wanted.bytes())
                            .all(|(id, scene)| id == scene || (id == b'_' && scene == b'-'))
                },
            )?))
        }
    };
    let mut config = mako_mods::ModConfig::default();
    if matches!(
        name,
        "mods-general-sakura" | "themes-title" | "hud-editor-sakura" | "hub-sakura" | "mods-sakura"
    ) {
        config.menu_theme = mako_mods::MenuTheme::Sakura;
    }
    if matches!(name, "mods-style" | "mods-picker") {
        let fps = mako_mods::FPS;
        config.set_value(
            fps,
            "text_color",
            mako_mods::SettingValue::Color(0x7dd3fcff),
        );
        config.set_value(fps, "border", mako_mods::SettingValue::Bool(true));
        config.set_value(fps, "match_theme", mako_mods::SettingValue::Bool(true));
    }
    if matches!(name, "mods-mixed" | "mods-sakura") {
        config.set_favorite(mako_mods::KEYSTROKES, true);
        config.set_favorite(mako_mods::FPS, true);
    }
    for info in mako_mods::BUILTIN {
        let wanted = if name == "mods-mixed" {
            matches!(
                info.id,
                mako_mods::KEYSTROKES | mako_mods::FPS | mako_mods::COORDINATES
            )
        } else if matches!(name, "hud-editor-server" | "hud-editor-server-moved") {
            matches!(
                info.id,
                mako_mods::BOSS_BAR
                    | mako_mods::SCOREBOARD
                    | mako_mods::COMPASS
                    | mako_mods::PLAYTIME
            )
        } else if name.starts_with("hud-editor-doll") {
            info.id == mako_mods::PAPER_DOLL
        } else {
            info.hud.is_some()
                && name != "hud-editor-empty"
                && (!matches!(
                    name,
                    "inventory-hud" | "inventory-hud-editor" | "hud-editor-sakura"
                ) || matches!(info.id, mako_mods::ITEM_COUNTER | mako_mods::PLAYTIME))
        };
        if wanted {
            config.set_enabled(info.id, true);
        }
    }
    if name == "mods-hud" {
        config.set_enabled(mako_mods::CUSTOM_CROSSHAIR, true);
    }
    if name == "mods-glass" {
        for id in [
            mako_mods::KEYSTROKES,
            mako_mods::FPS,
            mako_mods::CPS,
            mako_mods::COORDINATES,
            mako_mods::PING,
        ] {
            config.set_value(id, "blur", mako_mods::SettingValue::Bool(true));
        }
    }
    if name == "crosshair-settings" {
        config.set_enabled(mako_mods::CUSTOM_CROSSHAIR, true);
    }
    if name.starts_with("mods-custom-sky") {
        config.set_enabled(mako_mods::CUSTOM_SKY, true);
        let sky = match name {
            "mods-custom-sky-sunset" => 1,
            "mods-custom-sky-pack" => 3,
            _ => 0,
        };
        config.set_value(
            mako_mods::CUSTOM_SKY,
            "sky",
            mako_mods::SettingValue::Choice(sky),
        );
        config.set_value(
            mako_mods::CUSTOM_SKY,
            "stars",
            mako_mods::SettingValue::Bool(true),
        );
    }
    if name == "crosshair-editor" {
        config.set_enabled(mako_mods::CUSTOM_CROSSHAIR, true);
        config.set_crosshair_pixels(Some(mako_mods::CrosshairPixels::default()));
    }
    if name.starts_with("hud-editor-doll") {
        config.set_value(
            mako_mods::PAPER_DOLL,
            "show",
            mako_mods::SettingValue::Choice(1),
        );
    }
    if name == "hud-editor-doll-large" {
        config.set_placement(
            mako_mods::PAPER_DOLL,
            Some(mako_mods::Placement {
                x: 0.2,
                y: 0.3,
                scale: 2.0,
            }),
        );
        config.set_value(
            mako_mods::PAPER_DOLL,
            "side",
            mako_mods::SettingValue::Choice(1),
        );
    }
    if name == "hud-editor-resize" {
        config.set_placement(
            mako_mods::FPS,
            Some(mako_mods::Placement {
                x: 0.5,
                y: 0.4,
                scale: 3.0,
            }),
        );
    }
    if name == "hud-editor-server-moved" {
        for (id, x, y, scale) in [
            (mako_mods::BOSS_BAR, 0.1, 0.50, 0.75),
            (mako_mods::SCOREBOARD, 0.85, 0.25, 1.25),
        ] {
            config.set_placement(id, Some(mako_mods::Placement { x, y, scale }));
        }
    }
    let mut mods = Mods::new(config, None);
    mods.sprint.press();
    if name == "mods-server" {
        mods.receive(mako_mods::control::CHANNEL, SERVER_RULES);
    }
    let menu = page.map(|page| {
        let mut menu = ModMenu::new();
        if name == "themes-title" {
            menu.open_themes();
        } else if matches!(name, "locker" | "locker-hats" | "locker-halo") {
            menu.open_locker();
            if name != "locker" {
                menu.set_locker_tab(1);
            }
        } else {
            menu.open(page);
        }
        if name == "peakstone-catalog" {
            peakstone_scene_menu(&mut menu);
        }
        menu.pin_sidebar(name == "mods-sidebar");
        menu.set_crosshair_editor(name == "crosshair-editor");
        if help {
            menu.show_help_now();
        }
        if let Some(section) = name.strip_prefix("settings-") {
            menu.show_section(section);
        }
        if name == "settings-search" {
            menu.set_settings_query("shadow");
        }
        if name.starts_with("import") {
            menu.show_section("Import");
            menu.set_importer(crate::importer::Importer::scene(name));
        }
        menu
    });
    Some((mods, menu))
}

fn load_wallpaper(
    renderer: &mut Renderer,
    theme: mako_mods::MenuTheme,
    wallpaper: mako_mods::Wallpaper,
    blurred: bool,
) -> Option<(f32, f32)> {
    let key = wallpaper.picture(theme)?;
    let picture = crate::wallpaper::decode_wanted(crate::wallpaper::Wanted { key, blurred })?;
    renderer
        .set_theme_image(picture.size, &picture.rgba)
        .then(|| (picture.size.0 as f32 / picture.size.1 as f32, 1.0))
}

const OUTLINE_LOOK: (f32, f32) = (-20.0, 35.0);
const CRACK_SPAWN: (f64, f64, f64, f32, f32) = (17.5, 61.0, 16.0, 180.0, -6.0);
const CRACK_ROW_Z: i32 = 12;
const CRACK_FIRST_X: i32 = 15;
const CRACK_BOTTOM_Y: i32 = 61;
const INTERACTION_SPAWN: (f64, f64, f64, f32, f32) = (0.5, 61.0, 0.5, 0.0, 14.0);

fn crack_blocks(world: &mut World) {
    let stone = BlockState::new(1, 0);
    let planks = BlockState::new(5, 0);
    for stage in 0..10 {
        let x = CRACK_FIRST_X + stage % 5;
        let y = CRACK_BOTTOM_Y + stage / 5;
        let state = if stage < 5 { stone } else { planks };
        world.set_block(x, y, CRACK_ROW_Z, state);
        world.breaks.set(
            stage + 1,
            [x, y, CRACK_ROW_Z],
            i8::try_from(stage).unwrap_or(0),
        );
    }
    let shapes = [
        BlockState::new(44, 0),
        BlockState::new(53, 0),
        BlockState::new(85, 0),
        BlockState::new(102, 0),
        BlockState::new(50, 5),
    ];
    for (stage, state) in shapes.into_iter().enumerate() {
        let x = CRACK_FIRST_X + stage as i32;
        let y = CRACK_BOTTOM_Y + 2;
        world.set_block(x, y, CRACK_ROW_Z, state);
        world
            .breaks
            .set(20 + stage as i32, [x, y, CRACK_ROW_Z], 2 + 2 * stage as i8);
    }
}

fn tile_blocks(world: &mut World) {
    use mako_world::TileData;
    for x in -10..20 {
        for z in -9..14 {
            world.set_block(x, 60, z, BlockState::new(2, 0));
            for y in 61..90 {
                world.set_block(x, y, z, BlockState::AIR);
            }
        }
    }
    let row = 5;
    let place = |world: &mut World, x: i32, y: i32, id: u16, meta: u8| {
        world.set_block(x, y, row, BlockState::new(id, meta));
    };
    place(world, -5, 61, 54, 2);
    place(world, -4, 61, 54, 2);
    place(world, -2, 61, 54, 2);
    place(world, -1, 61, 130, 2);
    place(world, 0, 61, 146, 2);
    place(world, 2, 61, 63, 8);
    for x in 3..=6 {
        place(world, x, 61, 144, 1);
        world.tiles.set_data(
            [x, 61, row],
            TileData::Skull {
                kind: 4,
                rotation: ((x - 3) * 5 + 6) as u8,
                owner: None,
            },
        );
    }
    place(world, 7, 61, 176, 8);
    place(world, 9, 61, 138, 0);
    for x in 8..=10 {
        for z in row - 1..=row + 1 {
            world.set_block(x, 60, z, BlockState::new(133, 0));
        }
    }
    place(world, 11, 61, 116, 0);
    place(world, 13, 61, 52, 0);
    place(world, 15, 61, 119, 0);
    place(world, 16, 61, 119, 0);
    place(world, 14, 61, 63, 8);
    for z in 7..9 {
        world.set_block(2, 61, z, BlockState::new(68, 2));
    }
    world.set_block(0, 62, row, BlockState::new(68, 2));
    let lines = |a: &str, b: &str| {
        [
            a.to_string(),
            b.to_string(),
            String::new(),
            "Mako".to_string(),
        ]
    };
    world.tiles.set_data(
        [2, 61, row],
        TileData::Sign {
            lines: lines("Hello", "World"),
        },
    );
    world.tiles.set_data(
        [14, 61, row],
        TileData::Sign {
            lines: lines("Second", "sign"),
        },
    );
    world.tiles.set_data(
        [0, 62, row],
        TileData::Sign {
            lines: lines("Wall", "sign"),
        },
    );
    world.tiles.set_data(
        [13, 61, row],
        TileData::Spawner {
            mob: "Zombie".into(),
        },
    );
    world.tiles.set_data(
        [7, 61, row],
        TileData::Banner {
            base: 15,
            patterns: vec![("bs".into(), 1), ("cr".into(), 11), ("mc".into(), 4)],
        },
    );
    world
        .tiles
        .set_data([9, 61, row], TileData::Beacon { levels: 4 });
    world.tiles.open_lid([-4, 61, row], 1);
    world.tiles.open_lid([-5, 61, row], 1);
    world.tiles.open_lid([0, 61, row], 1);
    for _ in 0..5 {
        world.tiles.tick();
    }
    world.compute_light();
}

const HEAD_SAMPLE_URLS: [&str; 2] = [
    "https://textures.minecraft.net/texture/a553",
    "https://textures.minecraft.net/texture/b553",
];

fn head_sample(index: usize) -> ItemStack {
    let mut stack = ItemStack::new(ITEM_SKULL, 1, i16::from(PLAYER_SKULL));
    stack.skull_owner = Some(Arc::new(SkullOwner::Texture(
        HEAD_SAMPLE_URLS[index].into(),
    )));
    stack
}

fn head_sample_skin(index: usize) -> mako_assets::Image {
    let (base, shade, trim) = [
        (
            [20, 190, 170, 255],
            [12, 100, 124, 255],
            [241, 107, 118, 255],
        ),
        ([242, 177, 50, 255], [172, 87, 24, 255], [65, 73, 174, 255]),
    ][index];
    let mut rgba = vec![0; 64 * 64 * 4];
    for y in 0..16 {
        for x in 0..64 {
            let pixel = match (x, y) {
                (0..32, _) if (x + y) % 5 == 0 => shade,
                (9..=10 | 13..=14, 11..=12) => [11, 19, 34, 255],
                (10..=13, 14) => shade,
                (0..32, _) => base,
                (32..64, 0..9) => trim,
                _ => continue,
            };
            let offset = (y * 64 + x) * 4;
            rgba[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    mako_assets::Image {
        width: 64,
        height: 64,
        rgba,
    }
}

fn head_scene_blocks(world: &mut World) {
    for (index, x) in [3, 4].into_iter().enumerate() {
        world.set_block(x, 61, 5, BlockState::new(43, 0));
        world.set_block(x, 62, 5, BlockState::new(144, 1));
        world.tiles.set_data(
            [x, 62, 5],
            mako_world::TileData::Skull {
                kind: PLAYER_SKULL,
                rotation: 8,
                owner: head_sample(index).skull_owner.as_deref().cloned(),
            },
        );
    }
}

fn head_scene_entities(renderer: &mut Renderer, icons: &ItemIcons, textured: bool) {
    let mesh = renderer.entities_mut();
    let mut equipment = [const { None }; EQUIPMENT_SLOTS];
    equipment[SLOT_HELMET] = Some(Worn::from_stack(&head_sample(1)));
    let crown = gear::head_item(icons, &equipment);
    let player = snapshot_player(
        Vec3::new(5.6, 61.0, 5.2),
        165.0,
        SkinModel::Classic,
        (None, None),
        textured,
    );
    mesh.player_dressed(&player, None, crown.as_ref());
    if let Some(item) = icons.held(&Worn::from_stack(&head_sample(0))) {
        mesh.item_entity(Vec3::new(3.6, 61.2, 4.1), 2.8, 0.05, 1, &item, [1.0; 3]);
    }
}

fn interaction_world() -> Result<World> {
    let mut world = World::new();
    let bricks = BlockState::new(98, 0);
    for x in -1..=0 {
        for z in -1..=0 {
            world.insert_column(ColumnPos { x, z }, Column::empty());
        }
    }
    for x in -16..16 {
        for z in -16..16 {
            let state = if (-6..=6).contains(&x) && (-1..=9).contains(&z) {
                bricks
            } else {
                BlockState::new(2, 0)
            };
            world.set_block(x, 60, z, state);
        }
    }
    for (x, y, z) in [(0, 61, 5), (-4, 61, 7), (3, 61, 5)] {
        world.set_block(x, y, z, bricks);
    }
    let (x, y, z, yaw, pitch) = INTERACTION_SPAWN;
    let player = Player::new(x, y, z, yaw, pitch);
    let env = ClickEnv {
        creative: true,
        on_ground: true,
        eye: player.eye_position(),
        food: 20,
        player_box: player.bb,
        blockers: &[],
        sneaking: false,
        yaw,
        pitch,
        adventure: false,
        spectator: false,
        local: false,
        own_id: None,
        own_uuid: None,
    };
    let input = ClickInput {
        use_clicks: 1,
        ..ClickInput::default()
    };
    let mut clicker = Clicker::default();
    let mut actions = Vec::new();
    for (item, block @ [x, y, z], face, offset) in [
        (44, [-3, 60, 4], 1, [0.5, 1.0, 0.5]),
        (44, [-3, 61, 4], 1, [0.5, 0.5, 0.5]),
        (17, [-4, 61, 7], 2, [0.5, 0.5, 0.0]),
        (17, [-4, 60, 5], 1, [0.5, 1.0, 0.5]),
        (96, [0, 61, 5], 2, [0.5, 0.25, 0.0]),
        (17, [3, 61, 5], 4, [0.0, 0.5, 0.5]),
        (61, [4, 60, 5], 1, [0.5, 1.0, 0.5]),
        (0, [0, 61, 4], 2, [0.5, 0.1, 0.0]),
    ] {
        let held = (item != 0).then(|| ItemStack::new(item, 1, 0));
        world.inventory.set_slot(HOTBAR_START, held);
        let pick = Pick::Block {
            block,
            face,
            pos: [
                f64::from(x) + offset[0],
                f64::from(y) + offset[1],
                f64::from(z) + offset[2],
            ],
        };
        clicker.tick(&mut world, &pick, input, &env, &mut actions);
        anyhow::ensure!(
            actions
                .iter()
                .any(|action| matches!(action, mako_physics::ClickAction::Changed { .. })),
            "interaction scene: item {item} did not change the world at {block:?}"
        );
        actions.clear();
    }
    world.compute_light();
    Ok(world)
}

fn interaction_particles(
    renderer: &mut Renderer,
    world: &mut World,
    eye: [f64; 3],
    textured: bool,
) {
    let mut particles = Particles::new();
    let mut events = Vec::new();
    for (id, x, model, kind) in [(1, -1, SkinModel::Classic, 4), (2, 2, SkinModel::Slim, 5)] {
        let pos = FixedPos {
            x: x * 32,
            y: 61 * 32,
            z: 5 * 32 + 8,
        };
        let entity = Entity::new(EntityKind::Player { uuid: id as u128 }, pos, -128, 0);
        world.entities.spawn(id, entity);
        events.push(ParticleEvent::Animation { entity: id, kind });
        let (x, y, z) = pos.to_blocks();
        let mut player = snapshot_player(
            Vec3::new(x as f32, y as f32, z as f32),
            180.0,
            model,
            (None, None),
            textured,
        );
        player.pose = PlayerPose::default();
        player.hurt = true;
        renderer.entities_mut().player(&player);
    }
    particles.apply(&events, eye, world);
    for _ in 0..2 {
        particles.tick(world);
    }
    particles.system.fill(renderer.particle_batch_mut(), 0.5);
}

const SKIN_SLOT: u16 = 0;
const CAPE_SLOT: u16 = 1;
const PREVIEW_CAPE_SLOT: u16 = 2;

fn load_custom(renderer: &mut Renderer, scene: &Scene) -> Result<(Option<u16>, Option<u16>)> {
    let mut slots = (None, None);
    if let Some(path) = scene.skin {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let image = mako_assets::player_skin(&bytes)?;
        slots.0 = renderer
            .set_skin_slot(SKIN_SLOT, &image)
            .then_some(SKIN_SLOT);
        if let Some(mpk) = std::env::var_os("MAKO_SNAPSHOT_SKIN_MESH") {
            skin_mesh_from_mod(renderer, Path::new(&mpk), &image)?;
        }
    }
    if let Some(path) = scene.cape {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let image = mako_assets::player_cape(&bytes)?;
        slots.1 = renderer
            .set_skin_slot(CAPE_SLOT, &image)
            .then_some(CAPE_SLOT);
    }
    Ok(slots)
}

/// Dev check for 3D skin layer mods: loads the `.mpk` at `MAKO_SNAPSHOT_SKIN_MESH` like a dropped mod, builds the
/// custom skin's meshes with it and gives them to the custom skin's slot. Example:
/// `MAKO_SNAPSHOT_SKIN_MESH=3d-skin-layers-1.0.0.mpk mako-client --screenshot p.png --scene players --skin s.png`.
fn skin_mesh_from_mod(
    renderer: &mut Renderer,
    mpk: &Path,
    image: &mako_assets::Image,
) -> Result<()> {
    let root = std::env::temp_dir().join(format!("mako-skin-mesh-{}", std::process::id()));
    let folders = mako_peakstone::mods::Folders::at(&root);
    std::fs::create_dir_all(&folders.drop)?;
    std::fs::copy(mpk, folders.drop.join("skin-mesh.mpk"))
        .with_context(|| format!("cannot read {}", mpk.display()))?;
    let mut mods = crate::peakstone_mods::PeakstoneMods::new(Some(root.clone()));
    mods.reload(&BitmapFont::from_atlas(&[]));
    for message in mods.take_messages() {
        log::info!("skin mesh mod: {message}");
    }
    let [classic, slim] = mods.build_skin_mesh(&image.rgba, &|_| true);
    log::info!(
        "skin mesh mod: {} classic boxes, {} slim boxes",
        classic.len(),
        slim.len()
    );
    let mesh = |model, boxes: Vec<peakstone_host::SkinBox>| {
        let boxes: Vec<_> = boxes.iter().map(crate::app::skin_mesh_box).collect();
        let mesh = mako_render::skin_mesh::SkinMesh::new(model, &boxes);
        (!mesh.is_empty()).then(|| Arc::new(mesh))
    };
    let meshes = [
        mesh(SkinModel::Classic, classic),
        mesh(SkinModel::Slim, slim),
    ];
    renderer.entities_mut().set_skin_mesh(SKIN_SLOT, meshes);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn snapshot_player(
    position: Vec3,
    body_yaw: f32,
    model: SkinModel,
    (skin, cape): (Option<u16>, Option<u16>),
    textured: bool,
) -> PlayerInstance {
    PlayerInstance {
        position,
        body_yaw,
        pose: PlayerPose {
            limb_swing: 1.0,
            limb_amount: 0.4,
            ..PlayerPose::default()
        },
        model,
        textured,
        hurt: false,
        death: 0.0,
        skin,
        cape: cape.map(|slot| Cape {
            slot,
            shape: [CapeSwing::REST; CAPE_SEGMENTS],
        }),
        layers: SKIN_PARTS_ALL,
        local: false,
        armour: [None; ARMOUR_SLOTS],
    }
}

struct Fighter {
    dx: f32,
    yaw: f32,
    armour: Option<(u8, Option<u32>)>,
    held: Option<Worn>,
    using: bool,
    model: SkinModel,
}

fn hand_scene(renderer: &mut Renderer, icons: &ItemIcons, name: &str, textured: bool) {
    let old = HandStyle {
        old_block: matches!(name, "hand-block-old" | "hand-block-swing"),
        old_bow: name == "hand-bow-old",
        old_eat: matches!(
            name,
            "hand-eat-old" | "hand-gapple-old" | "hand-gapple-swing" | "hand-drink-old"
        ),
        use_swing: matches!(
            name,
            "hand-eat-swing" | "hand-gapple-swing" | "hand-block-swing"
        ),
        ..HandStyle::default()
    };
    let using = match name {
        "hand-block-old" | "hand-block-new" | "hand-block-hit" | "hand-block-swing" => {
            HandUse::Block
        }
        "hand-bow-old" | "hand-bow-new" => HandUse::Bow { drawn: 14.0 },
        "hand-eat-old" | "hand-eat-new" | "hand-eat-swing" | "hand-drink" | "hand-drink-old"
        | "hand-gapple-old" | "hand-gapple-new" | "hand-gapple-swing" => HandUse::Eat {
            remaining: 12.0,
            total: 32.0,
        },
        _ => HandUse::None,
    };
    let pose = HandPose {
        style: old,
        using,
        lowered: if name == "hand-equip" { 0.25 } else { 0.0 },
        swing: if matches!(
            name,
            "hand-swing" | "hand-block-hit" | "hand-eat-swing" | "hand-gapple-swing"
        ) {
            0.35
        } else if name == "hand-block-swing" {
            0.12
        } else {
            0.0
        },
        pitch: if name == "hand-map" { 60.0 } else { 0.0 },
        ..HandPose::default()
    };
    let light = pose.light(0.0);
    let lighting = renderer.world().lighting();
    let lamp = match name {
        "hand-night" => lighting.light(15, 0),
        "hand-cave" => lighting.light(0, 0),
        "hand-torch" => lighting.light(0, 13),
        _ => Lighting::FULL.light(15, 0),
    };
    if name == "hand-map" {
        use mako_world::{MapIcon, MapPatch, Maps};
        let data: Vec<u8> = (0..128 * 128usize)
            .map(|i| (((i % 128) / 8 + (i / 128) / 8) % 35 * 4 + 5) as u8)
            .collect();
        let mut maps = Maps::default();
        let icons = [
            MapIcon::from_packed(0x00, 0, 0),
            MapIcon::from_packed(0x34, 40, -30),
        ];
        let patch = MapPatch {
            columns: 128,
            rows: 128,
            x: 0,
            z: 0,
            data: &data,
        };
        maps.update(1, 0, icons.into_iter(), Some(patch));
        if let Some(map) = maps.get(1) {
            let mut rgba = vec![0u8; 128 * 128 * 4];
            map.write_rgba(&mut rgba);
            renderer.set_map_texture(0, &rgba);
            let card_icons: Vec<mako_render::MapCardIcon> = map
                .icons
                .iter()
                .map(|icon| mako_render::MapCardIcon {
                    kind: icon.kind,
                    rotation: icon.rotation,
                    x: icon.x,
                    z: icon.z,
                })
                .collect();
            let mesh = renderer.hand_entities_mut();
            mesh.clear();
            let arm = HandArm {
                model: SkinModel::Classic,
                skin: None,
                textured,
                sleeve: true,
                light,
            };
            let arms = pose.map_arms();
            mesh.hand_map_arms(arms, &arm);
            let card = mako_render::MapCard {
                slot: 0,
                icons: &card_icons,
            };
            mesh.map_card(pose.map(), &card, lamp);
        }
        return;
    }
    let mesh = renderer.hand_entities_mut();
    mesh.clear();
    mesh.set_lamp(lamp);
    if name == "hand-glint-green" {
        mesh.set_glint_tint(GREEN_GLINT);
    }
    let worn = match name {
        "hand-sword" | "hand-night" | "hand-cave" | "hand-torch" | "hand-block-old"
        | "hand-block-new" | "hand-block-hit" | "hand-block-swing" | "hand-swing"
        | "hand-equip" => Some(Worn::plain(276)),
        "hand-bow-idle" | "hand-bow-old" | "hand-bow-new" => Some(Worn::plain(261)),
        "hand-apple" | "hand-eat-old" | "hand-eat-new" | "hand-eat-swing" => Some(Worn::plain(260)),
        "hand-gapple-old" | "hand-gapple-new" | "hand-gapple-swing" => Some(Worn::plain(322)),
        "hand-pickaxe" => Some(Worn::plain(278)),
        "hand-potion" | "hand-drink" | "hand-drink-old" => Some(Worn {
            damage: 8194,
            ..Worn::plain(373)
        }),
        "hand-glint" | "hand-glint-green" => Some(Worn {
            enchanted: true,
            ..Worn::plain(276)
        }),
        "hand-block" => Some(Worn::plain(1)),
        "hand-chest" => Some(Worn::plain(54)),
        "hand-skull" => Some(Worn {
            damage: 4,
            ..Worn::plain(397)
        }),
        "player-head-skins" => Some(Worn::from_stack(&head_sample(0))),
        "hand-banner" => Some(Worn {
            damage: 1,
            ..Worn::plain(425)
        }),
        "hand-banner-pattern" => banner_showcase().into_iter().next(),
        _ => None,
    };
    let Some(worn) = worn else {
        mesh.hand_arm(
            pose.arm(),
            &HandArm {
                model: SkinModel::Classic,
                skin: None,
                textured,
                sleeve: true,
                light,
            },
        );
        return;
    };
    let held = match using {
        HandUse::Bow { drawn } => icons.held_named(crate::hand::bow_model(drawn), &worn),
        _ => icons.held(&worn),
    };
    if let Some(held) = held {
        mesh.hand_item(
            pose.item() * display_matrix(&held.model.first_person),
            &held,
            light,
        );
    }
}

fn patterned_banner(damage: i16, layers: &[(&str, u8)]) -> Worn {
    let mut look = mako_world::BannerLook {
        base: (damage & 15) as u8,
        count: 0,
        layers: [[0; 4]; mako_world::MAX_BANNER_LAYERS],
    };
    for (code, color) in layers {
        let mut entry = [0u8; 4];
        entry[..code.len()].copy_from_slice(code.as_bytes());
        entry[3] = *color;
        look.layers[usize::from(look.count)] = entry;
        look.count += 1;
    }
    Worn {
        damage,
        banner: Some(look),
        ..Worn::plain(425)
    }
}

fn banner_showcase() -> [Worn; 4] {
    [
        patterned_banner(1, &[("cr", 15), ("bo", 0)]),
        patterned_banner(11, &[("mc", 15), ("flo", 14)]),
        patterned_banner(4, &[("sku", 15), ("bri", 0)]),
        patterned_banner(2, &[("gru", 8), ("tt", 15), ("bs", 1)]),
    ]
}

fn warm_banners(icons: &ItemIcons, atlas: &mako_assets::BlockAtlas, renderer: &Renderer) {
    let plain = [1, 4, 11, 15].map(|damage| Worn {
        damage,
        ..Worn::plain(425)
    });
    for worn in banner_showcase().into_iter().chain(plain) {
        icons.held(&worn);
    }
    let view = crate::tile_view::TileView::load(atlas, renderer);
    view.pump_banners(&icons.banners(), renderer);
}

fn banner_players_scene(renderer: &mut Renderer, icons: &ItemIcons, textured: bool) {
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mesh = renderer.entities_mut();
    mesh.clear();
    for (index, worn) in banner_showcase().into_iter().enumerate() {
        let dx = 1.4 * (index as f32 - 1.5);
        let mut player = snapshot_player(
            Vec3::new(x + dx, y, z + 3.2),
            165.0 + 10.0 * index as f32,
            SkinModel::Classic,
            (None, None),
            textured,
        );
        player.pose.arm = gear::arm_pose(Some(&worn), false);
        let held = icons.held(&worn);
        mesh.player_held(&player, held.as_ref());
    }
}

fn chest_players_scene(renderer: &mut Renderer, icons: &ItemIcons, textured: bool, old: bool) {
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mesh = renderer.entities_mut();
    mesh.clear();
    mesh.set_old_look(old, true);
    let items = [
        Worn::plain(54),
        Worn::plain(146),
        Worn::plain(130),
        Worn {
            damage: 3,
            ..Worn::plain(397)
        },
        Worn {
            damage: 1,
            ..Worn::plain(425)
        },
        Worn::plain(276),
    ];
    for (index, worn) in items.into_iter().enumerate() {
        let dx = 0.95 * (index as f32 - 2.5);
        let mut player = snapshot_player(
            Vec3::new(x + dx, y, z + 3.4),
            165.0 + 6.0 * index as f32,
            SkinModel::Classic,
            (None, None),
            textured,
        );
        player.pose.arm = gear::arm_pose(Some(&worn), false);
        let held = icons.held(&worn);
        mesh.player_held(&player, held.as_ref());
    }
}

fn armour_scene(renderer: &mut Renderer, icons: &ItemIcons, textured: bool) {
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mut stone = Worn::plain(1);
    stone.damage = 0;
    let mut enchanted = Worn::plain(276);
    enchanted.enchanted = true;
    let fighters = [
        Fighter {
            dx: -1.9,
            yaw: 140.0,
            armour: Some((3, None)),
            held: Some(enchanted),
            using: false,
            model: SkinModel::Classic,
        },
        Fighter {
            dx: -0.95,
            yaw: 210.0,
            armour: Some((2, None)),
            held: Some(stone),
            using: false,
            model: SkinModel::Slim,
        },
        Fighter {
            dx: 0.0,
            yaw: 165.0,
            armour: Some((0, Some(0xb02e26))),
            held: Some(Worn::plain(261)),
            using: true,
            model: SkinModel::Classic,
        },
        Fighter {
            dx: 0.95,
            yaw: 195.0,
            armour: Some((4, None)),
            held: Some(Worn::plain(267)),
            using: true,
            model: SkinModel::Classic,
        },
        Fighter {
            dx: 1.9,
            yaw: 145.0,
            armour: Some((1, None)),
            held: Some(Worn::plain(322)),
            using: false,
            model: SkinModel::Slim,
        },
    ];
    let mesh = renderer.entities_mut();
    mesh.clear();
    for fighter in fighters {
        let mut equipment = [const { None }; EQUIPMENT_SLOTS];
        equipment[SLOT_HELD] = fighter.held;
        if let Some((material, dye)) = fighter.armour {
            let first = 298 + u16::from(material) * 4;
            for (slot, place) in equipment.iter_mut().enumerate().skip(1) {
                let mut worn = Worn::plain(first + (4 - slot) as u16);
                worn.dye = dye;
                *place = Some(worn);
            }
        }
        let mut player = snapshot_player(
            Vec3::new(x + fighter.dx, y, z + 3.2),
            fighter.yaw,
            fighter.model,
            (None, None),
            textured,
        );
        player.pose.arm = gear::arm_pose(equipment[SLOT_HELD].as_ref(), fighter.using);
        player.armour = gear::armour_from(&equipment);
        let held = equipment[SLOT_HELD]
            .as_ref()
            .and_then(|worn| icons.held(worn));
        mesh.player_held(&player, held.as_ref());
    }
}

fn push_players(renderer: &mut Renderer, scene: &Scene, textured: bool) -> Result<()> {
    let custom = load_custom(renderer, scene)?;
    let custom_model = if scene.name == Some("players-slim") {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    };
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mesh = renderer.entities_mut();
    mesh.clear();
    let at = |dx: f32| Vec3::new(x + dx, y, z + 4.0);
    if scene.name == Some("players-sleeping") {
        for (dx, head) in [
            (2.0, [0.0, 1.0]),
            (0.7, [0.0, -1.0]),
            (-0.7, [1.0, 0.0]),
            (-2.0, [-1.0, 0.0]),
        ] {
            let lying = snapshot_player(at(dx), 0.0, custom_model, (None, None), textured);
            mesh.player_sleeping(&lying, None, head);
        }
        return Ok(());
    }
    mesh.player(&snapshot_player(
        at(2.0),
        180.0,
        SkinModel::Classic,
        (None, None),
        textured,
    ));
    mesh.player(&snapshot_player(
        at(0.7),
        180.0,
        SkinModel::Slim,
        (None, None),
        textured,
    ));
    mesh.player(&snapshot_player(
        at(-0.7),
        150.0,
        custom_model,
        custom,
        textured,
    ));
    mesh.player(&snapshot_player(
        at(-2.0),
        20.0,
        custom_model,
        custom,
        textured,
    ));
    Ok(())
}

const CAPE_SCENE_LIFT: f32 = 30.0;

fn cape_scene(renderer: &mut Renderer, textured: bool) -> Result<()> {
    let cape = crate::cosmetics::CapeChoice::from_item("mako_beta")
        .unwrap_or_default()
        .texture()
        .context("no built-in cape")?;
    let image = mako_assets::player_cape(&cape.1)?;
    let slot = renderer
        .set_skin_slot(CAPE_SLOT, &image)
        .then_some(CAPE_SLOT);
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mesh = renderer.entities_mut();
    mesh.clear();
    for (dx, yaw, step, ticks) in [
        (2.6, 90.0, [0.0, 0.0], 20),
        (1.3, 90.0, [0.216, 0.0], 40),
        (0.0, 90.0, [0.28, 0.0], 40),
        (-1.3, 90.0, [0.28, -0.5], 5),
        (-2.6, 0.0, [0.0, 0.0], 4),
    ] {
        let mut feet = [0.0_f64; 3];
        let turning = step == [0.0, 0.0] && yaw == 0.0;
        let mut cloth = crate::cape_cloth::CapeCloth::new(feet, yaw);
        for tick in 0..ticks {
            feet[0] -= step[0];
            feet[1] += step[1];
            let turn = if turning {
                18.0 * (3 - tick) as f32
            } else {
                0.0
            };
            cloth.tick(feet, yaw + turn, false);
        }
        let mut player = snapshot_player(
            Vec3::new(x + dx, y + CAPE_SCENE_LIFT, z + 4.0),
            yaw,
            SkinModel::Classic,
            (None, slot),
            textured,
        );
        if let Some(cape) = &mut player.cape {
            cape.shape = cloth.sample(1.0, ticks as f32);
        }
        mesh.player(&player);
    }
    Ok(())
}

const HATS_DIR: &str = "brand/cosmetics/hats";
const HATS_PER_SHOT: usize = 3;
const DIAMOND_MATERIAL: u8 = 3;
const DIAMOND_HELMET_SLOT: usize = 3;
const HALO_FRAMES: u16 = 144;
const HALO_NIGHT_PHASE: f32 = 0.2;
const HALO_NIGHT_LAMP: [f32; 3] = [0.22, 0.22, 0.32];
const HALO_RAISE: f64 = 1.0;
const HALO_PITCH: f32 = 20.0;

#[derive(Clone, Copy)]
struct HaloShot {
    phase: f32,
    night: bool,
}

fn halo_shot(name: Option<&str>) -> Option<HaloShot> {
    let rest = name?.strip_prefix("hats-halo-")?;
    if rest == "night" {
        return Some(HaloShot {
            phase: HALO_NIGHT_PHASE,
            night: true,
        });
    }
    let frame = rest.parse::<u16>().ok().filter(|at| *at < HALO_FRAMES)?;
    Some(HaloShot {
        phase: f32::from(frame) / f32::from(HALO_FRAMES),
        night: false,
    })
}

fn halo_scene(renderer: &mut Renderer, shot: HaloShot, textured: bool) -> Result<()> {
    let folder = std::env::var_os("MAKO_HATS_DIR")
        .map_or_else(
            || std::path::PathBuf::from(HATS_DIR),
            std::path::PathBuf::from,
        )
        .join("hat_halo");
    let read = |name: &str| {
        std::fs::read(folder.join(name))
            .with_context(|| format!("cannot read {}/{name}", folder.display()))
    };
    let (model, image) = crate::model_cosmetics::read_art(
        "hat_halo",
        &read("geometry.json")?,
        &read("texture.png")?,
        mako_render::Attach::Head,
    )?;
    anyhow::ensure!(
        renderer.set_cosmetic_texture(0, &image),
        "cannot upload the halo texture"
    );
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let mesh = renderer.entities_mut();
    mesh.clear();
    if shot.night {
        mesh.set_lamp(HALO_NIGHT_LAMP);
    }
    mesh.wear(mako_render::WornModel {
        model: Arc::new(model),
        texture: 0,
        over_armour: false,
        replaces_helmet: true,
        phase: shot.phase,
    });
    mesh.player(&snapshot_player(
        Vec3::new(x, y, z + 1.7),
        160.0,
        SkinModel::Classic,
        (None, None),
        textured,
    ));
    Ok(())
}

struct HatShot {
    side: bool,
    group: usize,
    helmet: bool,
}

fn snapshot_hats() -> Result<()> {
    let dir = std::env::var_os("MAKO_HATS_DIR").map_or_else(
        || std::path::PathBuf::from(HATS_DIR),
        std::path::PathBuf::from,
    );
    let mut folders: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("cannot read {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join("geometry.json").is_file())
        .collect();
    folders.sort();
    let mut items = Vec::new();
    for folder in folders {
        let read = |name: &str| {
            std::fs::read(folder.join(name))
                .with_context(|| format!("cannot read {}/{name}", folder.display()))
        };
        let meta: serde_json::Value = serde_json::from_slice(&read("item.json")?)?;
        let attach = meta["attach"]
            .as_str()
            .and_then(mako_render::Attach::from_name)
            .context("item.json needs a valid attach")?;
        let (model, image) = crate::model_cosmetics::read_art(
            meta["item"].as_str().unwrap_or_default(),
            &read("geometry.json")?,
            &read("texture.png")?,
            attach,
        )?;
        let text = |key: &str| -> Arc<str> { meta[key].as_str().unwrap_or_default().into() };
        let source = match meta["source"].as_str() {
            Some("coins") => crate::cosmetics::Source::Coins,
            Some("free") => crate::cosmetics::Source::Free,
            Some("private") => crate::cosmetics::Source::Private,
            _ => crate::cosmetics::Source::Code,
        };
        let id = text("item");
        items.push(crate::model_cosmetics::ModelItem {
            item: id.clone(),
            label: text("label"),
            hint: text("hint"),
            locked: text("locked"),
            about: text("about"),
            order: meta["order"].as_i64().unwrap_or(0),
            key: id,
            attach,
            over_armour: meta["over_armour"].as_bool().unwrap_or(false),
            model: Arc::new(model),
            texture: Arc::new(image),
            meta: crate::cosmetics::ItemMeta {
                source,
                price_coins: meta["price_coins"]
                    .as_u64()
                    .and_then(|price| u32::try_from(price).ok()),
                added: meta["added"].as_str().map(Arc::from),
                ..crate::cosmetics::ItemMeta::default()
            },
        });
    }
    crate::model_cosmetics::apply(items);
    Ok(())
}

fn hat_shot(name: Option<&str>) -> Option<HatShot> {
    let rest = name?.strip_prefix("hats-")?;
    let (helmet, rest) = match rest.strip_prefix("helmet-") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let (view, group) = rest.split_once('-')?;
    let side = match view {
        "front" => false,
        "side" => true,
        _ => return None,
    };
    let group = usize::from(group.bytes().next()?.checked_sub(b'a')?);
    Some(HatShot {
        side,
        group,
        helmet,
    })
}

fn hats_scene(renderer: &mut Renderer, shot: &HatShot, textured: bool) -> Result<()> {
    let dir = std::env::var_os("MAKO_HATS_DIR").map_or_else(
        || std::path::PathBuf::from(HATS_DIR),
        std::path::PathBuf::from,
    );
    let mut folders: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("cannot read {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join("geometry.json").is_file())
        .collect();
    folders.sort();
    let group = folders
        .chunks(HATS_PER_SHOT)
        .nth(shot.group)
        .unwrap_or_default();
    let mut worn = Vec::new();
    for (index, folder) in group.iter().enumerate() {
        let read = |name: &str| {
            std::fs::read(folder.join(name))
                .with_context(|| format!("cannot read {}/{name}", folder.display()))
        };
        let item: serde_json::Value = serde_json::from_slice(&read("item.json")?)?;
        let attach = item["attach"]
            .as_str()
            .and_then(mako_render::Attach::from_name)
            .context("item.json needs a valid attach")?;
        let (model, image) = crate::model_cosmetics::read_art(
            item["item"].as_str().unwrap_or_default(),
            &read("geometry.json")?,
            &read("texture.png")?,
            attach,
        )?;
        let texture = u16::try_from(index)?;
        anyhow::ensure!(
            renderer.set_cosmetic_texture(texture, &image),
            "cannot upload the texture of {}",
            folder.display()
        );
        worn.push(mako_render::WornModel {
            model: Arc::new(model),
            texture,
            over_armour: item["over_armour"].as_bool().unwrap_or(false),
            replaces_helmet: true,
            phase: 0.0,
        });
    }
    let (x, y, z) = (SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32);
    let yaw = if shot.side { 90.0 } else { 180.0 };
    let mesh = renderer.entities_mut();
    mesh.clear();
    for (index, item) in worn.into_iter().enumerate() {
        let at = Vec3::new(x + (index as f32 - 1.0) * 1.1, y, z + 2.6);
        mesh.wear(item);
        let mut player = snapshot_player(at, yaw, SkinModel::Classic, (None, None), textured);
        if shot.helmet {
            player.armour[DIAMOND_HELMET_SLOT] = Some(mako_render::Armour {
                material: DIAMOND_MATERIAL,
                dye: None,
                enchanted: false,
            });
        }
        mesh.player(&player);
    }
    Ok(())
}

fn firework_scene(renderer: &mut Renderer, world: &World, camera: &Camera, ticks: u32) {
    use mako_particles::firework::{Explosion, Shape, burst};
    let mut system = mako_particles::ParticleSystem::new(7);
    let forward = camera.forward();
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let origin = camera.position + forward * 14.0 + Vec3::Y * 2.0;
    let explosion = |shape, colour: u32, fade: Option<u32>, flicker, trail| Explosion {
        shape,
        flicker,
        trail,
        colours: vec![colour],
        fades: fade.into_iter().collect(),
    };
    let shows = [
        (
            explosion(Shape::SmallBall, 0xb3312c, None, false, false),
            -6.0,
            0.0,
        ),
        (
            explosion(Shape::LargeBall, 0x253192, Some(0xf0f0f0), false, false),
            -3.0,
            3.0,
        ),
        (
            explosion(Shape::Star, 0xeb8844, None, false, false),
            0.0,
            0.0,
        ),
        (
            explosion(Shape::Creeper, 0x41cd34, None, true, false),
            3.0,
            3.0,
        ),
        (
            explosion(Shape::Burst, 0xf0f0f0, Some(0xb3312c), false, true),
            6.0,
            0.0,
        ),
    ];
    for (explosion, x, y) in shows {
        let at = origin + right * x + Vec3::Y * y;
        burst(
            &mut system,
            [f64::from(at.x), f64::from(at.y), f64::from(at.z)],
            &[explosion],
        );
    }
    for _ in 0..ticks {
        system.tick(world);
    }
    system.fill(renderer.particle_batch_mut(), 0.5);
}

fn particle_scene(
    renderer: &mut Renderer,
    atlas: &mako_assets::BlockAtlas,
    world: &World,
    camera: &Camera,
) {
    use mako_particles::spawn as ids;
    let mut particles = crate::particles::Particles::new();
    particles.set_tiles(mako_render::BlockTiles::new(atlas));
    let forward = camera.forward();
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let origin = camera.position + forward * 3.5;
    let at = |x: f32, y: f32| {
        let p = origin + right * x + Vec3::Y * y;
        [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
    };
    let system = &mut particles.system;
    let kinds = [
        ids::FLAME,
        ids::SMOKE,
        ids::HEART,
        ids::SPELL,
        ids::CRIT,
        ids::PORTAL,
        ids::REDSTONE,
        ids::CLOUD,
    ];
    for (i, id) in kinds.into_iter().enumerate() {
        for _ in 0..24 {
            let x = -2.1 + i as f32 * 0.6;
            if let Some(p) = mako_particles::make(id, at(x, -0.2), [0.0; 3], None, &mut system.rng)
            {
                system.push(p);
            }
        }
    }
    let [bx, by, bz] = at(0.0, -1.0).map(|v| v.floor() as i32);
    let stone = particles
        .texture(mako_world::BlockState::new(1, 0))
        .map(mako_particles::BlockTexture::plain);
    mako_particles::break_block(&mut particles.system, [bx, by, bz], stone);
    mako_particles::explosion(
        &mut particles.system,
        at(-1.5, 0.8).map(|v| v as f32),
        4.0,
        &[],
    );
    for _ in 0..4 {
        particles.system.tick(world);
    }
    particles.system.fill(renderer.particle_batch_mut(), 0.5);
}

const TERRAIN_SCENES: [(&str, &[u8], f32, f32, f64); 12] = [
    ("terrain-forest", &[4, 27], 0.0, 4.0, 0.5),
    ("terrain-hills", &[3, 34], 30.0, 8.0, 16.0),
    ("terrain-river", &[7], 0.0, 20.0, 6.0),
    ("terrain-beach", &[16], 0.0, 10.0, 6.0),
    ("terrain-desert", &[2], 0.0, 14.0, 8.0),
    ("terrain-taiga", &[5, 30], 0.0, 18.0, 12.0),
    ("terrain-jungle", &[21], 0.0, 10.0, 2.0),
    ("terrain-plains", &[1], 0.0, 14.0, 8.0),
    ("terrain-swamp", &[6], 0.0, 16.0, 8.0),
    ("terrain-roofed", &[29], 0.0, 18.0, 12.0),
    ("terrain-savanna", &[35], 0.0, 14.0, 8.0),
    ("terrain-snow", &[12], 0.0, 14.0, 8.0),
];

type SceneStart = (World, (f64, f64, f64, f32, f32));

#[derive(Debug, Clone, Copy)]
struct Horizon {
    at: [f64; 3],
    yaw: f32,
    pitch: f32,
    exact: u8,
    far: Option<u32>,
}

fn horizon_view(terrain: &mako_integrated_server::Terrain, name: &str) -> Option<Horizon> {
    let (name, real) = match name.strip_suffix(HORIZON_REAL_SUFFIX) {
        Some(base) => (base, true),
        None => (name, false),
    };
    let spawn = terrain.spawn_pos();
    let (sx, sz) = (spawn[0].floor() as i32, spawn[2].floor() as i32);
    let find = |want: &dyn Fn(i32, i32) -> bool| {
        (0..64)
            .flat_map(|r: i32| (-r..=r).flat_map(move |a| [(a, -r), (a, r), (-r, a), (r, a)]))
            .map(|(dx, dz)| (sx + dx * 64, sz + dz * 64))
            .find(|&(x, z)| want(x, z))
    };
    let land = |x: i32, z: i32| terrain.surface(x, z).water_level.is_none();
    let eye = |x: i32, z: i32, lift: f64| {
        let surface = terrain.surface(x, z);
        let top = surface
            .water_level
            .unwrap_or(surface.height)
            .max(surface.height);
        [
            f64::from(x) + 0.5,
            f64::from(top) + 1.62 + lift,
            f64::from(z) + 0.5,
        ]
    };
    let (at, yaw, pitch) = match name {
        "horizon-seam" => (eye(sx, sz, 24.0), 0.0, -0.16),
        "horizon-high" => (eye(sx, sz, 90.0), 0.0, -0.9),
        "horizon-ground" => (eye(sx, sz, 2.0), 0.0, -0.02),
        "horizon-forest" => {
            let (x, z) = find(&|x, z| {
                land(x, z)
                    && terrain
                        .forest(terrain.surface(x, z).biome)
                        .is_some_and(|forest| forest.cover > 0.6)
                    && [(-256, 0), (256, 0), (0, -256)].iter().all(|(dx, dz)| {
                        terrain
                            .forest(terrain.surface(x + dx, z + dz).biome)
                            .is_some_and(|forest| forest.cover > 0.5)
                    })
            })?;
            (eye(x, z, 30.0), 0.0, -0.12)
        }
        "horizon-mountains" => {
            let (x, z) = find(&|x, z| terrain.surface(x, z).height >= 96)?;
            (eye(x, z + 300, 20.0), 0.0, 0.02)
        }
        "horizon-ocean" => {
            let (x, z) = find(&|x, z| {
                [(0, 0), (0, -300), (0, -600)].iter().all(|(dx, dz)| {
                    let surface = terrain.surface(x + dx, z + dz);
                    surface
                        .water_level
                        .is_some_and(|level| level - surface.height > 6)
                })
            })?;
            (eye(x, z, 16.0), 0.0, -0.08)
        }
        _ => return None,
    };
    Some(Horizon {
        at,
        yaw,
        pitch,
        exact: if real { HORIZON_REAL } else { HORIZON_EXACT },
        far: (!real).then_some(HORIZON_FAR),
    })
}

fn horizon_world(terrain: mako_integrated_server::Terrain, view: &Horizon) -> World {
    let (mut session, mut world, _) = crate::sandbox::open(
        terrain,
        mako_integrated_server::ChunkStore::default(),
        Some(view.at),
    );
    session.set_view(view.exact);
    let started = Instant::now();
    let mut relit = Vec::new();
    while started.elapsed() < Duration::from_secs(1500) {
        session.grow(view.at[0], view.at[2]);
        session.deliver(|(cx, cz, column)| {
            world.insert_lit_column(mako_world::ColumnPos { x: cx, z: cz }, column, &mut relit);
            relit.clear();
        });
        if session.settled() && session.lod_near_chunks() >= u32::from(view.exact) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    world
}

fn terrain_scene(name: &str) -> Option<SceneStart> {
    let &(_, targets, yaw, pitch, lift) = TERRAIN_SCENES.iter().find(|scene| scene.0 == name)?;
    for seed in 1..80 {
        let terrain = mako_integrated_server::Terrain::new(seed);
        let spawn = terrain.spawn_pos();
        let (sx, sz) = (spawn[0].floor() as i32 >> 4, spawn[2].floor() as i32 >> 4);
        let inside = |x: i32, z: i32| {
            [(0, 0), (24, 0), (-24, 0), (0, 24), (0, -24)]
                .iter()
                .all(|(dx, dz)| {
                    terrain
                        .biome_at(x + dx, z + dz)
                        .is_some_and(|id| targets.contains(&id))
                })
        };
        let found = (0..28)
            .flat_map(|r: i32| (-r..=r).flat_map(move |a| [(a, -r), (a, r), (-r, a), (r, a)]))
            .map(|(dx, dz)| ((sx + dx) * 16 + 8, (sz + dz) * 16 + 8))
            .find(|&(x, z)| inside(x, z));
        let Some((x, z)) = found else {
            continue;
        };
        let (_, world, _) = crate::sandbox::open(
            terrain,
            mako_integrated_server::ChunkStore::default(),
            Some([f64::from(x) + 0.5, 100.0, f64::from(z) + 0.5]),
        );
        let ground = |x: i32, z: i32| {
            (1..200)
                .rev()
                .find(|&y| matches!(world.block(x, y, z).id(), 2 | 3 | 12 | 13 | 78 | 82 | 110))
        };
        for r in 0..10 {
            for (dx, dz) in (-r..=r).flat_map(|a| [(a, -r), (a, r), (-r, a), (r, a)]) {
                let (gx, gz) = (x + dx, z + dz);
                let Some(y) = ground(gx, gz) else {
                    continue;
                };
                let open = (y + 1..y + 6).all(|h| world.block(gx, h, gz).is_air());
                if open {
                    return Some((
                        world,
                        (
                            f64::from(gx) + 0.5,
                            f64::from(y) + 1.0 + lift,
                            f64::from(gz) + 0.5,
                            yaw,
                            pitch,
                        ),
                    ));
                }
            }
        }
    }
    None
}

fn trees_world(second: bool) -> SceneStart {
    use mako_integrated_server::{TreeShape, grow_tree, state_id, state_meta};
    let mut world = World::new();
    for cx in -3..=3 {
        for cz in -2..=4 {
            world.insert_column(
                mako_world::ColumnPos { x: cx, z: cz },
                mako_world::Column::empty(),
            );
        }
    }
    for x in -48..48 {
        for z in -32..64 {
            world.set_block(x, 58, z, BlockState::new(3, 0));
            world.set_block(x, 59, z, BlockState::new(2, 0));
        }
    }
    let rows = [
        [
            TreeShape::SmallOak,
            TreeShape::FancyOak,
            TreeShape::SwampOak,
            TreeShape::Birch,
            TreeShape::Spruce,
        ],
        [
            TreeShape::Pine,
            TreeShape::SmallJungle,
            TreeShape::BigJungle,
            TreeShape::Acacia,
            TreeShape::DarkOak,
        ],
    ];
    for (row, shapes) in rows
        .iter()
        .enumerate()
        .filter(|(row, _)| (*row == 1) == second)
    {
        for (i, &shape) in shapes.iter().enumerate() {
            let x = -20 + i as i32 * 10;
            let z = 14;
            grow_tree(shape, 11 + i as u64 * 7 + row as u64, |off, part| {
                let state = shape.state(part);
                let cell = (x + off[0], 59 + off[1], z + off[2]);
                if world.block(cell.0, cell.1, cell.2).is_air()
                    || matches!(part, mako_integrated_server::TreePart::Log(_))
                {
                    world.set_block(
                        cell.0,
                        cell.1,
                        cell.2,
                        BlockState::new(state_id(state), state_meta(state)),
                    );
                }
            });
        }
    }
    world.compute_light();
    (world, (0.5, 62.0, -10.0, 0.0, 5.0))
}

const OBJECT_SCENES: [&str; 14] = [
    "objects-pistons",
    "objects-banners",
    "objects-skulls",
    "objects-maps",
    "objects-projectiles",
    "objects-glint",
    "objects-items",
    "objects-items-2d",
    "objects-items-physics",
    "objects-hanging",
    "objects-vehicles",
    "objects-stands",
    "objects-fire",
    "objects-light",
];
const MOB_SCENES: [&str; 10] = [
    "mobs-cave",
    "mobs-horses",
    "mobs-layers",
    "mobs-hostile",
    "mobs-small",
    "mobs-slimes",
    "mobs-farm",
    "mobs-pets",
    "mobs-misc",
    "mobs-big",
];
const MOB_SCENE_LIFT: f32 = 14.0;

fn mob_row(name: &str) -> (f32, f32, Vec<(MobKind, MobLook)>) {
    let plain = |kind| (kind, MobLook::default());
    let with = |kind, f: fn(&mut MobLook)| {
        let mut look = MobLook::default();
        f(&mut look);
        (kind, look)
    };
    use MobKind::*;
    match name {
        "mobs-hostile" | "mobs-cave" => (
            5.5,
            2.0,
            vec![
                plain(Zombie),
                plain(Skeleton),
                plain(Creeper),
                plain(Spider),
                plain(Enderman),
            ],
        ),
        "mobs-small" => (
            5.0,
            1.8,
            vec![
                plain(Witch),
                plain(Blaze),
                plain(CaveSpider),
                plain(PigZombie),
                plain(Silverfish),
                plain(Endermite),
            ],
        ),
        "mobs-slimes" => (
            7.0,
            2.6,
            vec![
                with(Slime, |l| l.size = 2),
                with(MagmaCube, |l| l.size = 2),
                plain(Guardian),
                with(Skeleton, |l| l.variant = 1),
                plain(Bat),
            ],
        ),
        "mobs-farm" => (
            5.5,
            2.0,
            vec![
                plain(Pig),
                plain(Cow),
                plain(Sheep),
                plain(Chicken),
                plain(Villager),
            ],
        ),
        "mobs-horses" => (
            6.5,
            2.2,
            vec![
                with(Horse, |l| {
                    l.color = 0;
                    l.marking = 3;
                }),
                with(Horse, |l| {
                    l.color = 2;
                    l.marking = 1;
                    l.armour = 3;
                }),
                with(Horse, |l| l.variant = 1),
                with(Horse, |l| l.variant = 2),
                with(Horse, |l| l.variant = 3),
                with(Horse, |l| l.variant = 4),
            ],
        ),
        "mobs-layers" => (
            6.0,
            2.4,
            vec![
                with(Creeper, |l| l.bits = 1),
                with(Enderman, |l| {
                    l.carried = 2;
                    l.bits = 0;
                }),
                with(Wolf, |l| l.bits = 4),
                with(Guardian, |l| l.attacking = true),
                with(Wither, |l| l.armoured = true),
            ],
        ),
        "mobs-pets" => (
            5.5,
            2.0,
            vec![
                plain(Wolf),
                plain(Horse),
                plain(Rabbit),
                plain(Ocelot),
                plain(Squid),
            ],
        ),
        "mobs-misc" => (
            6.0,
            1.9,
            vec![
                plain(Snowman),
                plain(IronGolem),
                plain(Witch),
                plain(Mooshroom),
                with(Sheep, |l| l.color = 11),
                with(Pig, |l| l.baby = true),
                with(Zombie, |l| l.baby = true),
            ],
        ),
        _ => (
            16.0,
            8.0,
            vec![plain(Ghast), plain(Wither), plain(Giant), plain(Dragon)],
        ),
    }
}

const MAP_WALL: (u16, u16) = (3, 2);

fn map_wall_pixels(column: u16, row: u16) -> Vec<u8> {
    let size = MAP_PIXELS as usize;
    let width = (size * usize::from(MAP_WALL.0)) as f32;
    let height = (size * usize::from(MAP_WALL.1)) as f32;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let gx = (usize::from(column) * size + x) as f32;
            let gy = (usize::from(row) * size + y) as f32;
            let dx = gx - width * 0.5;
            let dy = gy - height * 0.55;
            let sun = (dx * dx + dy * dy).sqrt() < height * 0.3;
            let t = gy / height;
            let pixel = if sun {
                [250, 120 + (t * 80.0) as u8, 60, 255]
            } else if gy > height * 0.8 {
                [40, 70 + (t * 40.0) as u8, 120, 255]
            } else {
                [30 + (t * 120.0) as u8, 40, 90 + (t * 60.0) as u8, 255]
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    rgba
}

fn objects_scene(renderer: &mut Renderer, icons: &ItemIcons, name: &str, textured: bool) {
    let lift = SPAWN.1 as f32 + MOB_SCENE_LIFT;
    let (x, z) = (SPAWN.0 as f32, SPAWN.2 as f32);
    if name == "objects-maps" {
        for row in 0..MAP_WALL.1 {
            for column in 0..MAP_WALL.0 {
                renderer.set_map_texture(row * MAP_WALL.0 + column, &map_wall_pixels(column, row));
            }
        }
    }
    let day = Lighting::FULL.light(15, 0);
    let held = |id: u16| icons.held(&Worn::plain(id));
    let right = Vec3::NEG_X;
    let up = Vec3::Y;
    let mesh = renderer.entities_mut();
    mesh.clear();
    match name {
        "objects-items" | "objects-items-2d" | "objects-items-physics" => {
            let row = |dz: f32| z + 5.0 + dz;
            for (i, (id, count)) in [
                (276u16, 1u8),
                (1, 1),
                (260, 5),
                (264, 30),
                (50, 64),
                (297, 1),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(item) = held(id) {
                    let at = Vec3::new(x - 4.0 + i as f32 * 1.6, lift + 1.9, row(0.0));
                    let spin = 0.6 + i as f32 * 0.5;
                    match name {
                        "objects-items-2d" if !item.model.block => {
                            let basis = (right, up, right.cross(up));
                            mesh.item_entity_facing(at, 0.1, &item, basis, day);
                        }
                        "objects-items-physics" => {
                            let floor = Vec3::new(at.x, lift, at.z);
                            mesh.item_entity_resting(floor, spin, count, &item, day);
                        }
                        _ => mesh.item_entity(at, spin, 0.1, count, &item, day),
                    }
                }
            }
            for (i, count) in [1i16, 5, 20, 80, 200, 700, 1500, 3000]
                .into_iter()
                .enumerate()
            {
                let at = Vec3::new(x - 4.5 + i as f32 * 1.3, lift + 0.8, row(0.0));
                mesh.xp_orb(at, count, 3.0 + i as f32, right, up, day);
            }
            for (i, (id, meta)) in [(12u16, 0i16), (13, 0), (145, 0), (46, 0)]
                .into_iter()
                .enumerate()
            {
                let mut worn = Worn::plain(id);
                worn.damage = meta;
                if let Some(block) = icons.held(&worn) {
                    let at = Vec3::new(x - 4.5 + i as f32 * 1.4, lift - 0.8, row(0.5));
                    mesh.block_cube(at, &block, 0.98, day, 0.0);
                }
            }
            if let Some(tnt) = held(46) {
                for (i, fuse) in [75.0f32, 34.0, 4.0].into_iter().enumerate() {
                    let at = Vec3::new(x + 1.0 + i as f32 * 1.6, lift - 0.8, row(0.5));
                    mesh.block_cube(at, &tnt, 0.98 * tnt_swell(fuse), day, tnt_flash(fuse));
                }
            }
        }
        "objects-maps" => {
            let wall = Vec3::new((x - 2.0).floor(), (lift + 0.5).floor(), (z + 5.0).floor());
            for row in 0..MAP_WALL.1 {
                for column in 0..MAP_WALL.0 {
                    let at = wall + Vec3::new(-f32::from(column), -f32::from(row), 0.0);
                    let card = MapCard {
                        slot: row * MAP_WALL.0 + column,
                        icons: &[],
                    };
                    mesh.item_frame(at, 2, FrameContent::Map(Some(&card)), 0, day);
                }
            }
            let sword = held(276);
            let beside = wall + Vec3::new(2.0, 0.0, 0.0);
            let sword = sword
                .as_ref()
                .map_or(FrameContent::Empty, FrameContent::Item);
            mesh.item_frame(beside, 2, sword, 0, day);
            mesh.item_frame(beside + Vec3::NEG_Y, 2, FrameContent::Empty, 0, day);
            mesh.item_frame(
                beside + Vec3::NEG_Y * 2.0,
                2,
                FrameContent::Map(None),
                0,
                day,
            );
        }
        "objects-hanging" => {
            for (i, motive) in [0u8, 7, 12, 14, 20, 24].into_iter().enumerate() {
                let at = Vec3::new(x - 7.0 + i as f32 * 2.9, lift + 0.8, z + 6.0);
                mesh.painting(at, motive, 2, day);
            }
            let sword = held(276);
            let apple = held(260);
            for i in 0..4u8 {
                let at = Vec3::new(x - 2.5 + f32::from(i) * 1.5, lift - 0.8, z + 6.0);
                let item = if i % 2 == 0 {
                    sword.as_ref()
                } else {
                    apple.as_ref()
                };
                let item = item.map_or(FrameContent::Empty, FrameContent::Item);
                mesh.item_frame(at, 2, item, i * 2, day);
            }
        }
        "objects-pistons" => {
            let draw = |mesh: &mut mako_render::EntityMesh, state: BlockState, at: Vec3| {
                if let Some(model) = icons.block_model(state) {
                    mesh.block_cube(at, &model, 1.0, day, 0.0);
                }
            };
            for (row, id) in [33u16, 29].into_iter().enumerate() {
                let z0 = z + 4.0 + row as f32 * 3.0;
                for (column, progress) in [0.0f32, 0.5, 1.0].into_iter().enumerate() {
                    let x0 = x - 8.0 + column as f32 * 5.0;
                    let sticky = if id == 29 { 8 } else { 0 };
                    draw(mesh, BlockState::new(id, 5 | 8), Vec3::new(x0, lift, z0));
                    draw(
                        mesh,
                        BlockState::new(34, 5 | sticky),
                        Vec3::new(x0 + progress, lift, z0),
                    );
                    draw(
                        mesh,
                        BlockState::new(53, 0),
                        Vec3::new(x0 + 1.0 + progress, lift, z0),
                    );
                }
            }
            draw(
                mesh,
                BlockState::new(33, 1),
                Vec3::new(x + 8.0, lift, z + 4.0),
            );
            draw(
                mesh,
                BlockState::new(33, 2),
                Vec3::new(x + 10.0, lift, z + 4.0),
            );
            draw(
                mesh,
                BlockState::new(85, 0),
                Vec3::new(x + 8.0, lift, z + 7.0),
            );
            draw(
                mesh,
                BlockState::new(50, 5),
                Vec3::new(x + 10.0, lift, z + 7.0),
            );
        }
        "objects-vehicles" => {
            mesh.boat(Vec3::new(x - 3.0, lift, z + 5.0), 150.0, 8.0, day, false);
            mesh.minecart(
                Vec3::new(x - 1.0, lift, z + 5.0),
                CartTilt {
                    yaw: 160.0,
                    pitch: 25.0,
                    wobble: 0.0,
                },
                None,
                day,
                false,
            );
            let contents = [54u16, 61, 46];
            for (i, id) in contents.into_iter().enumerate() {
                let block = held(id);
                let at = Vec3::new(x + 1.0 + i as f32 * 2.0, lift, z + 5.0);
                let tilt = CartTilt {
                    yaw: 200.0 - i as f32 * 15.0,
                    ..CartTilt::default()
                };
                mesh.minecart(at, tilt, block.as_ref(), day, false);
            }
        }
        "objects-stands" => {
            let equip = |first: u16, dye: Option<u32>| {
                let mut armour = [None; ARMOUR_SLOTS];
                for (slot, place) in armour.iter_mut().enumerate() {
                    *place = Some(mako_render::Armour {
                        material: first as u8,
                        dye: if first == 0 { dye } else { None },
                        enchanted: first == 3,
                    });
                    let _ = slot;
                }
                armour
            };
            let stands = [
                (false, true, [None; ARMOUR_SLOTS]),
                (true, true, [None; ARMOUR_SLOTS]),
                (true, false, equip(3, None)),
                (true, true, equip(2, None)),
                (false, true, equip(0, Some(0xb02e26))),
            ];
            let sword = held(276);
            for (i, (arms, base, armour)) in stands.into_iter().enumerate() {
                let mut pose = mako_world::STAND_DEFAULT_POSE;
                if i == 3 {
                    pose[3] = [-80.0, 20.0, 0.0];
                    pose[0] = [10.0, 30.0, 0.0];
                }
                let stand = StandInstance {
                    position: Vec3::new(x - 4.0 + i as f32 * 2.0, lift, z + 5.0),
                    yaw: 165.0 + i as f32 * 8.0,
                    pose,
                    small: i == 4,
                    arms,
                    base,
                    visible: true,
                    armour,
                    hurt: false,
                };
                mesh.armor_stand(
                    &stand,
                    if i == 3 { sword.as_ref() } else { None },
                    None,
                    day,
                );
            }
        }
        "objects-projectiles" => {
            let toward = Vec3::NEG_Z;
            let basis = (right, up, toward);
            let y = lift + 1.2;
            for (i, (yaw, pitch)) in [(0.0f32, 0.0f32), (90.0, 20.0), (45.0, -30.0)]
                .into_iter()
                .enumerate()
            {
                let at = Vec3::new(x - 5.0 + i as f32 * 1.4, y, z + 5.0);
                mesh.arrow(at, arrow_direction(yaw, pitch), day);
            }
            for (i, (id, size)) in [
                (332u16, 0.5f32),
                (344, 0.5),
                (368, 0.5),
                (373, 0.5),
                (384, 0.5),
                (385, 1.5),
            ]
            .into_iter()
            .enumerate()
            {
                let mut worn = Worn::plain(id);
                if id == 373 {
                    worn.damage = 16421;
                }
                if let Some(sprite) = icons.held(&worn) {
                    let at = Vec3::new(x - 0.5 + i as f32 * 1.2, y, z + 5.0);
                    mesh.sprite(at, &sprite, size, basis, day);
                }
            }
            mesh.wither_skull(
                Vec3::new(x - 5.0, y - 1.6, z + 5.0),
                160.0,
                10.0,
                false,
                day,
            );
            mesh.wither_skull(Vec3::new(x - 3.8, y - 1.6, z + 5.0), 200.0, 10.0, true, day);
            let bobber = Vec3::new(x - 1.0, y - 1.7, z + 5.0);
            mesh.bobber(bobber, right, up, day);
            mesh.fishing_line(Vec3::new(x + 1.5, y - 0.2, z + 4.0), bobber, toward);
            let knot = Vec3::new(x + 3.0, y - 1.7, z + 5.0);
            mesh.leash_knot(knot, day);
            let mut pig = MobInstance::new(
                MobKind::Pig,
                MobLook::default(),
                Vec3::new(x + 5.0, y - 1.9, z + 5.0),
            );
            pig.body_yaw = 150.0;
            pig.light = day.into();
            mesh.mob(&pig);
            mesh.leash(
                knot + Vec3::Y * 0.4,
                pig.position + Vec3::Y * 0.5,
                toward,
                day,
            );
        }
        "objects-banners" => {
            for (i, worn) in banner_showcase().into_iter().enumerate() {
                let Some(item) = icons.held(&worn) else {
                    continue;
                };
                let dx = x - 2.5 + i as f32 * 1.6;
                mesh.item_frame(
                    Vec3::new(dx, lift + 1.2, z + 5.0),
                    2,
                    FrameContent::Item(&item),
                    0,
                    day,
                );
                mesh.item_entity(
                    Vec3::new(dx, lift - 0.4, z + 4.0),
                    0.4 * i as f32,
                    0.1,
                    1,
                    &item,
                    day,
                );
            }
        }
        "objects-skulls" => {
            let skull = |damage: i16| {
                icons.held(&Worn {
                    damage,
                    ..Worn::plain(397)
                })
            };
            for damage in 0..5i16 {
                let dx = f32::from(damage) * 1.2;
                if let Some(item) = skull(damage) {
                    let at = Vec3::new(x - 4.0 + dx, lift + 1.9, z + 5.0);
                    mesh.item_entity(at, 0.6 + dx, 0.1, 1, &item, day);
                    let floor = Vec3::new(at.x, lift, z + 3.8);
                    mesh.item_entity_resting(floor, dx, 1, &item, day);
                }
            }
            if let Some(item) = skull(3) {
                let player = snapshot_player(
                    Vec3::new(x + 3.0, lift, z + 5.0),
                    165.0,
                    SkinModel::Classic,
                    (None, None),
                    textured,
                );
                mesh.player_held(&player, Some(&item));
            }
        }
        "objects-glint" => {
            let mut sword = Worn::plain(276);
            sword.enchanted = true;
            let mut apple = Worn::plain(322);
            apple.enchanted = true;
            for (i, worn) in [&sword, &apple].into_iter().enumerate() {
                if let Some(item) = icons.held(worn) {
                    let at = Vec3::new(x - 4.0 + i as f32 * 1.4, lift + 1.2, z + 5.0);
                    mesh.item_entity(at, 0.6 + i as f32, 0.1, 1, &item, day);
                }
            }
            let armour = [Some(mako_render::Armour {
                material: 3,
                dye: None,
                enchanted: true,
            }); ARMOUR_SLOTS];
            let stand = StandInstance {
                position: Vec3::new(x - 0.5, lift, z + 5.0),
                yaw: 165.0,
                pose: mako_world::STAND_DEFAULT_POSE,
                small: false,
                arms: true,
                base: true,
                visible: true,
                armour,
                hurt: false,
            };
            mesh.armor_stand(&stand, icons.held(&sword).as_ref(), None, day);
            let mut player = snapshot_player(
                Vec3::new(x + 2.0, lift, z + 4.0),
                170.0,
                SkinModel::Classic,
                (None, None),
                textured,
            );
            player.pose.arm = gear::arm_pose(Some(&sword), false);
            mesh.player_held(&player, icons.held(&sword).as_ref());
        }
        "objects-fire" => {
            let light = day;
            for (i, kind) in [MobKind::Zombie, MobKind::Pig, MobKind::Creeper]
                .into_iter()
                .enumerate()
            {
                let at = Vec3::new(x - 2.5 + i as f32 * 2.5, lift, z + 5.0);
                let mut mob = MobInstance::new(kind, MobLook::default(), at);
                mob.body_yaw = 170.0;
                mob.light = light.into();
                mesh.mob(&mob);
                let (w, h) = if kind == MobKind::Pig {
                    (0.9, 0.9)
                } else {
                    (0.6, 1.95)
                };
                mesh.fire(at, w, h, right, Vec3::NEG_Z, 0);
            }
        }
        _ => {
            let sword = held(276);
            for (i, level) in [15u8, 8, 3].into_iter().enumerate() {
                let lamp = Lighting::FULL.light(level, 0);
                let at = Vec3::new(x - 2.0 + i as f32 * 2.0, lift, z + 4.0);
                mesh.set_lamp(lamp);
                let mut player =
                    snapshot_player(at, 170.0, SkinModel::Classic, (None, None), textured);
                player.pose.arm = gear::arm_pose(Some(&Worn::plain(276)), false);
                mesh.player_held(&player, sword.as_ref());
                mesh.set_lamp([1.0; 3]);
            }
        }
    }
}

fn mobs_scene(renderer: &mut Renderer, icons: &ItemIcons, name: &str) {
    let (x, y, z) = (
        SPAWN.0 as f32,
        SPAWN.1 as f32 + MOB_SCENE_LIFT,
        SPAWN.2 as f32,
    );
    let light = if name == "mobs-cave" {
        renderer.world().lighting().light(0, 0)
    } else {
        Lighting::FULL.light(15, 0)
    };
    let mesh = renderer.entities_mut();
    mesh.clear();
    let (distance, spacing, mobs) = mob_row(name);
    let count = mobs.len() as f32;
    for (i, (kind, look)) in mobs.into_iter().enumerate() {
        let dx = (i as f32 - (count - 1.0) / 2.0) * spacing;
        let mut instance = MobInstance::new(kind, look, Vec3::new(x + dx, y, z + distance));
        instance.body_yaw = 160.0 + (i % 3) as f32 * 20.0;
        instance.light = light.into();
        instance.age = 10.0;
        if kind == MobKind::Wolf {
            instance.shake = 0.3;
        }
        mesh.mob(&instance);
        if kind == MobKind::IronGolem {
            instance.rose = 100.0;
            if let Some(held) = icons.held(&Worn::plain(crate::app::POPPY)) {
                mesh.mob_rose(&instance, &held);
            }
        }
        if kind == MobKind::Witch
            && let Some(held) = icons.held(&Worn::plain(373))
        {
            mesh.mob_held(&instance, &held);
        }
        if kind == MobKind::Mooshroom
            && let Some(held) = icons.held(&Worn::plain(crate::app::RED_MUSHROOM))
        {
            mesh.mob_mushrooms(&instance, &held);
        }
        if kind == MobKind::Zombie {
            let mut equipment = [const { None }; mako_world::EQUIPMENT_SLOTS];
            for (slot, item) in [(4, 306), (3, 307), (2, 308), (1, 309)] {
                equipment[slot] = Some(Worn::plain(item));
            }
            mesh.mob_armour(&instance, &crate::gear::armour_from(&equipment));
        }
        if kind == MobKind::Snowman
            && let Some(held) = icons.held(&Worn::plain(PUMPKIN))
        {
            mesh.mob_crown(&instance, &HeadItem { held, skull: false });
        }
        if kind == MobKind::Enderman
            && let Some(block) = icons.held(&Worn::plain(look.carried))
        {
            mesh.mob_carried(&instance, &block);
        }
    }
}

fn nametag_scene(renderer: &mut Renderer, font: &BitmapFont) {
    let styles = [
        (2.0, "Vanilla", LabelStyle::default()),
        (
            0.7,
            "Mod 1.5",
            LabelStyle {
                background: false,
                shadow: true,
                scale: 1.5,
                ..LabelStyle::default()
            },
        ),
        (
            -0.7,
            "Shadow",
            LabelStyle {
                shadow: true,
                ..LabelStyle::default()
            },
        ),
        (
            -2.0,
            "Small",
            LabelStyle {
                scale: 0.6,
                ..LabelStyle::default()
            },
        ),
    ];
    let mesh = renderer.entities_mut();
    for (dx, name, style) in styles {
        let spans = [crate::chat::Span {
            text: name.to_string(),
            color: [1.0; 4],
            format: crate::font::Format::default(),
        }];
        let feet = Vec3::new(SPAWN.0 as f32 + dx, SPAWN.1 as f32, SPAWN.2 as f32 + 4.0);
        mesh.label_styled(
            mako_render::name_tag_anchor(feet, false),
            (Vec3::NEG_X, Vec3::Y),
            crate::text::spans_width(font, &spans),
            (
                crate::text::colored_glyphs(font, &spans),
                crate::text::span_lines(font, &spans),
            ),
            (false, false),
            style,
        );
    }
}

fn own_nametag_scene(renderer: &mut Renderer, font: &BitmapFont, textured: bool) {
    let mut world = mako_world::World::new();
    world.players.apply(mako_world::PlayerListUpdate::Add(vec![
        mako_world::PlayerInfo {
            uuid: 0,
            name: "Mako".to_string(),
            properties: Vec::new(),
            gamemode: 0,
            ping: 0,
            display_name: None,
            textures: None,
        },
    ]));
    let mut tags = crate::server_ui::NameTags::default();
    tags.sync(&world, "Mako", None, font);
    let Some(tag) = tags.get(0) else {
        return;
    };
    let feet = Vec3::new(SPAWN.0 as f32, SPAWN.1 as f32, SPAWN.2 as f32 + 4.0);
    let mesh = renderer.entities_mut();
    mesh.clear();
    mesh.player(&snapshot_player(
        feet,
        180.0,
        SkinModel::Classic,
        (None, None),
        textured,
    ));
    mesh.label_styled(
        mako_render::name_tag_anchor(feet, false),
        (Vec3::NEG_X, Vec3::Y),
        crate::text::spans_width(font, &tag.name),
        (
            crate::text::colored_glyphs(font, &tag.name),
            crate::text::span_lines(font, &tag.name),
        ),
        (false, false),
        LabelStyle::default(),
    );
}

fn health_mob_scene(renderer: &mut Renderer, font: &BitmapFont) {
    let position = Vec3::new(SPAWN.0 as f32 - 2.0, SPAWN.1 as f32, SPAWN.2 as f32 + 5.0);
    let mut zombie = MobInstance::new(MobKind::Zombie, MobLook::default(), position);
    zombie.body_yaw = 160.0;
    let mesh = renderer.entities_mut();
    mesh.mob(&zombie);
    crate::health_tag::HealthTag {
        vitals: crate::health_tag::Vitals {
            health: 7.0,
            max_health: Some(20.0),
            absorption: 0.0,
            color: mako_render::hearts::HeartColor::Normal,
        },
        style: crate::health_tag::Style::read(&mako_mods::ModConfig::default()),
    }
    .draw_world(
        mesh,
        font,
        position + Vec3::Y * 2.3,
        (Vec3::NEG_X, Vec3::Y),
        false,
    );
}

fn mako_label_scene(renderer: &mut Renderer, font: &BitmapFont) {
    let position = Vec3::new(SPAWN.0 as f32 - 2.0, SPAWN.1 as f32, SPAWN.2 as f32 + 5.0);
    let mut zombie = MobInstance::new(MobKind::Zombie, MobLook::default(), position);
    zombie.body_yaw = 160.0;
    let mesh = renderer.entities_mut();
    mesh.mob(&zombie);
    let spans = crate::chat::legacy("Harbor", mako_render::rgb(0xffffff));
    mesh.label_badged(
        position + Vec3::Y * 2.3,
        (Vec3::NEG_X, Vec3::Y),
        crate::text::spans_width(font, &spans),
        (
            crate::text::colored_glyphs(font, &spans),
            crate::text::span_lines(font, &spans),
        ),
        false,
        true,
    );
}

const LIQUID_FLOW_SPAWN: (f64, f64, f64, f32, f32) = (-16.5, 76.0, 0.5, 90.0, 28.0);

const WATER_POND_SPAWN: (f64, f64, f64, f32, f32) = (-29.5, 66.0, 7.5, 180.0, 42.0);
const WATER_POND: [&str; 7] = [
    "..###....",
    ".#####.#.",
    "#######..",
    ".######..",
    "..#####.#",
    ".#.###...",
    "....#..#.",
];

const FAR_CHUNKS: (i32, i32) = (27084, 27093);
const FAR_SPAWN: (f64, f64, f64, f32, f32) = (433357.383, 62.0, 433495.542, 90.0, 20.0);

fn far_world() -> World {
    let mut near = demo_world();
    let positions: Vec<mako_world::ColumnPos> = near.columns().map(|(pos, _)| *pos).collect();
    let mut world = mako_world::World::new();
    for pos in positions {
        if let Some(column) = near.take_column(pos) {
            world.insert_column(
                mako_world::ColumnPos {
                    x: pos.x + FAR_CHUNKS.0,
                    z: pos.z + FAR_CHUNKS.1,
                },
                column,
            );
        }
    }
    world
}

fn liquid_flow_world() -> World {
    let mut world = models_world();
    let stone = BlockState::new(1, 0);
    for step in 0..6 {
        let x0 = -44 + step * 4;
        for x in x0..x0 + 4 {
            for z in -6..=6 {
                for y in 61..(68 - step) {
                    world.set_block(x, y, z, stone);
                }
            }
        }
    }
    let mut ticks = crate::block_ticks::BlockTicks::new(&mut world, 1);
    world.set_block(-41, 68, -4, BlockState::new(9, 0));
    world.set_block(-41, 68, 4, BlockState::new(11, 0));
    world.set_block(-41, 68, 0, BlockState::new(9, 0));
    for _ in 0..600 {
        ticks.tick(&mut world, [-30.0, 0.0], 0);
    }
    world
}

fn water_pond_world() -> World {
    let mut world = models_world();
    let water = |x: i32, z: i32| {
        usize::try_from(z)
            .ok()
            .and_then(|z| WATER_POND.get(z))
            .zip(usize::try_from(x).ok())
            .is_some_and(|(row, x)| row.as_bytes().get(x) == Some(&b'#'))
    };
    for z in 0..WATER_POND.len() as i32 {
        for x in 0..WATER_POND[0].len() as i32 {
            if !water(x, z) {
                continue;
            }
            world.set_block(x - 34, 60, z - 4, BlockState::new(9, 0));
            for (dx, dz) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
                if !water(x + dx, z) && !water(x, z + dz) && !water(x + dx, z + dz) {
                    world.set_block(x + dx - 34, 60, z + dz - 4, BlockState::AIR);
                }
            }
        }
    }
    world
}

const LOCAL_PASSIVES: [(Species, f64, f64); 6] = [
    (Species::Pig, -3.0, 6.0),
    (Species::Cow, 0.0, 8.0),
    (Species::Sheep, 3.0, 6.0),
    (Species::Sheep, 5.0, 9.0),
    (Species::Chicken, -1.0, 4.0),
    (Species::Pig, -6.0, 9.0),
];
const LOCAL_HOSTILES: [(Species, f64, f64); 5] = [
    (Species::Zombie, -4.0, 10.0),
    (Species::Skeleton, -2.0, 12.0),
    (Species::Creeper, 1.0, 5.0),
    (Species::Spider, 6.0, 5.0),
    (Species::Zombie, 2.0, 11.0),
];

fn mob_stage(world: &mut World, spawn: [f64; 3], night: bool) {
    let ground = spawn[1] as i32 - 1;
    let (cx, cz) = (spawn[0].floor() as i32, spawn[2].floor() as i32);
    for x in (cx - 16)..=(cx + 16) {
        for z in (cz - 2)..=(cz + 18) {
            for y in (ground - 8)..=(ground + 12) {
                let state = match y.cmp(&ground) {
                    std::cmp::Ordering::Less => BlockState::new(3, 0),
                    std::cmp::Ordering::Equal => BlockState::new(2, 0),
                    std::cmp::Ordering::Greater => BlockState::AIR,
                };
                world.set_block(x, y, z, state);
            }
        }
    }
    if night {
        for (dx, dz) in [(-2, 3), (2, 5), (-5, 8), (4, 10), (0, 7)] {
            world.set_block(cx + dx, ground + 1, cz + dz, BlockState::new(50, 5));
        }
    }
    world.compute_light();
}

fn local_mobs_scene(
    renderer: &mut Renderer,
    world: &mut World,
    spawn: (f64, f64, f64, f32, f32),
    night: bool,
) {
    let time = if night { 18_000 } else { 6_000 };
    let mut mobs = Mobs::seeded(Rng::new(7));
    let wanted = LOCAL_PASSIVES
        .iter()
        .chain(LOCAL_HOSTILES.iter().filter(|_| night));
    for &(species, dx, dz) in wanted {
        let x = (spawn.0 + dx).floor();
        let z = (spawn.2 + dz).floor();
        mobs.add(species, [x + 0.5, spawn.1, z + 0.5]);
    }
    let mut player = Player::new(spawn.0, spawn.1, spawn.2, 0.0, 0.0);
    let mut survival = Survival::new(
        SurvivalMode::Creative,
        [spawn.0, spawn.1, spawn.2],
        Some(time),
    );
    for _ in 0..30 {
        mobs.tick(world, &mut player, &mut survival, &mut Vec::new());
    }
    let lighting = renderer.world().lighting();
    let mesh = renderer.entities_mut();
    mesh.clear();
    for (_, entity) in world.entities.iter() {
        let Some((kind, look)) = MobLook::from_entity(entity) else {
            continue;
        };
        let (x, y, z) = entity.pos.to_blocks();
        let at = Vec3::new(x as f32, y as f32, z as f32);
        let mut instance = MobInstance::new(kind, look, at);
        instance.body_yaw = entity.yaw_degrees();
        instance.age = 10.0;
        instance.light = lighting.at(world, at + Vec3::Y);
        mesh.mob(&instance);
    }
}

pub fn run(path: &Path, width: u32, height: u32, scene: &Scene) -> Result<()> {
    #[cfg(feature = "dev")]
    if scene.name == Some("hand-parity-suite") {
        return crate::hand_parity::run(path, width, height);
    }
    let atlas = load_atlas(false);
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
    let mut renderer = pollster::block_on(Renderer::offscreen(&instance, (width, height), &atlas))?;
    crate::cosmetics::install_hd(&mut renderer, crate::cosmetics::decode_hd());
    // `MAKO_SNAPSHOT_GLINT_TIME=<seconds>` sets the glint clock for world glints, to compare two shots of one scene.
    if let Some(seconds) = std::env::var("MAKO_SNAPSHOT_GLINT_TIME")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        renderer.set_glint_time(seconds);
    }
    let mut font = BitmapFont::from_atlas(&[]);
    let mut hud = Hud::new(font.clone());
    let head_scene = matches!(
        scene.name,
        Some("player-head-skins" | "inventory-head-skins" | "skull-items")
    );
    let skins = Arc::new(Skins::default());
    if let Some((gui, icons)) = load_gui_atlas() {
        renderer.set_gui_atlas(&gui);
        font = BitmapFont::from_atlas(&gui)
            .with_unicode(crate::unicode_font::UnicodeFont::open(Vec::new()));
        hud = Hud::new(font.clone());
        hud.items = Arc::new(icons.with_skins(skins.clone()));
    }
    if head_scene {
        for (index, url) in HEAD_SAMPLE_URLS.into_iter().enumerate() {
            anyhow::ensure!(
                skins.seed_skin(url, head_sample_skin(index)),
                "invalid sample skin"
            );
        }
        skins.pump(&renderer);
    }
    let lit_scene = matches!(
        scene.name,
        Some("lighting" | "lighting-night" | "lighting-end")
    );
    let breaking = scene.name == Some("break-crack");
    let interaction = scene.name == Some("interaction-189");
    let movement_scene = cfg!(feature = "dev") && scene.name == Some("movement-blocks");
    let (mut world, mut spawn) = match scene.name {
        #[cfg(feature = "dev")]
        Some("movement-blocks") => (crate::demo::movement_world(), crate::demo::MOVEMENT_SPAWN),
        Some(name) if MODEL_SCENES.contains(&name) => (models_world(), model_spawn(name)),
        _ if lit_scene => (lighting_world(), LIGHTING_SPAWN),
        _ if breaking => (demo_world(), CRACK_SPAWN),
        _ if interaction => (interaction_world()?, INTERACTION_SPAWN),
        Some("liquid-flow") => (liquid_flow_world(), LIQUID_FLOW_SPAWN),
        Some("water-pond") => (water_pond_world(), WATER_POND_SPAWN),
        Some("far-coords") => (far_world(), FAR_SPAWN),
        Some("terrain-trees") => trees_world(false),
        Some("terrain-trees-more") => trees_world(true),
        Some(name) if name.starts_with("horizon-") => {
            let terrain = mako_integrated_server::Terrain::new(HORIZON_SEED);
            let view = horizon_view(&terrain, name)
                .ok_or_else(|| anyhow::anyhow!("no {name} area found"))?;
            (
                horizon_world(terrain, &view),
                (view.at[0], view.at[1], view.at[2], 0.0, 0.0),
            )
        }
        Some(name) if name.starts_with("terrain-") => {
            terrain_scene(name).ok_or_else(|| anyhow::anyhow!("no {name} area found"))?
        }
        Some(
            name @ ("singleplayer"
            | "singleplayer-mobs"
            | "singleplayer-mobs-night"
            | "lod-512"
            | "lod-4096"),
        ) => {
            let (_, mut world, spawn) = crate::sandbox::open(
                mako_integrated_server::Terrain::new(0),
                mako_integrated_server::ChunkStore::default(),
                None,
            );
            if name.ends_with("night") || name.ends_with("mobs") {
                mob_stage(&mut world, spawn, name.ends_with("night"));
            }
            (world, (spawn[0], spawn[1], spawn[2], 0.0, 12.0))
        }
        _ => (demo_world(), SPAWN),
    };
    let weather = weather_scene(scene.name);
    if let Some(weather) = &weather {
        set_biome(&mut world, weather.biome);
    }
    if let Some(biome) = biome_scene(scene.name) {
        set_biome(&mut world, biome);
    }
    let tiles_scene = matches!(
        scene.name,
        Some("tiles" | "tiles-spawner" | "player-head-skins")
    );
    if tiles_scene {
        tile_blocks(&mut world);
        if head_scene {
            head_scene_blocks(&mut world);
        }
    }
    if breaking {
        crack_blocks(&mut world);
    }
    let lang = Arc::new(crate::language::load_translations("en_US"));
    let mut inventory = world.inventory.clone();
    let mut containers = windows(scene, &mut inventory, &lang);
    let effects = snapshot_effects(scene);
    let icons = hud.items.clone();
    for (pos, mesh) in mesh_sections(&world, &section_positions(&world)) {
        renderer.world_mut().update_section(pos, mesh);
    }
    #[cfg(feature = "dev")]
    if movement_scene {
        movement_collision_boxes(&world, renderer.boxes_mut());
    }
    let mut sim = Sim::new();
    if scene.name == Some("tiles-spawner") {
        spawn = (14.5, 61.0, 1.5, 0.0, 14.0);
    } else if scene.name == Some("player-head-skins") {
        spawn = (4.5, 61.0, 2.1, 0.0, 9.0);
    } else if tiles_scene {
        spawn = (4.5, 61.0, 1.5, 0.0, 10.0);
    }
    if let Some(shot) = halo_shot(scene.name) {
        spawn.1 += HALO_RAISE;
        spawn.4 = HALO_PITCH;
        if shot.night {
            renderer.set_sky_state(SkyState {
                time: 18000.0,
                dimension: Dimension::Overworld,
                ..SkyState::default()
            });
        }
    }
    sim.spawn(spawn.0, spawn.1, spawn.2, spawn.3, spawn.4);
    if matches!(
        scene.name,
        Some("lighting-night" | "hand-night" | "singleplayer-mobs-night")
    ) {
        renderer.set_sky_state(SkyState {
            time: 18000.0,
            dimension: Dimension::Overworld,
            ..SkyState::default()
        });
    }
    if scene.name == Some("lighting-end") {
        renderer.set_sky_state(SkyState {
            time: 18000.0,
            dimension: Dimension::End,
            ..SkyState::default()
        });
    }
    let mob_scene = scene
        .name
        .filter(|name| MOB_SCENES.contains(name) || OBJECT_SCENES.contains(name));
    let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
    if scene.name == Some("outline") {
        sim.player.yaw = OUTLINE_LOOK.0;
        sim.player.pitch = OUTLINE_LOOK.1;
    }
    if scene.name == Some("outline") || interaction {
        let mut scratch = Vec::new();
        let player = &sim.player;
        let target = block_outline(
            &world,
            player.eye_position(),
            (player.yaw, player.pitch),
            false,
            None,
            &mut scratch,
        );
        anyhow::ensure!(
            !interaction || target.is_some(),
            "interaction scene: open trapdoor outline is missing"
        );
        renderer.set_outline(target);
    }
    if breaking {
        let mut cracks = Vec::new();
        collect_cracks(&world, None, &mut cracks, &mut Vec::new());
        renderer.set_cracks(&cracks);
    }
    sim.sync_camera(&mut camera);
    if let Some(ticks) = scene
        .name
        .and_then(|n| n.strip_prefix("animated-"))
        .and_then(|n| n.parse::<u32>().ok())
    {
        crate::app::load_particle_assets(&mut renderer, &atlas);
        camera.yaw -= 0.9;
        camera.pitch = -0.45;
        for _ in 0..ticks {
            renderer.advance_block_animations(1.0 / mako_render::daylight::TICKS_PER_SECOND, true);
        }
    }
    if let Some(ticks) = scene
        .name
        .and_then(|n| n.strip_prefix("fireworks-"))
        .and_then(|n| n.parse::<u32>().ok())
    {
        crate::app::load_particle_assets(&mut renderer, &atlas);
        camera.pitch = 0.3;
        firework_scene(&mut renderer, &world, &camera, ticks);
    }
    if scene.name == Some("particles") {
        crate::app::load_particle_assets(&mut renderer, &atlas);
        particle_scene(&mut renderer, &atlas, &world, &camera);
    }
    if mob_scene.is_some() {
        camera.set_eye(
            Vec3::new(
                SPAWN.0 as f32,
                SPAWN.1 as f32 + MOB_SCENE_LIFT + 1.2,
                SPAWN.2 as f32,
            )
            .as_dvec3(),
        );
    }
    let sky = sky_scene(scene.name);
    if let Some((time, yaw, pitch)) = sky {
        renderer.set_sky_state(SkyState {
            time,
            dimension: Dimension::Overworld,
            ..sky_extras(scene.name)
        });
        renderer.set_render_distance(Some(SKY_RENDER_DISTANCE));
        renderer.set_custom_sky(custom_sky_scene(scene.name));
        camera.yaw = yaw;
        camera.pitch = pitch;
    }
    if let Some(weather) = &weather {
        let mut state = WeatherState::default();
        state.set_rain_strength(weather.rain);
        state.set_thunder_strength(weather.thunder);
        if weather.strike {
            state.strike([SPAWN.0 as f32 - 7.0, 61.0, SPAWN.2 as f32 + 18.0]);
        }
        renderer.set_render_distance(Some(SKY_RENDER_DISTANCE));
        camera.pitch = 0.18;
        let mut columns = Vec::new();
        collect_columns(
            &world,
            camera.position.to_array(),
            FANCY_RADIUS,
            &mut columns,
        );
        renderer.set_rain_columns(&columns, FANCY_RADIUS);
        renderer.set_bolts(state.bolts());
        renderer.set_weather(state.view());
    }
    if let Some(name) = scene.name.filter(|name| OVERLAY_SCENES.contains(name)) {
        overlay_scene(&mut renderer, &atlas, name);
    }
    if let Some(cloud) = cloud_scene(scene.name) {
        renderer.set_sky_state(SkyState {
            time: cloud.time,
            dimension: Dimension::Overworld,
            ..SkyState::default()
        });
        renderer.set_render_distance(Some(CLOUD_RENDER_DISTANCE));
        renderer.set_cloud_ticks(CLOUD_TICKS);
        renderer.set_cloud_settings(CloudSettings {
            enabled: true,
            fancy: cloud.fancy,
        });
        load_cloud_texture(&mut renderer);
        camera.yaw = cloud.yaw;
        camera.pitch = cloud.pitch;
        camera.position.y += cloud.lift;
    }
    if let Some(chunks) = scene
        .name
        .and_then(|name| name.strip_prefix("lod-"))
        .and_then(|chunks| chunks.parse::<u32>().ok())
    {
        let terrain = mako_integrated_server::Terrain::new(0);
        let source = crate::lod_source::WorldSurface::new(
            terrain,
            &mako_integrated_server::ChunkStore::default(),
        );
        renderer.set_lod_source(Some(Arc::new(source)));
        renderer.set_far_distance(Some(chunks), 3, 3, mako_render::FarDetail::High);
        camera.position.y += LOD_SCENE_LIFT;
        camera.pitch = LOD_SCENE_PITCH;
        anyhow::ensure!(
            renderer.settle_lod(&camera, std::time::Duration::from_secs(120)),
            "the far terrain did not finish building"
        );
    }
    if let Some((name, view)) = scene.name.and_then(|name| {
        let terrain = mako_integrated_server::Terrain::new(HORIZON_SEED);
        horizon_view(&terrain, name).map(|view| (name, view))
    }) {
        renderer.set_render_distance(Some(u32::from(view.exact)));
        camera.set_eye(glam::DVec3::from_array(view.at));
        camera.yaw = view.yaw;
        camera.pitch = view.pitch;
        if let Some(far) = view.far {
            let terrain = mako_integrated_server::Terrain::new(HORIZON_SEED);
            let source = crate::lod_source::WorldSurface::new(
                terrain,
                &mako_integrated_server::ChunkStore::default(),
            );
            renderer.set_lod_source(Some(Arc::new(source)));
            renderer.set_far_distance(
                Some(far),
                u32::from(view.exact),
                u32::from(view.exact),
                mako_render::FarDetail::High,
            );
            anyhow::ensure!(
                renderer.settle_lod(&camera, Duration::from_secs(900)),
                "the far terrain for {name} did not finish building"
            );
        }
        println!(
            "{name}: camera {:.0} {:.0} {:.0}, far terrain {:?}",
            view.at[0],
            view.at[1],
            view.at[2],
            renderer.lod_stats()
        );
    }
    let mut info = HudInfo {
        health: Some(20.0),
        food: Some(20),
        experience: Some((0.35, 7)),
        survival: true,
        ..HudInfo::default()
    };
    if scene.name == Some("debug-screen") {
        hud.debug = true;
        renderer.capture(&camera)?;
        let player = &sim.player;
        let frustum = camera.origin_frustum(width as f32 / height as f32, glam::Mat4::IDENTITY);
        let adapter = renderer.adapter_info();
        info.fps = 144;
        info.fps_shown = 120;
        info.position = Some((player.x, player.y, player.z));
        info.yaw = player.yaw;
        info.pitch = player.pitch;
        info.chunks = world.columns().count();
        info.entities = world.entities.len();
        info.server = Some("127.0.0.1:25570".into());
        info.debug = crate::debug_screen::DebugInfo::sample(crate::debug_screen::DebugSample {
            world: &world,
            feet: [player.x, player.y, player.z],
            eye: player.eye_position(),
            look: (player.yaw, player.pitch),
            frustum: &frustum,
            stats: renderer.world().stats(),
            particles: 0,
            chunk_updates: 0,
            target_fps: Some(260),
            display: (width, height),
            gpu: Some((adapter.name.clone(), format!("{:?}", adapter.backend))),
            local_difficulty: None,
        });
    }
    if let Some(
        name @ ("pause"
        | "pause-server"
        | "achievements"
        | "achievement-toast"
        | "statistics"
        | "statistics-blocks"
        | "statistics-items"
        | "statistics-mobs"
        | "statistics-blocks-all"
        | "statistics-items-all"),
    ) = scene.name
    {
        use crate::hud::Screen;
        use crate::statistics::Tab;

        hud.set_lang(lang.clone());
        // `pause-server`: the pause menu of a multiplayer game ("Disconnect" instead of "Save and Quit to Title").
        hud.local = name != "pause-server";
        // The session id of the recorded real frame: it seeds the ore pattern behind the map.
        hud.achievements = mako_client_base::achievements::Map::new("Player298");
        hud.screen = match name {
            "pause" | "pause-server" => Screen::Paused,
            "achievements" => Screen::Achievements,
            "achievement-toast" => Screen::Playing,
            _ => Screen::Statistics,
        };
        let now = Instant::now() - std::time::Duration::from_millis(900);
        let entries = [
            ("achievement.openInventory", 1),
            ("achievement.mineWood", 1),
            ("achievement.buildWorkBench", 1),
            ("achievement.buildPickaxe", 1),
            ("stat.playOneMinute", 12345),
            ("stat.walkOneCm", 28312),
            ("stat.sprintOneCm", 8240),
            ("stat.jump", 41),
            ("stat.mineBlock.minecraft.log", 22),
            ("stat.mineBlock.minecraft.stone", 90),
            ("stat.craftItem.minecraft.planks", 32),
            ("stat.useItem.minecraft.planks", 15),
            ("stat.craftItem.minecraft.stone_pickaxe", 3),
            ("stat.useItem.minecraft.stone_pickaxe", 129),
            ("stat.breakItem.minecraft.stone_pickaxe", 1),
            ("stat.killEntity.Zombie", 3),
            ("stat.entityKilledBy.Skeleton", 1),
        ];
        hud.stats.apply(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
            now,
        );
        if name.ends_with("-all") {
            // Every item the table knows, with all four statistics at 1, like `--stat-names` on the fixture server.
            let mut every = Vec::new();
            for (item, _) in mako_client_base::stats_data::ITEM_IDS {
                for kind in ["craftItem", "useItem", "mineBlock", "breakItem"] {
                    every.push((format!("stat.{kind}.minecraft.{item}"), 1));
                }
            }
            hud.stats.apply(every, now);
        }
        if name == "achievement-toast" {
            hud.stats
                .apply(vec![("achievement.buildFurnace".into(), 1)], now);
        }
        match name {
            "statistics-blocks" | "statistics-blocks-all" => hud.stats.select(Tab::Blocks),
            "statistics-items" | "statistics-items-all" => hud.stats.select(Tab::Items),
            "statistics-mobs" => hud.stats.select(Tab::Mobs),
            _ => {}
        }
        if let Some((x, y)) = scene.cursor {
            hud.set_cursor(x, y);
        }
        if let Some(scroll) = scene.scroll {
            // `--scroll N`: N wheel notches down (10 pixels each).
            let scale = gui_scale(width, height);
            hud.stats.scroll(
                (width as f32 / scale, height as f32 / scale),
                -(scroll as i32),
            );
        }
    }
    let menu = options_scene(scene);
    if menu.is_some() {
        hud.screen = crate::hud::Screen::Paused;
        hud.covered = true;
    }
    if matches!(scene.name, Some("pause" | "pause-server")) {
        hud.screen = crate::hud::Screen::Paused;
        hud.account_switch = true;
        hud.profile
            .set("Mako_Dev", None, mako_world::SkinModel::Classic);
        if let Some((x, y)) = scene.cursor {
            hud.set_cursor(x, y);
        }
    }
    if scene.name == Some("hud-vitals") {
        info.health = Some(13.0);
        info.food = Some(15);
        info.armor = 17;
        info.absorption = 7.0;
        info.poison = true;
        info.hunger = true;
        info.air = Some(170);
    }
    if let Some(name @ ("death" | "death-hardcore" | "death-quit")) = scene.name {
        hud.set_lang(lang.clone());
        hud.hardcore = name == "death-hardcore";
        hud.screen = if name == "death-quit" {
            crate::hud::Screen::ConfirmDeathQuit
        } else {
            crate::hud::Screen::Dead {
                buttons_at: Instant::now(),
            }
        };
        info.health = Some(0.0);
        info.score = 42;
        if let Some((x, y)) = scene.cursor {
            hud.set_cursor(x, y);
        }
    }
    load_sky_textures(&mut renderer);
    load_weather_textures(&mut renderer);
    let textured = load_skins(&renderer);
    load_armour(&renderer);
    load_mobs(&renderer);
    if let Some(name @ ("singleplayer-mobs" | "singleplayer-mobs-night")) = scene.name {
        local_mobs_scene(&mut renderer, &mut world, spawn, name.ends_with("night"));
    }
    if matches!(
        scene.name,
        Some(
            "players-banner"
                | "players-chests"
                | "players-chests-old"
                | "hand-banner"
                | "hand-banner-pattern"
                | "objects-banners"
                | "tile-items"
        )
    ) {
        warm_banners(&icons, &atlas, &renderer);
    }
    if let Some(name) = mob_scene {
        if OBJECT_SCENES.contains(&name) {
            objects_scene(&mut renderer, &icons, name, textured);
        } else {
            mobs_scene(&mut renderer, &icons, name);
        }
    }
    if scene.name == Some("health-tag-mob") {
        health_mob_scene(&mut renderer, &font);
    }
    if scene.name == Some("chat-mako-user") {
        mako_label_scene(&mut renderer, &font);
    }
    if let Some(options) = video_scene_options(scene.name) {
        load_cloud_texture(&mut renderer);
        load_shadow_texture(&mut renderer);
        apply_video_options(&mut renderer, &options);
    }
    if interaction {
        crate::app::load_particle_assets(&mut renderer, &atlas);
        interaction_particles(
            &mut renderer,
            &mut world,
            sim.player.eye_position(),
            textured,
        );
        hand_scene(&mut renderer, &icons, "hand-sword", textured);
    }
    if matches!(
        scene.name,
        Some("players" | "players-slim" | "players-sleeping" | "nametag-mod")
    ) {
        push_players(&mut renderer, scene, textured)?;
    }
    if let Some(shot) = hat_shot(scene.name) {
        hats_scene(&mut renderer, &shot, textured)?;
    }
    if let Some(shot) = halo_shot(scene.name) {
        halo_scene(&mut renderer, shot, textured)?;
    }
    if scene.name == Some("nametag-mod") {
        nametag_scene(&mut renderer, &font);
    }
    if scene.name == Some("own-nametag") {
        own_nametag_scene(&mut renderer, &font, textured);
    }
    if scene.name == Some("world-border") {
        let mut border = mako_world::Border::default();
        border.set_center(SPAWN.0, SPAWN.2 + 3.0 - 50.0);
        border.set_size(100.0);
        let now = Instant::now();
        let eye = [SPAWN.0, SPAWN.2];
        let mesh = renderer.entities_mut();
        mesh.clear();
        let walls = crate::border_view::walls(&border, eye, 16.0, now, 0.0);
        for wall in walls.into_iter().flatten() {
            mesh.border_wall(wall.corners.map(Vec3::from), wall.tile, wall.color);
        }
        hud.border_warning = 0.8;
    }
    if scene.name == Some("players-cape") {
        camera.position.y += CAPE_SCENE_LIFT;
        cape_scene(&mut renderer, textured)?;
    }
    if scene.name == Some("players-armour") {
        armour_scene(&mut renderer, &icons, textured);
    }
    if scene.name == Some("players-banner") {
        banner_players_scene(&mut renderer, &icons, textured);
    }
    if let Some(name @ ("players-chests" | "players-chests-old")) = scene.name {
        chest_players_scene(&mut renderer, &icons, textured, name.ends_with("old"));
    }
    if let Some(
        name @ ("hand-empty"
        | "hand-sword"
        | "hand-pickaxe"
        | "hand-block"
        | "hand-apple"
        | "hand-bow-idle"
        | "hand-potion"
        | "hand-swing"
        | "hand-equip"
        | "hand-chest"
        | "hand-skull"
        | "player-head-skins"
        | "hand-banner"
        | "hand-banner-pattern"
        | "hand-night"
        | "hand-cave"
        | "hand-torch"
        | "hand-glint"
        | "hand-map"
        | "hand-glint-green"
        | "hand-block-old"
        | "hand-block-new"
        | "hand-block-hit"
        | "hand-block-swing"
        | "hand-gapple-old"
        | "hand-gapple-new"
        | "hand-gapple-swing"
        | "hand-bow-old"
        | "hand-bow-new"
        | "hand-eat-old"
        | "hand-eat-swing"
        | "hand-drink"
        | "hand-drink-old"
        | "hand-eat-new"),
    ) = scene.name
    {
        hand_scene(&mut renderer, &icons, name, textured);
    }
    if tiles_scene {
        let mut view = crate::tile_view::TileView::load(&atlas, &renderer);
        view.sync(
            &world,
            &mut renderer,
            0.5,
            (camera.position.to_array(), glam::IVec3::ZERO),
            font.unicode().map(|u| &**u),
        );
        let reader = camera.position.to_array();
        let start = std::time::Instant::now();
        for tick in 0..=20 {
            view.animate_books(start + Duration::from_millis(50 * tick), |centre| {
                crate::tile_view::nearest_reader(centre, [reader])
            });
        }
        view.push_models(
            renderer.entities_mut(),
            &world,
            reader,
            textured,
            |owner| skins.skull(owner),
            |_| [1.0; 3].into(),
        );
        if head_scene {
            head_scene_entities(&mut renderer, &icons, textured);
        }
    }
    let custom = load_custom(&mut renderer, scene)?;
    if scene
        .name
        .is_some_and(|name| name.starts_with("locker") || name.starts_with("store"))
    {
        snapshot_hats()?;
    }
    let mut mod_scene = mods_scene(scene);
    if let Some((_, Some(menu))) = &mut mod_scene {
        menu.pump_icons(&renderer);
    }
    let scale = std::env::var("MAKO_SNAPSHOT_GUI_SCALE")
        .ok()
        .and_then(|setting| setting.parse().ok())
        .map_or_else(
            || gui_scale(width, height),
            |setting| crate::hud::scale_for(width, height, setting),
        );
    let view = Viewport::new(width, height, scale);
    if let Some((mods, _)) = &mut mod_scene {
        mods.config.gui_height = mako_mods::GuiHeight((height as f32 / scale).ceil());
    }
    let frame = HudFrame {
        font: &font,
        items: &icons,
        inventory: &inventory,
        lang: &lang,
        server_ui: None,
        fps: 240,
        ping: Some(42),
        item_count: mod_scene
            .as_ref()
            .map(|(mods, _)| hud_mods::item_count(&mods.config, &inventory)),
        playtime: 754,
        day: Some(12),
        stopwatch: Duration::from_millis(83_450),
        combo: 12,
        ender_pearl: None,
        golden_apple: None,
        server: Some("play.example.net:25565"),
        server_icon: None,
        memory: Some(412 << 20),
        cps: (9, 3),
        keys: Keys {
            forward: true,
            attack: true,
            ..Keys::default()
        },
        position: Some((sim.player.x, sim.player.y, sim.player.z)),
        yaw: sim.player.yaw,
        sprint: SprintState::Toggled,
        sneak_toggled: false,
        potions: &SCENE_POTIONS,
        block: None,
        packs: &[],
        server_pack: None,
        speed: None,
        saturation: None,
        action_bar: None,
        doll: false,
        modern: None,
        sample: false,
    };
    if let Some((_, Some(menu))) = &mut mod_scene
        && scene.name == Some("peakstone-catalog")
    {
        for (id, image) in peakstone_scene_icons() {
            menu.peakstone_view().icons.place(&renderer, id, &image);
        }
    }
    if let Some((mods, Some(menu))) = &mut mod_scene {
        menu.set_wallpaper(load_wallpaper(
            &mut renderer,
            mods.config.menu_theme,
            mods.config.wallpaper,
            scene.name != Some("themes-title"),
        ));
    }
    let title_theme = match scene.name {
        Some("title-sakura") => mako_mods::MenuTheme::Sakura,
        Some("title-autumn") => mako_mods::MenuTheme::Autumn,
        Some("title-winter") => mako_mods::MenuTheme::Winter,
        _ => mako_mods::MenuTheme::default(),
    };
    let panorama_scene = matches!(scene.name, Some("title-panorama" | "servers-panorama"));
    let panorama_ready = panorama_scene && load_panorama_textures(&mut renderer);
    if panorama_ready {
        renderer.set_panorama(true, PANORAMA_SCENE_SECONDS);
    }
    let title_wallpaper = if matches!(
        scene.name,
        Some(
            "title"
                | "title-modern"
                | "title-hover"
                | "title-sakura"
                | "title-autumn"
                | "title-winter"
                | "title-import"
                | "title-safe-mode"
                | "title-software-renderer"
        )
    ) || (scene.name == Some("title-panorama") && !panorama_ready)
    {
        load_wallpaper(
            &mut renderer,
            title_theme,
            mako_mods::Wallpaper::Theme,
            false,
        )
    } else {
        None
    };
    // `MAKO_SNAPSHOT_THEME=<file.makotheme>`: the title screen with a launcher theme, as the game shows it.
    let snapshot_look = std::env::var_os("MAKO_SNAPSHOT_THEME").and_then(|path| {
        let (shown, picture) = crate::launcher_look::load_file(
            std::path::Path::new(&path),
            (width, height),
            false,
            std::env::var_os("MAKO_SNAPSHOT_LIGHT").is_none(),
        )?;
        renderer
            .set_theme_image(picture.size, &picture.rgba)
            .then(|| Arc::new(shown))
    });
    if let (Some(look), Some((_, Some(menu)))) = (&snapshot_look, &mut mod_scene) {
        menu.set_launcher_look(Some(look.clone()));
        menu.set_wallpaper(Some((1.0, 1.0)));
    }
    let title_wallpaper = if snapshot_look.is_some() {
        Some((1.0, 1.0))
    } else {
        title_wallpaper
    };
    let ui = renderer.ui_mut();
    if let Some((mods, Some(menu))) = &mut mod_scene {
        ui.begin(width, height, scale);
        let _ = menu.draw(ui, view, mods, &frame);
        let index_of = |id: &str| mako_mods::BUILTIN.iter().position(|info| info.id == id);
        match scene.name {
            Some("mods-keybind") => {
                if let Some(index) = index_of(mako_mods::ZOOM) {
                    menu.start_capture(index, "key");
                }
            }
            Some("mods-picker") => {
                if let Some(index) = index_of(mako_mods::FPS) {
                    menu.open_style_picker(index, "text_color", mods);
                }
            }
            Some("mods-profiles") => menu.show_profile_code_copied(mods),
            Some(later) if later.starts_with("mods-menu-icons-") => {
                if let Some(page) = later.rsplit('-').next().and_then(|n| n.parse().ok()) {
                    menu.scroll_mods_page(page);
                }
            }
            Some("store-side") => menu.open_store_view(crate::mod_menu::StoreView::Detail(0)),
            Some("store-coins") => menu.scroll_store_to_end(),
            Some("store-explore") => menu.open_store_view(crate::mod_menu::StoreView::Explore),
            Some("store-creators") => menu.open_store_view(crate::mod_menu::StoreView::Creators),
            Some("store-creator") => menu.open_store_view(crate::mod_menu::StoreView::Creator(0)),
            Some("store-earn") => menu.open_store_view(crate::mod_menu::StoreView::Coins),
            Some("store-search") => menu.set_store_query("gold"),
            Some("store-nothing") => menu.set_store_query("wings"),
            Some("store-item" | "store-short") => menu.open_store_hat("hat_shark_beanie", false),
            Some("store-offline-item") => menu.open_store_hat("hat_shark_beanie", false),
            Some("store-confirm") => menu.open_store_hat("hat_shark_beanie", true),
            Some("store-halo") => menu.open_store_hat("hat_halo", false),
            Some("store-collections") => {
                menu.open_store_view(crate::mod_menu::StoreView::Collections);
            }
            Some("store-collection") => {
                menu.open_store_view(crate::mod_menu::StoreView::Collection(0));
            }
            _ => {}
        }
        if let Some((x, y)) = scene.cursor {
            menu.cursor(x * scale, y * scale, view, mods, &frame);
        } else if scene.name == Some("mods-hover") {
            menu.cursor(width as f32 * 0.5, height as f32 * 0.5, view, mods, &frame);
        }
        if scene.name == Some("hud-editor-sakura") {
            let editing = HudFrame {
                sample: true,
                ..frame
            };
            let mut layout = Vec::new();
            hud_mods::layout(
                &mods.config,
                |id| mods.active(id),
                &editing,
                (ui.size(), scale),
                &mut layout,
            );
            if let Some((_, rect, _)) = layout
                .into_iter()
                .find(|(id, ..)| *id == mako_mods::ITEM_COUNTER)
            {
                menu.cursor(
                    (rect.x + rect.w / 2.0) * scale,
                    (rect.y + rect.h / 2.0) * scale,
                    view,
                    mods,
                    &frame,
                );
                menu.press(winit::event::MouseButton::Left, view, mods, &frame);
                menu.cursor(width as f32 / 2.0, height as f32 / 2.0, view, mods, &frame);
                menu.skip_animation();
            }
        }
    }
    #[cfg(feature = "dev")]
    let pack_menu = if matches!(
        scene.name,
        Some("resource-packs" | "resource-packs-empty" | "resource-packs-disk")
    ) {
        use crate::pack_menu::{PACK_ICON_X, PACK_ICON_Y, PackMenu};

        renderer.set_block_atlas(&atlas)?;
        let size = (width as f32 / scale, height as f32 / scale);
        // `resource-packs-empty`: no pack files, only the built-in Default, like a fresh install
        // `resource-packs-disk`: the packs found in the game's resourcepacks folder, none selected
        let mut menu = match scene.name {
            Some("resource-packs-empty") => PackMenu::new(Vec::new(), &[]),
            Some("resource-packs-disk") => PackMenu::new(
                crate::app::pack_inventory()
                    .iter()
                    .map(crate::pack_menu::PackEntry::from)
                    .collect(),
                &[],
            ),
            _ => PackMenu::demo(),
        };
        if let Ok(mut jar) =
            mako_assets::MinecraftDir::locate().and_then(|dir| dir.version("1.8.9"))
        {
            menu.load_vanilla_art(&mut jar);
        }
        if let Some(cursor) = scene.cursor {
            menu.set_cursor(cursor, size);
        }
        renderer.set_gui_region(PACK_ICON_X, PACK_ICON_Y, &menu.icon_sheet(size));
        for (slot, image) in menu.icon_slots(size) {
            renderer.set_server_icon(slot, &image);
        }
        Some(menu)
    } else {
        None
    };
    let ui = renderer.ui_mut();
    ui.begin(width, height, scale);
    #[cfg(feature = "dev")]
    if scene.name == Some("chat-show-item") {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/chat-show-item.json"))?;
        hud.set_lang(lang.clone());
        hud.screen = crate::hud::Screen::chat("");
        let message = serde_json::json!({
            "text": "Harbor found ",
            "extra": [fixture["enchanted"]["component"]]
        });
        let pieces = crate::chat::parse_styled(&message.to_string(), &lang);
        hud.push_chat_styled(&pieces, 0, Instant::now());
        hud.set_cursor(
            1.0 + font.width("Harbor found [Harbor Blade]"),
            ui.size().1 - 32.0,
        );
    }
    if scene.name == Some("chat-mako-user") {
        hud.screen = crate::hud::Screen::chat("");
        let space = font.char_advance(' ');
        for text in [
            "<Steve> anyone seen the new client?",
            "<Harbor> yes, the logo shows next to my name",
            "[MVP+] Harbor: and in ranked chat lines too",
            "<Alex> Harbor: nice",
        ] {
            let mut pieces =
                crate::chat::parse_styled(&serde_json::json!({"text": text}).to_string(), &lang);
            crate::chat_badge::insert(&mut pieces, ["Harbor"].into_iter(), space);
            hud.push_chat_styled(&pieces, 0, Instant::now());
        }
        hud.set_cursor(8.0, ui.size().1 - 44.0);
    }
    if scene.name == Some("chat-closed") {
        for text in ["<Steve> anyone here?", "<Harbor> yes, this line shows"] {
            let message = serde_json::json!({ "text": text });
            let pieces = crate::chat::parse_styled(&message.to_string(), &lang);
            hud.push_chat_styled(&pieces, 0, Instant::now());
        }
    }
    if scene.name == Some("sign-editor") {
        let lines = [
            "Mako".to_string(),
            "Client".to_string(),
            String::new(),
            String::new(),
        ];
        hud.screen = crate::hud::Screen::Sign(crate::sign_editor::SignEdit::new(
            [0, 64, 0],
            lines,
            true,
            Instant::now(),
        ));
    }
    // `MAKO_SCENE_CLEAN=1` leaves the vanilla HUD out, for clean landscape shots in videos.
    let clean = std::env::var_os("MAKO_SCENE_CLEAN").is_some();
    if sky.is_none()
        && weather.is_none()
        && !movement_scene
        && !clean
        && !matches!(
            scene.name,
            Some("themes-title" | "title-panorama" | "servers-panorama")
        )
    {
        if scene.name == Some("hud-item-name") {
            hud.set_lang(lang.clone());
            hud.track_held(&inventory);
        }
        hud.editing_layout = mod_scene.as_ref().is_some_and(|(_, menu)| menu.is_some());
        let crosshair = mod_scene.as_ref().and_then(|(mods, _)| mods.crosshair);
        hud.draw(ui, &info, &inventory, Instant::now(), crosshair, None);
        hud.draw_chat_overlay(ui, Instant::now());
    }
    let mut health_preview = None;
    let mut locker_preview = None;
    let mut sky_preview = None;
    let mut floating_hats = Vec::new();
    let mut preview_hat: Option<String> = None;
    let mut dolls = Vec::new();
    if let Some((mods, menu)) = &mut mod_scene {
        let live = menu.as_ref().is_some_and(|menu| menu.shows_hud());
        if menu.is_none() || live {
            let shown = hud_mods::HudFrame {
                sample: live,
                ..frame
            };
            let mut layout = Vec::new();
            hud_mods::draw_all(ui, &mods.config, |id| mods.active(id), &shown, &mut layout);
        }
        if let Some(menu) = menu {
            health_preview = menu.draw(ui, view, mods, &frame);
            locker_preview = menu.locker_preview();
            sky_preview = menu.sky_preview();
            floating_hats = menu.floating_hats().to_vec();
            preview_hat = menu.preview_hat().map(str::to_owned);
            dolls = menu
                .dolls()
                .iter()
                .map(|&spot| (spot.feet(), hud_mods::doll_turn(&mods.config), spot.scale))
                .collect();
        }
    }
    if scene.name == Some("screenshot-panel") {
        let now = Instant::now();
        let mut panel = crate::screenshot_panel::ScreenshotPanel::system(None);
        let shot = mako_render::Screenshot {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        panel.begin(
            shot,
            |_| Ok(std::path::PathBuf::from("2026-11-11_01.45.06.png")),
            now,
        );
        for _ in 0..1000 {
            if panel.update(now, None).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if let Some((x, y)) = scene.cursor {
            panel.set_cursor(x, y);
        }
        panel.draw(
            ui,
            &font,
            mako_mods::DEFAULT_ACCENT,
            now,
            scene.cursor.is_some(),
        );
    }
    if scene.name == Some("item-glint-green") {
        icons.set_shiny_potions(true);
        ui.set_glint_tint(GREEN_GLINT);
    }
    if matches!(scene.name, Some("item-glint" | "item-glint-green")) {
        icons.set_needles(0.25, 0.5);
    }
    containers.settle_book(7);
    let preview = containers.draw(ui, &font, &inventory, &icons, &lang, &effects);
    #[cfg(feature = "dev")]
    if let Some(menu) = pack_menu {
        menu.draw(ui, &font, &lang);
    } else if scene.name == Some("server-resource-pack") {
        let mut prompt = crate::pack_menu::PackPrompt::new();
        if let Some(cursor) = scene.cursor {
            prompt.set_cursor(cursor);
        }
        prompt.draw(ui, &font, &lang);
    }
    if let Some(menu) = menu {
        let volumes = mako_audio::Volumes::default();
        menu.draw(ui, &font, &GameOptions::default(), &volumes);
    }
    if let Some(
        name @ ("title"
        | "title-modern"
        | "title-hover"
        | "title-sakura"
        | "title-autumn"
        | "title-winter"
        | "title-import"
        | "title-safe-mode"
        | "title-software-renderer"
        | "servers"
        | "servers-drag"
        | "servers-hover"
        | "servers-long"
        | "servers-compare"
        | "servers-compare-lan"
        | "servers-direct"
        | "servers-add"
        | "servers-edit"
        | "title-panorama"
        | "servers-panorama"
        | "worlds"
        | "worlds-create"
        | "worlds-delete"
        | "accounts"
        | "accounts-remove"
        | "accounts-adding"
        | "accounts-code"),
    ) = scene.name
    {
        let mut title = crate::menu::Menu::new("MakoDev");
        title.set_wallpaper(title_wallpaper);
        title.set_panorama(panorama_ready);
        title.set_launcher_look(snapshot_look.clone(), 1);
        title.set_button_style(mako_mods::ButtonStyle::Vanilla);
        if name == "title-modern" {
            title.set_button_style(mako_mods::ButtonStyle::Modern);
        }
        if name == "title-import" {
            title.set_import_offer(Some(
                crate::importer::OFFER.replace("{label}", "Lunar Client"),
            ));
        }
        if name == "title-safe-mode" {
            title.show_notice(&crate::safe_mode::NOTICE);
        }
        if name == "title-software-renderer" {
            title.show_notice(&crate::software_renderer::NOTICE);
        }
        if name == "title-hover"
            && let Some((x, y)) =
                title.button_center((width as f32 / scale, height as f32 / scale), "Mods")
        {
            title.set_cursor(x, y);
        }
        if name.starts_with("accounts") {
            accounts_scene(
                &mut title,
                name,
                (width as f32 / scale, height as f32 / scale),
                &lang,
            );
        }
        if name.starts_with("servers") {
            servers_scene(
                &mut title,
                name,
                (width as f32 / scale, height as f32 / scale),
                &lang,
            );
        }
        let _worlds_guard = name
            .starts_with("worlds")
            .then(|| {
                worlds_scene(
                    &mut title,
                    name,
                    (width as f32 / scale, height as f32 / scale),
                    &lang,
                )
            })
            .transpose()?;
        if let Some((x, y)) = scene.cursor {
            title.set_cursor(x, y);
        }
        // `MAKO_SNAPSHOT_CLOCK=<seconds>`: how long the title screen has been open, to see its particles move.
        let clock = std::env::var("MAKO_SNAPSHOT_CLOCK")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && (0.0..86_400.0).contains(v))
            .unwrap_or(0.0);
        title.draw(
            ui,
            &font,
            std::time::Instant::now() + std::time::Duration::from_secs_f32(clock),
            snapshot_look
                .as_ref()
                .and_then(|look| look.accent)
                .unwrap_or(mako_mods::DEFAULT_ACCENT),
            &Arc::new(Translations::default()),
        );
        title.pump_icons(&renderer);
    }
    renderer.set_sky_preview(sky_preview);
    if let Some((preview, (mods, _))) = health_preview.zip(mod_scene.as_ref()) {
        preview.draw(
            renderer.gui_entities_mut(),
            &font,
            mods,
            &crate::skins::Look {
                model: SkinModel::Classic,
                skin: custom.0,
                cape: None,
            },
            textured,
        );
    }
    for _ in 0..4 {
        for hat in &floating_hats {
            let _ = crate::model_cosmetics::worn(hat.item());
        }
        if let Some(hat) = &preview_hat {
            let _ = crate::model_cosmetics::worn(hat);
        }
        crate::model_cosmetics::pump(&renderer);
    }
    for hat in &floating_hats {
        if let Some(worn) = crate::model_cosmetics::worn(hat.item()) {
            hat.draw(renderer.gui_entities_mut(), &worn);
        }
    }
    if let Some(preview) = locker_preview {
        crate::model_cosmetics::wear(renderer.gui_entities_mut(), preview_hat.as_deref(), 0);
        let worn = crate::cosmetics::hd_slot(preview.cape()).or_else(|| {
            let (_, png) = preview.cape().texture()?;
            let image = mako_assets::player_cape(&png).ok()?;
            renderer
                .set_skin_slot(PREVIEW_CAPE_SLOT, &image)
                .then_some(PREVIEW_CAPE_SLOT)
        });
        preview.draw(
            renderer.gui_entities_mut(),
            &crate::skins::Look {
                model: SkinModel::Classic,
                skin: custom.0,
                cape: None,
            },
            custom.1.or(worn),
            textured,
        );
    }
    if let Some((anchor, pose)) = containers.book() {
        renderer
            .gui_entities_mut()
            .gui_book(anchor, crate::app::ENCHANT_BOOK_SCALE, &pose);
    }
    for (anchor, turn, scale) in dolls {
        let mut own = snapshot_player(Vec3::ZERO, 0.0, SkinModel::Classic, custom, textured);
        own.pose = PlayerPose::default();
        own.local = true;
        own.armour = gear::armour_from(&gear::own_equipment(&inventory));
        renderer.gui_entities_mut().inventory_player(
            &own,
            anchor,
            (turn, 0.0),
            mako_render::INVENTORY_MODEL_SCALE * scale,
        );
    }
    if let Some(preview) = preview {
        let mut own = snapshot_player(Vec3::ZERO, 0.0, SkinModel::Classic, custom, textured);
        let equipment = gear::own_equipment(&inventory);
        own.pose = PlayerPose {
            arm: gear::arm_pose(equipment[SLOT_HELD].as_ref(), false),
            ..PlayerPose::default()
        };
        own.local = true;
        own.armour = gear::armour_from(&equipment);
        let held = equipment[SLOT_HELD]
            .as_ref()
            .and_then(|worn| icons.held(worn));
        let crown = gear::head_item(&icons, &equipment);
        renderer.gui_entities_mut().inventory_player_items(
            &own,
            preview.anchor,
            preview.mouse,
            preview.scale,
            held.as_ref(),
            crown.as_ref(),
        );
    }
    if let Some((mods, Some(menu))) = &mod_scene {
        renderer.set_background_blur(menu.blur_background(mods));
        renderer.set_background_look(mako_render::BlurLook::MODS_MENU);
    }
    if scene.name == Some("mods-glass") {
        renderer.set_region_blur(true);
    }
    if scene.name == Some("motion-blur") {
        renderer.set_motion_blur(Some(mako_mods::blend_weight(8.0, 1.0 / 60.0)));
        let mut before = camera;
        before.yaw += 0.12;
        renderer.capture(&before)?;
    }
    let image = renderer.capture(&camera)?;
    let png = mako_assets::encode_png(&image)?;
    std::fs::write(path, png).with_context(|| format!("cannot write {}", path.display()))?;
    println!("screenshot {width}x{height} saved to {}", path.display());
    Ok(())
}

#[cfg(feature = "dev")]
fn movement_collision_boxes(world: &World, boxes: &mut mako_render::Boxes) {
    let mask = mako_physics::Aabb::new(0.0, 61.0, 0.0, 17.0, 66.0, 11.0);
    let mut collisions = Vec::new();
    for x in 0..17 {
        for z in 0..11 {
            for y in 61..65 {
                let block = world.block(x, y, z);
                let tint = match block.id() {
                    26 => [0.86, 0.27, 0.35, 0.9],
                    64 | 96 => [0.79, 0.56, 0.28, 0.9],
                    65 => [0.96, 0.78, 0.41, 0.9],
                    139 => [0.46, 0.52, 0.58, 0.9],
                    160 => [0.23, 0.75, 0.91, 0.5],
                    106 => {
                        let min = Vec3::new(x as f32, y as f32, z as f32 + 0.95);
                        let max = min + Vec3::new(1.0, 1.0, 0.02);
                        boxes.push(min, max, [0.34, 0.65, 0.31, 0.7]);
                        continue;
                    }
                    _ => continue,
                };
                mako_physics::collision_boxes(world, x, y, z, block, &mask, &mut collisions);
                for bb in collisions.drain(..) {
                    boxes.push(
                        Vec3::new(bb.min_x as f32, bb.min_y as f32, bb.min_z as f32),
                        Vec3::new(bb.max_x as f32, bb.max_y as f32, bb.max_z as f32),
                        tint,
                    );
                }
            }
        }
    }
}
