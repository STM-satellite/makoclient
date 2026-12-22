use std::collections::BTreeMap;

use mako_protocol::v774::play::BlockPos;
use mako_world_v774::{BlockRegistry, BlockRenderClass, BlockState};

use super::world::ServerWorld;

/// What a placement needs to know about the world: the block at a cell. The integrated server
/// implements it on its world (which loads chunks on demand) and the client on the world it
/// draws, so both work out a placed block's state with the same rules.
pub trait PlacementWorld {
    fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState>;
}

impl PlacementWorld for ServerWorld {
    fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        ServerWorld::block(self, x, y, z)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub cells: Vec<(BlockPos, BlockState)>,
}

/// The click geometry for one placement attempt. `target` is the cell selected
/// after replaceable-click handling: the clicked cell when it is replaceable,
/// otherwise the neighbor behind the clicked face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacementClick {
    pub clicked: BlockPos,
    pub target: BlockPos,
    pub face: i32,
    /// Where the click hit the block, from its corner. The server reads it from the packet's
    /// floats; the client, which predicts the placement, has the exact double.
    pub cursor: [f64; 3],
    pub yaw: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Horizontal {
    North,
    East,
    South,
    West,
}

impl Horizontal {
    fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }

    fn offset(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::East => (1, 0),
            Self::South => (0, 1),
            Self::West => (-1, 0),
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::East => Self::West,
            Self::South => Self::North,
            Self::West => Self::East,
        }
    }

    fn left(self) -> Self {
        match self {
            Self::North => Self::West,
            Self::East => Self::North,
            Self::South => Self::East,
            Self::West => Self::South,
        }
    }

    fn right(self) -> Self {
        self.left().opposite()
    }

    fn axis_shape(self) -> &'static str {
        match self {
            Self::North | Self::South => "north_south",
            Self::East | Self::West => "east_west",
        }
    }
}

fn pos(pos: BlockPos, direction: Horizontal, dy: i32) -> BlockPos {
    let (dx, dz) = direction.offset();
    BlockPos {
        x: pos.x + dx,
        y: pos.y + dy,
        z: pos.z + dz,
    }
}

fn face_offset(face: i32) -> Option<(i32, i32, i32)> {
    match face {
        0 => Some((0, -1, 0)),
        1 => Some((0, 1, 0)),
        2 => Some((0, 0, -1)),
        3 => Some((0, 0, 1)),
        4 => Some((-1, 0, 0)),
        5 => Some((1, 0, 0)),
        _ => None,
    }
}

fn horizontal_face(face: i32) -> Option<Horizontal> {
    match face {
        2 => Some(Horizontal::North),
        3 => Some(Horizontal::South),
        4 => Some(Horizontal::West),
        5 => Some(Horizontal::East),
        _ => None,
    }
}

/// The yaw quadrants are the same mapping used by the v774 debug overlay:
/// 0 is south, positive yaw turns through west, and the boundaries are the
/// diagonal directions.
fn player_horizontal(yaw: f32) -> Horizontal {
    match ((yaw.rem_euclid(360.0) + 45.0) / 90.0) as i32 % 4 {
        0 => Horizontal::South,
        1 => Horizontal::West,
        2 => Horizontal::North,
        _ => Horizontal::East,
    }
}

fn property<'a>(registry: &'a BlockRegistry, state: BlockState, key: &str) -> Option<&'a str> {
    registry
        .state(state)?
        .properties
        .iter()
        .find(|(name, _)| name.as_ref() == key)
        .map(|(_, value)| value.as_ref())
}

pub(super) fn state_with(
    registry: &BlockRegistry,
    base: BlockState,
    replacements: &[(&str, &str)],
) -> Option<BlockState> {
    let info = registry.state(base)?;
    let block = registry.block_name(base)?;
    let mut properties = BTreeMap::new();
    for (key, value) in info.properties.iter() {
        properties.insert(key.to_string(), value.to_string());
    }
    for &(key, value) in replacements {
        if !properties.contains_key(key) {
            return None;
        }
        properties.insert(key.to_string(), value.to_string());
    }
    let variant = properties
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(",");
    let state_name = if variant.is_empty() {
        block.to_string()
    } else {
        format!("{block}[{variant}]")
    };
    registry.state_by_name(&state_name)
}

fn free(registry: &BlockRegistry, world: &mut dyn PlacementWorld, at: BlockPos) -> bool {
    world
        .block(at.x, at.y, at.z)
        .is_some_and(|state| registry.is_replaceable(state))
}

fn single(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    target: BlockPos,
    state: BlockState,
) -> Option<Placement> {
    free(registry, world, target).then(|| Placement {
        cells: vec![(target, state)],
    })
}

fn all_free(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    cells: Vec<(BlockPos, BlockState)>,
) -> Option<Placement> {
    cells
        .iter()
        .all(|&(at, _)| free(registry, world, at))
        .then_some(Placement { cells })
}

// stairs_faces, slabs_faces and trapdoors_faces pin the horizontal-face
// cursor split and the top-half result for underside clicks.
fn vertical_half(
    face: i32,
    cursor: [f64; 3],
    top: &'static str,
    bottom: &'static str,
) -> &'static str {
    if face == 0 || (horizontal_face(face).is_some() && cursor[1] > 0.5) {
        top
    } else {
        bottom
    }
}

fn same_block(registry: &BlockRegistry, a: BlockState, b: BlockState) -> bool {
    match (registry.state(a), registry.state(b)) {
        (Some(a), Some(b)) => a.block == b.block,
        _ => false,
    }
}

fn is_stairs(registry: &BlockRegistry, state: BlockState) -> bool {
    registry
        .short_name(state)
        .is_some_and(|name| name.ends_with("_stairs"))
}

fn horizontal_named(name: &str) -> Option<Horizontal> {
    match name {
        "north" => Some(Horizontal::North),
        "east" => Some(Horizontal::East),
        "south" => Some(Horizontal::South),
        "west" => Some(Horizontal::West),
        _ => None,
    }
}

/// A stairs block's facing and half, when `state` is one.
fn stairs_facing_half(registry: &BlockRegistry, state: BlockState) -> Option<(Horizontal, &str)> {
    if !is_stairs(registry, state) {
        return None;
    }
    let facing = horizontal_named(property(registry, state, "facing")?)?;
    Some((facing, property(registry, state, "half")?))
}

