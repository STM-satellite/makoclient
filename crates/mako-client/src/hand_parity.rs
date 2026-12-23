use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use glam::Vec3;
use mako_mods::OldAnimations;
use mako_physics::{ClickAction, ClickEnv, ClickInput, Clicker, Input, Pick, SPRINT_UUID};
use mako_render::first_person::{Bobbing, HandUse};
use mako_render::player_model::display_matrix;
use mako_render::{
    Camera, CloudSettings, Dimension, HandArm, MapCard, MapCardIcon, Renderer, SkyState,
    mesh_sections,
};
use mako_world::item_data::ITEM_BOW;
use mako_world::{
    BlockState, Column, ColumnPos, ItemStack, MapIcon, MapPatch, Section, SkinModel, World, Worn,
};

use crate::app::{
    load_armour, load_atlas, load_gui_atlas, load_mobs, load_skins, load_sky_textures,
};
use crate::demo::section_positions;
use crate::font::BitmapFont;
use crate::fov::{self, FovEase};
use crate::hand::{self, Carried, HandState};
use crate::hud::{Hud, HudInfo, gui_scale};
use crate::sim::{Sim, camera_pitch, camera_yaw};
use crate::view::{Perspective, SelfModel, render_camera};
use crate::view_bob::ViewBob;
use crate::view_hurt::ViewHurt;
use crate::visual::Visual;

const ITEM_FILLED_MAP: u16 = 358;
const TICK_DT: f32 = 0.05;

fn parity_world() -> World {
    let mut world = World::new();
    for cx in -3..=3 {
        for cz in -3..=3 {
            let mut column = Column::empty();
            column.biomes = Some(Box::new([1u8; 256]));
            for section in column.sections.iter_mut().take(6) {
                *section = Some(Section::empty_lit(15));
            }
            world.insert_column(ColumnPos { x: cx, z: cz }, column);
        }
    }
    for cx in -3..=3 {
        for cz in -3..=3 {
            for y in 0..4 {
                let state = if y < 3 {
                    BlockState::new(1, 0)
                } else {
                    BlockState::new(2, 0)
                };
                for z in 0..16 {
                    for x in 0..16 {
                        world.set_block(cx * 16 + x, y, cz * 16 + z, state);
                    }
                }
            }
        }
    }
    for y in 4..7 {
        for z in 18..21 {
            for x in 18..21 {
                world.set_block(x, y, z, BlockState::new(9, 0));
            }
        }
    }
    for wx in -6..=6 {
        if [-6, -2, 0, 2, 6].contains(&wx) {
            for y in 4..12 {
                let state = if y % 2 == 0 {
                    if wx == 0 {
                        BlockState::new(35, 14)
                    } else {
                        BlockState::new(35, 11)
                    }
                } else if wx == 0 {
                    BlockState::new(41, 0)
                } else {
                    BlockState::new(1, 0)
                };
                world.set_block(wx, y, 14, state);
            }
        }
        world.set_block(wx, 7, 14, BlockState::new(35, 4));
        for wy in 16..96 {
            if [-6, 0, 6].contains(&wx) {
                let meta = if wy % 2 == 0 { 14 } else { 4 };
                world.set_block(wx, wy, 14, BlockState::new(35, meta));
            } else if [60, 70, 80].contains(&wy) {
                world.set_block(wx, wy, 14, BlockState::new(35, 11));
            }
        }
    }
    world
        .inventory
        .set_slot(9, Some(ItemStack::new(262, 64, 0)));
    world
        .inventory
        .set_slot(37, Some(ItemStack::new(276, 1, 0)));
    world
        .inventory
        .set_slot(38, Some(ItemStack::new(261, 1, 0)));
    world
        .inventory
        .set_slot(39, Some(ItemStack::new(260, 16, 0)));
    world
        .inventory
        .set_slot(40, Some(ItemStack::new(373, 1, 0)));
    world.inventory.set_slot(41, Some(ItemStack::new(1, 64, 0)));
    world
        .inventory
        .set_slot(42, Some(ItemStack::new(264, 1, 0)));
    world
        .inventory
        .set_slot(43, Some(ItemStack::new(358, 1, 0)));
    world
        .inventory
        .set_slot(44, Some(ItemStack::new(395, 1, 0)));

    let data: Vec<u8> = (0..128 * 128usize)
        .map(|i| (((i % 128) / 8 + (i / 128) / 8) % 35 * 4 + 5) as u8)
        .collect();
    let icons = [
        MapIcon::from_packed(0x00, 0, 0),
        MapIcon::from_packed(0x34, 40, -30),
        MapIcon::from_packed(0x18, -40, 30),
        MapIcon::from_packed(0x2C, -40, -30),
    ];
    let patch = MapPatch {
        columns: 128,
        rows: 128,
        x: 0,
        z: 0,
        data: &data,
    };
    world.maps.update(0, 0, icons.into_iter(), Some(patch));
    world
}

