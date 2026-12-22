//! The F5 views of the 1.21.11 client: first person, third person from behind and third person
//! from the front. The camera backs off from the eye along the view and stops short of blocks
//! it would sit in. Nothing here changes what the player does or sends: the view only moves where
//! the picture is taken from.

use mako_physics_v774::{Aabb, CollisionWorld, WorldCollider, raycast_block_in, view_vector};

/// How far the third-person camera sits from the eye in the open.
pub const THIRD_PERSON_DISTANCE: f64 = 4.0;
/// The camera is clipped with a ray from each corner of a box this far around the eye.
const CORNER: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Perspective {
    #[default]
    First,
    Back,
    Front,
}

impl Perspective {
    /// What F5 does: first person, behind, in front, first person again.
    pub fn next(self) -> Self {
        match self {
            Self::First => Self::Back,
            Self::Back => Self::Front,
            Self::Front => Self::First,
        }
    }

    pub fn is_first(self) -> bool {
        self == Self::First
    }
}

/// Where the camera is and where it looks, in the player's yaw and pitch degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// Blocks the camera sees through although the player cannot walk through them: glass, tinted
/// glass and stained glass (measured with the real client; panes and bars are not among them).
pub fn camera_sees_through(short_name: &str) -> bool {
    short_name == "glass" || short_name == "tinted_glass" || short_name.ends_with("_stained_glass")
}

fn prop<'a>(info: &'a mako_world_v774::registry::BlockStateInfo, key: &str) -> Option<&'a str> {
    info.properties
        .iter()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v.as_ref())
}

/// Pushes one box given in sixteenths of a block.
fn px(out: &mut Vec<Aabb>, at: [i32; 3], from: [f64; 3], to: [f64; 3]) {
    let base = at.map(f64::from);
    out.push(Aabb::new(
        base[0] + from[0] / 16.0,
        base[1] + from[1] / 16.0,
        base[2] + from[2] / 16.0,
        base[0] + to[0] / 16.0,
        base[1] + to[1] / 16.0,
        base[2] + to[2] / 16.0,
    ));
}

/// The panel of a door or open trapdoor against the side it faces away from: the cell side
/// (`north` is z 13 to 16, `south` z 0 to 3, `east` x 0 to 3, `west` x 13 to 16).
fn panel(out: &mut Vec<Aabb>, at: [i32; 3], side: &str) {
    match side {
        "south" => px(out, at, [0.0, 0.0, 0.0], [16.0, 16.0, 3.0]),
        "east" => px(out, at, [0.0, 0.0, 0.0], [3.0, 16.0, 16.0]),
        "west" => px(out, at, [13.0, 0.0, 0.0], [16.0, 16.0, 16.0]),
        _ => px(out, at, [0.0, 0.0, 13.0], [16.0, 16.0, 16.0]),
    }
}

/// How far above a sleeping player's eye the first person camera sits (same recording).
pub const SLEEPING_CAMERA_LIFT: f64 = 0.3;

/// The yaw of the direction a bed faces (south 0, west 90, north 180, east 270) for the bed at
/// the block holding `feet`, `None` when that block is no bed. A sleeping player's first person
/// camera looks 180 degrees from this yaw with the pitch level (measured with the real client,
/// `1.21.11-camera-sleep`: beds facing south, west, north and east give camera yaws -180, -90, 0
/// and 90). The F5 views keep the player's own yaw.
pub fn bed_facing_yaw(world: &WorldCollider<'_>, feet: [f64; 3]) -> Option<f32> {
    let at = feet.map(|v| v.floor() as i32);
    let state = world.world.block(at[0], at[1], at[2])?;
    let entry = world.registry.block(state)?;
    if !entry.short_name.ends_with("_bed") {
        return None;
    }
    let info = world.registry.state(state)?;
    Some(match prop(info, "facing")? {
        "south" => 0.0,
        "west" => 90.0,
        "north" => 180.0,
        "east" => 270.0,
        _ => return None,
    })
}

