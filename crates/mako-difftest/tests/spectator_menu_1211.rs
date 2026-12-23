//! The spectator menu and spectator flight against the real 1.21.11 client
//! (`scenarios/1.21.11-spectator-menu`, recorded with tools/oracle-1211): the recorded number
//! keys, wheel and middle button are replayed into our menu, which must teleport to the same
//! players on the same ticks, and the flight through blocks must match bit for bit.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use mako_client_v774::v774_player::scrolled_flying_speed;
use mako_client_v774::v774_spectator_menu::SpectatorMenu;
use mako_physics_v774::{Aabb, BlockPhysics, CollisionWorld, Input, Player};
use mako_protocol::v774::entities::clientbound::{
    ACTION_ADD_PLAYER, ACTION_UPDATE_GAME_MODE, ACTION_UPDATE_LISTED, PlayerInfoEntry,
    PlayerInfoUpdate,
};
use mako_protocol::v774::hud::clientbound::{SetPlayerTeam, TeamAction, TeamParameters};
use mako_protocol::v774::nbt::Nbt;
use mako_world_v774::{Dimension, World};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-spectator-menu";

fn read(kind: &str, name: &str) -> Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(kind)
        .join(SET)
        .join(format!("{name}.json"));
    Ok(serde_json::from_str(
        &fs::read_to_string(&path).map_err(|e| format!("{} ({e})", path.display()))?,
    )?)
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> Result<&str> {
    Ok(v.as_str().ok_or("expected a string")?)
}

/// Team name to colour and members, as the scenario's `team` commands leave them.
#[derive(Default)]
struct Teams(BTreeMap<String, (i32, Vec<String>)>);

impl Teams {
    fn run(&mut self, command: &str) {
        const COLORS: [&str; 16] = [
            "black",
            "dark_blue",
            "dark_green",
            "dark_aqua",
            "dark_red",
            "dark_purple",
            "gold",
            "gray",
            "dark_gray",
            "blue",
            "green",
            "aqua",
            "red",
            "light_purple",
            "yellow",
            "white",
        ];
        let words: Vec<&str> = command.split(' ').collect();
        match words.as_slice() {
            ["team", "add", name, ..] => {
                self.0.insert((*name).to_string(), (21, Vec::new()));
            }
            ["team", "remove", name] => {
                self.0.remove(*name);
            }
            ["team", "join", name, player] => {
                for (_, members) in self.0.values_mut() {
                    members.retain(|m| m != player);
                }
                if let Some((_, members)) = self.0.get_mut(*name) {
                    members.push((*player).to_string());
                }
            }
            ["team", "modify", name, "color", color] => {
                if let Some(team) = self.0.get_mut(*name)
                    && let Some(id) = COLORS.iter().position(|c| c == color)
                {
                    team.0 = id as i32;
                }
            }
            _ => {}
        }
    }
}