/// The shape a stair at `at` takes from its front and back neighbors. `cell` reads the
/// world with the stair being placed already in it. Oracle matrices `stairs_front_corners`,
/// `stairs_inner_corners` and `top_stairs_*` pin the cases; a corner is refused when the
/// stair beside it on the same side already faces the same way.
fn stair_shape(
    registry: &BlockRegistry,
    cell: &mut dyn FnMut(BlockPos) -> Option<BlockState>,
    at: BlockPos,
    facing: Horizontal,
    half: &str,
) -> &'static str {
    let can_take = |cell: &mut dyn FnMut(BlockPos) -> Option<BlockState>, side: Horizontal| {
        !cell(pos(at, side, 0))
            .and_then(|state| stairs_facing_half(registry, state))
            .is_some_and(|(f, h)| f == facing && h == half)
    };
    if let Some((other, other_half)) =
        cell(pos(at, facing, 0)).and_then(|state| stairs_facing_half(registry, state))
        && other_half == half
        && other != facing
        && other != facing.opposite()
        && can_take(cell, other.opposite())
    {
        return if other == facing.left() {
            "outer_left"
        } else {
            "outer_right"
        };
    }
    if let Some((other, other_half)) =
        cell(pos(at, facing.opposite(), 0)).and_then(|state| stairs_facing_half(registry, state))
        && other_half == half
        && other != facing
        && other != facing.opposite()
        && can_take(cell, other)
    {
        return if other == facing.left() {
            "inner_left"
        } else {
            "inner_right"
        };
    }
    "straight"
}

fn stairs(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    face: i32,
    cursor: [f64; 3],
    yaw: f32,
) -> Option<Placement> {
    let facing = player_horizontal(yaw);
    let half = vertical_half(face, cursor, "top", "bottom");
    let mut read = |at: BlockPos| world.block(at.x, at.y, at.z);
    let shape = stair_shape(registry, &mut read, target, facing, half);
    let state = state_with(
        registry,
        base,
        &[("facing", facing.name()), ("half", half), ("shape", shape)],
    )?;
    let mut placement = single(registry, world, target, state)?;
    // The stairs beside the new one take their shape again with it in place.
    for side in HORIZONTALS {
        let at = pos(target, side, 0);
        let Some(neighbor) = world.block(at.x, at.y, at.z) else {
            continue;
        };
        let Some((neighbor_facing, neighbor_half)) = stairs_facing_half(registry, neighbor) else {
            continue;
        };
        let mut read = |cell: BlockPos| {
            if cell == target {
                Some(state)
            } else {
                world.block(cell.x, cell.y, cell.z)
            }
        };
        let shape = stair_shape(registry, &mut read, at, neighbor_facing, neighbor_half);
        if property(registry, neighbor, "shape") != Some(shape)
            && let Some(updated) = state_with(registry, neighbor, &[("shape", shape)])
        {
            placement.cells.push((at, updated));
        }
    }
    Some(placement)
}

// slabs_faces and slabs_merge pin the half matrix and the same-type merge
// through the exposed horizontal face of the clicked slab.
fn slab(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    clicked: BlockPos,
    target: BlockPos,
    face: i32,
    cursor: [f64; 3],
) -> Option<Placement> {
    if let Some(clicked_state) = world.block(clicked.x, clicked.y, clicked.z)
        && same_block(registry, base, clicked_state)
    {
        let merges = matches!(
            (face, property(registry, clicked_state, "type")),
            (1, Some("bottom")) | (0, Some("top"))
        );
        if merges {
            let double = state_with(registry, base, &[("type", "double")])?;
            return Some(Placement {
                cells: vec![(clicked, double)],
            });
        }
    }
    // audit_slab_separated_merge and audit_slab_separated_merge_down pin the
    // reachable cases where the click enters an already occupied target cell
    // through the slab's missing half: clicking upward into a top slab adds
    // its missing bottom half, and clicking downward into a bottom slab adds
    // its missing top half.
    if let Some(target_state) = world.block(target.x, target.y, target.z)
        && same_block(registry, base, target_state)
    {
        let merges = matches!(
            (face, property(registry, target_state, "type")),
            (1, Some("top")) | (0, Some("bottom"))
        );
        if merges {
            let double = state_with(registry, base, &[("type", "double")])?;
            return Some(Placement {
                cells: vec![(target, double)],
            });
        }
    }
    let kind = vertical_half(face, cursor, "top", "bottom");
    let state = state_with(registry, base, &[("type", kind)])?;
    single(registry, world, target, state)
}

// logs_faces pins axis=y for up/down clicked faces, axis=z for north/south
// faces and axis=x for east/west faces.
fn log_axis(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    face: i32,
) -> Option<Placement> {
    let axis = match face {
        0 | 1 => "y",
        2 | 3 => "z",
        4 | 5 => "x",
        _ => return None,
    };
    let state = state_with(registry, base, &[("axis", axis)])?;
    single(registry, world, target, state)
}

fn is_door(registry: &BlockRegistry, state: BlockState) -> bool {
    registry
        .short_name(state)
        .is_some_and(|name| name.ends_with("_door"))
}

fn matching_door(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    at: BlockPos,
    facing: Horizontal,
) -> Option<BlockState> {
    let state = world.block(at.x, at.y, at.z)?;
    if !is_door(registry, state) {
        return None;
    }
    if property(registry, state, "facing") != Some(facing.name())
        || property(registry, state, "half") != Some("lower")
    {
        return None;
    }
    Some(state)
}

fn double_door_hinge(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    target: BlockPos,
    facing: Horizontal,
) -> Option<&'static str> {
    let left = pos(target, facing.left(), 0);
    if let Some(neighbor) = matching_door(registry, world, left, facing)
        && property(registry, neighbor, "hinge") == Some("left")
    {
        return Some("right");
    }
    let right = pos(target, facing.right(), 0);
    if let Some(neighbor) = matching_door(registry, world, right, facing)
        && property(registry, neighbor, "hinge") == Some("right")
    {
        return Some("left");
    }
    None
}

fn solid_side_count(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    target: BlockPos,
    side: Horizontal,
) -> u8 {
    let mut count = 0;
    for dy in 0..=1 {
        let at = pos(target, side, dy);
        if world.block(at.x, at.y, at.z).is_some_and(|state| {
            matches!(
                registry.render_class(state),
                BlockRenderClass::Opaque | BlockRenderClass::Translucent
            )
        }) {
            count += 1;
        }
    }
    count
}

fn aimed_hinge(facing: Horizontal, cursor: [f64; 3], face: i32) -> &'static str {
    let (nx, _, nz) = face_offset(face).unwrap_or((0, 0, 0));
    let target_x = cursor[0] - f64::from(nx);
    let target_z = cursor[2] - f64::from(nz);
    let coordinate = match facing {
        Horizontal::North | Horizontal::South => target_x,
        Horizontal::East | Horizontal::West => target_z,
    };
    let positive_side = match facing {
        Horizontal::South | Horizontal::West => "left",
        Horizontal::North | Horizontal::East => "right",
    };
    let negative_side = if positive_side == "left" {
        "right"
    } else {
        "left"
    };
    if coordinate == 0.5 {
        // doors_player_facings pins the exact centered-aim tie to the left
        // hinge in the authoritative server state for every player cardinal.
        "left"
    } else if coordinate > 0.5 {
        positive_side
    } else {
        negative_side
    }
}

