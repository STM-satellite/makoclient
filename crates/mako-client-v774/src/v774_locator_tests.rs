use mako_protocol::v774::play::clientbound::{Waypoint, WaypointIcon};

use super::*;

fn view(yaw: f32) -> LocatorView {
    LocatorView {
        eye: [0.5, 64.5, 0.5],
        feet: [0.5, 64.5, 0.5],
        yaw,
        pitch: 0.0,
        fov_y: 70_f32.to_radians(),
    }
}

fn sheet() -> LocatorSprites {
    let sprite = |i: f32| [i, 0.0, 9.0, 9.0];
    LocatorSprites {
        styles: vec![Style {
            name: "minecraft:default".into(),
            near: 128.0,
            far: 332.0,
            sprites: (0..4).map(|i| sprite(i as f32)).collect(),
        }],
        missing: sprite(99.0),
        uploads: Vec::new(),
    }
}

fn packet(
    operation: WaypointOperation,
    identifier: WaypointId,
    data: WaypointData,
    color: Option<[u8; 3]>,
) -> TrackedWaypoint {
    TrackedWaypoint {
        operation,
        waypoint: Waypoint {
            identifier,
            icon: WaypointIcon {
                style: "minecraft:default".into(),
                color,
            },
            data,
        },
    }
}

fn named(name: &str) -> WaypointId {
    WaypointId::Named(name.into())
}

fn block(x: i32, y: i32, z: i32) -> WaypointData {
    WaypointData::Block { x, y, z }
}

fn locator() -> Locator {
    let mut locator = Locator::default();
    locator.set_sprites(sheet());
    locator
}

fn track(locator: &mut Locator, id: WaypointId, data: WaypointData) {
    locator.apply(&packet(WaypointOperation::Track, id, data, None));
}

/// Draws at 427 by 240 GUI pixels and gives the dots, farthest first.
fn dots(locator: &Locator, view: &LocatorView) -> Vec<Dot> {
    let mut ui = Ui::new();
    ui.begin(854, 480, 2.0);
    locator.draw(&mut ui, 427.0, 240.0, view);
    locator.dots.borrow().clone()
}

#[test]
fn a_dot_stands_where_the_real_client_puts_it() {
    // The bearing in degrees right of the view and the left edge measured at 427 wide.
    for (bearing, left) in [
        (0.0_f32, Some(209.0)),
        (1.0, Some(210.0)),
        (-1.0, Some(207.0)),
        (30.5, Some(252.0)),
        (59.5, Some(294.0)),
        (60.5, None),
        (-59.5, Some(123.0)),
        (-60.5, None),
        (180.0, None),
    ] {
        let mut locator = locator();
        track(
            &mut locator,
            named("a"),
            WaypointData::Azimuth(bearing.to_radians()),
        );
        let shown = dots(&locator, &view(0.0));
        assert_eq!(shown.first().map(|d| d.left), left, "bearing {bearing}");
    }
}

#[test]
fn blocks_chunks_and_nothing_have_their_bearings() {
    // South is yaw 0, so a block to the west is 90 degrees to the right.
    let west = locate(&block(-10, 64, 0), &view(90.0));
    assert!(west.0.abs() < 1e-4 && (west.1 - 10.0).abs() < 1e-9);
    let chunk = locate(&WaypointData::Chunk { x: 0, z: 4 }, &view(0.0));
    assert!((chunk.0 + 6.34).abs() < 0.01, "{}", chunk.0);
    assert_eq!(chunk.2[1], 0.0);
    assert_eq!(locate(&WaypointData::Empty, &view(123.0)).0, 0.0);
}

#[test]
fn a_hostile_server_cannot_break_the_bar() {
    let mut locator = locator();
    for (i, angle) in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30]
        .into_iter()
        .enumerate()
    {
        track(
            &mut locator,
            named(&i.to_string()),
            WaypointData::Azimuth(angle),
        );
    }
    track(
        &mut locator,
        named("far"),
        block(i32::MAX, i32::MIN, i32::MAX),
    );
    dots(&locator, &view(f32::NAN));
    // Not a number and infinity stand in the middle.
    let middle = dots(&locator, &view(0.0))
        .iter()
        .filter(|dot| dot.left == 209.0)
        .count();
    assert!(middle >= 3, "{middle}");
    for i in 0..2 * MAX_WAYPOINTS {
        track(&mut locator, named(&format!("p{i}")), block(0, 64, 10));
    }
    assert_eq!(locator.points.len(), MAX_WAYPOINTS);
    // A known one can still be tracked again.
    track(&mut locator, named("far"), block(0, 64, 10));
    assert_eq!(locator.points[&named("far")].data, block(0, 64, 10));
}

#[test]
fn untrack_and_update_do_what_the_real_client_does() {
    let mut locator = locator();
    let op = |operation, data| packet(operation, named("a"), data, None);
    locator.apply(&op(WaypointOperation::Update, block(0, 64, 1)));
    locator.apply(&op(WaypointOperation::Untrack, block(0, 64, 1)));
    assert!(!locator.is_tracking());
    locator.apply(&op(WaypointOperation::Track, block(0, 64, 10)));
    locator.apply(&op(WaypointOperation::Update, block(0, 64, 20)));
    assert_eq!(locator.points[&named("a")].data, block(0, 64, 20));
    locator.apply(&op(WaypointOperation::Update, WaypointData::Empty));
    assert_eq!(locator.points[&named("a")].data, block(0, 64, 20));
    locator.apply(&op(WaypointOperation::Untrack, WaypointData::Empty));
    assert!(!locator.is_tracking());
}

