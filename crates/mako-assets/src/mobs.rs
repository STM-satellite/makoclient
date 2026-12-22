use rayon::prelude::*;

use crate::{Image, VersionJar, decode_png};

pub const MOB_AREA_WIDTH: u32 = 1024;
pub const MOB_AREA_HEIGHT: u32 = 2048;
pub const GLINT_SIZE: u32 = 64;
const MAP_BACKGROUND_TEXTURE: &str = "assets/minecraft/textures/map/map_background.png";
const MAP_ICONS_TEXTURE: &str = "assets/minecraft/textures/map/map_icons.png";
const FORCEFIELD_TEXTURE: &str = "assets/minecraft/textures/misc/forcefield.png";
pub const GLINT_TEXTURE: &str = "assets/minecraft/textures/misc/enchanted_item_glint.png";
/// The 1.21.11 jar's glint (the 1.8.9 name above is not in it): 128 x 128.
pub const GLINT_TEXTURE_V774: &str = "assets/minecraft/textures/misc/enchanted_glint_item.png";
const ARMOUR_GLINT_TEXTURE_V774: &str = "assets/minecraft/textures/misc/enchanted_glint_armor.png";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobTextureSpec {
    pub path: &'static str,
    pub width: u32,
    pub height: u32,
}

macro_rules! mob_textures {
    ($($name:ident => $path:literal, $w:literal, $h:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum MobTexture {
            $($name,)*
        }

        pub const MOB_TEXTURE_COUNT: usize = [$(MobTexture::$name,)*].len();

        pub const MOB_TEXTURES: [MobTextureSpec; MOB_TEXTURE_COUNT] = [
            $(MobTextureSpec {
                path: concat!("assets/minecraft/textures/", $path),
                width: $w,
                height: $h,
            },)*
        ];
    };
}

mob_textures! {
    Dragon => "entity/enderdragon/dragon.png", 256, 256;
    Paintings => "painting/paintings_kristoffer_zetterstrand.png", 256, 256;
    FireLow => "blocks/fire_layer_0.png", 16, 512;
    FireHigh => "blocks/fire_layer_1.png", 16, 512;
    IronGolem => "entity/iron_golem.png", 128, 128;
    Witch => "entity/witch.png", 64, 128;
    Boat => "entity/boat.png", 64, 32;
    Zombie => "entity/zombie/zombie.png", 64, 64;
    ZombiePigman => "entity/zombie_pigman.png", 64, 64;
    Villager => "entity/villager/villager.png", 64, 64;
    VillagerFarmer => "entity/villager/farmer.png", 64, 64;
    VillagerLibrarian => "entity/villager/librarian.png", 64, 64;
    VillagerPriest => "entity/villager/priest.png", 64, 64;
    VillagerSmith => "entity/villager/smith.png", 64, 64;
    VillagerButcher => "entity/villager/butcher.png", 64, 64;
    Bat => "entity/bat.png", 64, 64;
    Guardian => "entity/guardian.png", 64, 64;
    GuardianElder => "entity/guardian_elder.png", 64, 64;
    GuardianBeam => "entity/guardian_beam.png", 32, 32;
    Snowman => "entity/snowman.png", 64, 64;
    ArmorStand => "entity/armorstand/wood.png", 64, 64;
    ExperienceOrb => "entity/experience_orb.png", 64, 64;
    HorseWhite => "entity/horse/horse_white.png", 128, 128;
    HorseCreamy => "entity/horse/horse_creamy.png", 128, 128;
    HorseChestnut => "entity/horse/horse_chestnut.png", 128, 128;
    HorseBrown => "entity/horse/horse_brown.png", 128, 128;
    HorseBlack => "entity/horse/horse_black.png", 128, 128;
    HorseGray => "entity/horse/horse_gray.png", 128, 128;
    HorseDarkBrown => "entity/horse/horse_darkbrown.png", 128, 128;
    Donkey => "entity/horse/donkey.png", 128, 128;
    Mule => "entity/horse/mule.png", 128, 128;
    HorseZombie => "entity/horse/horse_zombie.png", 128, 128;
    HorseSkeleton => "entity/horse/horse_skeleton.png", 128, 128;
    Skeleton => "entity/skeleton/skeleton.png", 64, 32;
    WitherSkeleton => "entity/skeleton/wither_skeleton.png", 64, 32;
    Creeper => "entity/creeper/creeper.png", 64, 32;
    CreeperArmor => "entity/creeper/creeper_armor.png", 64, 32;
    Spider => "entity/spider/spider.png", 64, 32;
    SpiderEyes => "entity/spider_eyes.png", 64, 32;
    CaveSpider => "entity/spider/cave_spider.png", 64, 32;
    Enderman => "entity/enderman/enderman.png", 64, 32;
    EndermanEyes => "entity/enderman/enderman_eyes.png", 64, 32;
    Pig => "entity/pig/pig.png", 64, 32;
    PigSaddle => "entity/pig/pig_saddle.png", 64, 32;
    Cow => "entity/cow/cow.png", 64, 32;
    Mooshroom => "entity/cow/mooshroom.png", 64, 32;
    Sheep => "entity/sheep/sheep.png", 64, 32;
    SheepFur => "entity/sheep/sheep_fur.png", 64, 32;
    Chicken => "entity/chicken.png", 64, 32;
    Wolf => "entity/wolf/wolf.png", 64, 32;
    WolfTame => "entity/wolf/wolf_tame.png", 64, 32;
    WolfAngry => "entity/wolf/wolf_angry.png", 64, 32;
    WolfCollar => "entity/wolf/wolf_collar.png", 64, 32;
    Slime => "entity/slime/slime.png", 64, 32;
    MagmaCube => "entity/slime/magmacube.png", 64, 32;
    Squid => "entity/squid.png", 64, 32;
    Blaze => "entity/blaze.png", 64, 32;
    Ghast => "entity/ghast/ghast.png", 64, 32;
    GhastShooting => "entity/ghast/ghast_shooting.png", 64, 32;
    Silverfish => "entity/silverfish.png", 64, 32;
    Endermite => "entity/endermite.png", 64, 32;
    Ocelot => "entity/cat/ocelot.png", 64, 32;
    CatBlack => "entity/cat/black.png", 64, 32;
    CatRed => "entity/cat/red.png", 64, 32;
    CatSiamese => "entity/cat/siamese.png", 64, 32;
    RabbitBrown => "entity/rabbit/brown.png", 64, 32;
    RabbitWhite => "entity/rabbit/white.png", 64, 32;
    RabbitBlack => "entity/rabbit/black.png", 64, 32;
    RabbitSplotched => "entity/rabbit/white_splotched.png", 64, 32;
    RabbitGold => "entity/rabbit/gold.png", 64, 32;
    RabbitSalt => "entity/rabbit/salt.png", 64, 32;
    RabbitKiller => "entity/rabbit/caerbannog.png", 64, 32;
    Wither => "entity/wither/wither.png", 64, 32;
    Minecart => "entity/minecart.png", 64, 32;
    ItemFrameBack => "blocks/itemframe_background.png", 16, 16;
    Planks => "blocks/planks_oak.png", 16, 16;
    HorseMarkWhite => "entity/horse/horse_markings_white.png", 128, 128;
    HorseMarkWhitefield => "entity/horse/horse_markings_whitefield.png", 128, 128;
    HorseMarkWhiteDots => "entity/horse/horse_markings_whitedots.png", 128, 128;
    HorseMarkBlackDots => "entity/horse/horse_markings_blackdots.png", 128, 128;
    HorseArmorIron => "entity/horse/armor/horse_armor_iron.png", 128, 128;
    HorseArmorGold => "entity/horse/armor/horse_armor_gold.png", 128, 128;
    HorseArmorDiamond => "entity/horse/armor/horse_armor_diamond.png", 128, 128;
    WitherArmor => "entity/wither/wither_armor.png", 64, 32;
    WitherInvulnerable => "entity/wither/wither_invulnerable.png", 64, 32;
    LeashKnot => "entity/lead_knot.png", 32, 32;
    EnchantBook => "entity/enchanting_table_book.png", 64, 32;
    Arrow => "entity/arrow.png", 32, 32;
}

impl MobTexture {
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn spec(self) -> MobTextureSpec {
        MOB_TEXTURES[self as usize]
    }

    pub const fn origin(self) -> (u32, u32) {
        MOB_ORIGINS[self as usize]
    }

    pub const fn size(self) -> (u32, u32) {
        let spec = MOB_TEXTURES[self as usize];
        (spec.width, spec.height)
    }
}

const fn pack() -> [(u32, u32); MOB_TEXTURE_COUNT] {
    let mut origins = [(0, 0); MOB_TEXTURE_COUNT];
    let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
    let mut i = 0;
    while i < MOB_TEXTURE_COUNT {
        let spec = MOB_TEXTURES[i];
        if x + spec.width > MOB_AREA_WIDTH {
            y += row;
            x = 0;
            row = 0;
        }
        origins[i] = (x, y);
        x += spec.width;
        if spec.height > row {
            row = spec.height;
        }
        i += 1;
    }
    assert!(y + row <= MOB_AREA_HEIGHT);
    origins
}

pub const MOB_ORIGINS: [(u32, u32); MOB_TEXTURE_COUNT] = pack();

impl VersionJar {
    pub fn glint_texture(&mut self) -> Option<Image> {
        let image = self
            .read(GLINT_TEXTURE)
            .and_then(|bytes| decode_png(&bytes))
            .ok()?;
        let fits = image.width == GLINT_SIZE
            && image.height == GLINT_SIZE
            && image.rgba.len() == (GLINT_SIZE * GLINT_SIZE * 4) as usize;
        fits.then_some(image)
    }

    /// The 1.21.11 enchantment glint as a [`GLINT_SIZE`] square: the jar's 128 x 128 picture with
    /// every 2 x 2 texels averaged (a 64 x 64 one is taken as it is).
    pub fn glint_texture_v774(&mut self) -> Option<Image> {
        self.glint_picture(GLINT_TEXTURE_V774)
    }

    /// The same for the 1.21.11 glint over worn armour.
    pub fn armour_glint_texture_v774(&mut self) -> Option<Image> {
        self.glint_picture(ARMOUR_GLINT_TEXTURE_V774)
    }

    fn glint_picture(&mut self, path: &str) -> Option<Image> {
        let image = self.read(path).and_then(|bytes| decode_png(&bytes)).ok()?;
        let side = image.width;
        if image.height != side || image.rgba.len() != (side * side * 4) as usize {
            return None;
        }
        if side == GLINT_SIZE {
            return Some(image);
        }
        if side != GLINT_SIZE * 2 {
            return None;
        }
        let size = GLINT_SIZE as usize;
        let mut rgba = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        u32::from(image.rgba[((y * 2 + dy) * size * 2 + x * 2 + dx) * 4 + c])
                    };
                    rgba[(y * size + x) * 4 + c] =
                        ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        Some(Image {
            width: GLINT_SIZE,
            height: GLINT_SIZE,
            rgba,
        })
    }

    pub fn map_art(&mut self) -> Option<[Image; 3]> {
        let mut load = |path: &str| {
            self.read(path)
                .and_then(|bytes| decode_png(&bytes))
                .ok()
                .filter(|image| image.width > 0 && image.height >= image.width)
        };
        Some([
            load(MAP_BACKGROUND_TEXTURE)?,
            load(MAP_ICONS_TEXTURE)?,
            load(FORCEFIELD_TEXTURE)?,
        ])
    }

    pub fn entity_texture(&mut self, path: &str, width: u32, height: u32) -> Option<Image> {
        if !path.starts_with("assets/minecraft/textures/entity/") || path.contains("..") {
            return None;
        }
        let image = match self.read(path).and_then(|bytes| decode_png(&bytes)) {
            Ok(image) => image,
            Err(e) => {
                log::warn!("cannot load entity texture {path}: {e}");
                return None;
            }
        };
        crop_sized(image, path, width, height)
    }

    pub fn mob_textures(&mut self) -> Vec<Option<Image>> {
        let raw: Vec<_> = MOB_TEXTURES
            .iter()
            .map(|spec| (spec, self.read(spec.path)))
            .collect();
        raw.into_par_iter()
            .map(|(spec, bytes)| {
                let image = match bytes.and_then(|bytes| decode_png(&bytes)) {
                    Ok(image) => image,
                    Err(e) => {
                        log::warn!("cannot load mob texture {}: {e}", spec.path);
                        return None;
                    }
                };
                crop_frame(image, spec)
            })
            .collect()
    }
}