// doors_player_facings pins facing, the two-cell lower/upper placement and
// the left-hinge center tie; doors_hinge_cursor, doors_hinge_solid_west and
// doors_double_door pin the hinge precedence. The Door minecraft.wiki
// placement section describes the same aim/solid-neighbor/double-door order.
fn door(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    face: i32,
    cursor: [f64; 3],
    yaw: f32,
) -> Option<Placement> {
    let facing = player_horizontal(yaw);
    let hinge = double_door_hinge(registry, world, target, facing).unwrap_or_else(|| {
        let left = solid_side_count(registry, world, target, facing.left());
        let right = solid_side_count(registry, world, target, facing.right());
        if left > right {
            "left"
        } else if right > left {
            "right"
        } else {
            aimed_hinge(facing, cursor, face)
        }
    });
    let lower = state_with(
        registry,
        base,
        &[
            ("facing", facing.name()),
            ("half", "lower"),
            ("hinge", hinge),
        ],
    )?;
    let upper = state_with(
        registry,
        base,
        &[
            ("facing", facing.name()),
            ("half", "upper"),
            ("hinge", hinge),
        ],
    )?;
    let above = BlockPos {
        x: target.x,
        y: target.y + 1,
        z: target.z,
    };
    all_free(registry, world, vec![(target, lower), (above, upper)])
}

// beds_player_facings pins foot at the target cell and head one cell along
// the player-facing direction, matching the Bed minecraft.wiki placement text.
fn bed(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    yaw: f32,
) -> Option<Placement> {
    let facing = player_horizontal(yaw);
    let foot = state_with(
        registry,
        base,
        &[("facing", facing.name()), ("part", "foot")],
    )?;
    let head = state_with(
        registry,
        base,
        &[("facing", facing.name()), ("part", "head")],
    )?;
    all_free(
        registry,
        world,
        vec![(target, foot), (pos(target, facing, 0), head)],
    )
}

// trapdoors_faces and trapdoors_ceiling_facings pin wall facing to the
// outward clicked face and floor/ceiling facing opposite the player.
fn trapdoor(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    face: i32,
    cursor: [f64; 3],
    yaw: f32,
) -> Option<Placement> {
    let facing = horizontal_face(face).unwrap_or_else(|| player_horizontal(yaw).opposite());
    let half = vertical_half(face, cursor, "top", "bottom");
    let state = state_with(registry, base, &[("facing", facing.name()), ("half", half)])?;
    single(registry, world, target, state)
}

// buttons_faces and buttons_ceiling_facings pin floor/ceiling attachment,
// player-facing horizontal orientation there, and outward-face orientation on
// walls.
fn button(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    face: i32,
    yaw: f32,
) -> Option<Placement> {
    let (attachment, facing) = match face {
        0 => ("ceiling", player_horizontal(yaw)),
        1 => ("floor", player_horizontal(yaw)),
        _ => {
            let direction = horizontal_face(face)?;
            ("wall", direction)
        }
    };
    let state = state_with(
        registry,
        base,
        &[("face", attachment), ("facing", facing.name())],
    )?;
    single(registry, world, target, state)
}

const HORIZONTALS: [Horizontal; 4] = [
    Horizontal::North,
    Horizontal::East,
    Horizontal::South,
    Horizontal::West,
];

fn horizontal_index(direction: Horizontal) -> usize {
    match direction {
        Horizontal::North => 0,
        Horizontal::East => 1,
        Horizontal::South => 2,
        Horizontal::West => 3,
    }
}

fn is_rail(registry: &BlockRegistry, state: BlockState) -> bool {
    registry.short_name(state).is_some_and(|name| {
        matches!(
            name,
            "rail" | "powered_rail" | "detector_rail" | "activator_rail"
        )
    })
}

fn rail_shape(registry: &BlockRegistry, state: BlockState) -> Option<&'static str> {
    match property(registry, state, "shape")? {
        "north_south" => Some("north_south"),
        "east_west" => Some("east_west"),
        "ascending_east" => Some("ascending_east"),
        "ascending_west" => Some("ascending_west"),
        "ascending_north" => Some("ascending_north"),
        "ascending_south" => Some("ascending_south"),
        "south_east" => Some("south_east"),
        "south_west" => Some("south_west"),
        "north_west" => Some("north_west"),
        "north_east" => Some("north_east"),
        _ => None,
    }
}

fn shape_directions(shape: &str) -> Option<(Horizontal, Horizontal)> {
    match shape {
        "north_south" | "ascending_north" | "ascending_south" => {
            Some((Horizontal::North, Horizontal::South))
        }
        "east_west" | "ascending_east" | "ascending_west" => {
            Some((Horizontal::East, Horizontal::West))
        }
        "south_east" => Some((Horizontal::South, Horizontal::East)),
        "south_west" => Some((Horizontal::South, Horizontal::West)),
        "north_west" => Some((Horizontal::North, Horizontal::West)),
        "north_east" => Some((Horizontal::North, Horizontal::East)),
        _ => None,
    }
}

fn push_position(positions: &mut Vec<BlockPos>, at: BlockPos) {
    if !positions.contains(&at) {
        positions.push(at);
    }
}

// A flat rail end connects to a rail on the same level or one level lower;
// the upper end of an ascending rail connects one level higher. The focused
// rails_neighbor_lower_reorients and rails_neighbor_upper_reorients traces pin
// both sides of that vertical pairing.
fn shape_connection_positions(at: BlockPos, shape: &str) -> Vec<BlockPos> {
    let mut positions = Vec::new();
    let Some((first, second)) = shape_directions(shape) else {
        return positions;
    };
    let (ascending, endpoints) = match shape {
        "ascending_east" => (Some(Horizontal::East), [first, second]),
        "ascending_west" => (Some(Horizontal::West), [first, second]),
        "ascending_north" => (Some(Horizontal::North), [first, second]),
        "ascending_south" => (Some(Horizontal::South), [first, second]),
        _ => (None, [first, second]),
    };
    if let Some(direction) = ascending {
        push_position(&mut positions, pos(at, direction, 1));
        let opposite = direction.opposite();
        push_position(&mut positions, pos(at, opposite, 0));
        push_position(&mut positions, pos(at, opposite, -1));
    } else {
        for direction in endpoints {
            push_position(&mut positions, pos(at, direction, 0));
            push_position(&mut positions, pos(at, direction, -1));
        }
    }
    positions
}

fn shape_connects_to(shape: &str, at: BlockPos, other: BlockPos) -> bool {
    shape_connection_positions(at, shape).contains(&other)
}

fn rail_state_at(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    extra: Option<(BlockPos, BlockState)>,
    at: BlockPos,
) -> Option<BlockState> {
    let state = if extra.is_some_and(|(extra_at, _)| extra_at == at) {
        extra.map(|(_, state)| state)
    } else {
        world.block(at.x, at.y, at.z)
    }?;
    is_rail(registry, state).then_some(state)
}