struct Rig {
    world: World,
    renderer: Renderer,
    hud: Hud,
    textured: bool,
    width: u32,
    height: u32,
    sim: Sim,
    clicker: Clicker,
    hand: HandState,
    self_model: SelfModel,
    view_bob: ViewBob,
    view_hurt: ViewHurt,
    fov_ease: FovEase,
    bob_enabled: bool,
    invisible: bool,
    skin_model: SkinModel,
    records: Vec<serde_json::Value>,
}

impl Rig {
    fn new(width: u32, height: u32) -> Result<Self> {
        let atlas = load_atlas(false);
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
        let mut renderer =
            pollster::block_on(Renderer::offscreen(&instance, (width, height), &atlas))?;
        let mut font = BitmapFont::from_atlas(&[]);
        let mut hud = Hud::new(font.clone());
        if let Some((gui, icons)) = load_gui_atlas() {
            renderer.set_gui_atlas(&gui);
            font = BitmapFont::from_atlas(&gui)
                .with_unicode(crate::unicode_font::UnicodeFont::open(Vec::new()));
            hud = Hud::new(font.clone());
            hud.items = Arc::new(icons);
        }
        let world = parity_world();
        for (pos, mesh) in mesh_sections(&world, &section_positions(&world)) {
            renderer.world_mut().update_section(pos, mesh);
        }
        renderer.set_sky_state(SkyState {
            time: 6000.0,
            dimension: Dimension::Overworld,
            ..SkyState::default()
        });
        renderer.set_cloud_settings(CloudSettings {
            enabled: false,
            fancy: false,
        });
        load_sky_textures(&mut renderer);
        let textured = load_skins(&renderer);
        load_armour(&renderer);
        load_mobs(&renderer);
        if let Some(map) = world.maps.get(0) {
            let mut rgba = vec![0u8; 128 * 128 * 4];
            map.write_rgba(&mut rgba);
            renderer.set_map_texture(0, &rgba);
        }

        let mut sim = Sim::new();
        sim.spawn(0.5, 4.0, 0.5, 0.0, 0.0);
        let mut hand = HandState::default();
        hand.set_look(0.0, 0.0);
        let mut self_model = SelfModel::default();
        self_model.update(0.0, &sim.player);

        Ok(Self {
            world,
            renderer,
            hud,
            textured,
            width,
            height,
            sim,
            clicker: Clicker::default(),
            hand,
            self_model,
            view_bob: ViewBob::default(),
            view_hurt: ViewHurt::default(),
            fov_ease: FovEase::default(),
            bob_enabled: true,
            invisible: false,
            skin_model: SkinModel::Classic,
            records: Vec::new(),
        })
    }

    fn reset_player(&mut self, x: f64, y: f64, z: f64, yaw: f32, pitch: f32) {
        self.sim.player.sprinting = false;
        self.sim.player.movement_speed.remove(SPRINT_UUID);
        self.sim
            .player
            .apply_server_position(x, y, z, yaw, pitch, 0);
        self.sim.player.motion_x = 0.0;
        self.sim.player.motion_y = 0.0;
        self.sim.player.motion_z = 0.0;
        self.hand.set_look(yaw, pitch);
    }

