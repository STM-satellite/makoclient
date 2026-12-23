use glam::{Mat4, Vec3};
use mako_mods::{
    BLOCK_OUTLINE, CUSTOM_SKY, FOV_CHANGER, FULLBRIGHT, GLINT_COLOR, GlintStyle, HIT_COLOUR,
    HURT_CAM, HitParticles, LOW_FIRE, LOW_HEALTH, MENU_BLUR, MOTION_BLUR, MenuBlur, ModConfig,
    OLD_ANIMATIONS, OldAnimations, PARTICLE_CHANGER, SHADERS, SettingValue, ShaderSettings,
    VIEW_MODEL,
};
use mako_physics::{SLOWNESS_POTION_UUID, SPEED_POTION_UUID, SPRINT_UUID};
use mako_render::BlurLook;
use mako_render::custom_sky::{BuiltinSky, CustomSkyLook, SkySource};
use mako_render::daylight::VANILLA_HURT_FLASH;
use mako_render::outline::OutlineStyle;

const FIRE_DROP: f32 = 0.4;
const HAND_PIVOT: Vec3 = Vec3::new(0.56, -0.52, -0.72);

#[derive(Debug, Clone, PartialEq)]
pub struct Visual {
    pub hurt_scale: f32,
    pub outline: OutlineStyle,
    pub hit_colour: [f32; 3],
    pub hit_strength: f32,
    pub no_sprint_fov: bool,
    pub no_effects_fov: bool,
    pub custom_fov: Option<f32>,
    pub glint: GlintStyle,
    pub motion_blur: Option<f32>,
    pub shaders: Option<ShaderSettings>,
    pub old: OldAnimations,
    pub fullbright: f32,
    pub hit_particles: HitParticles,
    pub menu_blur: Option<MenuBlur>,
    pub fire_drop: f32,
    pub fire_alpha: f32,
    pub hand_offset: Mat4,
    pub low_health: Option<LowHealth>,
    pub swap: Option<crate::hand::SwapStyle>,
    pub custom_sky: Option<CustomSkyLook>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LowHealth {
    pub below: f32,
    pub strength: f32,
    pub pulse: bool,
}

impl LowHealth {
    pub fn amount(&self, health: f32, seconds: f32) -> f32 {
        if health <= 0.0 || health >= self.below {
            return 0.0;
        }
        let depth = 0.4 + 0.6 * (1.0 - health / self.below);
        let beat = if self.pulse {
            0.75 + 0.25 * (seconds * 1.2 * std::f32::consts::TAU).sin()
        } else {
            1.0
        };
        self.strength * depth * beat
    }
}

impl Default for Visual {
    fn default() -> Self {
        Self {
            hurt_scale: 1.0,
            outline: OutlineStyle::default(),
            hit_colour: [1.0, 0.0, 0.0],
            hit_strength: VANILLA_HURT_FLASH,
            no_sprint_fov: false,
            no_effects_fov: false,
            custom_fov: None,
            glint: GlintStyle::default(),
            motion_blur: None,
            shaders: None,
            old: OldAnimations::default(),
            fullbright: 0.0,
            hit_particles: HitParticles::default(),
            menu_blur: None,
            fire_drop: 0.0,
            fire_alpha: 1.0,
            hand_offset: Mat4::IDENTITY,
            low_health: None,
            swap: None,
            custom_sky: None,
        }
    }
}

impl Visual {
    pub fn from_config(config: &ModConfig, active: impl Fn(&str) -> bool) -> Self {
        let mut visual = Self::default();
        if active(HURT_CAM) {
            visual.hurt_scale = number(config, HURT_CAM, "strength", 100.0) / 100.0;
        }
        if active(BLOCK_OUTLINE) {
            visual.outline = OutlineStyle {
                color: rgba(config.color(BLOCK_OUTLINE, "color")),
                width: number(config, BLOCK_OUTLINE, "thickness", 2.0),
                fill: config
                    .flag(BLOCK_OUTLINE, "fill")
                    .then(|| rgba(config.color(BLOCK_OUTLINE, "fill_color"))),
            };
        }
        if active(FOV_CHANGER) {
            visual.no_sprint_fov = config.flag(FOV_CHANGER, "no_sprint");
            visual.no_effects_fov = config.flag(FOV_CHANGER, "no_effects");
            visual.custom_fov = config
                .flag(FOV_CHANGER, "custom_fov")
                .then(|| crate::fov::custom_degrees(number(config, FOV_CHANGER, "fov", 90.0)));
        }
        if active(HIT_COLOUR) {
            let [r, g, b, _] = rgba(config.color(HIT_COLOUR, "color"));
            visual.hit_colour = [r, g, b];
            visual.hit_strength = number(config, HIT_COLOUR, "strength", 30.0) / 100.0;
        }
        visual.glint = GlintStyle::resolve(config, active(GLINT_COLOR));
        visual.old = OldAnimations::resolve(config, active(OLD_ANIMATIONS));
        visual.motion_blur = mako_mods::motion_blur_strength(config, active(MOTION_BLUR));
        visual.shaders = mako_mods::shaders::resolve(config, active(SHADERS));
        visual.hit_particles = HitParticles::resolve(config, active(PARTICLE_CHANGER));
        visual.menu_blur = MenuBlur::resolve(config, active(MENU_BLUR));
        if active(LOW_FIRE) {
            visual.fire_drop = number(config, LOW_FIRE, "lower", 50.0) / 100.0 * FIRE_DROP;
            visual.fire_alpha = number(config, LOW_FIRE, "opacity", 100.0) / 100.0;
        }
        if active(VIEW_MODEL) {
            let shift = |key| number(config, VIEW_MODEL, key, 0.0) / 100.0;
            let size = number(config, VIEW_MODEL, "size", 100.0) / 100.0;
            visual.hand_offset =
                Mat4::from_translation(HAND_PIVOT + Vec3::new(shift("x"), shift("y"), shift("z")))
                    * Mat4::from_scale(Vec3::splat(size))
                    * Mat4::from_translation(-HAND_PIVOT);
        }
        visual.low_health = active(LOW_HEALTH).then(|| LowHealth {
            below: number(config, LOW_HEALTH, "hearts", 4.0) * 2.0,
            strength: number(config, LOW_HEALTH, "strength", 70.0) / 100.0,
            pulse: config.flag(LOW_HEALTH, "pulse"),
        });
        visual.swap = active(mako_mods::SMOOTH_SWAP).then(|| crate::hand::SwapStyle {
            speed: number(config, mako_mods::SMOOTH_SWAP, "speed", 150.0) / 100.0,
            depth: number(config, mako_mods::SMOOTH_SWAP, "depth", 60.0) / 100.0,
        });
        visual.custom_sky = active(CUSTOM_SKY).then(|| custom_sky(config));
        if active(FULLBRIGHT) {
            visual.fullbright = number(config, FULLBRIGHT, "brightness", 100.0) / 100.0;
        }
        visual
    }

