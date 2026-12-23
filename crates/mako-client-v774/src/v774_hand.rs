//! The first-person hand of the 1.21.11 client: the right arm of the player
//! skin, or the held item, at the vanilla hand position with the six-tick
//! swing.

use std::collections::HashMap;

use glam::{Mat3, Mat4};
use mako_assets::{HELD_ATLAS, HeldSprite, ItemDisplay};
use mako_render::first_person::{BRUSH_STROKE_TICKS, Bobbing, HandPose, HandUse};
use mako_render::player_model::{ArmPose, PartKind};
use mako_render::v774::hand::{arm_part_quads, display_matrix, held_quads};
use mako_render::v774::held_trident_quads;
use mako_render::v774::{EntityMeshV774, MobQuad};
use mako_world::SkinModel;

const TICK_SECONDS: f32 = 0.05;
const SWING_SECONDS: f32 = 6.0 * TICK_SECONDS;
/// A swing may restart once it is half over.
const RESTART_SECONDS: f32 = SWING_SECONDS / 2.0;

/// The attack and use swing: progress 0 to 1 over six ticks.
#[derive(Debug, Default)]
pub struct Swing {
    elapsed: Option<f32>,
}

impl Swing {
    pub fn trigger(&mut self) {
        if self.elapsed.is_none_or(|t| t >= RESTART_SECONDS) {
            self.elapsed = Some(0.0);
        }
    }

    pub fn advance(&mut self, dt: f32) {
        if let Some(elapsed) = &mut self.elapsed {
            *elapsed += dt;
            if *elapsed >= SWING_SECONDS {
                self.elapsed = None;
            }
        }
    }

    pub fn progress(&self) -> f32 {
        self.elapsed
            .map_or(0.0, |t| (t / SWING_SECONDS).clamp(0.0, 1.0))
    }
}

/// The shield as a raised one is another model.
const BOW: &str = "minecraft:bow";
const TRIDENT: &str = "minecraft:trident";
const SHIELD: &str = "minecraft:shield";
const SHIELD_RAISED: &str = "minecraft:shield_blocking";
/// The models of a loaded crossbow, which the client names instead of the item.
const LOADED: [&str; 2] = ["minecraft:crossbow_arrow", "minecraft:crossbow_firework"];

/// The stage models of a drawn bow: the item definition switches at 0.65 and 0.9 of a second of
/// use (13 and 18 ticks).
fn bow_stage(drawn: f32) -> &'static str {
    if drawn >= 18.0 {
        "minecraft:bow_pulling_2"
    } else if drawn >= 13.0 {
        "minecraft:bow_pulling_1"
    } else {
        "minecraft:bow_pulling_0"
    }
}

/// The model an item in use is drawn with when its item definition picks another one, in the
/// hand and in the slot alike; `None` keeps the item's own. The thresholds are the definitions'
/// own (`items/crossbow.json`, `items/brush.json`).
pub fn use_model(item: &str, using: HandUse) -> Option<&'static str> {
    Some(match (item, using) {
        (BOW, HandUse::Bow { drawn }) => bow_stage(drawn),
        ("minecraft:crossbow", HandUse::Crossbow { drawn, charge }) => {
            let pull = drawn / charge.max(1.0);
            if pull >= 1.0 {
                "minecraft:crossbow_pulling_2"
            } else if pull >= 0.58 {
                "minecraft:crossbow_pulling_1"
            } else {
                "minecraft:crossbow_pulling_0"
            }
        }
        ("minecraft:brush", HandUse::Brush { remaining }) => {
            let stroke = remaining.rem_euclid(BRUSH_STROKE_TICKS) / BRUSH_STROKE_TICKS;
            if stroke >= 0.75 {
                "minecraft:brush_brushing_2"
            } else if stroke >= 0.5 {
                "minecraft:brush_brushing_1"
            } else if stroke >= 0.25 {
                "minecraft:brush_brushing_0"
            } else {
                return None;
            }
        }
        ("minecraft:goat_horn", HandUse::Horn) => "minecraft:tooting_goat_horn",
        (TRIDENT, HandUse::Trident { .. }) => "minecraft:trident_throwing",
        (SHIELD, HandUse::Block) => SHIELD_RAISED,
        _ => return None,
    })
}