fn existing_mutual_rail_connection_count(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    extra: Option<(BlockPos, BlockState)>,
    at: BlockPos,
    state: BlockState,
) -> usize {
    let Some(shape) = rail_shape(registry, state) else {
        return 0;
    };
    shape_connection_positions(at, shape)
        .into_iter()
        .filter(|&connected| {
            rail_state_at(registry, world, extra, connected)
                .and_then(|connected_state| rail_shape(registry, connected_state))
                .is_some_and(|connected_shape| shape_connects_to(connected_shape, connected, at))
        })
        .count()
}

// A rail already holding two mutual connections is stable when a
// perpendicular rail is added beside it: rails_neighbor_line_ns_reorients and
// rails_cross_line_middle pin that negative case. A perpendicular rail beyond
// a line end does not connect back, so rails_perpendicular_beyond_end leaves
// the end free to curve. Rails with zero or one mutual connection remain free
// to reorient.
fn connectable_neighbor(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    extra: Option<(BlockPos, BlockState)>,
    target: BlockPos,
    at: BlockPos,
) -> Option<BlockState> {
    let state = rail_state_at(registry, world, extra, at)?;
    let shape = rail_shape(registry, state)?;
    if shape_connects_to(shape, at, target)
        || existing_mutual_rail_connection_count(registry, world, extra, at, state) < 2
    {
        Some(state)
    } else {
        None
    }
}

enum RailNeighborFilter {
    Connectable,
    ConnectedBack,
}

fn neighbor_rail_directions(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    extra: Option<(BlockPos, BlockState)>,
    at: BlockPos,
    filter: RailNeighborFilter,
) -> Vec<(Horizontal, i32)> {
    let mut directions = Vec::new();
    for direction in HORIZONTALS {
        for dy in [1, 0, -1] {
            let neighbor_at = pos(at, direction, dy);
            let present = match filter {
                RailNeighborFilter::Connectable => {
                    connectable_neighbor(registry, world, extra, at, neighbor_at).is_some()
                }
                RailNeighborFilter::ConnectedBack => {
                    rail_state_at(registry, world, extra, neighbor_at)
                        .and_then(|state| rail_shape(registry, state))
                        .is_some_and(|shape| shape_connects_to(shape, neighbor_at, at))
                }
            };
            if present {
                directions.push((direction, dy));
            }
        }
    }
    directions
}

fn direction_mask(directions: &[(Horizontal, i32)], level: bool) -> u8 {
    let mut mask = 0;
    for &(direction, dy) in directions {
        if !level || dy <= 0 {
            mask |= 1 << horizontal_index(direction);
        }
    }
    mask
}

// rails_simple_curves pins the authoritative target shape of each
// perpendicular two-neighbor pair.
fn curve_shape(a: Horizontal, b: Horizontal) -> Option<&'static str> {
    let mut pair = [a, b];
    pair.sort_by_key(|&direction| horizontal_index(direction));
    match pair {
        [Horizontal::North, Horizontal::East] => Some("north_east"),
        [Horizontal::North, Horizontal::West] => Some("north_west"),
        [Horizontal::East, Horizontal::South] => Some("south_east"),
        [Horizontal::South, Horizontal::West] => Some("south_west"),
        _ => None,
    }
}

fn mask_directions(mask: u8) -> impl Iterator<Item = Horizontal> + use<> {
    HORIZONTALS
        .into_iter()
        .filter(move |direction| mask & (1 << horizontal_index(*direction)) != 0)
}

// The compact geometry order is pinned by the rails neighbor matrices and the
// Rail minecraft.wiki placement rules: an upper neighbor makes an ascending
// rail, one or opposite neighbors make straight track, a perpendicular pair
// makes the connecting curve, and three or four normal-rail neighbors use the
// recorded south-east/south-west/north-east/north-west preference order. Rails
// that cannot curve retain the player/fallback axis in the perpendicular cases.
fn rail_geometry_shape(
    directions: &[(Horizontal, i32)],
    can_curve: bool,
    fallback: &'static str,
) -> &'static str {
    let upper = directions
        .iter()
        .filter(|&&(_, dy)| dy == 1)
        .fold(0u8, |mask, &(direction, _)| {
            mask | 1 << horizontal_index(direction)
        });
    if upper != 0 {
        for direction in [
            Horizontal::West,
            Horizontal::East,
            Horizontal::South,
            Horizontal::North,
        ] {
            if upper & (1 << horizontal_index(direction)) != 0 {
                return match direction {
                    Horizontal::West => "ascending_west",
                    Horizontal::East => "ascending_east",
                    Horizontal::South => "ascending_south",
                    Horizontal::North => "ascending_north",
                };
            }
        }
    }

    let mask = direction_mask(directions, true);
    let count = mask.count_ones();
    if count == 0 {
        return fallback;
    }
    let mut directions = mask_directions(mask);
    let Some(first) = directions.next() else {
        return fallback;
    };
    if count == 1 {
        return first.axis_shape();
    }
    if count == 2 {
        let Some(second) = directions.next() else {
            return fallback;
        };
        if first.opposite() == second {
            return first.axis_shape();
        }
        if can_curve && let Some(shape) = curve_shape(first, second) {
            return shape;
        }
        return fallback;
    }
    if can_curve {
        for shape in ["south_east", "south_west", "north_east", "north_west"] {
            let Some((a, b)) = shape_directions(shape) else {
                continue;
            };
            let needed = (1 << horizontal_index(a)) | (1 << horizontal_index(b));
            if mask & needed == needed {
                return shape;
            }
        }
    }
    fallback
}

// rails_neighbor_isolated_{ew,ns}_reorients and
// powered_rail_neighbor_isolated_ns_reorients pin direct neighbor
// reorientation; rails_neighbor_end_ns_reorients pins a
// one-connection neighbor curving toward the new rail, while
// rails_neighbor_line_ns_reorients pins a two-connection straight neighbor as
// stable. rails_four_way_neighbors pins that only neighbors connected by the
// final target shape are reconfigured, and rails_powered_perpendicular_end
// pins that indirect neighbors participate in that reconfiguration only when
// they already connect back.
fn rail(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    target: BlockPos,
    yaw: f32,
) -> Option<Placement> {
    if !free(registry, world, target) {
        return None;
    }
    let can_curve = registry.short_name(base) == Some("rail");
    let fallback = player_horizontal(yaw).axis_shape();
    let neighbors = neighbor_rail_directions(
        registry,
        world,
        None,
        target,
        RailNeighborFilter::Connectable,
    );
    let shape = rail_geometry_shape(&neighbors, can_curve, fallback);
    let state = state_with(registry, base, &[("shape", shape)])?;
    let mut cells = vec![(target, state)];

    let mut updated = Vec::new();
    for connected in shape_connection_positions(target, shape) {
        if updated.contains(&connected) {
            continue;
        }
        updated.push(connected);
        let Some(neighbor) = rail_state_at(registry, world, None, connected) else {
            continue;
        };
        let Some(current) = rail_shape(registry, neighbor) else {
            continue;
        };
        if existing_mutual_rail_connection_count(registry, world, None, connected, neighbor) >= 2 {
            continue;
        }
        let neighbor_can_curve = registry.short_name(neighbor) == Some("rail");
        let directions = neighbor_rail_directions(
            registry,
            world,
            Some((target, state)),
            connected,
            RailNeighborFilter::ConnectedBack,
        );
        let updated_shape = rail_geometry_shape(&directions, neighbor_can_curve, current);
        if updated_shape != current
            && let Some(updated_state) = state_with(registry, neighbor, &[("shape", updated_shape)])
        {
            cells.push((connected, updated_state));
        }
    }
    Some(Placement { cells })
}

