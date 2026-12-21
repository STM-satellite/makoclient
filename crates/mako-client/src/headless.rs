use std::time::{Duration, Instant};

use anyhow::Result;
use mako_physics::{
    ClickAction, ClickEnv, ClickInput, Clicker, DigStatus, Player, TickOutput, pick,
};
use mako_render::mesh_sections;
use mako_world::{EntityKind, World};

use crate::app::attack_targets;
use crate::bot::route::{Frame, Route, steer};
use crate::bot::{Scenario, Summary};
use crate::demo::{SPAWN, demo_world};
use crate::net::{NetSession, PlayerUpdate, Target, WindowUpdate};
use crate::sim::Sim;

const TICK: Duration = Duration::from_millis(50);
const ROUTE_TAIL_TICKS: u64 = 40;
const AIM_HEIGHT: f64 = 1.3;
const TRACE_TICKS: u64 = 20;
const KNOCKBACK_TRACE_TICKS: u32 = 6;
const DEATH_SCREEN_TICKS: u32 = 20;
const RELEASED_KEY_TICKS: u32 = 4;

pub struct Config<'a> {
    pub target: Option<&'a Target>,
    pub seconds: u64,
    pub scenario: Scenario,
    pub scenario_name: &'a str,
    pub route: Option<&'a Route>,
}

#[derive(Debug, Default)]
struct Tally {
    swings: u64,
    attacks: u64,
    dig_starts: u64,
    dig_finishes: u64,
    placements: u64,
    item_uses: u64,
    chats: u64,
}

struct Clicking {
    clicker: Clicker,
    pick_boxes: Vec<mako_physics::Aabb>,
    blockers: Vec<mako_physics::Aabb>,
    actions: Vec<ClickAction>,
    tally: Tally,
    trace: bool,
}

impl Clicking {
    fn new() -> Self {
        Self {
            clicker: Clicker::default(),
            pick_boxes: Vec::new(),
            trace: std::env::var_os("MAKO_TICK_TRACE").is_some(),
            blockers: Vec::new(),
            actions: Vec::new(),
            tally: Tally::default(),
        }
    }
}

fn nearest_other_player(world: &World, from: [f64; 3], own: Option<i32>) -> Option<[f64; 3]> {
    world
        .entities
        .iter()
        .filter(|(id, entity)| {
            Some(**id) != own && matches!(entity.kind, EntityKind::Player { .. })
        })
        .map(|(_, entity)| {
            let (x, y, z) = entity.smoothed_position();
            [x, y, z]
        })
        .min_by(|a, b| {
            let da = (a[0] - from[0]).hypot(a[2] - from[2]);
            let db = (b[0] - from[0]).hypot(b[2] - from[2]);
            da.total_cmp(&db)
        })
}

fn apply_windows(world: &mut World, updates: Vec<WindowUpdate>) {
    for update in updates {
        match update {
            WindowUpdate::SetSlot {
                window_id: 0,
                slot,
                item,
            } => {
                if let Ok(slot) = usize::try_from(slot) {
                    world.inventory.set_slot(slot, item);
                }
            }
            WindowUpdate::Items {
                window_id: 0,
                items,
            } => {
                for (slot, item) in items.into_iter().enumerate() {
                    world.inventory.set_slot(slot, item);
                }
            }
            _ => {}
        }
    }
}

