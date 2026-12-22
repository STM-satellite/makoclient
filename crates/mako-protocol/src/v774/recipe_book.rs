//! The recipe book packets. Ids and layouts follow minecraft-data
//! `pc/1.21.11`.

use std::io::Read;

use super::configuration::whole_body;
use super::containers::SlotDisplay;
use super::hud::{read_opt_plus_one, write_opt_plus_one};
use super::slot::HolderSet;
use super::{read_count, write_count};
use crate::codec::{
    read_bool, read_f32, read_u8, read_var_int, write_bool, write_f32, write_u8, write_var_int,
};
use crate::error::{Error, Result};
use crate::packet::Packet;

/// The categories of `RecipeBookAdd`, in wire order.
pub const CATEGORY_CRAFTING_BUILDING: i32 = 0;
pub const CATEGORY_CRAFTING_REDSTONE: i32 = 1;
pub const CATEGORY_CRAFTING_EQUIPMENT: i32 = 2;
pub const CATEGORY_CRAFTING_MISC: i32 = 3;
pub const CATEGORY_FURNACE_FOOD: i32 = 4;
pub const CATEGORY_FURNACE_BLOCKS: i32 = 5;
pub const CATEGORY_FURNACE_MISC: i32 = 6;
pub const CATEGORY_BLAST_FURNACE_BLOCKS: i32 = 7;
pub const CATEGORY_BLAST_FURNACE_MISC: i32 = 8;
pub const CATEGORY_SMOKER_FOOD: i32 = 9;
pub const CATEGORY_STONECUTTER: i32 = 10;

pub const FLAG_NOTIFICATION: u8 = 1;
pub const FLAG_HIGHLIGHT: u8 = 2;

/// The book ids of `RecipeBookChange`.
pub const BOOK_CRAFTING: i32 = 0;
pub const BOOK_FURNACE: i32 = 1;
pub const BOOK_BLAST_FURNACE: i32 = 2;
pub const BOOK_SMOKER: i32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum RecipeDisplay {
    Shapeless {
        ingredients: Vec<SlotDisplay>,
        result: SlotDisplay,
        station: SlotDisplay,
    },
    Shaped {
        width: i32,
        height: i32,
        ingredients: Vec<SlotDisplay>,
        result: SlotDisplay,
        station: SlotDisplay,
    },
    Furnace {
        ingredient: SlotDisplay,
        fuel: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
        duration: i32,
        experience: f32,
    },
    Stonecutter {
        ingredient: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
    },
    Smithing {
        template: SlotDisplay,
        base: SlotDisplay,
        addition: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
    },
}

fn read_displays(r: &mut &[u8]) -> Result<Vec<SlotDisplay>> {
    let count = read_count(r, 1)?;
    let mut all = Vec::with_capacity(count.min(16));
    for _ in 0..count {
        all.push(SlotDisplay::read(r)?);
    }
    Ok(all)
}

fn write_displays(out: &mut Vec<u8>, all: &[SlotDisplay]) -> Result<()> {
    write_count(out, all.len())?;
    all.iter().try_for_each(|display| display.write(out))
}

impl RecipeDisplay {
    pub fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(match read_var_int(r)? {
            0 => Self::Shapeless {
                ingredients: read_displays(r)?,
                result: SlotDisplay::read(r)?,
                station: SlotDisplay::read(r)?,
            },
            1 => Self::Shaped {
                width: read_var_int(r)?,
                height: read_var_int(r)?,
                ingredients: read_displays(r)?,
                result: SlotDisplay::read(r)?,
                station: SlotDisplay::read(r)?,
            },
            2 => Self::Furnace {
                ingredient: SlotDisplay::read(r)?,
                fuel: SlotDisplay::read(r)?,
                result: SlotDisplay::read(r)?,
                station: SlotDisplay::read(r)?,
                duration: read_var_int(r)?,
                experience: read_f32(r)?,
            },
            3 => Self::Stonecutter {
                ingredient: SlotDisplay::read(r)?,
                result: SlotDisplay::read(r)?,
                station: SlotDisplay::read(r)?,
            },
            4 => Self::Smithing {
                template: SlotDisplay::read(r)?,
                base: SlotDisplay::read(r)?,
                addition: SlotDisplay::read(r)?,
                result: SlotDisplay::read(r)?,
                station: SlotDisplay::read(r)?,
            },
            other => {
                return Err(Error::InvalidAction {
                    what: "recipe display",
                    value: other,
                });
            }
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::Shapeless {
                ingredients,
                result,
                station,
            } => {
                write_var_int(out, 0);
                write_displays(out, ingredients)?;
                result.write(out)?;
                station.write(out)
            }
            Self::Shaped {
                width,
                height,
                ingredients,
                result,
                station,
            } => {
                write_var_int(out, 1);
                write_var_int(out, *width);
                write_var_int(out, *height);
                write_displays(out, ingredients)?;
                result.write(out)?;
                station.write(out)
            }
            Self::Furnace {
                ingredient,
                fuel,
                result,
                station,
                duration,
                experience,
            } => {
                write_var_int(out, 2);
                ingredient.write(out)?;
                fuel.write(out)?;
                result.write(out)?;
                station.write(out)?;
                write_var_int(out, *duration);
                write_f32(out, *experience);
                Ok(())
            }
            Self::Stonecutter {
                ingredient,
                result,
                station,
            } => {
                write_var_int(out, 3);
                ingredient.write(out)?;
                result.write(out)?;
                station.write(out)
            }
            Self::Smithing {
                template,
                base,
                addition,
                result,
                station,
            } => {
                write_var_int(out, 4);
                template.write(out)?;
                base.write(out)?;
                addition.write(out)?;
                result.write(out)?;
                station.write(out)
            }
        }
    }

