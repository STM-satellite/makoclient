use crate::aabb::Aabb;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_world_v774::Entity;

/// The entity data index of the pose.
pub const POSE_DATA_INDEX: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pose {
    #[default]
    Standing,
    Crouching,
    Swimming,
    FallFlying,
    SpinAttack,
    Sleeping,
    Dying,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dimensions {
    pub width: f32,
    pub height: f32,
    pub eye_height: f32,
}

impl Pose {
    pub const fn dimensions(self) -> Dimensions {
        match self {
            Self::Standing => Dimensions {
                width: 0.6,
                height: 1.8,
                eye_height: 1.62,
            },
            Self::Crouching => Dimensions {
                width: 0.6,
                height: 1.5,
                eye_height: 1.27,
            },
            Self::Swimming | Self::FallFlying | Self::SpinAttack => Dimensions {
                width: 0.6,
                height: 0.6,
                eye_height: 0.4,
            },
            Self::Sleeping => Dimensions {
                width: 0.2,
                height: 0.2,
                eye_height: 0.2,
            },
            // A dying player is a small box, but the eye stays where it was.
            Self::Dying => Dimensions {
                width: 0.2,
                height: 0.2,
                eye_height: 1.62,
            },
        }
    }

    /// The pose for an entity data pose id (index 6). Long jumping has no player size of its
    /// own and unknown ids count as standing, so both give `Standing`.
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::FallFlying,
            2 => Self::Sleeping,
            3 => Self::Swimming,
            4 => Self::SpinAttack,
            5 => Self::Crouching,
            7 => Self::Dying,
            _ => Self::Standing,
        }
    }

    /// The entity data pose id (index 6) of this pose.
    pub const fn id(self) -> i32 {
        match self {
            Self::Standing => 0,
            Self::FallFlying => 1,
            Self::Sleeping => 2,
            Self::Swimming => 3,
            Self::SpinAttack => 4,
            Self::Crouching => 5,
            Self::Dying => 7,
        }
    }

    /// The box and eye height times the entity's scale attribute.
    pub fn scaled_dimensions(self, scale: f32) -> Dimensions {
        let dims = self.dimensions();
        Dimensions {
            width: dims.width * scale,
            height: dims.height * scale,
            eye_height: dims.eye_height * scale,
        }
    }

    pub fn aabb_at(self, x: f64, y: f64, z: f64) -> Aabb {
        let dims = self.dimensions();
        Aabb::from_feet(x, y, z, dims.width, dims.height)
    }
}

/// The pose a remote player is in: only the pose entity data (index 6) counts, not the flags
/// byte. A missing or unknown value is standing.
pub fn remote_pose(entity: &Entity) -> Pose {
    match entity.metadata.get(&POSE_DATA_INDEX) {
        Some(EntityDataValue::Pose(id)) => Pose::from_id(*id),
        _ => Pose::Standing,
    }
}

/// Whether an entity type draws and collides like a player: it takes the pose sizes.
pub fn is_posed_player(name: &str) -> bool {
    matches!(name, "minecraft:player" | "minecraft:mannequin")
}

/// A remote player's box and eye height: the pose table times the scale attribute.
pub fn remote_dimensions(entity: &Entity, scale: f32) -> Dimensions {
    remote_pose(entity).scaled_dimensions(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pose_ids_give_the_table_sizes() {
        let sizes = |id| {
            let d = Pose::from_id(id).dimensions();
            (d.width, d.height, d.eye_height)
        };
        assert_eq!(sizes(0), (0.6, 1.8, 1.62));
        assert_eq!(sizes(5), (0.6, 1.5, 1.27));
        for id in [1, 3, 4] {
            assert_eq!(sizes(id), (0.6, 0.6, 0.4), "pose {id}");
        }
        assert_eq!(sizes(2), (0.2, 0.2, 0.2));
        assert_eq!(sizes(7), (0.2, 0.2, 1.62));
        // Long jumping and unknown ids count as standing.
        for id in [6, 8, 99, -1] {
            assert_eq!(sizes(id), (0.6, 1.8, 1.62), "pose {id}");
        }
    }

    fn entity() -> Entity {
        Entity {
            id: 1,
            uuid: 1,
            kind: 0,
            position: [1.0, 64.0, 1.0],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            on_ground: true,
            data: 0,
            passengers: Vec::new(),
            leash_holder: None,
            attributes: Default::default(),
            effects: Default::default(),
            metadata: Default::default(),
            equipment: Default::default(),
            teleports: 0,
            places: 0,
            seatings: 0,
            moves: 0,
            motions: 0,
        }
    }

    #[test]
    fn a_remote_players_pose_comes_from_index_6_not_the_flags_byte() {
        let mut entity = entity();
        assert_eq!(remote_pose(&entity), Pose::Standing);
        // The crouching bit of the flags byte does nothing by itself.
        entity.metadata.insert(0, EntityDataValue::Byte(0x02));
        assert_eq!(remote_pose(&entity), Pose::Standing);
        entity
            .metadata
            .insert(POSE_DATA_INDEX, EntityDataValue::Pose(3));
        assert_eq!(remote_pose(&entity), Pose::Swimming);
        assert_eq!(remote_dimensions(&entity, 1.0).height, 0.6);
        entity
            .metadata
            .insert(POSE_DATA_INDEX, EntityDataValue::Pose(6));
        assert_eq!(remote_pose(&entity), Pose::Standing);
    }

    #[test]
    fn scale_multiplies_the_box_and_the_eye() {
        let d = Pose::Crouching.scaled_dimensions(2.0);
        assert_eq!((d.width, d.height, d.eye_height), (1.2, 3.0, 2.54));
    }
}