/// The world as the real client's player list and teams stood at one tick.
fn world(tab: &Value, teams: &Teams) -> Result<World> {
    let mut world = World::new(Dimension::OVERWORLD);
    let entries = list(&tab["all"])
        .map(|player| {
            let id = text(&player["uuid"])?.replace('-', "");
            Ok(PlayerInfoEntry {
                uuid: u128::from_str_radix(&id, 16)?,
                name: Some(text(&player["name"])?.to_string()),
                properties: Vec::new(),
                chat_session: None,
                game_mode: Some(if player["mode"] == "SPECTATOR" { 3 } else { 0 }),
                listed: player["listed"].as_bool(),
                latency: None,
                display_name: None,
                list_order: None,
                show_hat: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    world.players.apply_update(&PlayerInfoUpdate {
        actions: ACTION_ADD_PLAYER | ACTION_UPDATE_GAME_MODE | ACTION_UPDATE_LISTED,
        entries,
    });
    for (name, (color, members)) in &teams.0 {
        world.ui.scoreboard.apply_team(&SetPlayerTeam {
            name: name.clone(),
            action: TeamAction::Create {
                parameters: Box::new(TeamParameters {
                    display_name: Nbt::String(name.clone()),
                    flags: 0,
                    name_tag_visibility: 0,
                    collision_rule: 0,
                    color: *color,
                    prefix: Nbt::String(String::new()),
                    suffix: Nbt::String(String::new()),
                }),
                players: members.clone(),
            },
        });
    }
    Ok(world)
}

/// The ticks and targets (the packet's bytes) of the teleports the real client sent.
fn recorded(ticks: &[Value]) -> Vec<(u64, String)> {
    ticks
        .iter()
        .flat_map(|tick| {
            list(&tick["packets"])
                .filter(|p| p["class"] == "ServerboundTeleportToEntityPacket")
                .filter_map(move |p| {
                    Some((tick["tick"].as_u64()?, p["wire"].as_str()?.to_string()))
                })
        })
        .collect()
}

/// Replays one recording into `menu`, its tick 0 at `start`.
fn replay_menu(name: &str, menu: &mut SpectatorMenu, start: Instant) -> Result<usize> {
    let scenario = read("scenarios", name)?;
    let trace = read("traces", name)?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let lang = HashMap::new();
    let mut teams = Teams::default();
    let mut tab = Value::Null;
    let mut wheel = 0.0;
    let mut sent = Vec::new();
    for tick in ticks {
        let Some(at) = tick["tick"].as_u64() else {
            continue;
        };
        if tick["tab_state"].is_object() {
            tab = tick["tab_state"].clone();
        }
        let now = start + Duration::from_millis(at * 50);
        for event in list(&scenario["events"]).filter(|e| e["tick"].as_u64() == Some(at)) {
            for command in list(&event["commands"]) {
                teams.run(text(command)?);
            }
            let ui = &event["ui"];
            let mut targets = Vec::new();
            for key in list(&ui["press"]).filter_map(Value::as_u64) {
                if (49..58).contains(&key) {
                    let world = world(&tab, &teams)?;
                    targets.extend(menu.key(key as usize - 49, &world, &lang, now));
                }
            }
            if let Some(amount) = ui["wheel"].as_f64() {
                wheel += amount;
                let notches = wheel as i32;
                wheel -= f64::from(notches);
                menu.scroll(notches, now);
            }
            if list(&ui["buttons_press"]).any(|b| b.as_u64() == Some(2)) {
                let world = world(&tab, &teams)?;
                targets.extend(menu.use_selected(&world, &lang, now));
            }
            sent.extend(targets.into_iter().map(|id| (at, format!("{id:032x}"))));
        }
    }
    let real = recorded(ticks);
    if sent != real {
        return Err(format!("{name}: real teleports {real:?}, ours {sent:?}").into());
    }
    Ok(real.len())
}

/// Scenarios one client ran in a row, faster than the menu's 5 s: the next one found the menu
/// the last one left. Each with its tick 0 in milliseconds after the first one's, from the
/// real client's clock at the screenshots of oracle run 51052195568.
const LEFT_OPEN: [(&str, u64); 3] = [("q2_wheel", 0), ("q3_alone", 12314), ("q4_teams", 18520)];

#[test]
fn the_menu_teleports_where_the_real_one_does() -> Result {
    let start = Instant::now();
    let mut teleports = 0;
    for name in [
        "p3_team",
        "q1_pages",
        "r2_snapshot",
        "r3_teams",
        "r5_up",
        "r6_timer",
        "r7_names",
    ] {
        teleports += replay_menu(name, &mut SpectatorMenu::default(), start)?;
    }
    let mut menu = SpectatorMenu::default();
    for (name, at) in LEFT_OPEN {
        teleports += replay_menu(name, &mut menu, start + Duration::from_millis(at))?;
    }
    assert!(teleports > 0, "no teleport was compared");
    Ok(())
}

/// Every block solid: a spectator that still collided with anything would not move.
struct Stone;

impl CollisionWorld for Stone {
    fn block_physics(&self, _: i32, _: i32, _: i32) -> BlockPhysics {
        BlockPhysics::SOLID
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
        out.push(Aabb::new(x, y, z, x + 1.0, y + 1.0, z + 1.0));
    }

    fn is_loaded(&self, _: i32, _: i32) -> bool {
        true
    }
}

fn input(keys: &str) -> Input {
    Input {
        forward: keys.contains('W'),
        backward: keys.contains('S'),
        left: keys.contains('A'),
        right: keys.contains('D'),
        jump: keys.contains('J'),
        shift: keys.contains('N'),
        sprint: keys.contains('R'),
        ..Input::default()
    }
}

#[test]
fn spectator_flight_matches_the_real_client() -> Result {
    let scenario = read("scenarios", "p8_fly")?;
    let trace = read("traces", "p8_fly")?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, ticks) = ticks.split_first().ok_or("empty trace")?;
    let bits =
        |v: &Value| -> Result<f64> { Ok(f64::from_bits(u64::from_str_radix(text(v)?, 16)?)) };
    let float =
        |v: &Value| -> Result<f32> { Ok(f32::from_bits(u32::from_str_radix(text(v)?, 16)?)) };
    let mut player = Player::new(
        bits(&initial["x"])?,
        bits(&initial["y"])?,
        bits(&initial["z"])?,
        float(&initial["yaw"])?,
        float(&initial["pitch"])?,
    );
    player.spectator = true;
    player.abilities.may_fly = true;
    player.abilities.flying = true;
    player.abilities.invulnerable = true;
    let steps: Vec<Input> = list(&scenario["steps"])
        .flat_map(|step| {
            let keys = step["keys"].as_str().unwrap_or("");
            std::iter::repeat_n(input(keys), step["ticks"].as_u64().unwrap_or(0) as usize)
        })
        .collect();
    let mut wheel = 0.0;
    for (at, (tick, keys)) in ticks.iter().zip(steps).enumerate() {
        for event in list(&scenario["events"]).filter(|e| e["tick"].as_u64() == Some(at as u64)) {
            if let Some(amount) = event["ui"]["wheel"].as_f64() {
                wheel += amount;
                let notches = wheel as i32;
                wheel -= f64::from(notches);
                let speed = &mut player.abilities.flying_speed;
                *speed = scrolled_flying_speed(*speed, notches);
            }
        }
        player.tick(keys, &Stone);
        let speed = float(&tick["spectator"]["fly_speed"])?;
        assert_eq!(
            player.abilities.flying_speed.to_bits(),
            speed.to_bits(),
            "tick {at}: flying speed"
        );
        let real = [bits(&tick["x"])?, bits(&tick["y"])?, bits(&tick["z"])?];
        assert_eq!(player.position, real, "tick {at}: position");
    }
    Ok(())
}
