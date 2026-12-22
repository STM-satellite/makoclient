//! The survival rules of the 1.8.9 game, kept apart from the client so that a change to the
//! menus, HUD or renderer does not recompile them: vitals, drops, food, experience, enchanting,
//! mobs and the block ticks.

pub mod block_ticks;
mod entity_event;
mod java_random;
pub mod mobs;
pub mod survival;
pub mod table_books;

pub use entity_event::EntityEvent;
pub use java_random::JavaRandom;