/// Resolves the authoritative placement-time state of a placed block family.
/// The behavioral rules are pinned by the oracle traces under
/// `crates/mako-difftest/traces/1.21.11-placement` and the placement sections
/// of the corresponding minecraft.wiki block pages.
pub fn resolve(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    click: PlacementClick,
) -> Option<Placement> {
    // A block with a `waterlogged` property placed into a water source holds the water
    // (`waterlogged_stairs`, `waterlogged_slab`, `waterlogged_trapdoor`).
    let target = click.target;
    let in_source = world
        .block(target.x, target.y, target.z)
        .is_some_and(|old| {
            registry.short_name(old) == Some("water")
                && property(registry, old, "level") == Some("0")
        });
    let base = if in_source && property(registry, base, "waterlogged") == Some("false") {
        state_with(registry, base, &[("waterlogged", "true")]).unwrap_or(base)
    } else {
        base
    };
    resolve_family(registry, world, base, click)
}

fn resolve_family(
    registry: &BlockRegistry,
    world: &mut dyn PlacementWorld,
    base: BlockState,
    click: PlacementClick,
) -> Option<Placement> {
    let PlacementClick {
        clicked,
        target,
        face,
        cursor,
        yaw,
    } = click;
    face_offset(face)?;
    let Some(name) = registry.short_name(base) else {
        return single(registry, world, target, base);
    };
    if name.ends_with("_stairs") {
        stairs(registry, world, base, target, face, cursor, yaw)
    } else if name.ends_with("_slab") {
        slab(registry, world, base, clicked, target, face, cursor)
    } else if name.ends_with("_log")
        || matches!(
            name,
            "crimson_stem" | "warped_stem" | "stripped_crimson_stem" | "stripped_warped_stem"
        )
        || name.ends_with("_wood")
        || name.ends_with("_hyphae")
    {
        log_axis(registry, world, base, target, face)
    } else if name.ends_with("_door") {
        door(registry, world, base, target, face, cursor, yaw)
    } else if name.ends_with("_bed") {
        bed(registry, world, base, target, yaw)
    } else if name.ends_with("_trapdoor") {
        trapdoor(registry, world, base, target, face, cursor, yaw)
    } else if name.ends_with("_button") {
        button(registry, world, base, target, face, yaw)
    } else if matches!(
        name,
        "rail" | "powered_rail" | "detector_rail" | "activator_rail"
    ) {
        rail(registry, world, base, target, yaw)
    } else {
        single(registry, world, target, base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world_v774::Dimension;

    use crate::v774::world::FlatBlocks;

    struct CombinationSpec<'a> {
        keys: &'a [&'a str],
        values: &'a [&'a [&'a str]],
        defaults: &'a [&'a str],
    }

    fn combinations(
        out: &mut String,
        id: &mut u32,
        name: &str,
        keys: &[&str],
        values: &[&[&str]],
        defaults: &[&str],
    ) {
        fn visit(
            out: &mut String,
            id: &mut u32,
            spec: &CombinationSpec<'_>,
            index: usize,
            current: &mut Vec<String>,
        ) {
            if index == spec.keys.len() {
                let default = current
                    .iter()
                    .zip(spec.defaults.iter())
                    .all(|(value, default)| value == default);
                out.push_str(&format!(
                    "{{\"id\":{},\"default\":{},\"properties\":{{{}}}}},",
                    *id,
                    default,
                    spec.keys
                        .iter()
                        .zip(current.iter())
                        .map(|(key, value)| format!("\"{key}\":\"{value}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                ));
                *id += 1;
                return;
            }
            for value in spec.values[index] {
                current.push((*value).to_string());
                visit(out, id, spec, index + 1, current);
                current.pop();
            }
        }

        let spec = CombinationSpec {
            keys,
            values,
            defaults,
        };
        let mut states = String::new();
        visit(&mut states, id, &spec, 0, &mut Vec::new());
        states.pop();
        out.push_str(&format!("\"{name}\":{{\"states\":[{states}]}},"));
    }

    fn registry() -> BlockRegistry {
        let mut id = 0;
        let mut report = String::from("{");
        combinations(&mut report, &mut id, "minecraft:air", &[], &[], &[]);
        combinations(&mut report, &mut id, "minecraft:stone", &[], &[], &[]);
        combinations(&mut report, &mut id, "minecraft:short_grass", &[], &[], &[]);
        combinations(
            &mut report,
            &mut id,
            "minecraft:snow",
            &["layers"],
            &[&["1", "2", "3", "4", "5", "6", "7", "8"]],
            &["1"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:oak_log",
            &["axis"],
            &[&["x", "y", "z"]],
            &["y"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:mushroom_stem",
            &["down", "east", "north", "south", "up", "west"],
            &[
                &["false", "true"],
                &["false", "true"],
                &["false", "true"],
                &["false", "true"],
                &["false", "true"],
                &["false", "true"],
            ],
            &["true", "true", "true", "true", "true", "true"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:oak_slab",
            &["type", "waterlogged"],
            &[&["bottom", "double", "top"], &["false", "true"]],
            &["bottom", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:oak_stairs",
            &["facing", "half", "shape", "waterlogged"],
            &[
                &["east", "north", "south", "west"],
                &["bottom", "top"],
                &[
                    "inner_left",
                    "inner_right",
                    "outer_left",
                    "outer_right",
                    "straight",
                ],
                &["false", "true"],
            ],
            &["north", "bottom", "straight", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:spruce_stairs",
            &["facing", "half", "shape", "waterlogged"],
            &[
                &["east", "north", "south", "west"],
                &["bottom", "top"],
                &[
                    "inner_left",
                    "inner_right",
                    "outer_left",
                    "outer_right",
                    "straight",
                ],
                &["false", "true"],
            ],
            &["north", "bottom", "straight", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:oak_trapdoor",
            &["facing", "half", "open", "powered", "waterlogged"],
            &[
                &["east", "north", "south", "west"],
                &["bottom", "top"],
                &["false", "true"],
                &["false", "true"],
                &["false", "true"],
            ],
            &["north", "bottom", "false", "false", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:stone_button",
            &["face", "facing", "powered"],
            &[
                &["ceiling", "floor", "wall"],
                &["east", "north", "south", "west"],
                &["false", "true"],
            ],
            &["floor", "north", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:oak_door",
            &["facing", "half", "hinge", "open", "powered"],
            &[
                &["east", "north", "south", "west"],
                &["lower", "upper"],
                &["left", "right"],
                &["false", "true"],
                &["false", "true"],
            ],
            &["north", "lower", "left", "false", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:red_bed",
            &["facing", "occupied", "part"],
            &[
                &["east", "north", "south", "west"],
                &["false", "true"],
                &["foot", "head"],
            ],
            &["north", "false", "foot"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:rail",
            &["shape", "waterlogged"],
            &[
                &[
                    "ascending_east",
                    "ascending_north",
                    "ascending_south",
                    "ascending_west",
                    "east_west",
                    "north_east",
                    "north_south",
                    "north_west",
                    "south_east",
                    "south_west",
                ],
                &["false", "true"],
            ],
            &["north_south", "false"],
        );
        combinations(
            &mut report,
            &mut id,
            "minecraft:powered_rail",
            &["powered", "shape", "waterlogged"],
            &[
                &["false", "true"],
                &[
                    "ascending_east",
                    "ascending_north",
                    "ascending_south",
                    "ascending_west",
                    "east_west",
                    "north_south",
                ],
                &["false", "true"],
            ],
            &["false", "north_south", "false"],
        );
        for block in ["minecraft:detector_rail", "minecraft:activator_rail"] {
            combinations(
                &mut report,
                &mut id,
                block,
                &["powered", "shape", "waterlogged"],
                &[
                    &["false", "true"],
                    &[
                        "ascending_east",
                        "ascending_north",
                        "ascending_south",
                        "ascending_west",
                        "east_west",
                        "north_south",
                    ],
                    &["false", "true"],
                ],
                &["false", "north_south", "false"],
            );
        }
        report.pop();
        report.push('}');
        BlockRegistry::from_blocks_report(report.as_bytes()).unwrap()
    }

    fn world() -> ServerWorld {
        ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default())
    }

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos { x, y, z }
    }

    fn base(registry: &BlockRegistry, name: &str) -> BlockState {
        registry.default_state(name).unwrap()
    }

    fn resolve_one(
        registry: &BlockRegistry,
        world: &mut ServerWorld,
        item: &str,
        clicked: BlockPos,
        face: i32,
        cursor: [f64; 3],
        yaw: f32,
    ) -> Placement {
        let (dx, dy, dz) = face_offset(face).unwrap();
        let target = at(clicked.x + dx, clicked.y + dy, clicked.z + dz);
        resolve(
            registry,
            world,
            base(registry, item),
            PlacementClick {
                clicked,
                target,
                face,
                cursor,
                yaw,
            },
        )
        .unwrap()
    }

    fn state_string(registry: &BlockRegistry, state: BlockState) -> String {
        registry.state_name(state).unwrap()
    }

    #[test]
    fn replaceable_target_cells_are_overwritten() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let snow_one = registry.state_by_name("minecraft:snow[layers=1]").unwrap();
        let snow_two = registry.state_by_name("minecraft:snow[layers=2]").unwrap();
        for (x, cover, expected, name) in [
            (
                0,
                base(&registry, "minecraft:short_grass"),
                true,
                "short grass",
            ),
            (1, snow_one, true, "one-layer snow"),
            (2, snow_two, false, "two-layer snow"),
        ] {
            let target = at(x, y, 0);
            world.set_block(target.x, target.y, target.z, cover);
            let placement = resolve(
                &registry,
                &mut world,
                base(&registry, "minecraft:stone"),
                PlacementClick {
                    clicked: target,
                    target,
                    face: 1,
                    cursor: [0.5, 1.0, 0.5],
                    yaw: 0.0,
                },
            );
            assert_eq!(
                placement.is_some(),
                expected,
                "{name}: replaceable target semantics"
            );
            if expected {
                assert_eq!(placement.unwrap().cells[0].0, target);
            }
        }
    }

    #[test]
    fn player_yaw_cardinals_match_the_v774_debug_mapping() {
        assert_eq!(player_horizontal(0.0), Horizontal::South);
        assert_eq!(player_horizontal(90.0), Horizontal::West);
        assert_eq!(player_horizontal(180.0), Horizontal::North);
        assert_eq!(player_horizontal(-90.0), Horizontal::East);
    }

    #[test]
    fn mushroom_stems_do_not_use_log_axis_placement() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:mushroom_stem",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells.len(), 1);
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:mushroom_stem[down=true,east=true,north=true,south=true,up=true,west=true]"
        );
    }

    #[test]
    fn stairs_follow_player_facing_face_and_cursor_half() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let bottom = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_stairs",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, bottom.cells[0].1),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
        );
        let top = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_stairs",
            at(2, y + 1, 0),
            0,
            [0.5, 0.0, 0.5],
            90.0,
        );
        assert_eq!(
            state_string(&registry, top.cells[0].1),
            "minecraft:oak_stairs[facing=west,half=top,shape=straight,waterlogged=false]"
        );
    }

    #[test]
    fn slab_halves_and_same_type_merge_follow_the_clicked_face() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let low = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_slab",
            at(1, y, 0),
            2,
            [0.5, 0.25, 0.0],
            0.0,
        );
        assert_eq!(
            state_string(&registry, low.cells[0].1),
            "minecraft:oak_slab[type=bottom,waterlogged=false]"
        );
        let bottom_state = registry
            .state_by_name("minecraft:oak_slab[type=bottom,waterlogged=false]")
            .unwrap();
        world.set_block(0, y, 2, bottom_state);
        let merged = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_slab",
            at(0, y, 2),
            1,
            [0.5, 0.5, 0.5],
            0.0,
        );
        assert_eq!(merged.cells[0].0, at(0, y, 2));
        assert_eq!(
            state_string(&registry, merged.cells[0].1),
            "minecraft:oak_slab[type=double,waterlogged=false]"
        );
    }

    #[test]
    fn logs_use_the_clicked_face_axis() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        world.set_block(0, y + 5, 0, base(&registry, "minecraft:stone"));
        for (face, axis) in [(1, "y"), (0, "y"), (2, "z"), (5, "x")] {
            let placement = resolve_one(
                &registry,
                &mut world,
                "minecraft:oak_log",
                at(0, y + 5, 0),
                face,
                [0.5; 3],
                0.0,
            );
            assert_eq!(
                state_string(&registry, placement.cells[0].1),
                format!("minecraft:oak_log[axis={axis}]")
            );
        }
    }

    #[test]
    fn doors_place_two_halves_and_choose_aimed_or_solid_side_hinge() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let stone = base(&registry, "minecraft:stone");
        world.set_block(-1, y, 2, stone);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_door",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells.len(), 2);
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:oak_door[facing=south,half=lower,hinge=right,open=false,powered=false]"
        );
        assert_eq!(
            state_string(&registry, placement.cells[1].1),
            "minecraft:oak_door[facing=south,half=upper,hinge=right,open=false,powered=false]"
        );
    }

    #[test]
    fn door_hinges_follow_the_aimed_side_and_center_tie() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        for (cursor_x, hinge) in [(0.25, "right"), (0.75, "left")] {
            let placement = resolve_one(
                &registry,
                &mut world,
                "minecraft:oak_door",
                at(0, y - 1, 2),
                1,
                [cursor_x, 1.0, 0.5],
                0.0,
            );
            assert_eq!(
                state_string(&registry, placement.cells[0].1),
                format!(
                    "minecraft:oak_door[facing=south,half=lower,hinge={hinge},open=false,powered=false]"
                )
            );
        }
        for (yaw, facing, hinge) in [
            (0.0, "south", "left"),
            (90.0, "west", "left"),
            (180.0, "north", "left"),
            (-90.0, "east", "left"),
        ] {
            let placement = resolve_one(
                &registry,
                &mut world,
                "minecraft:oak_door",
                at(0, y - 1, 2),
                1,
                [0.5, 1.0, 0.5],
                yaw,
            );
            assert_eq!(
                state_string(&registry, placement.cells[0].1),
                format!(
                    "minecraft:oak_door[facing={facing},half=lower,hinge={hinge},open=false,powered=false]"
                )
            );
        }
    }

    #[test]
    fn beds_place_the_head_one_block_along_player_facing() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:red_bed",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells[0].0, at(0, y, 2));
        assert_eq!(placement.cells[1].0, at(0, y, 3));
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:red_bed[facing=south,occupied=false,part=foot]"
        );
        assert_eq!(
            state_string(&registry, placement.cells[1].1),
            "minecraft:red_bed[facing=south,occupied=false,part=head]"
        );
    }

    #[test]
    fn trapdoors_and_buttons_resolve_face_dependent_directions() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let trapdoor = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_trapdoor",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, trapdoor.cells[0].1),
            "minecraft:oak_trapdoor[facing=north,half=bottom,open=false,powered=false,waterlogged=false]"
        );
        let button = resolve_one(
            &registry,
            &mut world,
            "minecraft:stone_button",
            at(0, y, 1),
            3,
            [0.5, 0.5, 1.0],
            -45.0,
        );
        assert_eq!(
            state_string(&registry, button.cells[0].1),
            "minecraft:stone_button[face=wall,facing=south,powered=false]"
        );
    }

    #[test]
    fn stair_corners_follow_perpendicular_neighbors() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let straight_west = registry
            .state_by_name(
                "minecraft:spruce_stairs[facing=west,half=bottom,shape=straight,waterlogged=false]",
            )
            .unwrap();
        world.set_block(0, y, 3, straight_west);

        let outer = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_stairs",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, outer.cells[0].1),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=outer_right,waterlogged=false]"
        );

        let inner = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_stairs",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            180.0,
        );
        assert_eq!(
            state_string(&registry, inner.cells[0].1),
            "minecraft:oak_stairs[facing=north,half=bottom,shape=inner_left,waterlogged=false]"
        );

        let top_west = registry
            .state_by_name(
                "minecraft:spruce_stairs[facing=west,half=top,shape=straight,waterlogged=false]",
            )
            .unwrap();
        world.set_block(0, y, 3, top_west);
        let mismatched_half = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_stairs",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, mismatched_half.cells[0].1),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"
        );
    }

    #[test]
    fn matching_neighbor_door_controls_the_double_door_hinge() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        let existing = registry
            .state_by_name(
                "minecraft:oak_door[facing=south,half=lower,hinge=left,open=false,powered=false]",
            )
            .unwrap();
        world.set_block(1, y, 2, existing);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_door",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:oak_door[facing=south,half=lower,hinge=right,open=false,powered=false]"
        );
    }

    #[test]
    fn ceiling_trapdoors_face_opposite_the_player_and_buttons_face_with_them() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        world.set_block(0, y, 0, base(&registry, "minecraft:stone"));
        let trapdoor = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_trapdoor",
            at(0, y, 0),
            0,
            [0.5, 0.0, 0.5],
            90.0,
        );
        assert_eq!(
            state_string(&registry, trapdoor.cells[0].1),
            "minecraft:oak_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged=false]"
        );
        let button = resolve_one(
            &registry,
            &mut world,
            "minecraft:stone_button",
            at(0, y, 0),
            0,
            [0.5, 0.0, 0.5],
            90.0,
        );
        assert_eq!(
            state_string(&registry, button.cells[0].1),
            "minecraft:stone_button[face=ceiling,facing=west,powered=false]"
        );
    }

    #[test]
    fn slab_merges_into_a_same_type_slab_in_the_target_cell() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y();
        world.set_block(0, y - 1, 0, base(&registry, "minecraft:stone"));
        let top = registry
            .state_by_name("minecraft:oak_slab[type=top,waterlogged=false]")
            .unwrap();
        world.set_block(0, y, 0, top);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:oak_slab",
            at(0, y - 1, 0),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells.len(), 1);
        assert_eq!(placement.cells[0].0, at(0, y, 0));
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:oak_slab[type=double,waterlogged=false]"
        );
    }

    #[test]
    fn rails_use_the_player_axis_without_neighbors() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        for (x, yaw, shape) in [(0, 0.0, "north_south"), (2, 90.0, "east_west")] {
            let placement = resolve_one(
                &registry,
                &mut world,
                "minecraft:rail",
                at(x, y - 1, 2),
                1,
                [0.5, 1.0, 0.5],
                yaw,
            );
            assert_eq!(placement.cells.len(), 1);
            assert_eq!(
                state_string(&registry, placement.cells[0].1),
                format!("minecraft:rail[shape={shape},waterlogged=false]")
            );
        }
    }

    fn rail_state(registry: &BlockRegistry, shape: &str) -> BlockState {
        registry
            .state_by_name(&format!("minecraft:rail[shape={shape},waterlogged=false]"))
            .unwrap()
    }

    #[test]
    fn simple_perpendicular_rail_pairs_curve_in_all_directions() {
        for (first, second, shape) in [
            (Horizontal::North, Horizontal::East, "north_east"),
            (Horizontal::North, Horizontal::West, "north_west"),
            (Horizontal::East, Horizontal::South, "south_east"),
            (Horizontal::South, Horizontal::West, "south_west"),
        ] {
            let directions = [(first, 0), (second, 0)];
            assert_eq!(rail_geometry_shape(&directions, true, "north_south"), shape);
        }
    }

    #[test]
    fn rails_align_an_isolated_neighbor_and_reorient_it() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        world.set_block(1, y, 2, rail_state(&registry, "north_south"));
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells.len(), 2);
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
        assert_eq!(placement.cells[1].0, at(1, y, 2));
        assert_eq!(
            state_string(&registry, placement.cells[1].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
    }

    #[test]
    fn rails_curve_an_unsaturated_line_end_but_not_a_straight_line() {
        let registry = registry();
        let mut end_world = world();
        let y = end_world.surface_y() + 5;
        let ns = rail_state(&registry, "north_south");
        end_world.set_block(1, y, 2, ns);
        end_world.set_block(1, y, 1, ns);
        let end = resolve_one(
            &registry,
            &mut end_world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(end.cells.len(), 2);
        assert_eq!(
            state_string(&registry, end.cells[0].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
        assert_eq!(end.cells[1].0, at(1, y, 2));
        assert_eq!(
            state_string(&registry, end.cells[1].1),
            "minecraft:rail[shape=north_west,waterlogged=false]"
        );

        let mut line_world = world();
        line_world.set_block(1, y, 2, ns);
        line_world.set_block(1, y, 1, ns);
        line_world.set_block(1, y, 3, ns);
        let line = resolve_one(
            &registry,
            &mut line_world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(line.cells.len(), 1);
        assert_eq!(
            state_string(&registry, line.cells[0].1),
            "minecraft:rail[shape=north_south,waterlogged=false]"
        );
    }

    #[test]
    fn rails_crossing_a_straight_line_do_not_disconnect_it() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let ns = rail_state(&registry, "north_south");
        world.set_block(1, y, 1, ns);
        world.set_block(1, y, 2, ns);
        world.set_block(1, y, 3, ns);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            90.0,
        );
        assert_eq!(placement.cells.len(), 1);
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
    }

    #[test]
    fn perpendicular_rails_do_not_saturate_a_line_end() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let ns = rail_state(&registry, "north_south");
        let ew = rail_state(&registry, "east_west");
        world.set_block(0, y, 3, ew);
        world.set_block(1, y, 3, ew);
        world.set_block(2, y, 3, ew);
        world.set_block(1, y, 1, ns);
        world.set_block(1, y, 2, ns);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            90.0,
        );
        let state_at = |x, z| {
            placement
                .cells
                .iter()
                .find(|(pos, _)| *pos == at(x, y, z))
                .map(|(_, state)| state_string(&registry, *state))
        };
        assert_eq!(
            state_at(0, 2),
            Some("minecraft:rail[shape=south_east,waterlogged=false]".to_string())
        );
        assert_eq!(
            state_at(0, 3),
            Some("minecraft:rail[shape=north_east,waterlogged=false]".to_string())
        );
        assert_eq!(
            state_at(1, 2),
            Some("minecraft:rail[shape=north_west,waterlogged=false]".to_string())
        );
        assert_eq!(placement.cells.len(), 3);
    }

    #[test]
    fn unconnected_powered_rails_do_not_pull_a_curve_off_track() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let ew = rail_state(&registry, "east_west");
        let powered_ns = registry
            .state_by_name(
                "minecraft:powered_rail[powered=false,shape=north_south,waterlogged=false]",
            )
            .unwrap();
        world.set_block(-1, y, 1, ew);
        world.set_block(0, y, 1, ew);
        world.set_block(1, y, 0, powered_ns);
        world.set_block(1, y, 1, powered_ns);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            90.0,
        );
        let state_at = |x, z| {
            placement
                .cells
                .iter()
                .find(|(pos, _)| *pos == at(x, y, z))
                .map(|(_, state)| state_string(&registry, *state))
        };
        assert_eq!(
            state_at(0, 2),
            Some("minecraft:rail[shape=north_south,waterlogged=false]".to_string())
        );
        assert_eq!(
            state_at(0, 1),
            Some("minecraft:rail[shape=south_west,waterlogged=false]".to_string())
        );
        assert_eq!(placement.cells.len(), 2);
    }

    #[test]
    fn rails_pair_across_one_level_changes() {
        let registry = registry();
        let y = world().surface_y() + 5;
        let ns = rail_state(&registry, "north_south");

        let mut lower_world = world();
        lower_world.set_block(1, y - 1, 2, ns);
        let lower = resolve_one(
            &registry,
            &mut lower_world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(lower.cells.len(), 2);
        assert_eq!(
            state_string(&registry, lower.cells[0].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
        assert_eq!(
            state_string(&registry, lower.cells[1].1),
            "minecraft:rail[shape=ascending_west,waterlogged=false]"
        );

        let mut upper_world = world();
        upper_world.set_block(1, y + 1, 2, ns);
        let upper = resolve_one(
            &registry,
            &mut upper_world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(upper.cells.len(), 2);
        assert_eq!(
            state_string(&registry, upper.cells[0].1),
            "minecraft:rail[shape=ascending_east,waterlogged=false]"
        );
        assert_eq!(
            state_string(&registry, upper.cells[1].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
    }

    #[test]
    fn four_way_rail_placement_updates_only_connected_neighbors() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let ns = rail_state(&registry, "north_south");
        for (x, z) in [(0, 1), (1, 2), (0, 3), (-1, 2)] {
            world.set_block(x, y, z, ns);
        }
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:rail[shape=south_east,waterlogged=false]"
        );
        assert_eq!(placement.cells.len(), 2);
        assert_eq!(placement.cells[1].0, at(1, y, 2));
        assert_eq!(
            state_string(&registry, placement.cells[1].1),
            "minecraft:rail[shape=east_west,waterlogged=false]"
        );
    }

    #[test]
    fn straight_rail_families_use_the_player_axis_without_neighbors() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        for (z, block) in [
            (0, "minecraft:powered_rail"),
            (2, "minecraft:detector_rail"),
            (4, "minecraft:activator_rail"),
        ] {
            for (x, yaw, shape) in [(0, 0.0, "north_south"), (2, 90.0, "east_west")] {
                let placement = resolve_one(
                    &registry,
                    &mut world,
                    block,
                    at(x, y - 1, z),
                    1,
                    [0.5, 1.0, 0.5],
                    yaw,
                );
                assert_eq!(
                    state_string(&registry, placement.cells[0].1),
                    format!("{block}[powered=false,shape={shape},waterlogged=false]")
                );
            }
        }
    }

    #[test]
    fn powered_rails_align_an_isolated_neighbor_without_curving() {
        let registry = registry();
        let mut world = world();
        let y = world.surface_y() + 5;
        let neighbor = registry
            .state_by_name(
                "minecraft:powered_rail[powered=false,shape=north_south,waterlogged=false]",
            )
            .unwrap();
        world.set_block(1, y, 2, neighbor);
        let placement = resolve_one(
            &registry,
            &mut world,
            "minecraft:powered_rail",
            at(0, y - 1, 2),
            1,
            [0.5, 1.0, 0.5],
            0.0,
        );
        assert_eq!(placement.cells.len(), 2);
        assert_eq!(
            state_string(&registry, placement.cells[0].1),
            "minecraft:powered_rail[powered=false,shape=east_west,waterlogged=false]"
        );
        assert_eq!(
            state_string(&registry, placement.cells[1].1),
            "minecraft:powered_rail[powered=false,shape=east_west,waterlogged=false]"
        );
    }
}