    pub fn menu_backdrop(
        &self,
        legacy_blur: bool,
        legacy_menu: bool,
        mods_menu: bool,
        any_menu: bool,
    ) -> Option<BlurLook> {
        match self.menu_blur {
            Some(blur) if any_menu => Some(BlurLook {
                radius: blur.radius,
                saturation: blur.saturation,
                ..BlurLook::default()
            }),
            _ if legacy_blur && mods_menu => Some(BlurLook::MODS_MENU),
            _ if legacy_blur && legacy_menu => Some(BlurLook::default()),
            _ => None,
        }
    }

    pub fn suppresses_fov(&self, uuid: u128) -> bool {
        (self.no_sprint_fov && uuid == SPRINT_UUID)
            || (self.no_effects_fov && (uuid == SPEED_POTION_UUID || uuid == SLOWNESS_POTION_UUID))
    }
}

pub fn custom_sky(config: &ModConfig) -> CustomSkyLook {
    let percent = |key, fallback: f32, max: f32| {
        let value = number(config, CUSTOM_SKY, key, fallback);
        if value.is_finite() {
            value.clamp(0.0, max) / 100.0
        } else {
            fallback / 100.0
        }
    };
    CustomSkyLook {
        source: match config.choice(CUSTOM_SKY, "sky") {
            1 => SkySource::Builtin(BuiltinSky::Sunset),
            2 => SkySource::Builtin(BuiltinSky::Clean),
            3 => SkySource::Pack,
            _ => SkySource::Builtin(BuiltinSky::Nebula),
        },
        brightness: percent("brightness", 100.0, 150.0),
        speed: percent("speed", 100.0, 300.0),
        sun: config.flag(CUSTOM_SKY, "sun"),
        moon: config.flag(CUSTOM_SKY, "moon"),
        stars: config.flag(CUSTOM_SKY, "stars"),
    }
}

fn number(config: &ModConfig, id: &str, key: &str, fallback: f32) -> f32 {
    match config.value(id, key) {
        Some(SettingValue::Number(value)) => value,
        _ => fallback,
    }
}

fn rgba(packed: u32) -> [f32; 4] {
    let channel = |shift: u32| ((packed >> shift) & 0xff) as f32 / 255.0;
    [channel(24), channel(16), channel(8), channel(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured(id: &str, settings: &[(&str, SettingValue)]) -> ModConfig {
        let mut config = ModConfig::default();
        for (key, value) in settings {
            assert!(config.set_value(id, key, *value), "{id} {key}");
        }
        config
    }

    #[test]
    fn disabled_mods_keep_the_vanilla_values() {
        let config = configured(HURT_CAM, &[("strength", SettingValue::Number(0.0))]);
        assert_eq!(Visual::from_config(&config, |_| false), Visual::default());
        assert_eq!(Visual::default().hurt_scale, 1.0);
        assert_eq!(Visual::default().hit_strength, VANILLA_HURT_FLASH);
    }

    #[test]
    fn default_settings_of_enabled_mods_keep_the_look_and_hide_the_fov_changes() {
        let config = ModConfig::default();
        let visual = Visual::from_config(&config, |_| true);
        assert_eq!(visual.hurt_scale, 1.0);
        assert_eq!(visual.outline, OutlineStyle::default());
        assert_eq!(visual.hit_colour, [1.0, 0.0, 0.0]);
        assert!((visual.hit_strength - VANILLA_HURT_FLASH).abs() < 1e-6);
        assert!(visual.no_sprint_fov && visual.no_effects_fov);
    }

    #[test]
    fn particle_changer_and_menu_blur_resolve_only_while_active() {
        let config = configured(
            PARTICLE_CHANGER,
            &[
                ("crit_multiplier", SettingValue::Number(4.0)),
                ("size", SettingValue::Number(200.0)),
            ],
        );
        let off = Visual::from_config(&config, |_| false);
        assert_eq!(off.hit_particles, HitParticles::default());
        assert_eq!(off.menu_blur, None);
        let on = Visual::from_config(&config, |id| id == PARTICLE_CHANGER || id == MENU_BLUR);
        assert_eq!((on.hit_particles.crits, on.hit_particles.size), (4, 2.0));
        assert!(on.menu_blur.is_some());
    }

    #[test]
    fn menu_backdrop_keeps_the_old_blur_and_lets_the_mod_cover_every_menu() {
        let vanilla = Visual::default();
        assert_eq!(vanilla.menu_backdrop(false, true, true, true), None);
        assert_eq!(
            vanilla.menu_backdrop(true, true, false, true),
            Some(BlurLook::default())
        );
        assert_eq!(vanilla.menu_backdrop(true, false, false, true), None);
        let mods = vanilla.menu_backdrop(true, true, true, true).unwrap();
        assert!(mods.radius > BlurLook::default().radius);
        assert!(mods.brightness < BlurLook::default().brightness);
        let config = configured(MENU_BLUR, &[("saturation", SettingValue::Number(0.0))]);
        let modded = Visual::from_config(&config, |id| id == MENU_BLUR);
        let look = modded.menu_backdrop(false, false, true, true);
        assert_eq!(look.map(|look| look.saturation), Some(0.0));
        assert_eq!(look.map(|look| look.radius), Some(1.0));
        assert_eq!(modded.menu_backdrop(true, false, false, false), None);
    }

    #[test]
    fn hurt_strength_scales_the_tilt_and_zero_turns_it_off() {
        let half = configured(HURT_CAM, &[("strength", SettingValue::Number(50.0))]);
        assert_eq!(
            Visual::from_config(&half, |id| id == HURT_CAM).hurt_scale,
            0.5
        );
        let none = configured(HURT_CAM, &[("strength", SettingValue::Number(0.0))]);
        assert_eq!(
            Visual::from_config(&none, |id| id == HURT_CAM).hurt_scale,
            0.0
        );
    }

    #[test]
    fn outline_colour_and_thickness_map_to_the_render_style() {
        let config = configured(
            BLOCK_OUTLINE,
            &[
                ("color", SettingValue::Color(0x11_22_33_80)),
                ("thickness", SettingValue::Number(3.0)),
            ],
        );
        let style = Visual::from_config(&config, |id| id == BLOCK_OUTLINE).outline;
        assert_eq!(style.width, 3.0);
        assert!((style.color[0] - 0x11 as f32 / 255.0).abs() < 1e-6);
        assert!((style.color[1] - 0x22 as f32 / 255.0).abs() < 1e-6);
        assert!((style.color[2] - 0x33 as f32 / 255.0).abs() < 1e-6);
        assert!((style.color[3] - 0x80 as f32 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn custom_fov_needs_the_mod_and_the_toggle_and_stays_in_range() {
        let set = |toggle: bool, fov: f32| {
            configured(
                FOV_CHANGER,
                &[
                    ("custom_fov", SettingValue::Bool(toggle)),
                    ("fov", SettingValue::Number(fov)),
                ],
            )
        };
        let on = |id: &str| id == FOV_CHANGER;
        assert_eq!(
            Visual::from_config(&set(true, 130.0), on).custom_fov,
            Some(130.0)
        );
        assert_eq!(Visual::from_config(&set(false, 130.0), on).custom_fov, None);
        assert_eq!(
            Visual::from_config(&set(true, 130.0), |_| false).custom_fov,
            None
        );
        assert_eq!(
            Visual::from_config(&set(true, 900.0), on).custom_fov,
            Some(150.0)
        );
        assert_eq!(
            Visual::from_config(&set(true, -5.0), on).custom_fov,
            Some(30.0)
        );
        assert_eq!(Visual::default().custom_fov, None);
    }

    #[test]
    fn fov_toggles_suppress_only_their_own_modifiers() {
        let sprint_only = configured(
            FOV_CHANGER,
            &[
                ("no_sprint", SettingValue::Bool(true)),
                ("no_effects", SettingValue::Bool(false)),
            ],
        );
        let visual = Visual::from_config(&sprint_only, |id| id == FOV_CHANGER);
        assert!(visual.suppresses_fov(SPRINT_UUID));
        assert!(!visual.suppresses_fov(SPEED_POTION_UUID));
        assert!(!visual.suppresses_fov(SLOWNESS_POTION_UUID));

        let effects_only = configured(
            FOV_CHANGER,
            &[
                ("no_sprint", SettingValue::Bool(false)),
                ("no_effects", SettingValue::Bool(true)),
            ],
        );
        let visual = Visual::from_config(&effects_only, |id| id == FOV_CHANGER);
        assert!(!visual.suppresses_fov(SPRINT_UUID));
        assert!(visual.suppresses_fov(SPEED_POTION_UUID));
        assert!(visual.suppresses_fov(SLOWNESS_POTION_UUID));
        assert!(!Visual::default().suppresses_fov(SPRINT_UUID));
    }

    #[test]
    fn hit_colour_and_strength_map_to_the_flash() {
        let config = configured(
            HIT_COLOUR,
            &[
                ("color", SettingValue::Color(0x00_ff_00_ff)),
                ("strength", SettingValue::Number(50.0)),
            ],
        );
        let visual = Visual::from_config(&config, |id| id == HIT_COLOUR);
        assert_eq!(visual.hit_colour, [0.0, 1.0, 0.0]);
        assert_eq!(visual.hit_strength, 0.5);
    }

    #[test]
    fn fullbright_is_off_until_enabled_and_follows_the_brightness() {
        let config = configured(FULLBRIGHT, &[("brightness", SettingValue::Number(40.0))]);
        assert_eq!(Visual::from_config(&config, |_| false).fullbright, 0.0);
        assert_eq!(
            Visual::from_config(&config, |id| id == FULLBRIGHT).fullbright,
            0.4
        );
        let full = Visual::from_config(&ModConfig::default(), |id| id == FULLBRIGHT);
        assert_eq!(full.fullbright, 1.0);
    }
}