    fn zero_motion(&mut self) {
        self.view_bob.reset();
        self.view_hurt.reset();
        self.fov_ease = FovEase::default();
    }

    fn set_look(&mut self, yaw: f32, pitch: f32) {
        self.sim.player.yaw = yaw;
        self.sim.player.pitch = pitch;
        self.hand.set_look(yaw, pitch);
    }

    fn step_tick(&mut self, mut input: Input, click: ClickInput) {
        let bow_ticks = self
            .clicker
            .use_ticks()
            .filter(|_| {
                self.world
                    .inventory
                    .held()
                    .is_some_and(|s| s.item == ITEM_BOW)
            })
            .map(|t| t.max - t.remaining);
        self.fov_ease.tick(fov::player_target(
            &self.sim.player,
            bow_ticks,
            &Visual::default(),
        ));

        let env = ClickEnv {
            creative: false,
            on_ground: self.sim.player.on_ground,
            eye: self.sim.player.eye_position(),
            food: 10,
            player_box: self.sim.player.bb,
            blockers: &[],
            sneaking: input.sneak,
            yaw: self.sim.player.yaw,
            pitch: self.sim.player.pitch,
            adventure: false,
            spectator: false,
            local: false,
            own_id: Some(1),
            own_uuid: Some(0),
        };
        let mut actions = Vec::new();
        let miss = Pick::Miss {
            pos: self.sim.player.eye_position(),
        };
        self.clicker
            .tick(&mut self.world, &miss, click, &env, &mut actions);
        input.using_item = self.clicker.is_using();
        for action in actions {
            if matches!(action, ClickAction::Swing) {
                self.self_model.swing();
            }
        }
        let _ = self.sim.tick(&self.world, &input);
        self.view_bob.tick(&self.sim.player, false, false);
        self.view_hurt.tick(false);
        self.self_model.update(TICK_DT, &self.sim.player);
        let slot = self.world.inventory.selected();
        let carried = self.world.inventory.held().map(|stack| Carried {
            slot,
            worn: Worn::from_stack(stack),
        });
        self.hand
            .set_look(self.sim.player.yaw, self.sim.player.pitch);
        self.hand.tick(carried);
    }

    fn settle(&mut self, slot: u8, ticks: usize) {
        self.world.inventory.select(slot);
        for _ in 0..ticks {
            self.step_tick(Input::default(), ClickInput::default());
        }
    }

    fn tick_n(&mut self, ticks: usize, input: Input, use_held: bool) {
        for _ in 0..ticks {
            let click = ClickInput {
                use_held,
                ..ClickInput::default()
            };
            self.step_tick(input, click);
        }
    }

    fn record_only(&mut self, name: &str, alpha: f32) {
        let bob = self.view_bob.sample(alpha);
        let fov_mul = self.fov_ease.factor(alpha);
        let swing = self.self_model.sample_at(alpha).map_or(0.0, |s| s.swing);
        let ticks = self.clicker.use_ticks();
        let p = &self.sim.player;
        self.records.push(serde_json::json!({
            "name": name,
            "alpha": alpha,
            "slot": self.world.inventory.selected(),
            "x": p.x, "y": p.y, "z": p.z,
            "vx": p.motion_x, "vy": p.motion_y, "vz": p.motion_z,
            "yaw": p.yaw, "pitch": p.pitch,
            "on_ground": p.on_ground,
            "sprinting": p.sprinting,
            "swing": swing,
            "lowered": self.hand.lowered(alpha),
            "walked": bob.walked,
            "bob": bob.amount,
            "tilt": bob.tilt,
            "fov_mul": fov_mul,
            "use_remaining": ticks.map(|t| t.remaining),
            "use_max": ticks.map(|t| t.max),
            "bob_enabled": self.bob_enabled,
        }));
    }