fn double(image: &Image) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut rgba = Vec::with_capacity(w * h * 16);
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let at = ((y / 2) * w + x / 2) * 4;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width: image.width * 2,
        height: image.height * 2,
        rgba,
    }
}

fn shrink(image: &Image, factor: u32) -> Image {
    let (width, height) = (image.width / factor, image.height / factor);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let at = ((y * factor * image.width + x * factor) * 4) as usize;
            rgba.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

fn crop_frame(image: Image, spec: &MobTextureSpec) -> Option<Image> {
    crop_sized(image, spec.path, spec.width, spec.height)
}

fn crop_sized(image: Image, path: &str, width: u32, height: u32) -> Option<Image> {
    let factor = image.width.checked_div(width).unwrap_or(0);
    let image = if factor > 1
        && image.width.is_multiple_of(width)
        && image.height == height * factor
        && image.rgba.len() == (image.width * image.height * 4) as usize
    {
        shrink(&image, factor)
    } else {
        image
    };
    let image = if image.width * 2 == width
        && image.height * 2 == height
        && image.rgba.len() == (image.width * image.height * 4) as usize
    {
        double(&image)
    } else {
        image
    };
    let fits = width > 0
        && height > 0
        && image.width == width
        && image.height >= height
        && image.height.is_multiple_of(height)
        && image.rgba.len() == (image.width * image.height * 4) as usize;
    if !fits {
        log::warn!(
            "mob texture {path} is {}x{}, expected {width}x{height}",
            image.width,
            image.height,
        );
        return None;
    }
    let keep = (width * height * 4) as usize;
    let mut rgba = image.rgba;
    rgba.truncate(keep);
    Some(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_textures_do_not_overlap_and_fit_the_area() {
        for (i, a) in MOB_TEXTURES.iter().enumerate() {
            let (ax, ay) = MOB_ORIGINS[i];
            assert!(ax + a.width <= MOB_AREA_WIDTH && ay + a.height <= MOB_AREA_HEIGHT);
            for (j, b) in MOB_TEXTURES.iter().enumerate().skip(i + 1) {
                let (bx, by) = MOB_ORIGINS[j];
                let apart = ax + a.width <= bx
                    || bx + b.width <= ax
                    || ay + a.height <= by
                    || by + b.height <= ay;
                assert!(apart, "{} overlaps {}", a.path, b.path);
            }
        }
    }

    #[test]
    fn texture_paths_are_unique_png_files() {
        let mut paths: Vec<_> = MOB_TEXTURES.iter().map(|s| s.path).collect();
        assert!(paths.iter().all(|p| p.ends_with(".png")));
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), MOB_TEXTURE_COUNT);
    }

    #[test]
    fn enum_indexes_follow_the_table() {
        assert_eq!(MobTexture::Dragon.index(), 0);
        assert_eq!(MobTexture::Zombie.spec().width, 64);
        assert!(
            MobTexture::Zombie
                .spec()
                .path
                .ends_with("zombie/zombie.png")
        );
        assert_eq!(MobTexture::Arrow.index(), MOB_TEXTURE_COUNT - 1);
    }

    #[test]
    fn half_size_layers_are_doubled_to_the_model_size() {
        let spec = MobTextureSpec {
            path: "x.png",
            width: 4,
            height: 4,
        };
        let small = Image {
            width: 2,
            height: 2,
            rgba: (0..16).collect(),
        };
        let big = crop_frame(small, &spec).unwrap();
        assert_eq!((big.width, big.height), (4, 4));
        assert_eq!(&big.rgba[0..4], &[0, 1, 2, 3]);
        assert_eq!(&big.rgba[4..8], &[0, 1, 2, 3]);
        assert_eq!(&big.rgba[32..36], &[8, 9, 10, 11]);
        assert_eq!(&big.rgba[60..64], &[12, 13, 14, 15]);
    }

    #[test]
    fn sized_crop_rejects_zero_and_wrong_sizes() {
        let image = || Image {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
        };
        assert!(crop_sized(image(), "x.png", 0, 2).is_none());
        assert!(crop_sized(image(), "x.png", 2, 2).is_some());
        assert!(crop_sized(image(), "x.png", 3, 2).is_none());
    }

    #[test]
    fn animation_strips_keep_the_first_frame_only() {
        let spec = MobTextureSpec {
            path: "x.png",
            width: 2,
            height: 2,
        };
        let strip = Image {
            width: 2,
            height: 6,
            rgba: (0..48).collect(),
        };
        let frame = crop_frame(strip, &spec).unwrap();
        assert_eq!((frame.width, frame.height, frame.rgba.len()), (2, 2, 16));
        assert_eq!(frame.rgba[15], 15);
        let wrong = Image {
            width: 3,
            height: 2,
            rgba: vec![0; 24],
        };
        assert!(crop_frame(wrong, &spec).is_none());
    }
}
