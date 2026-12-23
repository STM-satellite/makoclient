use mako_protocol::v774::entities::clientbound::{
    ACTION_ADD_PLAYER, ACTION_UPDATE_DISPLAY_NAME, ACTION_UPDATE_GAME_MODE, ACTION_UPDATE_HAT,
    ACTION_UPDATE_LATENCY, ACTION_UPDATE_LIST_ORDER, ACTION_UPDATE_LISTED, AttachEntity,
    MoveEntityPos, MoveEntityPosRot, MoveEntityRot, MoveMinecart, PlayerInfoRemove,
    PlayerInfoUpdate, RemoveEntities, RemoveMobEffect, RotateHead, SetEntityMotion, SetPassengers,
    SpawnEntity, SyncEntityPosition, TeleportEntity, UpdateAttributes, UpdateMobEffect,
};
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::clientbound::SetEquipment;
use rustc_hash::FxHashMap;

use crate::registry::RegistryLookups;

const REL_X: u32 = 1 << 0;
const REL_Y: u32 = 1 << 1;
const REL_Z: u32 = 1 << 2;
const REL_YAW: u32 = 1 << 3;
const REL_PITCH: u32 = 1 << 4;
const REL_DX: u32 = 1 << 5;
const REL_DY: u32 = 1 << 6;
const REL_DZ: u32 = 1 << 7;

/// A relative move: the client rounds where it thinks the entity is to 1/4096 of a block and
/// adds the packet's delta to that (`pig_walk`: 5.9 and a delta of 2458 give 6.5, not 6.5001).
fn moved(position: [f64; 3], dx: i16, dy: i16, dz: i16) -> [f64; 3] {
    let step = |p: f64, d: i16| ((p * 4096.0 + 0.5).floor() + f64::from(d)) / 4096.0;
    [
        step(position[0], dx),
        step(position[1], dy),
        step(position[2], dz),
    ]
}