/// The model an item shows in a hand, where that is another than its flat one.
pub fn hand_model(item: &str) -> &str {
    match item {
        TRIDENT => "minecraft:trident_in_hand",
        "minecraft:wooden_spear" => "minecraft:wooden_spear_in_hand",
        "minecraft:stone_spear" => "minecraft:stone_spear_in_hand",
        "minecraft:copper_spear" => "minecraft:copper_spear_in_hand",
        "minecraft:iron_spear" => "minecraft:iron_spear_in_hand",
        "minecraft:golden_spear" => "minecraft:golden_spear_in_hand",
        "minecraft:diamond_spear" => "minecraft:diamond_spear_in_hand",
        "minecraft:netherite_spear" => "minecraft:netherite_spear_in_hand",
        _ => item,
    }
}

/// Whether [`hand_model`] gave the item a spear's model.
pub fn is_spear(model: &str) -> bool {
    model.ends_with("_spear_in_hand")
}

/// One hand's item and how far its hand is lowered.
#[derive(Debug, Clone, Copy, Default)]
pub struct HandItem<'a> {
    pub name: Option<&'a str>,
    /// How far the hand is lowered by the equip dip, 0 to 1.
    pub lowered: f32,
    /// The item shows the enchantment glint.
    pub glint: bool,
}

/// Whether the own skin is not drawn: the Invisibility effect or spectator mode. Armour and held
/// items stay.
pub fn own_skin_hidden(invisibility_effect: bool, spectator: bool) -> bool {
    invisibility_effect || spectator
}

/// The one hand that is drawn (`true`: the off hand), when the other is out of sight: a bow or
/// a crossbow in use hides it, and so does a loaded crossbow in the main hand.
fn only_hand(scene: &HandScene<'_>) -> Option<bool> {
    match scene.using {
        Some((off_hand, HandUse::Bow { .. } | HandUse::Crossbow { .. })) => Some(off_hand),
        _ => scene
            .main
            .name
            .is_some_and(|name| LOADED.contains(&name))
            .then_some(false),
    }
}

/// The pose one hand's item is used in.
fn side_using(scene: &HandScene<'_>, off_hand: bool) -> Option<HandUse> {
    let side = if off_hand { scene.off } else { scene.main };
    let loaded = side.name.is_some_and(|name| LOADED.contains(&name));
    // The spin of a riptide launch turns both hands.
    let using = scene
        .using
        .filter(|(in_off_hand, using)| *in_off_hand == off_hand || *using == HandUse::Spin)
        .map(|(_, using)| using)
        // A crossbow that has finished charging rests, though the button is still held.
        .filter(|using| !(loaded && matches!(using, HandUse::Crossbow { .. })));
    // A loaded crossbow in the main hand is held ready to aim.
    using.or_else(|| (!off_hand && loaded).then_some(HandUse::Loaded))
}

/// What the hand needs to know each frame.
pub struct HandScene<'a> {
    pub main: HandItem<'a>,
    pub off: HandItem<'a>,
    /// The main hand is the left one.
    pub left_handed: bool,
    pub skin: (u16, SkinModel),
    /// The bare arms are not drawn.
    pub invisible: bool,
    pub brightness: f32,
    /// The colour of the light at the eyes, over the brightness.
    pub tint: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub bobbing: Bobbing,
    /// View angle minus lagging angle in degrees: pitch, yaw.
    pub sway: [f32; 2],
    /// The hand an item is in use in (`true`: the off hand) and what the use looks like.
    pub using: Option<(bool, HandUse)>,
}