fn route_tick(
    frame: &Frame,
    world: &mut World,
    sim: &mut Sim,
    net: &mut Option<NetSession>,
    clicking: &mut Clicking,
) -> Result<Option<mako_physics::TickOutput>> {
    if let Some(message) = &frame.chat {
        if let Some(net) = net {
            net.send_chat(message)?;
        }
        clicking.tally.chats += 1;
    }
    if let Some(slot) = frame.slot {
        world.inventory.select(slot);
    }
    let own = net.as_ref().and_then(|net| net.own_entity_id());
    let eye = sim.player.eye_position();
    let target = nearest_other_player(world, eye, own).map(|[x, y, z]| [x, y + AIM_HEIGHT, z]);
    steer(&mut sim.player, frame, target);
    if let Some(slot) = clicking.clicker.sync_slot(world.inventory.selected())
        && let Some(net) = net
    {
        net.send_held_slot(slot)?;
    }
    let player = &sim.player;
    let picked = pick(
        world,
        player.eye_position(),
        player.head_yaw,
        player.pitch,
        false,
        attack_targets(&world.entities, None),
        &mut clicking.pick_boxes,
    );
    clicking.blockers.clear();
    clicking
        .blockers
        .extend(attack_targets(&world.entities, None).map(|target| target.bb));
    let env = ClickEnv {
        creative: false,
        on_ground: player.on_ground,
        eye: player.eye_position(),
        food: player.food_level,
        player_box: player.bb,
        blockers: &clicking.blockers,
        sneaking: player.sneaking,
        yaw: player.yaw,
        pitch: player.pitch,
        adventure: false,
        spectator: false,
        local: false,
        own_id: own,
        own_uuid: net.as_ref().and_then(|net| net.uuid()),
    };
    let input = ClickInput {
        clicks: u32::from(frame.left_click),
        held: frame.left_held,
        use_clicks: u32::from(frame.right_click),
        use_held: frame.right_held,
    };
    clicking.actions.clear();
    clicking
        .clicker
        .tick(world, &picked, input, &env, &mut clicking.actions);
    world.entities.tick_smoothing();
    clicking.clicker.drain_sounds().for_each(drop);
    clicking.clicker.drain_particles().for_each(drop);
    clicking.clicker.drain_destroyed().for_each(drop);
    for action in clicking.actions.drain(..) {
        match action {
            ClickAction::Swing => {
                clicking.tally.swings += 1;
                if let Some(net) = net {
                    net.send_swing()?;
                }
            }
            ClickAction::Attack { id, player: other } => {
                clicking.tally.attacks += 1;
                if let Some(net) = net {
                    net.send_attack(id)?;
                }
                sim.player.attack(other, world.inventory.held());
                if clicking.trace {
                    log::info!(
                        "tick trace attack entity {id} player {other} sprint {} motion {:.6} {:.6} {:.6}",
                        sim.player.sprinting,
                        sim.player.motion_x,
                        sim.player.motion_y,
                        sim.player.motion_z
                    );
                }
            }
            ClickAction::Dig {
                status,
                block,
                face,
            } => {
                match status {
                    DigStatus::Start => clicking.tally.dig_starts += 1,
                    DigStatus::Finish => clicking.tally.dig_finishes += 1,
                    DigStatus::Abort => {}
                }
                if let Some(net) = net {
                    net.send_dig(status, block, face)?;
                }
            }
            ClickAction::UseOnBlock {
                block,
                face,
                cursor,
                stack,
            } => {
                clicking.tally.placements += 1;
                if clicking.trace {
                    let eye = sim.player.eye_position();
                    log::info!(
                        "tick trace use on block {block:?} face {face} cursor {cursor:?} eye {:.6} {:.6} {:.6} yaw {} pitch {}",
                        eye[0],
                        eye[1],
                        eye[2],
                        sim.player.yaw,
                        sim.player.pitch
                    );
                }
                if let Some(net) = net {
                    net.send_use_on_block(block, face, cursor, stack)?;
                }
            }
            ClickAction::UseItem { stack } => {
                clicking.tally.item_uses += 1;
                if clicking.trace {
                    log::info!(
                        "tick trace use item yaw {} pitch {}",
                        sim.player.yaw,
                        sim.player.pitch
                    );
                }
                if let Some(net) = net {
                    net.send_use_item(stack)?;
                }
            }
            ClickAction::ReleaseUse => {
                if let Some(net) = net {
                    net.send_release_use()?;
                }
            }
            ClickAction::InteractAt { id, hit } => {
                if let Some(net) = net {
                    net.send_interact(id, Some(hit))?;
                }
            }
            ClickAction::Interact { id } => {
                if let Some(net) = net {
                    net.send_interact(id, None)?;
                }
            }
            ClickAction::Turn { yaw, pitch } => sim.player.set_rotation(yaw, pitch),
            ClickAction::Changed { .. } => {}
        }
    }
    let mut tick_input = frame.input;
    tick_input.using_item = clicking.clicker.is_using();
    Ok(sim.tick(world, &tick_input))
}