fn byte_angle(b: i8) -> f32 {
    f32::from(b) * (360.0 / 256.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeInstance {
    pub base: f64,
    pub modifiers: FxHashMap<String, (f64, i8)>,
}

impl AttributeInstance {
    pub fn value(&self) -> f64 {
        let mut d0 = self.base;
        for &(amount, op) in self.modifiers.values() {
            if op == 0 {
                d0 += amount;
            }
        }
        let mut d1 = d0;
        for &(amount, op) in self.modifiers.values() {
            if op == 1 {
                d1 += d0 * amount;
            }
        }
        for &(amount, op) in self.modifiers.values() {
            if op == 2 {
                d1 *= 1.0 + amount;
            }
        }
        d1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobEffect {
    pub amplifier: i32,
    pub duration: i32,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub id: i32,
    pub uuid: u128,
    pub kind: i32,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
    pub on_ground: bool,
    pub data: i32,
    pub passengers: Vec<i32>,
    /// The entity that holds this one's lead.
    pub leash_holder: Option<i32>,
    pub attributes: FxHashMap<i32, AttributeInstance>,
    pub effects: FxHashMap<i32, MobEffect>,
    pub metadata: FxHashMap<u8, EntityDataValue>,
    pub equipment: FxHashMap<u8, Slot>,
    /// How many teleports this entity has had: a teleport moves it without making it walk.
    pub teleports: u32,
    /// How many position or turn packets this entity has had: each one starts a new walk.
    pub moves: u32,
    /// How many move, turn and place packets it has had, with riders or without: a vehicle
    /// starts a new walk at each.
    pub places: u32,
    /// How many times the server has set this entity's motion.
    pub motions: u32,
    /// How many times the server has listed who sits on it.
    pub seatings: u32,
}

impl Entity {
    fn count_move(&mut self) {
        self.places = self.places.wrapping_add(1);
        if self.passengers.is_empty() {
            self.moves = self.moves.wrapping_add(1);
        }
    }

    pub fn is_invisible(&self) -> bool {
        matches!(self.metadata.get(&0), Some(EntityDataValue::Byte(flags)) if flags & 0x20 != 0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct EntityStore {
    entities: FxHashMap<i32, Entity>,
}

impl EntityStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(&mut self, p: &SpawnEntity) {
        self.entities.insert(
            p.entity_id,
            Entity {
                id: p.entity_id,
                uuid: p.uuid,
                kind: p.kind,
                position: p.position,
                velocity: p.velocity.0,
                yaw: byte_angle(p.yaw),
                pitch: byte_angle(p.pitch),
                head_yaw: byte_angle(p.head_yaw),
                on_ground: false,
                data: p.data,
                passengers: Vec::new(),
                leash_holder: None,
                attributes: FxHashMap::default(),
                effects: FxHashMap::default(),
                metadata: FxHashMap::default(),
                equipment: FxHashMap::default(),
                teleports: 0,
                moves: 0,
                motions: 0,
                places: 0,
                seatings: 0,
            },
        );
    }

    pub fn remove(&mut self, p: &RemoveEntities) -> usize {
        let mut removed = 0;
        for id in &p.entity_ids {
            if self.entities.remove(id).is_some() {
                removed += 1;
            }
        }
        removed
    }

    pub fn move_rel(&mut self, p: &MoveEntityPos) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.position = moved(e.position, p.dx, p.dy, p.dz);
        e.on_ground = p.on_ground;
        e.count_move();
        true
    }

    pub fn move_rel_rot(&mut self, p: &MoveEntityPosRot) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.position = moved(e.position, p.dx, p.dy, p.dz);
        e.yaw = byte_angle(p.yaw);
        e.pitch = byte_angle(p.pitch);
        e.on_ground = p.on_ground;
        e.count_move();
        true
    }

    pub fn rotate(&mut self, p: &MoveEntityRot) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.yaw = byte_angle(p.yaw);
        e.pitch = byte_angle(p.pitch);
        e.on_ground = p.on_ground;
        e.count_move();
        true
    }

    pub fn rotate_head(&mut self, p: &RotateHead) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.head_yaw = byte_angle(p.head_yaw);
        true
    }

    pub fn sync_position(&mut self, p: &SyncEntityPosition) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.position = p.position;
        e.yaw = p.yaw;
        e.pitch = p.pitch;
        e.on_ground = p.on_ground;
        e.count_move();
        true
    }

    pub fn teleport(&mut self, p: &TeleportEntity) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        let apply = |bit: u32, current: f64, incoming: f64| {
            if p.relative & bit != 0 {
                current + incoming
            } else {
                incoming
            }
        };
        e.position = [
            apply(REL_X, e.position[0], p.position[0]),
            apply(REL_Y, e.position[1], p.position[1]),
            apply(REL_Z, e.position[2], p.position[2]),
        ];
        e.velocity = [
            apply(REL_DX, e.velocity[0], p.motion[0]),
            apply(REL_DY, e.velocity[1], p.motion[1]),
            apply(REL_DZ, e.velocity[2], p.motion[2]),
        ];
        e.yaw = if p.relative & REL_YAW != 0 {
            e.yaw + p.yaw
        } else {
            p.yaw
        };
        e.pitch = if p.relative & REL_PITCH != 0 {
            e.pitch + p.pitch
        } else {
            p.pitch
        };
        e.on_ground = p.on_ground;
        e.teleports = e.teleports.wrapping_add(1);
        e.count_move();
        e.motions = e.motions.wrapping_add(1);
        true
    }

    pub fn move_minecart(&mut self, p: &MoveMinecart) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        let Some(step) = p.steps.last() else {
            return true;
        };
        e.position = [
            f64::from(step.position[0]),
            f64::from(step.position[1]),
            f64::from(step.position[2]),
        ];
        e.velocity = [
            f64::from(step.velocity[0]),
            f64::from(step.velocity[1]),
            f64::from(step.velocity[2]),
        ];
        e.yaw = step.yaw;
        e.pitch = step.pitch;
        e.count_move();
        e.motions = e.motions.wrapping_add(1);
        true
    }

    pub fn set_velocity(&mut self, p: &SetEntityMotion) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.velocity = p.velocity.0;
        e.motions = e.motions.wrapping_add(1);
        true
    }

    /// Puts an entity the local player moves itself (the boat it steers) where it went.
    pub fn place(&mut self, id: i32, position: [f64; 3], yaw: f32) -> bool {
        let Some(e) = self.entities.get_mut(&id) else {
            return false;
        };
        e.position = position;
        e.yaw = yaw;
        true
    }

    /// Set Entity Link: a holder id that is not above zero takes the lead off.
    pub fn attach(&mut self, p: &AttachEntity) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.leash_holder = (p.holder_id > 0).then_some(p.holder_id);
        true
    }

    pub fn set_passengers(&mut self, p: &SetPassengers) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.passengers = p.passengers.clone();
        e.seatings = e.seatings.wrapping_add(1);
        true
    }

    pub fn update_attributes(&mut self, p: &UpdateAttributes) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        for attr in &p.attributes {
            let mut modifiers = FxHashMap::default();
            for m in &attr.modifiers {
                modifiers.insert(m.id.clone(), (m.amount, m.operation));
            }
            e.attributes.insert(
                attr.id,
                AttributeInstance {
                    base: attr.base,
                    modifiers,
                },
            );
        }
        true
    }

    pub fn update_effect(&mut self, p: &UpdateMobEffect) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.effects.insert(
            p.effect_id,
            MobEffect {
                amplifier: p.amplifier,
                duration: p.duration,
                flags: p.flags,
            },
        );
        true
    }

    pub fn remove_effect(&mut self, p: &RemoveMobEffect) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        e.effects.remove(&p.effect_id).is_some()
    }

    pub fn apply_metadata(&mut self, p: &SetEntityData) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        for entry in &p.entries {
            e.metadata.insert(entry.index, entry.value.clone());
        }
        true
    }

    pub fn apply_equipment(&mut self, p: &SetEquipment) -> bool {
        let Some(e) = self.entities.get_mut(&p.entity_id) else {
            return false;
        };
        for (slot, item) in &p.slots {
            e.equipment.insert(*slot, item.clone());
        }
        true
    }

    pub fn get_mut(&mut self, id: i32) -> Option<&mut Entity> {
        self.entities.get_mut(&id)
    }

    pub fn get(&self, id: i32) -> Option<&Entity> {
        self.entities.get(&id)
    }

    pub fn entity_name<'a>(&self, lookups: &'a RegistryLookups, id: i32) -> Option<&'a str> {
        lookups.entity_type_name(self.entities.get(&id)?.kind)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entity> {
        self.entities.values()
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn clear(&mut self) {
        self.entities.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerInfo {
    pub uuid: u128,
    pub name: String,
    pub properties: Vec<ProfileProperty>,
    pub game_mode: i32,
    pub listed: bool,
    pub latency: i32,
    pub display_name: Option<Nbt>,
    pub list_order: i32,
    pub show_hat: bool,
}

impl PlayerInfo {
    fn new(uuid: u128) -> Self {
        Self {
            uuid,
            name: String::new(),
            properties: Vec::new(),
            game_mode: 0,
            listed: false,
            latency: 0,
            display_name: None,
            list_order: 0,
            show_hat: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlayerList {
    players: FxHashMap<u128, PlayerInfo>,
    generation: u64,
}

impl PlayerList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.players.values().map(|info| info.name.as_str())
    }

    /// Changes with every add, update or remove, so the tab list can keep its
    /// layout until the list really changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn apply_update(&mut self, p: &PlayerInfoUpdate) {
        self.generation = self.generation.wrapping_add(1);
        for entry in &p.entries {
            let info = if p.actions & ACTION_ADD_PLAYER != 0 {
                self.players
                    .entry(entry.uuid)
                    .or_insert_with(|| PlayerInfo::new(entry.uuid))
            } else {
                let Some(info) = self.players.get_mut(&entry.uuid) else {
                    continue;
                };
                info
            };
            if p.actions & ACTION_ADD_PLAYER != 0 {
                if let Some(name) = &entry.name {
                    info.name = name.clone();
                }
                info.properties = entry.properties.clone();
            }
            if p.actions & ACTION_UPDATE_GAME_MODE != 0
                && let Some(gm) = entry.game_mode
            {
                info.game_mode = gm;
            }
            if p.actions & ACTION_UPDATE_LISTED != 0
                && let Some(listed) = entry.listed
            {
                info.listed = listed;
            }
            if p.actions & ACTION_UPDATE_LATENCY != 0
                && let Some(latency) = entry.latency
            {
                info.latency = latency;
            }
            if p.actions & ACTION_UPDATE_DISPLAY_NAME != 0
                && let Some(display) = &entry.display_name
            {
                info.display_name = display.clone();
            }
            if p.actions & ACTION_UPDATE_LIST_ORDER != 0
                && let Some(order) = entry.list_order
            {
                info.list_order = order;
            }
            if p.actions & ACTION_UPDATE_HAT != 0
                && let Some(hat) = entry.show_hat
            {
                info.show_hat = hat;
            }
        }
    }

    pub fn apply_remove(&mut self, p: &PlayerInfoRemove) -> usize {
        self.generation = self.generation.wrapping_add(1);
        let mut removed = 0;
        for uuid in &p.players {
            if self.players.remove(uuid).is_some() {
                removed += 1;
            }
        }
        removed
    }

    pub fn get(&self, uuid: u128) -> Option<&PlayerInfo> {
        self.players.get(&uuid)
    }

    pub fn iter(&self) -> impl Iterator<Item = &PlayerInfo> {
        self.players.values()
    }

    pub fn len(&self) -> usize {
        self.players.len()
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.players.clear();
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::{
        AttributeModifier, EntityAttribute, MinecartStep, PlayerInfoEntry,
    };

    use crate::{Dimension, World};

    use super::*;

    #[test]
    fn entity_store_tracks_spawn_moves_teleports_passengers_attributes_and_effects() {
        let mut store = EntityStore::new();
        store.spawn(&SpawnEntity {
            entity_id: 10,
            uuid: 0xabcd,
            kind: 55,
            position: [1.0, 64.0, -2.0],
            velocity: LpVec3([0.0, 0.5, 0.0]),
            pitch: 0,
            yaw: 64,
            head_yaw: -64,
            data: 3,
        });
        assert_eq!(store.len(), 1);
        assert_eq!(store.get(10).unwrap().yaw, 90.0);
        assert_eq!(store.get(10).unwrap().head_yaw, -90.0);

        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 10,
            dx: 4096,
            dy: -2048,
            dz: 0,
            on_ground: true,
        }));
        assert_eq!(store.get(10).unwrap().position, [2.0, 63.5, -2.0]);
        assert!(store.get(10).unwrap().on_ground);

        assert!(store.teleport(&TeleportEntity {
            entity_id: 10,
            position: [1.5, 100.0, 0.5],
            motion: [0.1, 0.0, 0.0],
            yaw: 15.0,
            pitch: -10.0,
            relative: REL_X | REL_YAW,
            on_ground: false,
        }));
        let ent = store.get(10).unwrap();
        assert_eq!(ent.position, [3.5, 100.0, 0.5]);
        assert_eq!(ent.yaw, 105.0);
        assert_eq!(ent.pitch, -10.0);
        assert_eq!(ent.velocity, [0.1, 0.0, 0.0]);

        assert!(store.set_velocity(&SetEntityMotion {
            entity_id: 10,
            velocity: LpVec3([0.0, -0.25, 0.25]),
        }));
        assert_eq!(store.get(10).unwrap().velocity, [0.0, -0.25, 0.25]);

        assert!(store.set_passengers(&SetPassengers {
            entity_id: 10,
            passengers: vec![11, 12],
        }));
        assert_eq!(store.get(10).unwrap().passengers, [11, 12]);

        assert!(store.update_attributes(&UpdateAttributes {
            entity_id: 10,
            attributes: vec![EntityAttribute {
                id: 22,
                base: 0.1,
                modifiers: vec![
                    AttributeModifier {
                        id: "a".into(),
                        amount: 0.1,
                        operation: 0,
                    },
                    AttributeModifier {
                        id: "b".into(),
                        amount: 0.5,
                        operation: 1,
                    },
                    AttributeModifier {
                        id: "c".into(),
                        amount: 0.3,
                        operation: 2,
                    },
                ],
            }],
        }));
        let speed = store.get(10).unwrap().attributes[&22].value();
        assert!((speed - 0.39).abs() < 1e-12, "{speed}");

        assert!(store.update_effect(&UpdateMobEffect {
            entity_id: 10,
            effect_id: 1,
            amplifier: 1,
            duration: 200,
            flags: 2,
        }));
        assert_eq!(store.get(10).unwrap().effects[&1].amplifier, 1);
        assert!(store.remove_effect(&RemoveMobEffect {
            entity_id: 10,
            effect_id: 1,
        }));
        assert!(!store.get(10).unwrap().effects.contains_key(&1));

        assert!(store.apply_metadata(&SetEntityData {
            entity_id: 10,
            entries: vec![mako_protocol::v774::metadata::EntityDataEntry {
                index: 9,
                value: EntityDataValue::Float(20.0),
            }],
        }));
        assert_eq!(
            store.get(10).unwrap().metadata.get(&9),
            Some(&EntityDataValue::Float(20.0))
        );
        assert!(!store.apply_metadata(&SetEntityData {
            entity_id: 999,
            entries: Vec::new(),
        }));

        let helm = Slot {
            count: 1,
            item_id: 310,
            added: Vec::new(),
            removed: Vec::new(),
        };
        assert!(store.apply_equipment(&SetEquipment {
            entity_id: 10,
            slots: vec![(5, helm.clone())],
        }));
        assert_eq!(store.get(10).unwrap().equipment.get(&5), Some(&helm));
        assert!(!store.apply_equipment(&SetEquipment {
            entity_id: 999,
            slots: vec![(0, Slot::empty())],
        }));

        assert!(store.move_minecart(&MoveMinecart {
            entity_id: 10,
            steps: vec![
                MinecartStep {
                    position: [0.0, 64.0, 0.0],
                    velocity: [0.0; 3],
                    yaw: 0.0,
                    pitch: 0.0,
                    weight: 1.0,
                },
                MinecartStep {
                    position: [4.0, 64.0, -1.0],
                    velocity: [1.0, 0.0, 0.0],
                    yaw: 90.0,
                    pitch: -5.0,
                    weight: 0.5,
                },
            ],
        }));
        let cart = store.get(10).unwrap();
        assert_eq!(cart.position, [4.0, 64.0, -1.0]);
        assert_eq!(cart.velocity, [1.0, 0.0, 0.0]);
        assert_eq!(cart.yaw, 90.0);
        assert!(store.move_minecart(&MoveMinecart {
            entity_id: 10,
            steps: Vec::new(),
        }));
        assert!(!store.move_minecart(&MoveMinecart {
            entity_id: 999,
            steps: Vec::new(),
        }));

        assert_eq!(
            store.remove(&RemoveEntities {
                entity_ids: vec![10, 99]
            }),
            1
        );
        assert!(store.is_empty());
    }

    #[test]
    fn player_list_tracks_adds_partial_updates_and_reset_keeps_players() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.entities.spawn(&SpawnEntity {
            entity_id: 5,
            uuid: 1,
            kind: 1,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER | ACTION_UPDATE_LISTED,
            entries: vec![PlayerInfoEntry {
                uuid: 100,
                name: Some("Steve".into()),
                properties: vec![ProfileProperty {
                    name: "textures".into(),
                    value: "v".into(),
                    signature: None,
                }],
                listed: Some(true),
                ..PlayerInfoEntry::default()
            }],
        });
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_UPDATE_LATENCY | ACTION_UPDATE_LIST_ORDER | ACTION_UPDATE_DISPLAY_NAME,
            entries: vec![
                PlayerInfoEntry {
                    uuid: 100,
                    latency: Some(42),
                    list_order: Some(7),
                    display_name: Some(Some(Nbt::String("King".into()))),
                    ..PlayerInfoEntry::default()
                },
                PlayerInfoEntry {
                    uuid: 999,
                    latency: Some(10),
                    ..PlayerInfoEntry::default()
                },
            ],
        });
        assert_eq!(world.players.len(), 1);
        let before_remove = world.players.generation();
        assert_ne!(before_remove, 0);
        let steve = world.players.get(100).unwrap();
        assert_eq!(steve.name, "Steve");
        assert!(steve.listed);
        assert_eq!(steve.latency, 42);
        assert_eq!(steve.list_order, 7);
        assert_eq!(steve.display_name, Some(Nbt::String("King".into())));

        world.reset(Dimension::NETHER);
        assert!(world.entities.is_empty());
        assert_eq!(world.players.len(), 1);

        assert_eq!(
            world.players.apply_remove(&PlayerInfoRemove {
                players: vec![100, 200]
            }),
            1
        );
        assert!(world.players.is_empty());
        assert_ne!(world.players.generation(), before_remove);
    }
}