/// A texture the renderer has to write into the entity sheet.
pub struct HandUpload {
    pub slot: u16,
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

/// The display of a left-hand item: the same numbers mirrored (the left hand's own entry in the
/// model, or the right hand's when it has none).
fn left_display(sprite: &HeldSprite) -> ItemDisplay {
    let mut display = sprite
        .first_person_left
        .unwrap_or(sprite.model.first_person);
    display.translation[0] = -display.translation[0];
    display.rotation[1] = -display.rotation[1];
    display.rotation[2] = -display.rotation[2];
    display
}

fn bare_arm(pose: &HandPose, model: SkinModel, light: Mat3, out: &mut Vec<MobQuad>) {
    let part = if pose.left {
        PartKind::LeftArm
    } else {
        PartKind::RightArm
    };
    arm_part_quads(pose.arm(), model, part, ArmPose::Empty, true, light, out);
}

#[derive(Default)]
pub struct Hand {
    swings: [Swing; 2],
    baked: HashMap<String, Option<HeldSprite>>,
    uploaded: [Option<String>; 2],
    quads: Vec<MobQuad>,
}

impl Hand {
    /// Starts the swing of one hand.
    pub fn swing(&mut self, off_hand: bool) {
        self.swings[usize::from(off_hand)].trigger();
    }

    pub fn advance(&mut self, dt: f32) {
        for swing in &mut self.swings {
            swing.advance(dt);
        }
    }

    /// Forgets the baked held items, so a resource reload bakes them again.
    pub fn forget_items(&mut self) {
        self.baked.clear();
        self.uploaded = [None, None];
    }