    pub fn result(&self) -> &SlotDisplay {
        match self {
            Self::Shapeless { result, .. }
            | Self::Shaped { result, .. }
            | Self::Furnace { result, .. }
            | Self::Stonecutter { result, .. }
            | Self::Smithing { result, .. } => result,
        }
    }

    pub fn station(&self) -> &SlotDisplay {
        match self {
            Self::Shapeless { station, .. }
            | Self::Shaped { station, .. }
            | Self::Furnace { station, .. }
            | Self::Stonecutter { station, .. }
            | Self::Smithing { station, .. } => station,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecipeBookEntry {
    pub display_id: i32,
    pub display: RecipeDisplay,
    pub group: Option<i32>,
    pub category: i32,
    /// The item sets the recipe needs, one per ingredient; the client counts
    /// them against the player's items to tell craftable recipes.
    pub requirements: Option<Vec<HolderSet>>,
    pub flags: u8,
}

impl RecipeBookEntry {
    fn read(r: &mut &[u8]) -> Result<Self> {
        let display_id = read_var_int(r)?;
        let display = RecipeDisplay::read(r)?;
        let group = read_opt_plus_one(r)?;
        let category = read_var_int(r)?;
        let requirements = if read_bool(r)? {
            let count = read_count(r, 1)?;
            let mut sets = Vec::with_capacity(count.min(16));
            for _ in 0..count {
                sets.push(HolderSet::read(r)?);
            }
            Some(sets)
        } else {
            None
        };
        Ok(Self {
            display_id,
            display,
            group,
            category,
            requirements,
            flags: read_u8(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.display_id);
        self.display.write(out)?;
        write_opt_plus_one(out, self.group)?;
        write_var_int(out, self.category);
        write_bool(out, self.requirements.is_some());
        if let Some(sets) = &self.requirements {
            write_count(out, sets.len())?;
            sets.iter().try_for_each(|set| set.write(out))?;
        }
        write_u8(out, self.flags);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BookSetting {
    pub open: bool,
    pub filtering: bool,
}

pub mod clientbound {
    use super::*;

    /// Recipe Book Add: recipes the player knows. `replace` drops the old
    /// list first.
    #[derive(Debug, Clone, PartialEq)]
    pub struct RecipeBookAdd {
        pub entries: Vec<RecipeBookEntry>,
        pub replace: bool,
    }

    impl Packet for RecipeBookAdd {
        const ID: i32 = 0x48;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_count(out, self.entries.len())?;
            self.entries.iter().try_for_each(|entry| entry.write(out))?;
            write_bool(out, self.replace);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                // An entry is far longer than a byte, but a byte bounds the count.
                let count = read_count(s, 1)?;
                let mut entries = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    entries.push(RecipeBookEntry::read(s)?);
                }
                Ok(Self {
                    entries,
                    replace: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RecipeBookRemove {
        pub display_ids: Vec<i32>,
    }

    impl Packet for RecipeBookRemove {
        const ID: i32 = 0x49;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_count(out, self.display_ids.len())?;
            self.display_ids
                .iter()
                .for_each(|&id| write_var_int(out, id));
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let count = read_count(s, 1)?;
                let mut display_ids = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    display_ids.push(read_var_int(s)?);
                }
                Ok(Self { display_ids })
            })
        }
    }

    /// Recipe Book Settings: crafting, furnace, blast furnace and smoker.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct RecipeBookSettings {
        pub books: [BookSetting; 4],
    }

    impl Packet for RecipeBookSettings {
        const ID: i32 = 0x4a;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            for book in &self.books {
                write_bool(out, book.open);
                write_bool(out, book.filtering);
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let mut books = [BookSetting::default(); 4];
                for book in &mut books {
                    book.open = read_bool(s)?;
                    book.filtering = read_bool(s)?;
                }
                Ok(Self { books })
            })
        }
    }

    /// Place Ghost Recipe: the server could not fill the grid, so the client
    /// shows the recipe as faint items.
    #[derive(Debug, Clone, PartialEq)]
    pub struct PlaceGhostRecipe {
        pub container_id: i32,
        pub display: RecipeDisplay,
    }

    impl Packet for PlaceGhostRecipe {
        const ID: i32 = 0x3d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            self.display.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    display: RecipeDisplay::read(s)?,
                })
            })
        }
    }
}

pub mod serverbound {
    use super::*;