#[test]
fn the_sprite_follows_the_distance() {
    let sheet = sheet();
    let style = &sheet.styles[0];
    let picked = |distance| style.sprite(distance).map(|s| s[0]);
    for (distance, sprite) in [
        (0.0, 0.0),
        (127.9, 0.0),
        (128.0, 1.0),
        (229.9, 1.0),
        (230.0, 2.0),
        (331.9, 2.0),
        (332.0, 3.0),
        (f64::INFINITY, 3.0),
    ] {
        assert_eq!(picked(distance), Some(sprite), "distance {distance}");
    }
    let two = Style {
        sprites: style.sprites[..2].to_vec(),
        ..style.clone()
    };
    assert_eq!(two.sprite(128.0).map(|s| s[0]), Some(1.0));
    let none = Style {
        sprites: Vec::new(),
        ..style.clone()
    };
    assert_eq!(none.sprite(1.0), None);
    // An unknown style draws the missing picture.
    let mut locator = locator();
    let mut unknown = packet(WaypointOperation::Track, named("a"), block(0, 64, 9), None);
    unknown.waypoint.icon.style = "no:such".into();
    locator.apply(&unknown);
    assert_eq!(dots(&locator, &view(0.0))[0].sprite, sheet.missing);
}

#[test]
fn a_waypoint_without_a_colour_takes_one_from_its_id() {
    let uuid = WaypointId::Uuid(0x069a79f4_44e9_4726_a5be_fca90e38aaf5);
    for (id, color) in [
        (named("abc"), 0x02_e6_bb),
        (named("Steve"), 0xc9_e6_b5),
        (uuid, 0xe6_61_85),
        // An exact half, as recorded on the real client.
        (WaypointId::Uuid(0x03_02_01), 0xe6_99_4c),
        // Black becomes the same light grey as grey.
        (named(""), 0xe6_e6_e6),
    ] {
        assert_eq!(default_color(&id), color, "{id:?}");
    }
    let mut locator = locator();
    locator.apply(&packet(
        WaypointOperation::Track,
        named("a"),
        block(0, 64, 9),
        Some([1, 2, 3]),
    ));
    assert_eq!(dots(&locator, &view(0.0))[0].color, 0x0001_0203);
}

#[test]
fn the_nearest_dot_is_drawn_last() {
    let mut locator = locator();
    track(&mut locator, named("near"), block(0, 64, 5));
    track(&mut locator, named("far"), block(0, 64, 50));
    track(&mut locator, named("endless"), WaypointData::Empty);
    let order: Vec<f64> = dots(&locator, &view(0.0)).iter().map(|d| d.apart).collect();
    assert_eq!(order, [f64::INFINITY, 50.0, 5.0]);
    // Of dots equally far the newer one lies on top, also after being tracked again.
    let mut locator = self::locator();
    let colored = |id, color| {
        packet(
            WaypointOperation::Track,
            named(id),
            WaypointData::Empty,
            Some(color),
        )
    };
    locator.apply(&colored("b", [0, 0, 1]));
    locator.apply(&colored("a", [0, 0, 2]));
    locator.apply(&colored("b", [0, 0, 3]));
    let drawn: Vec<u32> = dots(&locator, &view(0.0)).iter().map(|d| d.color).collect();
    assert_eq!(drawn, [3, 2]);
}

#[test]
fn an_arrow_points_at_what_is_above_or_below_the_picture() {
    let view = view(0.0);
    // Half of 70 degrees: at 10 blocks ahead the picture ends 7.002 up.
    assert_eq!(arrows([0.0, 7.1, 10.0], &view), (true, false));
    assert_eq!(arrows([0.0, 6.9, 10.0], &view), (false, false));
    assert_eq!(arrows([0.0, -7.1, -10.0], &view), (false, true));
    let down = LocatorView {
        pitch: 45.0,
        ..view
    };
    assert_eq!(arrows([0.0, 1.0, 10.0], &down), (true, false));
}

#[test]
fn a_loaded_entity_near_its_waypoint_takes_the_dot_along() {
    let mut locator = locator();
    track(&mut locator, WaypointId::Uuid(7), block(0, 64, 10));
    assert!(locator.may_follow(7) && !locator.may_follow(8));
    let at = |locator: &Locator| dots(locator, &view(0.0))[0].left;
    let still = at(&locator);
    // Two blocks to the side: the dot turns towards it.
    locator.follow(7, [2.5, 64.0, 10.5], 0.5);
    assert!(at(&locator) < still);
    locator.unfollow();
    // Four steps away: the server's block counts.
    locator.follow(7, [2.5, 63.0, 11.5], 0.5);
    locator.follow(7, [0.5, 64.0, 14.5], 0.5);
    assert_eq!(at(&locator), still);
}

#[test]
fn changed_experience_shows_for_five_seconds() {
    let mut locator = locator();
    // The first change a new player sees does not count.
    locator.experience(0.5);
    assert!(!locator.shows_experience());
    locator.experience(0.5);
    assert!(!locator.shows_experience());
    locator.experience(0.6);
    assert!(locator.shows_experience());
    locator.advance(4.9);
    assert!(locator.shows_experience());
    locator.advance(0.2);
    assert!(!locator.shows_experience());
    locator.experience_screen_closed();
    assert!(locator.shows_experience());
    locator.respawned();
    assert!(!locator.shows_experience());
    locator.experience(0.6);
    assert!(!locator.shows_experience());
}