    /// Fills `mesh` with the arms that hold a map and returns the matrix of the map's own
    /// space (128 pixels, y up, z toward the viewer) and the off hand's atlas upload. With
    /// `two_handed` (nothing in the off hand) both arms hold the map; otherwise the right arm
    /// is bare under a smaller map and the off hand's item is drawn as usual.
    pub fn fill_map(
        &mut self,
        scene: &HandScene<'_>,
        two_handed: bool,
        off_slot: u16,
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> (Mat4, Option<HandUpload>) {
        mesh.clear();
        mesh.set_light_tint(Some(scene.tint));
        self.quads.clear();
        let pose = HandPose {
            left: scene.left_handed,
            swing: self.swings[0].progress(),
            pitch: scene.pitch,
            bobbing: scene.bobbing,
            lowered: scene.main.lowered,
            sway: scene.sway,
            ..HandPose::default()
        };
        let light = pose.light(scene.yaw);
        let (slot, model) = scene.skin;
        if !two_handed {
            let upload = self.fill_side(scene, true, off_slot, &mut bake, mesh);
            self.quads.clear();
            if !scene.invisible {
                bare_arm(&pose, model, light, &mut self.quads);
                mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
            }
            return (pose.map_one_handed(), upload);
        }
        let arms = pose.map_arms();
        for (matrix, part) in [
            (arms.right, PartKind::RightArm),
            (arms.left, PartKind::LeftArm),
        ]
        .into_iter()
        .filter(|_| !scene.invisible)
        {
            arm_part_quads(
                matrix,
                model,
                part,
                ArmPose::Holding,
                true,
                light,
                &mut self.quads,
            );
        }
        mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
        (pose.map(), None)
    }

    /// Fills `mesh` with both hands and returns the held item atlases that have to be
    /// (re)written. `bake` loads an item the first time it is held. The main hand's atlas goes
    /// to `held_slots[0]`, the off hand's to `held_slots[1]`.
    pub fn fill(
        &mut self,
        scene: &HandScene<'_>,
        held_slots: [u16; 2],
        mut bake: impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> [Option<HandUpload>; 2] {
        mesh.clear();
        mesh.set_light_tint(Some(scene.tint));
        let mut uploads = [None, None];
        let only = only_hand(scene);
        // The off hand first: it is drawn behind the main hand.
        for hand in [1usize, 0] {
            if only.is_some_and(|off_hand| off_hand != (hand == 1)) {
                continue;
            }
            uploads[hand] = self.fill_side(scene, hand == 1, held_slots[hand], &mut bake, mesh);
        }
        uploads
    }

    fn fill_side(
        &mut self,
        scene: &HandScene<'_>,
        off_hand: bool,
        held_slot: u16,
        bake: &mut impl FnMut(&str) -> Option<HeldSprite>,
        mesh: &mut EntityMeshV774,
    ) -> Option<HandUpload> {
        let hand = usize::from(off_hand);
        let side = if off_hand { scene.off } else { scene.main };
        let using = side_using(scene, off_hand);
        let item = side.name.filter(|name| !name.is_empty());
        let left = off_hand != scene.left_handed;
        let pose = HandPose {
            left,
            swing: self.swings[hand].progress(),
            pitch: scene.pitch,
            bobbing: scene.bobbing,
            lowered: side.lowered,
            sway: scene.sway,
            using: using.unwrap_or_default(),
            ..HandPose::default()
        };
        let light = pose.light(scene.yaw);
        self.quads.clear();
        let item = item.map(|name| {
            using
                .and_then(|using| use_model(name, using))
                .unwrap_or_else(|| hand_model(name))
        });
        if let Some(name) = item
            && !self.baked.contains_key(name)
        {
            self.baked.insert(name.to_string(), bake(name));
        }
        let sprite = item
            .and_then(|name| self.baked.get(name))
            .and_then(Option::as_ref);
        let Some(sprite) = sprite else {
            // A bare main hand shows the arm; a bare off hand shows nothing.
            if !off_hand && !scene.invisible {
                let (slot, model) = scene.skin;
                bare_arm(&pose, model, light, &mut self.quads);
                mesh.push(&self.quads, false, slot, [64, 64], scene.brightness, false);
            }
            return None;
        };
        let display = if left {
            left_display(sprite)
        } else {
            sprite.model.first_person
        };
        let matrix: Mat4 = pose.item_modern() * display_matrix(&display);
        if sprite.special.as_ref().is_some_and(|s| s.kind == "trident") {
            held_trident_quads(matrix, light, HELD_ATLAS as f32, &mut self.quads);
        } else {
            held_quads(
                matrix,
                &sprite.model,
                HELD_ATLAS as f32,
                light,
                &mut self.quads,
            );
        }
        mesh.push(
            &self.quads,
            false,
            held_slot,
            [HELD_ATLAS; 2],
            scene.brightness,
            false,
        );
        if side.glint {
            mesh.push_item_glint(
                &self.quads,
                [HELD_ATLAS; 2],
                crate::v774_game::entities::glint_slot(),
            );
        }
        let name = item?;
        if self.uploaded[hand].as_deref() == Some(name) {
            return None;
        }
        self.uploaded[hand] = Some(name.to_string());
        Some(HandUpload {
            slot: held_slot,
            size: [sprite.atlas.width, sprite.atlas.height],
            rgba: sprite.atlas.rgba.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use mako_assets::{HeldModel, HeldQuad, Image, ItemDisplay};

    use super::*;

    fn sprite() -> HeldSprite {
        HeldSprite {
            model: HeldModel {
                quads: vec![HeldQuad {
                    corners: [
                        [0.0, 1.0, 0.5],
                        [1.0, 1.0, 0.5],
                        [1.0, 0.0, 0.5],
                        [0.0, 0.0, 0.5],
                    ],
                    uv: [[1.0, 1.0], [17.0, 1.0], [17.0, 17.0], [1.0, 17.0]],
                    normal: [0.0, 0.0, 1.0],
                    tint: 255,
                }],
                block: false,
                frame_turned: false,
                third_person: ItemDisplay::default(),
                first_person: ItemDisplay::default(),
                head: ItemDisplay::default(),
            },
            special: None,
            first_person_left: None,
            contexts: Box::default(),
            atlas: Image {
                width: HELD_ATLAS,
                height: HELD_ATLAS,
                rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
            },
        }
    }

    fn scene(item: Option<&str>) -> HandScene<'_> {
        HandScene {
            main: HandItem {
                name: item,
                lowered: 0.0,
                glint: false,
            },
            off: HandItem::default(),
            left_handed: false,
            skin: (3, SkinModel::Classic),
            invisible: false,
            brightness: 1.0,
            tint: [1.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            bobbing: Bobbing::default(),
            sway: [0.0; 2],
            using: None,
        }
    }

    #[test]
    fn a_swing_runs_six_ticks_and_ends() {
        let mut swing = Swing::default();
        assert_eq!(swing.progress(), 0.0);
        swing.trigger();
        swing.advance(0.15);
        assert!((swing.progress() - 0.5).abs() < 1e-5);
        swing.advance(0.14);
        assert!(swing.progress() < 1.0 && swing.progress() > 0.9);
        swing.advance(0.02);
        assert_eq!(swing.progress(), 0.0);
    }

    #[test]
    fn a_swing_restarts_only_after_its_half() {
        let mut swing = Swing::default();
        swing.trigger();
        swing.advance(0.1);
        swing.trigger();
        assert!((swing.progress() - 0.1 / SWING_SECONDS).abs() < 1e-5);
        swing.advance(0.06);
        swing.trigger();
        assert_eq!(swing.progress(), 0.0);
    }

    #[test]
    fn an_empty_hand_draws_the_arm_with_its_sleeve() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let upload = hand.fill(
            &scene(None),
            [60, 61],
            |_| panic!("nothing to bake"),
            &mut mesh,
        );
        assert!(upload.iter().all(Option::is_none));
        assert_eq!(mesh.quad_count(), 12);
    }

    #[test]
    fn an_invisible_player_shows_no_bare_arm() {
        assert!(!own_skin_hidden(false, false));
        assert!(own_skin_hidden(true, false) && own_skin_hidden(false, true));
        let mut mesh = EntityMeshV774::default();
        let hidden = HandScene {
            invisible: true,
            ..scene(None)
        };
        Hand::default().fill(&hidden, [1, 2], |_| None, &mut mesh);
        assert_eq!(mesh.quad_count(), 0);
    }

    #[test]
    fn a_held_item_replaces_the_arm_and_uploads_its_atlas_once() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let [upload, off] = hand.fill(
            &scene(Some("minecraft:stick")),
            [60, 61],
            |_| Some(sprite()),
            &mut mesh,
        );
        let upload = upload.expect("first upload");
        assert!(off.is_none());
        assert_eq!(upload.slot, 60);
        assert_eq!(upload.size, [HELD_ATLAS; 2]);
        assert_eq!(mesh.quad_count(), 1);
        let again = hand.fill(
            &scene(Some("minecraft:stick")),
            [60, 61],
            |_| panic!("cached"),
            &mut mesh,
        );
        assert!(again.iter().all(Option::is_none));
        assert_eq!(mesh.quad_count(), 1);
    }

    #[test]
    fn an_item_without_a_model_falls_back_to_the_arm() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        hand.fill(
            &scene(Some("minecraft:chest")),
            [60, 61],
            |_| None,
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), 12);
    }

    #[test]
    fn a_new_held_item_bakes_once_and_reuploads_when_swapped_back() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut bakes = 0;
        for item in [
            "minecraft:stick",
            "minecraft:bow",
            "minecraft:stick",
            "minecraft:stick",
        ] {
            hand.fill(
                &scene(Some(item)),
                [60, 61],
                |_| {
                    bakes += 1;
                    Some(sprite())
                },
                &mut mesh,
            );
        }
        assert_eq!(bakes, 2);
    }