/// The shapes the camera meets that are not full blocks and that the player's own collision
/// table does not model (it treats them as full blocks): panes, bars, gates, doors, trapdoors,
/// chests, lanterns, chains, rods, skulls, pots, and the blocks with no collision. Measured
/// against the real client's camera (`camera_1211` test); `true` when the block was handled.
fn thin_shape(
    short: &str,
    info: &mako_world_v774::registry::BlockStateInfo,
    x: i32,
    y: i32,
    z: i32,
    out: &mut Vec<Aabb>,
) -> bool {
    let at = [x, y, z];
    let flag = |key: &str| prop(info, key) == Some("true");
    match short {
        "glass_pane" | "iron_bars" => {
            px(out, at, [7.0, 0.0, 7.0], [9.0, 16.0, 9.0]);
            if flag("north") {
                px(out, at, [7.0, 0.0, 0.0], [9.0, 16.0, 8.0]);
            }
            if flag("south") {
                px(out, at, [7.0, 0.0, 8.0], [9.0, 16.0, 16.0]);
            }
            if flag("west") {
                px(out, at, [0.0, 0.0, 7.0], [8.0, 16.0, 9.0]);
            }
            if flag("east") {
                px(out, at, [8.0, 0.0, 7.0], [16.0, 16.0, 9.0]);
            }
        }
        _ if short.ends_with("_stained_glass_pane") => {
            return thin_shape("glass_pane", info, x, y, z, out);
        }
        _ if short.ends_with("_fence_gate") => {
            if !flag("open") {
                let low = if flag("in_wall") { 21.0 } else { 24.0 };
                if matches!(prop(info, "facing"), Some("east" | "west")) {
                    px(out, at, [6.0, 0.0, 0.0], [10.0, low, 16.0]);
                } else {
                    px(out, at, [0.0, 0.0, 6.0], [16.0, low, 10.0]);
                }
            }
        }
        _ if short.ends_with("_trapdoor") => {
            if flag("open") {
                panel(out, at, prop(info, "facing").unwrap_or("north"));
            } else if prop(info, "half") == Some("top") {
                px(out, at, [0.0, 13.0, 0.0], [16.0, 16.0, 16.0]);
            } else {
                px(out, at, [0.0, 0.0, 0.0], [16.0, 3.0, 16.0]);
            }
        }
        _ if short.ends_with("_door") => {
            let facing = prop(info, "facing").unwrap_or("north");
            let right = prop(info, "hinge") == Some("right");
            let side = if flag("open") {
                match (facing, right) {
                    ("east", true) => "north",
                    ("east", false) => "south",
                    ("south", true) => "east",
                    ("south", false) => "west",
                    ("west", true) => "south",
                    ("west", false) => "north",
                    (_, true) => "west",
                    (_, false) => "east",
                }
            } else {
                facing
            };
            // Closed, a door facing `south` fills the north side of its cell and so on.
            panel(out, at, side);
        }
        // No collision.
        "structure_void" | "light" => {}
        _ if short.ends_with("_sign") || short.ends_with("_button") => {}
        "chest" | "trapped_chest" | "ender_chest" => {
            px(out, at, [1.0, 0.0, 1.0], [15.0, 14.0, 15.0])
        }
        // A bed is a 9 px high slab over its whole cell (measured: the sleeping camera in the
        // `09_sleep` trace passes over it).
        _ if short.ends_with("_bed") => px(out, at, [0.0, 0.0, 0.0], [16.0, 9.0, 16.0]),
        "lantern" | "soul_lantern" => {
            let lift = if flag("hanging") { 1.0 } else { 0.0 };
            px(out, at, [5.0, lift, 5.0], [11.0, 7.0 + lift, 11.0]);
            px(out, at, [6.0, 7.0 + lift, 6.0], [10.0, 9.0 + lift, 10.0]);
        }
        "chain" | "iron_chain" => match prop(info, "axis") {
            Some("x") => px(out, at, [0.0, 6.5, 6.5], [16.0, 9.5, 9.5]),
            Some("z") => px(out, at, [6.5, 6.5, 0.0], [9.5, 9.5, 16.0]),
            _ => px(out, at, [6.5, 0.0, 6.5], [9.5, 16.0, 9.5]),
        },
        "end_rod" | "lightning_rod" => px(out, at, [6.0, 0.0, 6.0], [10.0, 16.0, 10.0]),
        "anvil" | "chipped_anvil" | "damaged_anvil" => {
            px(out, at, [2.0, 0.0, 2.0], [14.0, 4.0, 14.0]);
            if matches!(prop(info, "facing"), Some("east" | "west")) {
                px(out, at, [3.0, 4.0, 4.0], [13.0, 5.0, 12.0]);
                px(out, at, [4.0, 5.0, 6.0], [12.0, 10.0, 10.0]);
                px(out, at, [0.0, 10.0, 3.0], [16.0, 16.0, 13.0]);
            } else {
                px(out, at, [4.0, 4.0, 3.0], [12.0, 5.0, 13.0]);
                px(out, at, [6.0, 5.0, 4.0], [10.0, 10.0, 12.0]);
                px(out, at, [3.0, 10.0, 0.0], [13.0, 16.0, 16.0]);
            }
        }
        "brewing_stand" => {
            px(out, at, [1.0, 0.0, 1.0], [15.0, 2.0, 15.0]);
            px(out, at, [7.0, 0.0, 7.0], [9.0, 14.0, 9.0]);
        }
        "lectern" => {
            px(out, at, [0.0, 0.0, 0.0], [16.0, 2.0, 16.0]);
            px(out, at, [4.0, 2.0, 4.0], [12.0, 14.0, 12.0]);
        }
        // How far these reach along z is measured (`camera_1211`); their other sides are from
        // the Minecraft Wiki, mirrored where only one facing was recorded.
        "grindstone" => {
            let facing = prop(info, "facing").unwrap_or("north");
            let turned = matches!(facing, "east" | "west");
            match prop(info, "face") {
                Some("wall") => {
                    let (from, to) = match facing {
                        "south" => ([4.0, 2.0, 4.0], [12.0, 14.0, 16.0]),
                        "north" => ([4.0, 2.0, 0.0], [12.0, 14.0, 12.0]),
                        "east" => ([4.0, 2.0, 4.0], [16.0, 14.0, 12.0]),
                        _ => ([0.0, 2.0, 4.0], [12.0, 14.0, 12.0]),
                    };
                    px(out, at, from, to);
                    if turned {
                        px(out, at, [7.0, 5.0, 2.0], [13.0, 11.0, 14.0]);
                    }
                }
                face => {
                    let lift = if face == Some("floor") { 4.0 } else { 0.0 };
                    if turned {
                        px(out, at, [2.0, lift, 4.0], [14.0, lift + 12.0, 12.0]);
                    } else {
                        px(out, at, [4.0, lift, 2.0], [12.0, lift + 12.0, 14.0]);
                    }
                }
            }
        }
        "bell" if prop(info, "attachment") == Some("floor") => {
            if matches!(prop(info, "facing"), Some("east" | "west")) {
                px(out, at, [4.0, 0.0, 0.0], [12.0, 16.0, 16.0]);
            } else {
                px(out, at, [0.0, 0.0, 4.0], [16.0, 16.0, 12.0]);
            }
        }
        // Hung from a wall or a ceiling: the bell and its lip.
        "bell" => {
            px(out, at, [5.0, 6.0, 5.0], [11.0, 13.0, 11.0]);
            px(out, at, [4.0, 4.0, 4.0], [12.0, 6.0, 12.0]);
        }
        "cake" => {
            let bites = prop(info, "bites").and_then(|b| b.parse::<u8>().ok());
            let west = 1.0 + 2.0 * f64::from(bites.unwrap_or(0));
            px(out, at, [west, 0.0, 1.0], [15.0, 8.0, 15.0]);
        }
        _ if short == "candle" || short.ends_with("_candle") => {
            let (from, to) = match prop(info, "candles") {
                Some("2") => ([5.0, 0.0, 7.0], [11.0, 6.0, 9.0]),
                Some("3") => ([5.0, 0.0, 6.0], [10.0, 6.0, 11.0]),
                Some("4") => ([5.0, 0.0, 5.0], [11.0, 6.0, 10.0]),
                _ => ([7.0, 0.0, 7.0], [9.0, 6.0, 9.0]),
            };
            px(out, at, from, to);
        }
        // Bamboo and dripstone stand off the middle of their cell, by the block's position.
        "bamboo" | "pointed_dripstone" => {
            let (from, to) = if short == "bamboo" {
                ([6.5, 0.0, 6.5], [9.5, 16.0, 9.5])
            } else {
                match (prop(info, "thickness"), prop(info, "vertical_direction")) {
                    (Some("tip"), Some("down")) => ([5.0, 5.0, 5.0], [11.0, 16.0, 11.0]),
                    (Some("tip"), _) => ([5.0, 0.0, 5.0], [11.0, 11.0, 11.0]),
                    (Some("tip_merge"), _) => ([5.0, 0.0, 5.0], [11.0, 16.0, 11.0]),
                    (Some("frustum"), _) => ([4.0, 0.0, 4.0], [12.0, 16.0, 12.0]),
                    (Some("middle"), _) => ([3.0, 0.0, 3.0], [13.0, 16.0, 13.0]),
                    _ => ([2.0, 0.0, 2.0], [14.0, 16.0, 14.0]),
                }
            };
            let [dx, _, dz] = mako_world_v774::position::outline_offset(short, x, z);
            let shift = [dx * 16.0, 0.0, dz * 16.0];
            let moved = |p: [f64; 3]| std::array::from_fn(|i| p[i] + shift[i]);
            px(out, at, moved(from), moved(to));
        }
        // The rim, the funnel and, pointing down, the spout (a side spout is above the funnel's foot).
        "hopper" => {
            px(out, at, [0.0, 10.0, 0.0], [16.0, 16.0, 16.0]);
            px(out, at, [4.0, 4.0, 4.0], [12.0, 10.0, 12.0]);
            if prop(info, "facing") == Some("down") {
                px(out, at, [6.0, 0.0, 6.0], [10.0, 4.0, 10.0]);
            }
        }
        "campfire" | "soul_campfire" => px(out, at, [0.0, 0.0, 0.0], [16.0, 7.0, 16.0]),
        "daylight_detector" => px(out, at, [0.0, 0.0, 0.0], [16.0, 6.0, 16.0]),
        "conduit" => px(out, at, [5.0, 5.0, 5.0], [11.0, 11.0, 11.0]),
        "dragon_egg" | "decorated_pot" | "cactus" => {
            px(out, at, [1.0, 0.0, 1.0], [15.0, 16.0, 15.0])
        }
        "heavy_core" => px(out, at, [4.0, 0.0, 4.0], [12.0, 8.0, 12.0]),
        "turtle_egg" if prop(info, "eggs") != Some("1") => {
            px(out, at, [1.0, 0.0, 1.0], [15.0, 7.0, 15.0])
        }
        "flower_pot" => px(out, at, [5.0, 0.0, 5.0], [11.0, 6.0, 11.0]),
        _ if short.ends_with("_skull") || short.ends_with("_head") => {
            px(out, at, [4.0, 0.0, 4.0], [12.0, 8.0, 12.0]);
        }
        _ => return false,
    }
    true
}

