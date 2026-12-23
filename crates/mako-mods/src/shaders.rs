use crate::{ModConfig, SHADERS, SettingValue};

pub(crate) const DEFAULT_STRENGTH: f32 = 1.0;

#[derive(Debug, Clone, PartialEq)]
pub struct ShaderSettings {
    pub pack: Option<String>,
    pub strength: f32,
    pub debug_view: bool,
}

pub fn resolve(config: &ModConfig, active: bool) -> Option<ShaderSettings> {
    if !active {
        return None;
    }
    let strength = match config.value(SHADERS, "strength") {
        Some(SettingValue::Number(value)) if value.is_finite() => value.clamp(0.0, 1.0),
        _ => DEFAULT_STRENGTH,
    };
    Some(ShaderSettings {
        pack: config.shader_pack().map(str::to_owned),
        strength,
        debug_view: config.flag(SHADERS, "debug_view"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_are_none_when_disabled() {
        let mut config = ModConfig::default();
        config.set_shader_pack(Some("glow.zip"));
        assert!(!config.enabled(SHADERS));
        assert_eq!(resolve(&config, false), None);
    }

    #[test]
    fn active_shaders_carry_the_pack_and_the_settings() {
        let mut config = ModConfig::default();
        assert_eq!(
            resolve(&config, true),
            Some(ShaderSettings {
                pack: None,
                strength: 1.0,
                debug_view: false,
            })
        );
        config.set_shader_pack(Some("glow.zip"));
        config.set_value(SHADERS, "strength", SettingValue::Number(0.5));
        config.set_value(SHADERS, "debug_view", SettingValue::Bool(true));
        assert_eq!(
            resolve(&config, true),
            Some(ShaderSettings {
                pack: Some("glow.zip".into()),
                strength: 0.5,
                debug_view: true,
            })
        );
    }
}