    #[test]
    fn a_drawn_bow_and_a_loaded_crossbow_leave_the_other_hand_out() {
        let mut hands = scene(Some("minecraft:bow"));
        hands.off.name = Some("minecraft:torch");
        assert_eq!(only_hand(&hands), None);
        hands.using = Some((false, HandUse::Bow { drawn: 4.0 }));
        assert_eq!(only_hand(&hands), Some(false));
        hands.using = Some((
            true,
            HandUse::Crossbow {
                drawn: 4.0,
                charge: 25.0,
            },
        ));
        assert_eq!(only_hand(&hands), Some(true));
        hands.using = Some((false, HandUse::Block));
        assert_eq!(only_hand(&hands), None);
        hands.main.name = Some("minecraft:crossbow_arrow");
        assert_eq!(only_hand(&hands), Some(false));
    }

    #[test]
    fn an_item_in_use_shows_the_model_its_definition_picks() {
        let crossbow = |drawn| HandUse::Crossbow {
            drawn,
            charge: 25.0,
        };
        for (drawn, model) in [(14.0, "0"), (14.5, "1"), (25.0, "2")] {
            assert_eq!(
                use_model("minecraft:crossbow", crossbow(drawn)),
                Some(format!("minecraft:crossbow_pulling_{model}").as_str())
            );
        }
        let brush = |remaining| use_model("minecraft:brush", HandUse::Brush { remaining });
        assert_eq!(brush(200.0), None);
        assert_eq!(brush(198.0), Some("minecraft:brush_brushing_2"));
        assert_eq!(
            use_model("minecraft:goat_horn", HandUse::Horn),
            Some("minecraft:tooting_goat_horn")
        );
        assert_eq!(use_model("minecraft:apple", HandUse::Horn), None);
    }