/// The world as the camera sees it: the collision shapes of the blocks, minus clear glass.
pub struct CameraWorld<'a>(pub WorldCollider<'a>);

impl CollisionWorld for CameraWorld<'_> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::BlockPhysics {
        self.0.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let state = self.0.world.block(x, y, z);
        let entry = state.and_then(|state| self.0.registry.block(state));
        if entry.is_some_and(|entry| camera_sees_through(&entry.short_name)) {
            return;
        }
        if let (Some(state), Some(entry)) = (state, entry)
            && let Some(info) = self.0.registry.state(state)
            && thin_shape(&entry.short_name, info, x, y, z, out)
        {
            return;
        }
        self.0.block_boxes(x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.0.is_loaded(chunk_x, chunk_z)
    }
}

/// The distance the camera may back off along `back` (a unit vector from the eye) before a
/// block is in the way: the shortest of the eight rays that start a corner of a small box
/// around the eye.
pub fn clipped_distance(
    world: &impl CollisionWorld,
    eye: [f64; 3],
    back: [f64; 3],
    boxes: &mut Vec<Aabb>,
) -> f64 {
    let mut distance = THIRD_PERSON_DISTANCE;
    for corner in 0..8u32 {
        let offset = |bit: u32| (f64::from((corner >> bit) & 1) * 2.0 - 1.0) * CORNER;
        let start = [eye[0] + offset(0), eye[1] + offset(1), eye[2] + offset(2)];
        let Some(hit) = raycast_block_in(world, start, back, THIRD_PERSON_DISTANCE, boxes) else {
            continue;
        };
        let reach = (0..3)
            .map(|axis| (hit.hit[axis] - eye[axis]).powi(2))
            .sum::<f64>()
            .sqrt();
        distance = distance.min(reach);
    }
    distance
}