    /// Change Recipe Book Settings: one book's open and filter state.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ChangeRecipeBookSettings {
        pub book: i32,
        pub open: bool,
        pub filtering: bool,
    }

    impl Packet for ChangeRecipeBookSettings {
        const ID: i32 = 0x2d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.book);
            write_bool(out, self.open);
            write_bool(out, self.filtering);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    book: read_var_int(s)?,
                    open: read_bool(s)?,
                    filtering: read_bool(s)?,
                })
            })
        }
    }

    /// Set Seen Recipe: the player has looked at a recipe.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SeenRecipe {
        pub display_id: i32,
    }

    impl Packet for SeenRecipe {
        const ID: i32 = 0x2e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.display_id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    display_id: read_var_int(s)?,
                })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::clientbound::*;
    use super::serverbound::*;
    use super::*;
    use crate::v774::slot::Slot;

    fn shaped() -> RecipeDisplay {
        RecipeDisplay::Shaped {
            width: 2,
            height: 1,
            ingredients: vec![
                SlotDisplay::Tag("minecraft:planks".into()),
                SlotDisplay::Composite(vec![SlotDisplay::Item(4), SlotDisplay::Empty]),
            ],
            result: SlotDisplay::ItemStack(Slot {
                count: 4,
                item_id: 9,
                ..Slot::empty()
            }),
            station: SlotDisplay::Item(3),
        }
    }

    #[test]
    fn every_display_kind_round_trips() {
        let all = [
            shaped(),
            RecipeDisplay::Shapeless {
                ingredients: vec![SlotDisplay::Item(1), SlotDisplay::Item(2)],
                result: SlotDisplay::Item(5),
                station: SlotDisplay::Empty,
            },
            RecipeDisplay::Furnace {
                ingredient: SlotDisplay::Item(1),
                fuel: SlotDisplay::AnyFuel,
                result: SlotDisplay::Item(2),
                station: SlotDisplay::Item(3),
                duration: 200,
                experience: 0.35,
            },
            RecipeDisplay::Stonecutter {
                ingredient: SlotDisplay::Item(1),
                result: SlotDisplay::Item(2),
                station: SlotDisplay::Item(3),
            },
            RecipeDisplay::Smithing {
                template: SlotDisplay::Item(1),
                base: SlotDisplay::Item(2),
                addition: SlotDisplay::Item(3),
                result: SlotDisplay::Item(4),
                station: SlotDisplay::Item(5),
            },
        ];
        for display in all {
            let packet = PlaceGhostRecipe {
                container_id: 7,
                display,
            };
            assert_eq!(
                PlaceGhostRecipe::decode(&packet.encode().unwrap()).unwrap(),
                packet
            );
        }
    }

    #[test]
    fn the_book_add_packet_round_trips() {
        let packet = RecipeBookAdd {
            entries: vec![
                RecipeBookEntry {
                    display_id: 0,
                    display: shaped(),
                    group: Some(3),
                    category: CATEGORY_CRAFTING_MISC,
                    requirements: Some(vec![
                        HolderSet::Tag("minecraft:planks".into()),
                        HolderSet::Ids(vec![4, 5]),
                    ]),
                    flags: FLAG_NOTIFICATION | FLAG_HIGHLIGHT,
                },
                RecipeBookEntry {
                    display_id: 1,
                    display: shaped(),
                    group: None,
                    category: CATEGORY_CRAFTING_EQUIPMENT,
                    requirements: None,
                    flags: 0,
                },
            ],
            replace: true,
        };
        assert_eq!(
            RecipeBookAdd::decode(&packet.encode().unwrap()).unwrap(),
            packet
        );
    }

    #[test]
    fn the_small_packets_round_trip() {
        let remove = RecipeBookRemove {
            display_ids: vec![1, 300, 70000],
        };
        assert_eq!(
            RecipeBookRemove::decode(&remove.encode().unwrap()).unwrap(),
            remove
        );
        let mut settings = RecipeBookSettings::default();
        settings.books[BOOK_SMOKER as usize] = BookSetting {
            open: true,
            filtering: true,
        };
        assert_eq!(
            RecipeBookSettings::decode(&settings.encode().unwrap()).unwrap(),
            settings
        );
        let change = ChangeRecipeBookSettings {
            book: BOOK_CRAFTING,
            open: true,
            filtering: false,
        };
        assert_eq!(
            ChangeRecipeBookSettings::decode(&change.encode().unwrap()).unwrap(),
            change
        );
        let seen = SeenRecipe { display_id: 12 };
        assert_eq!(SeenRecipe::decode(&seen.encode().unwrap()).unwrap(), seen);
    }

    #[test]
    fn hostile_input_is_refused() {
        let mut body = Vec::new();
        write_var_int(&mut body, RecipeBookAdd::ID);
        write_var_int(&mut body, 1_000_000);
        assert!(RecipeBookAdd::decode(&body).is_err());
        let mut body = Vec::new();
        write_var_int(&mut body, PlaceGhostRecipe::ID);
        write_var_int(&mut body, 1);
        write_var_int(&mut body, 9);
        assert!(PlaceGhostRecipe::decode(&body).is_err());
    }
}