fn log_knockback(tick: u64, phase: &str, p: &Player, output: Option<&TickOutput>) {
    log::info!(
        "knockback at route tick {tick} {phase}: pos {:.6} {:.6} {:.6} motion {:.6} {:.6} {:.6} ground {} web {} sprint {} packet {:?}",
        p.x,
        p.y,
        p.z,
        p.motion_x,
        p.motion_y,
        p.motion_z,
        p.on_ground,
        p.in_web(),
        p.sprinting,
        output.map(|o| o.packet)
    );
}

fn log_arrivals(tick: u64, started: Instant, changes: &crate::net::Changes) {
    if !changes.arrivals.is_empty() {
        log::info!(
            "tick trace {tick} recv order at {} us: {:?}",
            started.elapsed().as_micros(),
            changes.arrivals
        );
    }
}

fn log_received(tick: u64, changes: &crate::net::Changes) {
    if let Some((base, modifiers)) = &changes.movement_speed {
        log::info!("tick trace {tick} recv speed base {base} modifiers {modifiers:?}");
    }
    if let Some(flags) = changes.own_flags {
        log::info!("tick trace {tick} recv flags {flags:#04x}");
    }
    if changes.health.is_some() || changes.food.is_some() {
        log::info!(
            "tick trace {tick} recv health {:?} food {:?}",
            changes.health,
            changes.food
        );
    }
    if changes.respawned {
        log::info!("tick trace {tick} recv respawn");
    }
    for update in &changes.player {
        log::info!("tick trace {tick} recv {update:?}");
    }
}

fn log_tick(tick: u64, frame: &Frame, p: &Player, output: &TickOutput) {
    log::info!(
        "tick trace {tick} input {:?} click {} sprint {} sneak {} ground {} speed {} jmf {} pos {:.6} {:.6} {:.6} motion {:.6} {:.6} {:.6} sent {:?} {:?} {:?}",
        frame.input,
        frame.left_click,
        p.sprinting,
        p.sneaking,
        p.on_ground,
        p.movement_speed.value(),
        p.jump_movement_factor(),
        p.x,
        p.y,
        p.z,
        p.motion_x,
        p.motion_y,
        p.motion_z,
        output.sprint_action,
        output.sneak_action,
        output.packet
    );
}

