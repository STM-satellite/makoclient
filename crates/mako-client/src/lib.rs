#[allow(unused_imports)]
use mako_client_base::{
    achievements, banner_tex, block_properties, book, border_view, boss, brand, chat, chat_badge,
    chat_history, chat_item, chat_view, chunk_borders, chunk_ram, clipboard, connect_error,
    crosshair, debug_screen, demo, font, fov, frame_graph, framestats, game_options, hand, heads,
    held_name, hitbox, hud, hud_mods, image_clipboard, items, keybinds, limiter, links, menu_theme,
    mods, nametag, needles, net_types, owner_badge, picking, profile_chip, scoreboard_ui,
    screenshot, screenshot_actions, screenshot_panel, screenshot_upload, server_ui, sign_editor,
    skins, smooth_scroll, statistics, stats_data, text, text_field, titles, tooltip, ui_style,
    unicode_font, v774_settings, visual, vitals, wheel, widgets,
};
#[allow(unused_imports)]
use mako_client_cosmetics::{
    cape_cloth, coin_pill, coins, cosmetics, cosmetics_sync, model_cosmetics, store,
};
use mako_client_survival::{block_ticks, mobs, survival};
#[allow(unused_imports)]
use mako_client_v774::{
    v774_bob, v774_chat, v774_chat_events, v774_containers, v774_controls, v774_crafting,
    v774_creative, v774_death, v774_debug, v774_effects, v774_game, v774_hand, v774_host, v774_hud,
    v774_hud_mods, v774_hurt, v774_icons, v774_item_name, v774_join, v774_level_events,
    v774_mod_menu, v774_motion_sounds, v774_music, v774_options, v774_overlay, v774_particles,
    v774_pause, v774_recipe_book, v774_server_hud, v774_shell, v774_sounds, v774_weather,
    v774_worlds,
};
pub use mako_client_v774::{v774_item_use, v774_player};

mod ambient;
mod animation;
mod anvil;
mod app;
mod beacon_ui;
mod benchmark;
mod block_info;
mod bot;
mod cape_catalog;
mod catalog_icons;
mod commands;
mod containers;
mod crash;
mod crash_log;
mod enchant_ui;
mod environment;
mod favicon;
#[cfg(feature = "frame-log")]
mod framelog;
mod gear;
mod gpu_recovery;
#[cfg(feature = "dev")]
mod hand_parity;
mod headless;
mod health_tag;
mod importer;
mod input;
mod lan;
mod language;
#[cfg(feature = "frame-log")]
mod latency;
mod launcher_link;
mod launcher_look;
mod local_windows;
mod lod_source;
mod map_view;
mod menu;
mod mod_menu;
mod mod_preview;
mod mod_profiles;
mod modrinth;
mod net;
mod options;
mod options_menu;
mod os_info;
mod pack_browser;
mod pack_menu;
mod pack_sky;
mod packs;
mod particles;
mod peakstone_mods;
mod peakstone_world;
mod perfrec;
mod pickup;
mod plugin_channels;
mod projectiles;
mod safe_mode;
mod sandbox;
mod saves;
mod screen_effects;
mod settings;
mod shader_options;
mod shader_packs;
mod sim;
mod snapshot;
mod software_renderer;
mod sound;
mod startup;
mod tab_complete;
mod teardown;
mod telemetry;
mod theme_particles;
mod theme_studio;
mod tile_view;
mod tnt_timer;
mod trade_ui;
mod turn_trace;
mod v774_bot;
mod v774_mod_menu_host;
mod view;
mod view_bob;
mod view_hurt;
mod wallpaper;
mod waypoints;
mod weather;
mod world_icon;
mod world_screen;
mod world_sounds;
mod world_start;

use anyhow::{Context, Result, bail};
use app::{App, Capture, Options};
use mako_auth::GameSession;
use mako_protocol::ProtocolVersion;
use net::Target;
use winit::event_loop::{ControlFlow, EventLoop};

const OFFLINE_ALLOWED: bool = cfg!(any(debug_assertions, feature = "dev"));

/// Development and debug builds only: `MAKO_TEST_PANIC=<stage>` panics when the client reaches that
/// stage (`startup`, `1.8.9` or `1.21.11`, the headless game paths), so a test can check the crash
/// report and the log of a child process. Release builds ignore the variable.
fn test_panic(stage: &str) {
    if cfg!(any(debug_assertions, feature = "dev"))
        && std::env::var("MAKO_TEST_PANIC").is_ok_and(|wanted| wanted == stage)
    {
        log::info!("test panic requested at stage {stage}");
        panic!("test panic requested by MAKO_TEST_PANIC ({stage})");
    }
}

/// Run the graphical client with the command-line arguments of this process.
pub fn run() -> Result<()> {
    let result = run_client();
    if let Err(error) = &result {
        telemetry::startup_failed(&format!("{error:#}"));
    }
    result
}