    fn render_one(
        &mut self,
        out_dir: &Path,
        name: &str,
        alpha: f32,
        draw_hand: bool,
    ) -> Result<()> {
        let (x, y, z) = self.sim.player.interpolated_position(f64::from(alpha));
        let eye = Vec3::new(x as f32, y as f32 + self.sim.player.eye_height(), z as f32);
        let eye_block = self
            .world
            .block(
                eye.x.floor() as i32,
                eye.y.floor() as i32,
                eye.z.floor() as i32,
            )
            .id();
        let in_water = matches!(eye_block, 8 | 9);
        let view_scale = fov::view_scale(in_water, None);
        let mut first = Camera::new(
            eye,
            camera_yaw(self.sim.player.yaw),
            camera_pitch(self.sim.player.pitch),
        );
        first.fov_y = 70.0_f32.to_radians() * self.fov_ease.factor(alpha) * view_scale;
        let camera = render_camera(&first, Perspective::First, |_, _| None);
        let bobbing = if self.bob_enabled {
            self.view_bob.sample(alpha)
        } else {
            Bobbing::default()
        };
        self.renderer.set_view_bobbing(self.bob_enabled);
        self.renderer.set_view_bob(bobbing);
        self.renderer.set_view_roll(self.view_hurt.roll(alpha));
        self.renderer.set_hand_fov_scale(view_scale);

        let lighting = self.renderer.world().lighting();
        let lamp = lighting.at(&self.world, eye);
        let swing = self.self_model.sample_at(alpha).map_or(0.0, |s| s.swing);
        let ticks = self.clicker.use_ticks();
        let pose = hand::pose(
            &self.hand,
            swing,
            bobbing,
            ticks,
            OldAnimations::default(),
            alpha,
        );

        let icons = self.hud.items.clone();
        let mesh = self.renderer.hand_entities_mut();
        mesh.clear();
        mesh.set_lamp(lamp);
        if draw_hand {
            let light = pose.light(self.sim.player.yaw);
            if let Some(worn) = self.hand.shown() {
                if worn.item == ITEM_FILLED_MAP {
                    if !self.invisible {
                        let arm = HandArm {
                            model: self.skin_model,
                            skin: None,
                            textured: self.textured,
                            sleeve: true,
                            light,
                        };
                        mesh.hand_map_arms(pose.map_arms(), &arm);
                    }
                    if let Some(map) = self.world.maps.get(0) {
                        let card_icons: Vec<MapCardIcon> = map
                            .icons
                            .iter()
                            .map(|icon| MapCardIcon {
                                kind: icon.kind,
                                rotation: icon.rotation,
                                x: icon.x,
                                z: icon.z,
                            })
                            .collect();
                        let card = MapCard {
                            slot: 0,
                            icons: &card_icons,
                        };
                        mesh.map_card(pose.map(), &card, lamp);
                    }
                } else {
                    let held = match pose.using {
                        HandUse::Bow { drawn } if worn.item == ITEM_BOW => {
                            icons.held_named(hand::bow_model(drawn), worn)
                        }
                        _ => icons.held(worn),
                    };
                    if let Some(held) = held {
                        let matrix = pose.item() * display_matrix(&held.model.first_person);
                        mesh.hand_item(matrix, &held, light);
                    }
                }
            } else if !self.invisible {
                mesh.hand_arm(
                    pose.arm(),
                    &HandArm {
                        model: self.skin_model,
                        skin: None,
                        textured: self.textured,
                        sleeve: true,
                        light,
                    },
                );
            }
        }

        let scale = gui_scale(self.width, self.height);
        let ui = self.renderer.ui_mut();
        ui.begin(self.width, self.height, scale);
        let info = HudInfo {
            health: Some(20.0),
            food: Some(10),
            experience: Some((0.0, 0)),
            survival: true,
            ..HudInfo::default()
        };
        self.hud
            .draw(ui, &info, &self.world.inventory, Instant::now(), None, None);

        let image = self.renderer.capture(&camera)?;
        let png = mako_assets::encode_png(&image)?;
        let out = out_dir.join(format!("{name}.png"));
        std::fs::write(&out, png).with_context(|| format!("cannot write {}", out.display()))?;
        Ok(())
    }