pub fn run(config: &Config) -> Result<()> {
    let trace = std::env::var_os("MAKO_TICK_TRACE").is_some();
    let mut world = World::new();
    let mut net = config.target.map(NetSession::connect).transpose()?;
    if let Some(net) = &mut net {
        net.set_arrival_trace(trace);
    }
    let started = Instant::now();
    let mut sim = Sim::new();
    if net.is_none() {
        world = demo_world();
        sim.spawn(SPAWN.0, SPAWN.1, SPAWN.2, SPAWN.3, SPAWN.4);
    }
    let mut clicking = Clicking::new();
    let deadline = Instant::now() + Duration::from_secs(config.seconds);
    let mut next_tick = Instant::now();
    let mut tick_number = 0u64;
    let mut summary = Summary::default();
    let mut sections = 0usize;
    let mut quads = 0usize;
    let mut mesh_time = Duration::ZERO;
    let mut knockback_trace = 0u32;
    let mut death_screen: Option<u32> = None;
    let mut released_keys = 0u32;
    while Instant::now() < deadline {
        if let Some(route) = config.route
            && tick_number >= route.len() + ROUTE_TAIL_TICKS
        {
            break;
        }
        if let Some(net) = &mut net {
            net.set_pose(&sim.player);
            let mut changes = net.poll(&mut world)?;
            if let Some(reason) = changes.disconnected {
                return Err(anyhow::anyhow!(reason));
            }
            if changes.respawned {
                sim.respawn(changes.dimension.is_none());
                if death_screen.take().is_some() {
                    released_keys = RELEASED_KEY_TICKS;
                }
            }
            if trace {
                log_arrivals(tick_number, started, &changes);
                log_received(tick_number, &changes);
            }
            apply_windows(&mut world, std::mem::take(&mut changes.windows));
            if changes.health.is_some_and(|health| health <= 0.0) && death_screen.is_none() {
                death_screen = Some(0);
            }
            if let Some(gamemode) = changes.gamemode {
                sim.set_gamemode(gamemode);
            }
            if let Some((base, modifiers)) = changes.movement_speed {
                sim.player.movement_speed.replace(base, modifiers);
            }
            if let Some(food) = changes.food {
                sim.player.food_level = food;
            }
            for update in &changes.player {
                if let PlayerUpdate::SetMotion(motion) = update {
                    log_knockback(tick_number, "velocity", &sim.player, None);
                    log::info!(
                        "knockback at route tick {tick_number}: set motion {:.6} {:.6} {:.6}",
                        motion[0],
                        motion[1],
                        motion[2]
                    );
                    knockback_trace = KNOCKBACK_TRACE_TICKS;
                }
                sim.apply(update);
            }
            if !changes.dirty.is_empty() {
                let start = Instant::now();
                let meshes = mesh_sections(&world, &changes.dirty);
                mesh_time += start.elapsed();
                sections += meshes.len();
                quads += meshes.iter().map(|(_, m)| m.quad_count()).sum::<usize>();
            }
        }
        let now = Instant::now();
        if now >= next_tick {
            next_tick += TICK;
            if next_tick < now {
                next_tick = now + TICK;
            }
            if let Some(shown) = death_screen.as_mut() {
                if let Some(output) = sim.tick(&world, &mako_physics::Input::default()) {
                    if let Some(net) = &mut net {
                        net.send_tick(&output)?;
                    }
                    if trace {
                        log::info!(
                            "tick trace {tick_number} dead {shown} sprint {} sent {:?} {:?}",
                            sim.player.sprinting,
                            output.sprint_action,
                            output.packet
                        );
                    }
                }
                *shown += 1;
                if *shown == DEATH_SCREEN_TICKS
                    && let Some(net) = &mut net
                {
                    net.send_respawn()?;
                }
            } else if released_keys > 0 {
                if let Some(output) = sim.tick(&world, &mako_physics::Input::default()) {
                    released_keys -= 1;
                    if let Some(net) = &mut net {
                        net.send_tick(&output)?;
                    }
                }
            } else if let Some(route) = config.route {
                if let Some(frame) = route.frame(tick_number).filter(|_| sim.ready(&world)) {
                    let before = (sim.player.x, sim.player.z);
                    if let Some(output) =
                        route_tick(frame, &mut world, &mut sim, &mut net, &mut clicking)?
                    {
                        if let Some(net) = &mut net {
                            net.send_tick(&output)?;
                        }
                        summary.record(&sim.player, &output, before);
                        if trace {
                            log::info!(
                                "tick trace {tick_number} sent at {} us",
                                started.elapsed().as_micros()
                            );
                            log_tick(tick_number, frame, &sim.player, &output);
                        }
                        if knockback_trace > 0 {
                            knockback_trace -= 1;
                            log_knockback(tick_number, "tick", &sim.player, Some(&output));
                        }
                        if tick_number.is_multiple_of(TRACE_TICKS) {
                            let p = &sim.player;
                            log::info!(
                                "route tick {tick_number}: pos {:.3} {:.3} {:.3} yaw {:.1} pitch {:.1} ground {}",
                                p.x,
                                p.y,
                                p.z,
                                p.yaw,
                                p.pitch,
                                p.on_ground
                            );
                        }
                        tick_number += 1;
                    }
                } else if tick_number >= route.len() {
                    let input = mako_physics::Input::default();
                    if let Some(output) = sim.tick(&world, &input) {
                        if let Some(net) = &mut net {
                            net.send_tick(&output)?;
                        }
                        tick_number += 1;
                    }
                }
            } else {
                let input = config.scenario.input(tick_number, &mut sim.player);
                let before = (sim.player.x, sim.player.z);
                if let Some(output) = sim.tick(&world, &input) {
                    if let Some(net) = &mut net {
                        if config.scenario.swings(tick_number) {
                            net.send_swing()?;
                        }
                        net.send_tick(&output)?;
                    }
                    summary.record(&sim.player, &output, before);
                    tick_number += 1;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(net) = &net {
        let stats = net.stats();
        println!(
            "headless ok: {} chunks loaded, {} unloaded, {} block changes, {} teleports",
            stats.chunks_loaded, stats.chunks_unloaded, stats.block_changes, stats.teleports
        );
        println!(
            "entities: {} tracked, {} players listed, {} knockbacks, {} explosions",
            world.entities.len(),
            world.players.len(),
            stats.knockbacks,
            stats.explosions
        );
        println!(
            "meshed {sections} sections ({quads} quads) in {:.1} ms, {:.1} us per section",
            mesh_time.as_secs_f64() * 1e3,
            mesh_time.as_secs_f64() * 1e6 / sections.max(1) as f64
        );
    } else {
        println!("headless ok: offline demo world");
    }
    if config.route.is_some() {
        let t = &clicking.tally;
        println!(
            "route actions: {} chats, {} swings, {} attacks, {} dig starts, {} dig finishes, {} placements, {} item uses",
            t.chats, t.swings, t.attacks, t.dig_starts, t.dig_finishes, t.placements, t.item_uses
        );
    }
    summary.print(config.scenario_name, &sim.player);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::tests::Server;
    use mako_protocol::Packet;
    use mako_protocol::play::{clientbound as cb, players::EntityMetadata, serverbound as sb};
    use mako_world::{BlockState, Column, ColumnPos, Entity, FixedPos};

    #[test]
    fn sprint_hit_miss_sends_combat_before_movement() {
        const BOT: i32 = 7;
        const TARGET: i32 = 8;
        let (mut net, mut server) = Server::connect(BOT);
        let mut world = World::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while net.own_entity_id().is_none() {
            net.poll(&mut world).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut net = Some(net);
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        for z in 0..=5 {
            world.set_block(0, 3, z, BlockState::new(1, 0));
        }
        assert!(world.entities.spawn(
            TARGET,
            Entity::new(
                EntityKind::Player { uuid: 2 },
                FixedPos {
                    x: 16,
                    y: 128,
                    z: 112
                },
                0,
                0,
            ),
        ));
        let route = Route::parse(concat!(
            "6 forward sprint\n",
            "1 forward sprint lclick\n",
            "1 forward sprint\n",
            "1 forward sprint yaw=180\n",
            "1 forward sprint lclick\n",
            "1\n",
            "11 yaw=0\n",
            "1 lclick\n",
        ))
        .unwrap();
        let mut sim = Sim::new();
        sim.spawn(0.5, 4.0, 0.5, 0.0, 0.0);
        sim.player.on_ground = true;
        let mut clicking = Clicking::new();
        let mut sprint_speed = 0;

        for tick in 0..route.len() {
            let output = route_tick(
                route.frame(tick).unwrap(),
                &mut world,
                &mut sim,
                &mut net,
                &mut clicking,
            )
            .unwrap()
            .unwrap();
            let net = net.as_mut().unwrap();
            net.send_tick(&output).unwrap();
            let mut packets = Vec::new();
            loop {
                let packet = server.read();
                let name = match i32::from(packet[0]) {
                    sb::Animation::ID => "swing",
                    sb::UseEntity::ID => {
                        let attack = sb::UseEntity::decode(&packet).unwrap();
                        assert_eq!(attack.target, TARGET);
                        assert_eq!(attack.action, sb::UseAction::Attack);
                        "attack"
                    }
                    sb::EntityAction::ID => match sb::EntityAction::decode(&packet).unwrap().action
                    {
                        sb::EntityActionKind::StartSprinting => "start sprint",
                        sb::EntityActionKind::StopSprinting => "stop sprint",
                        action => panic!("unexpected entity action {action:?}"),
                    },
                    sb::Player::ID => "ground",
                    sb::PlayerPosition::ID => "position",
                    sb::PlayerLook::ID => "look",
                    sb::PlayerPositionAndLook::ID => "position and look",
                    id => panic!("unexpected packet {id:#04x}"),
                };
                packets.push(name);
                if matches!(packet[0], 0x03..=0x06) {
                    break;
                }
            }

            let expected: &[_] = match tick {
                0 => &["start sprint", "position"],
                1..=5 | 7 => &["position"],
                6 => &["swing", "attack", "position"],
                8 => &["look"],
                9 => &["swing", "position"],
                10 => &["stop sprint", "position"],
                11 => &["position and look"],
                13 => &["position"],
                22 => &["swing", "attack", "ground"],
                _ => &["ground"],
            };
            assert_eq!(packets, expected, "tick {tick}");

            if tick == 6 {
                sprint_speed = sim.player.movement_speed.value().to_bits();
                server.send(&EntityMetadata {
                    entity_id: BOT,
                    metadata: vec![0, 0, 0x7f],
                });
                server.send(&cb::EntityProperties {
                    entity_id: BOT,
                    properties: vec![cb::EntityProperty {
                        key: mako_physics::MOVEMENT_SPEED_KEY.into(),
                        value: sim.player.movement_speed.base,
                        modifiers: Vec::new(),
                    }],
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let changes = net.poll(&mut world).unwrap();
                    for update in &changes.player {
                        sim.apply(update);
                    }
                    if let Some((base, modifiers)) = changes.movement_speed {
                        sim.player.movement_speed.replace(base, modifiers);
                        break;
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!sim.player.sprinting);
            }
            if tick == 7 {
                assert!(sim.player.sprinting);
                assert_eq!(sim.player.movement_speed.value().to_bits(), sprint_speed);
            }
        }
    }

    fn connect_test_client(bot: i32) -> (NetSession, Server, World, Sim) {
        let (mut net, server) = Server::connect(bot);
        let mut world = World::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while net.own_entity_id().is_none() {
            net.poll(&mut world).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        for cx in -1..=1 {
            for cz in -1..=1 {
                world.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
            }
        }
        for x in -4..=8 {
            for z in -4..=8 {
                world.set_block(x, 3, z, BlockState::new(1, 0));
            }
        }
        let mut sim = Sim::new();
        sim.spawn(0.5, 4.0, 0.5, 0.0, 0.0);
        sim.player.motion_y = f64::from_bits(0xbfb4_1205_c28f_5c29);
        sim.player.on_ground = true;
        sim.player.set_sent_state(mako_physics::SentState {
            x: 0.5,
            y: 4.0,
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
            ticks_since_position: 20,
            sprinting: false,
            sneaking: false,
        });
        (net, server, world, sim)
    }

    fn apply_poll(net: &mut NetSession, world: &mut World, sim: &mut Sim) -> crate::net::Changes {
        net.set_pose(&sim.player);
        let changes = net.poll(world).unwrap();
        if let Some((base, modifiers)) = &changes.movement_speed {
            sim.player
                .movement_speed
                .replace(*base, modifiers.iter().copied());
        }
        for update in &changes.player {
            sim.apply(update);
        }
        changes
    }

    fn read_tick_packets(server: &mut Server, target: Option<i32>) -> Vec<&'static str> {
        let mut packets = Vec::new();
        loop {
            let packet = server.read();
            let name = match i32::from(packet[0]) {
                sb::Animation::ID => "swing",
                sb::UseEntity::ID => {
                    let attack = sb::UseEntity::decode(&packet).unwrap();
                    if let Some(expected) = target {
                        assert_eq!(attack.target, expected);
                    }
                    assert_eq!(attack.action, sb::UseAction::Attack);
                    "attack"
                }
                sb::EntityAction::ID => match sb::EntityAction::decode(&packet).unwrap().action {
                    sb::EntityActionKind::StartSprinting => "start sprint",
                    sb::EntityActionKind::StopSprinting => "stop sprint",
                    sb::EntityActionKind::StartSneaking => "start sneak",
                    sb::EntityActionKind::StopSneaking => "stop sneak",
                    action => panic!("unexpected entity action {action:?}"),
                },
                sb::Player::ID => "ground",
                sb::PlayerPosition::ID => "position",
                sb::PlayerLook::ID => "look",
                sb::PlayerPositionAndLook::ID => "position and look",
                id => panic!("unexpected packet {id:#04x}"),
            };
            packets.push(name);
            if matches!(packet[0], 0x03..=0x06) {
                break;
            }
        }
        packets
    }

    #[test]
    fn server_sprint_flag_clear_on_sneak_matches_vanilla_1_8_9() {
        const BOT: i32 = 7;
        let (net, mut server, mut world, mut sim) = connect_test_client(BOT);
        let mut net = Some(net);
        let route = Route::parse("8 forward sprint\n2 back sneak\n").unwrap();
        let mut clicking = Clicking::new();

        for tick in 0..route.len() {
            if tick == 8 {
                server.send(&EntityMetadata {
                    entity_id: BOT,
                    metadata: vec![0, 0, 0x7f],
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                while apply_poll(net.as_mut().unwrap(), &mut world, &mut sim)
                    .own_flags
                    .is_none()
                {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!sim.player.sprinting);
                assert_eq!(
                    sim.player.movement_speed.value().to_bits(),
                    0x3fc0_a3d7_10f5_c290
                );
            }
            if tick == 9 {
                server.send(&EntityMetadata {
                    entity_id: BOT,
                    metadata: vec![0, 2, 0x7f],
                });
                server.send(&cb::EntityProperties {
                    entity_id: BOT,
                    properties: vec![cb::EntityProperty {
                        key: mako_physics::MOVEMENT_SPEED_KEY.into(),
                        value: sim.player.movement_speed.base,
                        modifiers: Vec::new(),
                    }],
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                while apply_poll(net.as_mut().unwrap(), &mut world, &mut sim)
                    .movement_speed
                    .is_none()
                {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            let output = route_tick(
                route.frame(tick).unwrap(),
                &mut world,
                &mut sim,
                &mut net,
                &mut clicking,
            )
            .unwrap()
            .unwrap();
            net.as_mut().unwrap().send_tick(&output).unwrap();
            let packets = read_tick_packets(&mut server, None);
            match tick {
                0 => assert_eq!(packets, ["start sprint", "position"]),
                7 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.z.to_bits(), 0x4003_47eb_bb6d_9b91);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3fc3_74f3_a247_d688);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                8 => {
                    assert_eq!(packets, ["stop sprint", "start sneak", "position"]);
                    assert!(!sim.player.sprinting && sim.player.sneaking);
                    assert_eq!(sim.player.z.to_bits(), 0x4004_30f4_ac12_18fa);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3faf_cf2c_5a95_8b55);
                    assert_eq!(
                        sim.player.movement_speed.value().to_bits(),
                        0x3fc0_a3d7_10f5_c290
                    );
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3ca3_d70a);
                }
                9 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.z.to_bits(), 0x4004_73fb_4c7c_6f27);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3f92_4c4e_3c97_77bb);
                    assert_eq!(
                        sim.player.movement_speed.value().to_bits(),
                        0x3fb9_9999_a000_0000
                    );
                }
                _ => assert_eq!(packets, ["position"]),
            }
        }
    }

    #[test]
    fn teleport_then_sprint_jump_matches_vanilla_1_8_9() {
        const BOT: i32 = 7;
        let (net, mut server, mut world, mut sim) = connect_test_client(BOT);
        let mut net = Some(net);
        let route = Route::parse(concat!(
            "10 forward sprint\n",
            "1\n",
            "10 forward sprint jump\n",
            "1\n",
            "16 forward sprint\n",
            "1\n",
            "2 forward sprint jump\n",
        ))
        .unwrap();
        let mut clicking = Clicking::new();
        let teleports = [
            (11u64, 2.5, 4.0, 2.5, 45.0f32, 0.0f32),
            (22, 2.5, 5.5, 2.5, -135.0, 30.0),
            (39, 3.5, 4.0, 3.5, 90.0, 0.0),
        ];

        for tick in 0..route.len() {
            let teleport = teleports.iter().find(|t| t.0 == tick).copied();
            if let Some((_, x, y, z, yaw, pitch)) = teleport {
                server.send(&cb::PlayerPositionAndLook {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                    flags: 0,
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let changes = apply_poll(net.as_mut().unwrap(), &mut world, &mut sim);
                    if changes
                        .player
                        .iter()
                        .any(|u| matches!(u, PlayerUpdate::Teleport(_)))
                    {
                        break;
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                let confirm = sb::PlayerPositionAndLook::decode(&server.read()).unwrap();
                assert_eq!((confirm.x, confirm.y, confirm.z), (x, y, z));
                assert_eq!((confirm.yaw, confirm.pitch), (yaw, pitch));
                assert!(!confirm.on_ground);
            }
            let output = route_tick(
                route.frame(tick).unwrap(),
                &mut world,
                &mut sim,
                &mut net,
                &mut clicking,
            )
            .unwrap()
            .unwrap();
            net.as_mut().unwrap().send_tick(&output).unwrap();
            let packets = read_tick_packets(&mut server, None);
            match tick {
                10 => {
                    assert_eq!(packets, ["stop sprint", "position"]);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3ca3_d70a);
                }
                11 => {
                    assert_eq!(packets, ["start sprint", "position and look"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4002_25df_ca00_0000);
                    assert_eq!(sim.player.y.to_bits(), 0x4011_ae14_7a00_0000);
                    assert_eq!(sim.player.z.to_bits(), 0x4005_da20_3600_0000);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                12 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4000_fe1a_3b44_f85a);
                    assert_eq!(sim.player.y.to_bits(), 0x4013_0346_db0e_bedf);
                    assert_eq!(sim.player.z.to_bits(), 0x4007_01e5_c4bb_07a6);
                }
                21 => {
                    assert_eq!(packets, ["stop sprint", "position"]);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3ca3_d70a);
                }
                22 => {
                    assert_eq!(packets, ["start sprint", "position and look"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4004_1c62_42c0_0000);
                    assert_eq!(sim.player.y.to_bits(), 0x4016_0000_0000_0000);
                    assert_eq!(sim.player.z.to_bits(), 0x4003_e39d_bd40_0000);
                    assert_eq!(sim.player.motion_x.to_bits(), 0x3f89_d44c_26ba_9840);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                23 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4004_5b1c_b266_ba98);
                    assert_eq!(sim.player.motion_x.to_bits(), 0x3f9c_8a96_b1fb_5b47);
                }
                39 => {
                    assert_eq!(packets, ["start sprint", "position and look"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4009_617c_1e00_0000);
                    assert_eq!(sim.player.y.to_bits(), 0x4011_ae14_7a00_0000);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                40 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.x.to_bits(), 0x4007_bf33_5224_23ce);
                    assert_eq!(sim.player.motion_x.to_bits(), 0xbfc7_ca38_707c_c3f8);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn stap_hit_sprint_jump_matches_vanilla_1_8_9() {
        const BOT: i32 = 7;
        const TARGET: i32 = 8;
        let (net, mut server, mut world, mut sim) = connect_test_client(BOT);
        assert!(world.entities.spawn(
            TARGET,
            Entity::new(
                EntityKind::Player { uuid: 2 },
                FixedPos {
                    x: 16,
                    y: 128,
                    z: 112
                },
                0,
                0,
            ),
        ));
        let mut net = Some(net);
        let route = Route::parse(concat!(
            "4 forward sprint\n",
            "1 back\n",
            "1 forward sprint lclick\n",
            "1 forward sprint jump\n",
            "1 forward sprint\n",
        ))
        .unwrap();
        let mut clicking = Clicking::new();

        for tick in 0..route.len() {
            let output = route_tick(
                route.frame(tick).unwrap(),
                &mut world,
                &mut sim,
                &mut net,
                &mut clicking,
            )
            .unwrap()
            .unwrap();
            net.as_mut().unwrap().send_tick(&output).unwrap();
            let packets = read_tick_packets(&mut server, Some(TARGET));
            match tick {
                0 => assert_eq!(packets, ["start sprint", "position"]),
                4 => {
                    assert_eq!(packets, ["stop sprint", "position"]);
                    assert_eq!(sim.player.z.to_bits(), 0x3ff5_b48b_3160_264e);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3f97_4238_91c8_9d1e);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3ca3_d70a);
                }
                5 => {
                    assert_eq!(packets, ["swing", "attack", "start sprint", "position"]);
                    assert_eq!(sim.player.z.to_bits(), 0x3ff8_1b68_a3a7_48c2);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3fb4_fb76_23b3_32ae);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                6 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.y.to_bits(), 0x4011_ae14_7a00_0000);
                    assert_eq!(sim.player.z.to_bits(), 0x3ffe_a827_c9e2_7bec);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3fcc_9c07_c41f_3678);
                    assert_eq!(sim.player.jump_movement_factor().to_bits(), 0x3cd4_fdf3);
                }
                7 => {
                    assert_eq!(packets, ["position"]);
                    assert_eq!(sim.player.y.to_bits(), 0x4013_0346_db0e_bedf);
                    assert_eq!(sim.player.z.to_bits(), 0x4001_5203_3cb3_315e);
                    assert_eq!(sim.player.motion_z.to_bits(), 0x3fcd_00a7_2041_10c8);
                }
                _ => assert_eq!(packets, ["position"]),
            }
        }
    }
}