fn run_client() -> Result<()> {
    startup::begin();
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_hal=off,wgpu_core=warn"),
    )
    .target(env_logger::Target::Pipe(Box::new(crash_log::Tee)))
    .init();

    crash::install();

    test_panic("startup");

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let session_from_stdin = has("--session-from-stdin");
    if session_from_stdin && std::env::var_os(mako_auth::channel::LINK_ENV).is_some() {
        let _ = mako_auth::channel::write_ready(std::io::stdout().lock());
    }
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    telemetry::set_started_by(if has("--quick-setup") {
        telemetry::StartedBy::QuickSetup
    } else if session_from_stdin {
        telemetry::StartedBy::Launcher
    } else {
        telemetry::StartedBy::Other
    });
    telemetry::start(telemetry::Consent {
        analytics: has("--analytics"),
        crash_reports: !has("--no-crash-reports"),
        daily_count: has("--daily-count"),
    });
    if has("--safe-mode") {
        safe_mode::enter();
    }
    let session = if session_from_stdin {
        Some(
            GameSession::read_from(&mut std::io::stdin().lock())
                .context("cannot read the session from the launcher")?,
        )
    } else {
        None
    };
    let mut benchmark = has("--benchmark")
        .then(|| benchmark::Settings::parse(|flag| value(flag).map(String::from), has))
        .transpose()?;
    if session.is_none()
        && !OFFLINE_ALLOWED
        && let Some(benchmark) = &mut benchmark
    {
        benchmark.limit_without_sign_in();
    }
    let backend = value("--backend").map(String::from).or_else(|| {
        benchmark
            .as_ref()
            .and_then(|settings| settings.backend.clone())
    });
    let parse_backend = |flag: &str, name: &str| {
        let backends = wgpu::Backends::from_comma_list(name);
        if backends.is_empty() {
            bail!("unknown {flag} {name}; use dx12, vulkan, metal or gl");
        }
        Ok(backends)
    };
    let backends = match (backend, value("--prefer-backend")) {
        (Some(name), _) => vec![parse_backend("--backend", &name)?],
        (None, Some(name)) => gpu_recovery::order(mako_render::backend_candidates_preferring(
            parse_backend("--prefer-backend", name)?,
        )),
        (None, None) => gpu_recovery::order(mako_render::backend_candidates()),
    };
    if session.is_none() && OFFLINE_ALLOWED && benchmark.is_none() {
        log::warn!(
            "No Minecraft account: this development build plays offline as {}. Online servers will refuse to let you in; start the client from Mako Launcher (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher) and sign in to play on them.",
            value("--name").unwrap_or("MakoDev")
        );
    }
    if session.is_none() && !OFFLINE_ALLOWED && benchmark.is_none() {
        bail!(
            "Start Mako Client from the launcher and sign in with a Microsoft account that owns Minecraft: Java Edition."
        );
    }
    let name = session
        .as_ref()
        .map_or(value("--name").unwrap_or("MakoDev"), |s| s.name.as_str());
    let connect = value("--connect")
        .map(|address| Target::parse(address, name))
        .transpose()?
        .map(|target| target.with_session(session.clone()));

    let game_version = match value("--game-version") {
        None => ProtocolVersion::V1_8_9,
        Some(id) => ProtocolVersion::from_game_version(id)
            .with_context(|| format!("unknown --game-version {id}; use 1.8.9 or 1.21.11"))?,
    };
    telemetry::set_game(game_version.game_version());
    v774_mod_menu::set_mod_menu_host(v774_mod_menu_host::host);
    v774_game::set_activity_hook(|code| {
        telemetry::heartbeat(match code {
            1 => telemetry::Activity::Singleplayer,
            2 => telemetry::Activity::Multiplayer,
            _ => telemetry::Activity::Menu,
        });
    });
    // 1.21.11 opens the same title screen as 1.8.9 unless it joins, hosts or
    // runs headless; the title screen needs the 1.8.9 font and widgets.
    let modern = game_version == ProtocolVersion::V1_21_11
        && connect.is_none()
        && !has("--host")
        && !has("--headless")
        && mako_assets::MinecraftDir::locate().is_ok_and(|dir| dir.has_game_files());
    if game_version == ProtocolVersion::V1_21_11 && !modern {
        let hosting = has("--host");
        if connect.is_some() && (hosting || has("--lan")) {
            bail!("--host and --lan open your own world; do not combine them with --connect");
        }
        if has("--lan") && !hosting {
            bail!("--lan only works together with --host");
        }
        if connect.is_none() && has("--headless") {
            bail!("--game-version 1.21.11 --headless needs --connect <host[:port]>");
        }
        if connect.is_none() && !hosting && !has("--headless") {
            let player = Target::parse("127.0.0.1", name)?.with_session(session.clone());
            return v774_game::run(v774_game::Start::Singleplayer(player), has("--freecam"));
        }
        let mut hosted = None;
        let target = match connect {
            Some(target) => target,
            None => {
                let port = if hosting {
                    value("--host-port")
                        .map(str::parse)
                        .transpose()
                        .context("invalid --host-port")?
                        .unwrap_or(mako_integrated_server::v774::DEFAULT_PORT)
                } else {
                    0
                };
                let config = if has("--lan") {
                    mako_integrated_server::v774::HostConfig::lan(port)
                } else {
                    mako_integrated_server::v774::HostConfig::localhost(port)
                };
                let world = v774_host::start(config)?;
                let address = format!("127.0.0.1:{}", world.address().port());
                hosted = Some(world);
                Target::parse(&address, name)?.with_session(session.clone())
            }
        };
        let _hosted = hosted;
        if !has("--headless") {
            return v774_game::run(v774_game::Start::Connect(target), has("--freecam"));
        }
        let seconds = value("--seconds")
            .map(str::parse)
            .transpose()
            .context("invalid --seconds")?
            .unwrap_or(15);
        log::info!("starting the 1.21.11 headless game");
        test_panic("1.21.11");
        if let Some(path) = value("--bot-route") {
            let route = bot::route::Route::load(std::path::Path::new(path))?;
            let seconds = value("--seconds")
                .map(str::parse)
                .transpose()
                .context("invalid --seconds")?
                .unwrap_or(600);
            return v774_bot::run(&target, Some(&route), seconds, path);
        }
        return v774_join::run(&target, seconds);
    }
    if let Some(path) = value("--screenshot") {
        let size = value("--size").unwrap_or("1280x720");
        let (width, height) = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .filter(|&(w, h): &(u32, u32)| (1..=8192).contains(&w) && (1..=8192).contains(&h))
            .context("--size must look like 1280x720")?;
        let scene = snapshot::Scene {
            name: value("--scene"),
            cursor: value("--cursor").and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            }),
            scroll: value("--scroll").and_then(|v| v.parse().ok()),
            skin: value("--skin").map(std::path::Path::new),
            cape: value("--cape").map(std::path::Path::new),
        };
        return snapshot::run(std::path::Path::new(path), width, height, &scene);
    }

    if has("--headless") {
        let scenario_name = value("--bot");
        let route_path = value("--bot-route");
        let route = route_path
            .map(|path| bot::route::Route::load(std::path::Path::new(path)))
            .transpose()?;
        if connect.is_none() && scenario_name.is_none() && route.is_none() {
            bail!(
                "--headless needs --connect <host[:port]>, --bot <scenario> or --bot-route <file>"
            );
        }
        let scenario_name = scenario_name.unwrap_or("idle");
        let scenario = bot::Scenario::parse(scenario_name)?;
        log::info!("starting the 1.8.9 headless game");
        test_panic("1.8.9");
        let seconds = value("--seconds")
            .map(str::parse)
            .transpose()
            .context("invalid --seconds")?
            .unwrap_or(if route.is_some() { 600 } else { 15 });
        return headless::run(&headless::Config {
            target: connect.as_ref(),
            seconds,
            scenario,
            scenario_name: route_path.unwrap_or(scenario_name),
            route: route.as_ref(),
        });
    }

    let capture = value("--capture")
        .map(|path| -> Result<Capture> {
            let mut capture = Capture::new(path.into());
            if let Some(frames) = value("--capture-after") {
                capture.after_frames = frames.parse().context("invalid --capture-after")?;
            }
            capture.hold_tab = has("--capture-tab");
            capture.open_chat = has("--capture-chat");
            capture.perspective = match value("--capture-view") {
                Some("back") => view::Perspective::Back,
                Some("front") => view::Perspective::Front,
                _ => view::Perspective::First,
            };
            Ok(capture)
        })
        .transpose()?;

    let has_game_files = has("--checker")
        || benchmark.is_some()
        || mako_assets::MinecraftDir::locate().is_ok_and(|dir| dir.has_game_files());
    if OFFLINE_ALLOWED && !has_game_files {
        log::warn!(
            "The Minecraft 1.8.9 files were not found, so blocks show placeholder textures. Run Mako Launcher once (cargo build --release -p mako-client -p mako-launcher, then ./target/release/mako-launcher), sign in and press Play: it downloads them from Mojang."
        );
    }
    if !OFFLINE_ALLOWED && !has_game_files {
        log::error!(
            "The Minecraft 1.8.9 files were not found. Open Mako Launcher and press Play, and it downloads them from Mojang."
        );
        telemetry::startup_failed("the Minecraft 1.8.9 files were not found");
        std::process::exit(mako_assets::MISSING_FILES_EXIT_CODE);
    }

    let options = Options {
        smoke: has("--smoke"),
        checker: has("--checker"),
        vsync: !has("--no-vsync") && benchmark.is_none(),
        singleplayer: has("--singleplayer") && (OFFLINE_ALLOWED || session.is_some()),
        connect,
        name: name.to_string(),
        capture,
        session,
        benchmark,
        backends,
        record_packets: has("--record-packets"),
        modern,
    };

    startup::mark("arguments read");
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    startup::mark("event loop created");
    let mut app = App::new(options);
    startup::mark("app created");
    event_loop.run_app(&mut app)?;
    app.finish()
}
