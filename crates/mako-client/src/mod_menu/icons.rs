macro_rules! table {
    ($($id:ident => $file:literal,)*) => {
        &[$((
            mako_mods::$id,
            include_bytes!(concat!("../../../../brand/icons/", $file, "-96.png")),
        ),)*]
    };
}

const ICONS: &[(&str, &[u8])] = table!(
    KEYSTROKES => "keystrokes",
    CPS => "cps",
    FPS => "fps",
    ARMOR_STATUS => "armor-hud",
    POTION_STATUS => "potion-status",
    COORDINATES => "coordinates",
    TOGGLE_SPRINT => "toggle-sprint",
    FREELOOK => "freelook",
    PING => "ping",
    DIRECTION => "direction",
    CUSTOM_CROSSHAIR => "custom-crosshair",
    ZOOM => "zoom",
    FLY_BOOST => "fly-boost",
    ITEM_COUNTER => "item-counter",
    PLAYTIME => "playtime",
    DAY_COUNTER => "day-counter",
    STOPWATCH => "stopwatch",
    COMBO => "combo",
    HEALTH_INDICATOR => "health-indicator",
    BLOCK_INFO => "block-info",
    COOLDOWNS => "cooldowns",
    CLOCK => "clock",
    PACK_DISPLAY => "pack-display",
    SERVER_ADDRESS => "server-address",
    MEMORY => "memory",
    TOGGLE_SNEAK => "toggle-sneak",
    HURT_CAM => "hurt-cam",
    BLOCK_OUTLINE => "block-outline",
    FOV_CHANGER => "fov-changer",
    HIT_COLOUR => "hit-colour",
    NICK_HIDER => "nick-hider",
    NAMETAG => "nametag",
    GLINT_COLOR => "glint-color",
    MOTION_BLUR => "motion-blur",
    SHADERS => "shaders",
    PARTICLE_CHANGER => "particle-changer",
    MENU_BLUR => "menu-blur",
    SPEEDOMETER => "speedometer",
    SATURATION => "saturation",
    COMPASS => "compass",
    INVENTORY_HUD => "inventory-hud",
    PAPER_DOLL => "paper-doll",
    LOW_FIRE => "low-fire",
    VIEW_MODEL => "view-model",
    LOW_HEALTH => "low-health",
    SCOREBOARD => "scoreboard",
    CHAT => "chat",
    TAB_LIST => "tab-list",
    TITLES => "titles",
    BOSS_BAR => "boss-bar",
    ACTION_BAR => "action-bar",
    TNT_COUNTDOWN => "tnt-countdown",
    CHUNK_BORDERS => "chunk-borders",
    HITBOX => "hitbox",
    ITEMS_2D => "items-2d",
    ITEM_PHYSICS => "item-physics",
    KILL_SOUNDS => "kill-sounds",
    SCROLL_TOOLTIPS => "scroll-tooltips",
    ENVIRONMENT => "environment",
    CUSTOM_SKY => "custom-sky",
    FULLBRIGHT => "fullbright",
    WAYPOINTS => "waypoints",
    SMOOTH_SWAP => "smooth-swap",
    OLD_ANIMATIONS => "old-animations",
);

pub(super) fn of(id: &str) -> Option<&'static [u8]> {
    ICONS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, png)| *png)
}