    #[test]
    fn a_crossbow_charged_while_the_button_is_held_rests_in_the_off_hand() {
        let mut scene = scene(None);
        scene.off = HandItem {
            glint: false,
            name: Some("minecraft:crossbow_arrow"),
            lowered: 0.0,
        };
        scene.using = Some((
            true,
            HandUse::Crossbow {
                drawn: 30.0,
                charge: 25.0,
            },
        ));
        assert_eq!(side_using(&scene, true), None);
        assert_eq!(only_hand(&scene), Some(true));
        scene.main = scene.off;
        scene.using = scene.using.map(|(_, using)| (false, using));
        assert_eq!(side_using(&scene, false), Some(HandUse::Loaded));
    }

    #[test]
    fn a_skin_change_neither_bakes_nor_uploads_the_held_item() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        hand.fill(
            &scene(Some("minecraft:stick")),
            [60, 61],
            |_| Some(sprite()),
            &mut mesh,
        );
        let mut other = scene(Some("minecraft:stick"));
        other.skin = (9, SkinModel::Slim);
        let again = hand.fill(&other, [60, 61], |_| panic!("cached"), &mut mesh);
        assert!(again.iter().all(Option::is_none));
        // Without an item the new skin slot is used and nothing is baked.
        let mut bare = scene(None);
        bare.skin = (9, SkinModel::Slim);
        let none = hand.fill(&bare, [60, 61], |_| panic!("nothing"), &mut mesh);
        assert!(none.iter().all(Option::is_none));
        assert_eq!(mesh.quad_count(), 12);
    }

    #[test]
    fn the_off_hand_draws_its_item_in_its_own_slot_and_nothing_when_empty() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut scene = scene(Some("minecraft:stick"));
        scene.off = HandItem {
            name: Some("minecraft:torch"),
            lowered: 0.0,
            glint: false,
        };
        let [main, off] = hand.fill(&scene, [60, 61], |_| Some(sprite()), &mut mesh);
        assert_eq!(main.map(|u| u.slot), Some(60));
        assert_eq!(off.map(|u| u.slot), Some(61));
        assert_eq!(mesh.quad_count(), 2);
        scene.off = HandItem::default();
        hand.fill(&scene, [60, 61], |_| Some(sprite()), &mut mesh);
        assert_eq!(mesh.quad_count(), 1);
    }

    #[test]
    fn a_left_handed_player_holds_the_main_item_on_the_left() {
        let middle = |left_handed| {
            let mut hand = Hand::default();
            let mut mesh = EntityMeshV774::default();
            let mut scene = scene(None);
            scene.left_handed = left_handed;
            hand.fill(&scene, [60, 61], |_| None, &mut mesh);
            let corners: Vec<f32> = hand
                .quads
                .iter()
                .flat_map(|quad| quad.corners.map(|corner| corner.x))
                .collect();
            corners.iter().sum::<f32>() / corners.len() as f32
        };
        assert!(middle(false) > 0.2);
        assert!(middle(true) < -0.2);
    }

    #[test]
    fn a_raised_shield_is_baked_as_its_own_model() {
        let mut hand = Hand::default();
        let mut mesh = EntityMeshV774::default();
        let mut scene = scene(Some("minecraft:shield"));
        let mut names = Vec::new();
        hand.fill(
            &scene,
            [60, 61],
            |name| {
                names.push(name.to_string());
                Some(sprite())
            },
            &mut mesh,
        );
        scene.using = Some((false, HandUse::Block));
        hand.fill(
            &scene,
            [60, 61],
            |name| {
                names.push(name.to_string());
                Some(sprite())
            },
            &mut mesh,
        );
        assert_eq!(names, ["minecraft:shield", "minecraft:shield_blocking"]);
    }
}