/// Whether a point (the third-person camera) is in water: the block holds water and the point is
/// below its surface.
pub fn point_in_water(world: &impl CollisionWorld, at: [f64; 3]) -> bool {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    let fluid = world.fluid_state(x, y, z);
    if fluid.amount == 0 {
        return false;
    }
    let height = if world.fluid_state(x, y + 1, z).amount == 0 {
        f64::from(fluid.own_height())
    } else {
        1.0
    };
    at[1] < f64::from(y) + height
}

/// The view for `perspective` from the player's eye and look. First person is the eye itself.
pub fn view_for(
    perspective: Perspective,
    world: &impl CollisionWorld,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    boxes: &mut Vec<Aabb>,
) -> View {
    let (yaw, pitch) = match perspective {
        Perspective::First | Perspective::Back => (yaw, pitch),
        Perspective::Front => (yaw + 180.0, -pitch),
    };
    if perspective.is_first() {
        return View { eye, yaw, pitch };
    }
    let look = view_vector(yaw, pitch);
    let back = [-look[0], -look[1], -look[2]];
    let distance = clipped_distance(world, eye, back, boxes);
    View {
        eye: [
            eye[0] + back[0] * distance,
            eye[1] + back[1] * distance,
            eye[2] + back[2] * distance,
        ],
        yaw,
        pitch,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use mako_physics_v774::BlockPhysics;

    use super::*;

    #[derive(Default)]
    struct Blocks(HashSet<(i32, i32, i32)>);

    impl CollisionWorld for Blocks {
        fn block_physics(&self, _x: i32, _y: i32, _z: i32) -> BlockPhysics {
            BlockPhysics::AIR
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if self.0.contains(&(x, y, z)) {
                out.push(Aabb::new(
                    f64::from(x),
                    f64::from(y),
                    f64::from(z),
                    f64::from(x + 1),
                    f64::from(y + 1),
                    f64::from(z + 1),
                ));
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    #[test]
    fn only_clear_glass_is_seen_through() {
        for name in ["glass", "tinted_glass", "red_stained_glass"] {
            assert!(camera_sees_through(name), "{name}");
        }
        for name in [
            "glass_pane",
            "red_stained_glass_pane",
            "ice",
            "oak_leaves",
            "barrier",
        ] {
            assert!(!camera_sees_through(name), "{name}");
        }
    }

    #[test]
    fn f5_cycles_back_front_first() {
        let mut view = Perspective::First;
        let mut seen = Vec::new();
        for _ in 0..4 {
            view = view.next();
            seen.push(view);
        }
        assert_eq!(
            seen,
            [
                Perspective::Back,
                Perspective::Front,
                Perspective::First,
                Perspective::Back
            ]
        );
    }

    #[test]
    fn the_camera_backs_off_four_blocks_in_the_open() {
        let world = Blocks::default();
        let mut boxes = Vec::new();
        let eye = [0.5, 5.62, 0.5];
        // Yaw 0 looks along +z, so the camera sits at -z.
        let back = view_for(Perspective::Back, &world, eye, 0.0, 0.0, &mut boxes);
        assert!((back.eye[2] - (0.5 - 4.0)).abs() < 1e-9);
        assert_eq!((back.yaw, back.pitch), (0.0, 0.0));
        let front = view_for(Perspective::Front, &world, eye, 0.0, 20.0, &mut boxes);
        assert!((front.eye[2] - (0.5 + 4.0 * 20f64.to_radians().cos())).abs() < 1e-4);
        assert_eq!((front.yaw, front.pitch), (180.0, -20.0));
        let first = view_for(Perspective::First, &world, eye, 10.0, 5.0, &mut boxes);
        assert_eq!(first.eye, eye);
    }

    #[test]
    fn a_wall_behind_the_player_stops_the_camera_at_its_face() {
        let mut world = Blocks::default();
        for x in -3..4 {
            for y in 4..9 {
                world.0.insert((x, y, -2));
            }
        }
        let mut boxes = Vec::new();
        let view = view_for(
            Perspective::Back,
            &world,
            [0.5, 5.62, 0.5],
            0.0,
            0.0,
            &mut boxes,
        );
        // The wall's face is at z -1, 1.5 blocks behind the eye. The corner rays are measured to
        // the eye, so the camera backs off sqrt(1.5^2 + 0.1^2 + 0.1^2) = 1.5067 (the real client
        // puts it at z -1.0067 in `1.21.11-camera/02_wall_2`).
        assert!((view.eye[2] - -1.00665).abs() < 1e-4, "{view:?}");
    }
}