    fn capture_pair(&mut self, out_dir: &Path, name: &str, alpha: f32) -> Result<()> {
        self.render_one(out_dir, name, alpha, true)?;
        self.render_one(out_dir, &format!("{name}_nohand"), alpha, false)?;
        self.record_only(name, alpha);
        Ok(())
    }
}

pub fn run(out_dir: &Path, width: u32, height: u32) -> Result<()> {
    let shots = out_dir.join("screenshots");
    std::fs::create_dir_all(&shots)?;
    let mut rig = Rig::new(width, height)?;

    rig.reset_player(0.5, 4.0, 0.5, 0.0, 0.0);
    rig.settle(0, 45);
    rig.zero_motion();

    rig.capture_pair(&shots, "empty", 0.0)?;
    rig.tick_n(
        5,
        Input {
            sneak: true,
            ..Input::default()
        },
        false,
    );
    rig.capture_pair(&shots, "empty_sneak", 0.0)?;
    rig.tick_n(5, Input::default(), false);
    rig.invisible = true;
    rig.capture_pair(&shots, "empty_invis", 0.0)?;
    rig.invisible = false;

    rig.step_tick(
        Input::default(),
        ClickInput {
            clicks: 1,
            ..ClickInput::default()
        },
    );
    rig.tick_n(2, Input::default(), false);
    rig.capture_pair(&shots, "empty_swing_t3", 0.0)?;
    rig.tick_n(1, Input::default(), false);
    rig.capture_pair(&shots, "empty_swing_t4", 0.0)?;
    rig.capture_pair(&shots, "empty_swing_t4_p5", 0.5)?;

    rig.settle(1, 45);
    rig.capture_pair(&shots, "sword_idle", 0.0)?;
    rig.step_tick(
        Input::default(),
        ClickInput {
            clicks: 1,
            ..ClickInput::default()
        },
    );
    rig.tick_n(2, Input::default(), false);
    rig.capture_pair(&shots, "sword_swing_t3", 0.0)?;
    rig.tick_n(1, Input::default(), false);
    rig.capture_pair(&shots, "sword_swing_t4", 0.0)?;
    rig.capture_pair(&shots, "sword_swing_t4_p5", 0.5)?;

    rig.settle(1, 15);
    rig.step_tick(
        Input::default(),
        ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        },
    );
    rig.tick_n(4, Input::default(), true);
    rig.capture_pair(&shots, "sword_block", 0.0)?;
    rig.tick_n(5, Input::default(), false);

    rig.settle(2, 45);
    rig.capture_pair(&shots, "bow_idle", 0.0)?;
    rig.step_tick(
        Input::default(),
        ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        },
    );
    rig.tick_n(4, Input::default(), true);
    rig.capture_pair(&shots, "bow_drawn_05", 0.0)?;
    rig.tick_n(8, Input::default(), true);
    rig.capture_pair(&shots, "bow_drawn_13", 0.0)?;
    rig.tick_n(1, Input::default(), true);
    rig.capture_pair(&shots, "bow_drawn_14", 0.0)?;
    rig.capture_pair(&shots, "bow_drawn_14_p5", 0.5)?;
    rig.tick_n(4, Input::default(), true);
    rig.capture_pair(&shots, "bow_drawn_18", 0.0)?;
    rig.tick_n(2, Input::default(), true);
    rig.capture_pair(&shots, "bow_drawn_20", 0.0)?;
    rig.tick_n(25, Input::default(), false);

    rig.settle(3, 45);
    rig.capture_pair(&shots, "flat_apple", 0.0)?;
    rig.step_tick(
        Input::default(),
        ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        },
    );
    rig.tick_n(3, Input::default(), true);
    rig.capture_pair(&shots, "eat_t04", 0.0)?;
    rig.tick_n(10, Input::default(), true);
    rig.capture_pair(&shots, "eat_t14", 0.0)?;
    rig.tick_n(6, Input::default(), true);
    rig.capture_pair(&shots, "eat_t20", 0.0)?;
    rig.capture_pair(&shots, "eat_t20_p5", 0.5)?;
    rig.tick_n(5, Input::default(), false);

    rig.settle(4, 45);
    rig.capture_pair(&shots, "flat_potion", 0.0)?;
    rig.step_tick(
        Input::default(),
        ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        },
    );
    rig.tick_n(13, Input::default(), true);
    rig.capture_pair(&shots, "drink_t14", 0.0)?;
    rig.tick_n(6, Input::default(), true);
    rig.capture_pair(&shots, "drink_t20", 0.0)?;
    rig.tick_n(5, Input::default(), false);

    rig.world
        .inventory
        .set_slot(44, Some(ItemStack::new(373, 1, 8194)));
    rig.settle(8, 45);
    rig.step_tick(
        Input::default(),
        ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        },
    );
    rig.tick_n(19, Input::default(), true);
    rig.capture_pair(&shots, "drink_swift_t20", 0.0)?;
    rig.tick_n(5, Input::default(), false);
    rig.world
        .inventory
        .set_slot(44, Some(ItemStack::new(395, 1, 0)));

    rig.settle(5, 45);
    rig.capture_pair(&shots, "block_stone", 0.0)?;
    rig.settle(6, 45);
    rig.capture_pair(&shots, "flat_diamond", 0.0)?;

    rig.settle(7, 45);
    for p in [-20.0f32, 0.0, 20.0, 45.0, 60.0, 90.0] {
        rig.set_look(0.0, p);
        rig.tick_n(15, Input::default(), false);
        let tag = if p < 0.0 {
            format!("m{}", (-p) as i32)
        } else {
            format!("{}", p as i32)
        };
        rig.capture_pair(&shots, &format!("map_p{tag}"), 0.0)?;
    }
    rig.set_look(0.0, 60.0);
    rig.tick_n(15, Input::default(), false);
    rig.step_tick(
        Input::default(),
        ClickInput {
            clicks: 1,
            ..ClickInput::default()
        },
    );
    rig.tick_n(2, Input::default(), false);
    rig.capture_pair(&shots, "map_swing_t3_p60", 0.0)?;
    rig.tick_n(1, Input::default(), false);
    rig.capture_pair(&shots, "map_swing_p60", 0.0)?;
    rig.capture_pair(&shots, "map_swing_t4_p5_p60", 0.5)?;
    rig.tick_n(5, Input::default(), false);

    rig.set_look(0.0, 0.0);
    rig.tick_n(15, Input::default(), false);
    rig.step_tick(
        Input::default(),
        ClickInput {
            clicks: 1,
            ..ClickInput::default()
        },
    );
    rig.tick_n(3, Input::default(), false);
    rig.capture_pair(&shots, "map_swing_p0", 0.0)?;
    rig.tick_n(5, Input::default(), false);

    rig.set_look(0.0, 60.0);
    rig.tick_n(15, Input::default(), false);
    rig.tick_n(
        5,
        Input {
            sneak: true,
            ..Input::default()
        },
        false,
    );
    rig.capture_pair(&shots, "map_p60_sneak", 0.0)?;
    rig.tick_n(5, Input::default(), false);
    rig.invisible = true;
    rig.capture_pair(&shots, "map_p60_invis", 0.0)?;
    rig.invisible = false;

    rig.reset_player(0.5, 4.0, 0.5, 0.0, 0.0);
    rig.settle(1, 45);
    rig.zero_motion();
    rig.bob_enabled = true;
    rig.capture_pair(&shots, "walk_t00", 0.0)?;
    let walk_in = Input {
        forward: true,
        ..Input::default()
    };
    for t in 1..=20 {
        rig.step_tick(walk_in, ClickInput::default());
        rig.record_only(&format!("walk_tick_{t:02}"), 0.0);
        if matches!(t, 6 | 8 | 10 | 12 | 14 | 16 | 18 | 20) {
            rig.capture_pair(&shots, &format!("walk_t{t:02}"), 0.0)?;
            if t == 10 {
                rig.capture_pair(&shots, "walk_t10_p5", 0.5)?;
            }
        }
        if t == 12 {
            rig.bob_enabled = false;
            rig.capture_pair(&shots, "walk_nobob_t12", 0.0)?;
            rig.bob_enabled = true;
        }
    }

    rig.reset_player(0.5, 4.0, 0.5, 0.0, 0.0);
    rig.settle(1, 30);
    rig.zero_motion();
    rig.bob_enabled = true;
    let sprint_in = Input {
        forward: true,
        sprint: true,
        ..Input::default()
    };
    for t in 1..=20 {
        rig.step_tick(sprint_in, ClickInput::default());
        rig.record_only(&format!("sprint_tick_{t:02}"), 0.0);
        if matches!(t, 5 | 10 | 15 | 20) {
            rig.capture_pair(&shots, &format!("sprint_t{t:02}"), 0.0)?;
        }
        if t == 20 {
            rig.bob_enabled = false;
            rig.capture_pair(&shots, "sprint_nobob_t20", 0.0)?;
            rig.bob_enabled = true;
        }
    }

    for _ in 0..20 {
        rig.reset_player(0.5, 80.0, 0.5, 0.0, 0.0);
        rig.step_tick(Input::default(), ClickInput::default());
    }
    rig.reset_player(0.5, 80.0, 0.5, 0.0, 0.0);
    rig.zero_motion();
    rig.sim.player.on_ground = false;
    rig.bob_enabled = true;
    rig.capture_pair(&shots, "fall_t00", 0.0)?;
    for t in 1..=20 {
        rig.step_tick(Input::default(), ClickInput::default());
        rig.record_only(&format!("fall_tick_{t:02}"), 0.0);
        if matches!(t, 5 | 10 | 15 | 20) {
            rig.capture_pair(&shots, &format!("fall_t{t:02}"), 0.0)?;
            if t == 10 {
                rig.capture_pair(&shots, "fall_t10_p5", 0.5)?;
            }
        }
        if t == 15 {
            rig.bob_enabled = false;
            rig.capture_pair(&shots, "fall_nobob_t15", 0.0)?;
            rig.bob_enabled = true;
        }
    }

    rig.reset_player(0.5, 4.0, 0.5, 0.0, 0.0);
    rig.settle(8, 20);
    rig.capture_pair(&shots, "empty_map_item", 0.0)?;

    rig.settle(1, 15);
    rig.invisible = true;
    rig.capture_pair(&shots, "sword_invis", 0.0)?;
    rig.invisible = false;

    rig.settle(0, 15);
    rig.zero_motion();
    rig.view_hurt.hurt();
    for _ in 0..5 {
        rig.view_hurt.tick(false);
    }
    rig.capture_pair(&shots, "hurt_empty_t5", 0.0)?;
    rig.view_hurt.reset();

    rig.reset_player(19.5, 4.0, 19.5, 0.0, 0.0);
    rig.settle(0, 10);
    rig.zero_motion();
    rig.capture_pair(&shots, "underwater_empty", 0.0)?;

    rig.skin_model = SkinModel::Slim;
    rig.reset_player(0.5, 4.0, 0.5, 0.0, 0.0);
    rig.settle(0, 20);
    rig.zero_motion();
    rig.capture_pair(&shots, "empty_slim", 0.0)?;
    rig.settle(7, 25);
    rig.set_look(0.0, 60.0);
    rig.tick_n(15, Input::default(), false);
    rig.capture_pair(&shots, "map_p60_slim", 0.0)?;

    std::fs::write(
        out_dir.join("poses.json"),
        serde_json::to_string_pretty(&rig.records)?,
    )?;
    println!(
        "hand parity suite saved {} records to {}",
        rig.records.len(),
        out_dir.display()
    );
    Ok(())
}
