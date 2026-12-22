use crate::KeyBind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    PvpHud,
    Performance,
    Visual,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::PvpHud, Self::Performance, Self::Visual];

    pub fn name(self) -> &'static str {
        match self {
            Self::PvpHud => "PvP HUD",
            Self::Performance => "Performance",
            Self::Visual => "Visual",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingKind {
    Toggle {
        default: bool,
    },
    Range {
        min: f32,
        max: f32,
        step: f32,
        default: f32,
    },
    Choice {
        options: &'static [&'static str],
        default: usize,
    },
    Key {
        default: KeyBind,
    },
    Color {
        default: u32,
        alpha: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingDef {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: SettingKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: Category,
    pub new: bool,
    pub hud: Option<(f32, f32)>,
    pub settings: &'static [SettingDef],
}

impl ModInfo {
    pub fn setting(&self, key: &str) -> Option<(usize, &'static SettingDef)> {
        self.settings.iter().enumerate().find(|(_, s)| s.key == key)
    }

    pub fn movable_hud(&self) -> bool {
        self.hud.is_some() || matches!(self.id, crate::BOSS_BAR | crate::SCOREBOARD)
    }
}

const fn toggle(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> SettingDef {
    SettingDef {
        key,
        label,
        help,
        kind: SettingKind::Toggle { default },
    }
}

const fn color(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: u32,
    alpha: bool,
) -> SettingDef {
    SettingDef {
        key,
        label,
        help,
        kind: SettingKind::Color { default, alpha },
    }
}

const fn key(label: &'static str, help: &'static str, default: KeyBind) -> SettingDef {
    SettingDef {
        key: "key",
        label,
        help,
        kind: SettingKind::Key { default },
    }
}

const fn range(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    (min, max, step): (f32, f32, f32),
    default: f32,
) -> SettingDef {
    SettingDef {
        key,
        label,
        help,
        kind: SettingKind::Range {
            min,
            max,
            step,
            default,
        },
    }
}

const fn choice(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    options: &'static [&'static str],
) -> SettingDef {
    SettingDef {
        key,
        label,
        help,
        kind: SettingKind::Choice {
            options,
            default: 0,
        },
    }
}

const BACKGROUND_HELP: &str = "Draws a dark box behind the text so it is easy to read.";
const BACKGROUND: SettingDef = toggle("background", "Background", BACKGROUND_HELP, true);
const NO_BACKGROUND: SettingDef = toggle("background", "Background", BACKGROUND_HELP, false);
const BLUR: SettingDef = toggle(
    "blur",
    "Blur behind",
    "Blurs the game behind the box. Costs a little frame time while it is on.",
    false,
);
const BACKGROUND_COLOR: SettingDef = color(
    "background_color",
    "Background color",
    "Color and see-through amount of the box behind the text.",
    0x0f121799,
    true,
);
const TEXT_COLOR: SettingDef = color(
    "text_color",
    "Text color",
    "Color of the text and icons.",
    0xffffffff,
    false,
);
const BORDER: SettingDef = toggle(
    "border",
    "Border",
    "Draws a thin line around the box.",
    false,
);
const BORDER_COLOR: SettingDef = color(
    "border_color",
    "Border color",
    "Color of the line around the box.",
    0xffffff66,
    true,
);
const MATCH_THEME: SettingDef = toggle(
    "match_theme",
    "Match theme",
    "Draws labels and the border in your menu accent color.",
    false,
);

pub const STYLE_KEYS: &[&str] = &[
    "background",
    "blur",
    "background_color",
    "text_color",
    "border",
    "border_color",
    "match_theme",
];

pub const FREELOOK_MODES: &[&str] = &["Hold", "Toggle", "Snap"];
pub const KILL_SOUND_NAMES: &[&str] = &["Experience orb", "Level up", "Pling", "Anvil"];
pub const COUNTER_ITEMS: &[&str] = &[
    "Arrows",
    "Golden apples",
    "Ender pearls",
    "Potions",
    "Snowballs",
];

pub const BUILTIN: &[ModInfo] = &[
    ModInfo {
        id: crate::KEYSTROKES,
        name: "Keystrokes",
        description: "Shows your movement keys and mouse buttons.",
        category: Category::PvpHud,
        new: false,
        hud: Some((1.0, 0.0)),
        settings: &[
            toggle(
                "mouse",
                "Show mouse buttons",
                "Adds the left and right mouse buttons under the keys.",
                true,
            ),
            toggle(
                "space",
                "Show space bar",
                "Adds a bar that lights up when you jump.",
                true,
            ),
            toggle(
                "mouse_cps",
                "Show CPS on mouse buttons",
                "Writes your clicks per second on the mouse buttons.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::CPS,
        name: "CPS",
        description: "Shows your clicks per second.",
        category: Category::PvpHud,
        new: false,
        hud: Some((0.0, 0.072)),
        settings: &[
            toggle(
                "right",
                "Show right clicks",
                "Shows right clicks next to left clicks.",
                true,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::FPS,
        name: "FPS",
        description: "Shows your frames per second.",
        category: Category::PvpHud,
        new: false,
        hud: Some((0.0, 0.0)),
        settings: &[
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::ARMOR_STATUS,
        name: "Armor status",
        description: "Shows your armor and its durability.",
        category: Category::PvpHud,
        new: false,
        hud: Some((1.0, 0.92)),
        settings: &[
            choice(
                "durability",
                "Durability",
                "Choose how each items durability is displayed.",
                &["Remaining", "Remaining + Max", "Percentage", "Bar", "None"],
            ),
            toggle(
                "durability_color",
                "Durability color",
                "Colors durability text by how much durability is left.",
                true,
            ),
            toggle(
                "held",
                "Show held item",
                "Adds the item in your hand under the armor.",
                true,
            ),
            toggle(
                "held_tools_only",
                "Held item: tools and weapons only",
                "Shows the item in your hand only if it has durability, like swords, tools and bows.",
                false,
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::POTION_STATUS,
        name: "Potion status",
        description: "Shows active potion effects and their time left.",
        category: Category::PvpHud,
        new: false,
        hud: Some((0.0, 0.7)),
        settings: &[
            toggle(
                "icons",
                "Show icons",
                "Shows the effect icon next to its name.",
                true,
            ),
            toggle(
                "center_inventory",
                "Center inventory",
                "Keeps the player inventory centered when potion effects are active.",
                false,
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::COORDINATES,
        name: "Coordinates",
        description: "Shows your position and facing direction.",
        category: Category::PvpHud,
        new: false,
        hud: Some((0.0, 0.25)),
        settings: &[
            toggle(
                "facing",
                "Show facing",
                "Adds the direction you look at under the position.",
                true,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::TOGGLE_SPRINT,
        name: "Toggle sprint",
        description: "Press sprint once to keep sprinting.",
        category: Category::PvpHud,
        new: false,
        hud: Some((0.0, 0.4825)),
        settings: &[
            toggle(
                "status",
                "Show status text",
                "Shows a short line on screen while the toggle is on.",
                true,
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::FREELOOK,
        name: "Freelook",
        description: "Look around without turning your player.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            choice(
                "mode",
                "Key mode",
                "Hold the key, press it once to turn on and off, or snap to the back view.",
                FREELOOK_MODES,
            ),
            key(
                "Key",
                "The key or mouse button that starts freelook.",
                KeyBind::single(crate::keys::LEFT_ALT),
            ),
            toggle(
                "third_person",
                "Third person view",
                "Switches to the back view while you look around.",
                true,
            ),
        ],
    },
    ModInfo {
        id: crate::PING,
        name: "Ping",
        description: "Shows your server-reported latency.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.0, 0.1441)),
        settings: &[
            toggle(
                "label",
                "Show ping label",
                "Writes \"ms\" after the number.",
                false,
            ),
            toggle(
                "latency_colors",
                "Color by latency",
                "Green for a good connection, yellow and red for a slow one.",
                false,
            ),
            toggle(
                "hide_unavailable",
                "Hide when unavailable",
                "Hides the box when the server sends no ping.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::DIRECTION,
        name: "Direction",
        description: "Shows your heading as a direction, compass point or degrees.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.0, 0.4234)),
        settings: &[
            choice(
                "format",
                "Display",
                "Shows the direction as a name with its axis, a compass point or degrees.",
                &["Name + axis", "Compass", "Degrees"],
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::CUSTOM_CROSSHAIR,
        name: "Custom crosshair",
        description: "Customize the aiming mark at the center of your screen.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            choice(
                "shape",
                "Shape",
                "The form of the crosshair until you draw your own.",
                &[
                    "Cross",
                    "Gapped cross",
                    "Dot",
                    "Circle",
                    "Circle with dot",
                    "Cross with dot",
                    "T-shape",
                    "X",
                    "Square",
                    "Arrow",
                ],
            ),
            range(
                "size",
                "Size",
                "How big the crosshair is.",
                (2.0, 10.0, 1.0),
                5.0,
            ),
            range(
                "scale",
                "Scale",
                "Makes the whole crosshair bigger or smaller.",
                (0.5, 3.0, 0.25),
                1.0,
            ),
            toggle(
                "fixed_scale",
                "Ignore GUI scale",
                "Keeps the crosshair the same size when you change the GUI scale.",
                false,
            ),
            choice(
                "color",
                "Color",
                "Color of the crosshair. Pick Custom to use your own color.",
                &["White", "Red", "Green", "Cyan", "Yellow", "Custom"],
            ),
            color(
                "custom_color",
                "Custom color",
                "Your own color. It is used when Color is set to Custom.",
                0xffffffff,
                false,
            ),
            range(
                "opacity",
                "Opacity",
                "How solid the crosshair is, in percent.",
                (10.0, 100.0, 5.0),
                100.0,
            ),
            range(
                "thickness",
                "Line thickness",
                "How thick the crosshair lines are.",
                (1.0, 3.0, 0.5),
                1.0,
            ),
            range(
                "gap",
                "Center gap",
                "Empty space in the middle of the cross.",
                (1.0, 5.0, 0.5),
                1.0,
            ),
            toggle(
                "dot",
                "Center dot",
                "Adds a dot in the middle of any shape.",
                false,
            ),
            range(
                "dot_size",
                "Dot size",
                "How wide the center dot is.",
                (1.0, 6.0, 0.5),
                1.0,
            ),
            toggle(
                "outline",
                "Outline",
                "Adds an edge so the crosshair shows on bright blocks.",
                false,
            ),
            color(
                "outline_color",
                "Outline color",
                "Color of the outline.",
                0x000000ff,
                false,
            ),
            range(
                "outline_thickness",
                "Outline thickness",
                "How wide the outline is.",
                (0.5, 2.0, 0.5),
                0.5,
            ),
            toggle(
                "vanilla_blend",
                "Vanilla blending",
                "Inverts the colors behind the crosshair, like vanilla, so it shows on any background.",
                false,
            ),
            toggle(
                "third_person",
                "Show in third person",
                "Vanilla hides the crosshair in third person.",
                false,
            ),
            toggle(
                "hide_in_chat",
                "Hide while chat is open",
                "Hides the crosshair when you type in chat.",
                false,
            ),
            toggle(
                "hide_spectator",
                "Hide in spectator mode",
                "Hides the crosshair when you are a spectator.",
                false,
            ),
            toggle(
                "highlight",
                "Highlight on entity",
                "Changes the color when you aim at a player or mob. Only the look changes.",
                false,
            ),
            color(
                "highlight_color",
                "Highlight color",
                "Color used when you aim at a player or mob.",
                0xff5555ff,
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::ZOOM,
        name: "Zoom",
        description: "Magnifies your view while you hold the zoom key.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            key(
                "Zoom key",
                "Hold this key or mouse button to zoom.",
                KeyBind::single(crate::keys::KEY_C),
            ),
            range(
                "fov_percent",
                "Starting field of view",
                "How far you zoom in at first. Lower is closer.",
                (10.0, 75.0, 5.0),
                crate::zoom::DEFAULT_FOV_PERCENT,
            ),
            toggle(
                "scroll",
                "Scroll to adjust",
                "The mouse wheel zooms in and out while you hold the key.",
                true,
            ),
            toggle(
                "smooth",
                "Smooth transition",
                "Eases into the zoom instead of jumping.",
                true,
            ),
            toggle(
                "hide_hand",
                "Hide hand",
                "Hides your hand while you are zooming.",
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::FLY_BOOST,
        name: "Creative fly boost",
        description: "Flies faster in creative when you hold sprint.",
        category: Category::PvpHud,
        new: true,
        hud: None,
        settings: &[range(
            "multiplier",
            "Speed multiplier",
            "Extra speed on top of vanilla sprint flight. Servers can turn this off.",
            (
                crate::fly_boost::MIN_MULTIPLIER,
                crate::fly_boost::MAX_MULTIPLIER,
                0.5,
            ),
            crate::fly_boost::DEFAULT_MULTIPLIER,
        )],
    },
    ModInfo {
        id: crate::ITEM_COUNTER,
        name: "Item counter",
        description: "Counts one item across your inventory and hotbar.",
        category: Category::PvpHud,
        new: true,
        hud: Some((1.0, 0.3364)),
        settings: &[
            choice(
                "item",
                "Item",
                "The item that is counted in your inventory and hotbar.",
                COUNTER_ITEMS,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::PLAYTIME,
        name: "Playtime",
        description: "Shows how long you have been in this session.",
        category: Category::PvpHud,
        new: true,
        hud: Some((1.0, 0.4324)),
        settings: &[
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::DAY_COUNTER,
        name: "Day counter",
        description: "Shows the in-game day, counted like the F3 screen.",
        category: Category::PvpHud,
        new: true,
        hud: Some((1.0, 0.5625)),
        settings: &[
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::STOPWATCH,
        name: "Stopwatch",
        description: "A stopwatch on a key: press to start, again to stop, again to reset.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.5, 0.175)),
        settings: &[
            key(
                "Stopwatch key",
                "Starts, stops and resets the stopwatch. Set a key to use it.",
                KeyBind::NONE,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::COMBO,
        name: "Combo counter",
        description: "Counts your hits on players in a row without taking damage.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.7, 0.1)),
        settings: &[
            toggle(
                "hide_zero",
                "Hide at 0",
                "Shows the counter only during a combo.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::HEALTH_INDICATOR,
        name: "Health indicator",
        description: "Shows the health of other players under their name tag and above mobs.",
        category: Category::PvpHud,
        new: true,
        hud: None,
        settings: &[
            choice(
                "display",
                "Display",
                "Shows health as hearts or as a number.",
                &["Hearts", "Number"],
            ),
            toggle(
                "color_by_health",
                "Color by health",
                "Colors the display green, yellow, or red as health changes.",
                false,
            ),
            toggle(
                "players",
                "Show on players",
                "Shows health under the name tags of other players.",
                true,
            ),
            toggle(
                "mobs",
                "Show above mobs",
                "Shows health above mobs too.",
                true,
            ),
        ],
    },
    ModInfo {
        id: crate::BLOCK_INFO,
        name: "Block info",
        description: "Shows the name of the block you are looking at and the tool it needs.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.5, 0.37)),
        settings: &[
            toggle(
                "icon",
                "Show icon",
                "Shows the block's item icon next to its name.",
                true,
            ),
            toggle(
                "tool",
                "Show tool",
                "Shows the tool the block needs: green if your held item can mine it.",
                true,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::COOLDOWNS,
        name: "Cooldowns",
        description: "Shows a timer after you throw an ender pearl or eat a golden apple.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.5, 0.25)),
        settings: &[
            range(
                "pearl_seconds",
                "Ender pearl timer (0 = off)",
                "Seconds the timer runs after you throw an ender pearl.",
                (0.0, 60.0, 1.0),
                15.0,
            ),
            range(
                "apple_seconds",
                "Golden apple timer (0 = off)",
                "Seconds the timer runs after you eat a golden apple.",
                (0.0, 60.0, 1.0),
                0.0,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::CLOCK,
        name: "Clock",
        description: "Shows the local time.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.5, 0.1)),
        settings: &[
            choice(
                "format",
                "Time format",
                "Shows the time as 14:30 or as 2:30 PM.",
                &["24-hour", "12-hour"],
            ),
            toggle(
                "seconds",
                "Show seconds",
                "Adds seconds to the time.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::PACK_DISPLAY,
        name: "Pack display",
        description: "Lists your active resource packs and opens the pack organizer in game.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.2, 0.1)),
        settings: &[
            toggle(
                "server_pack",
                "Show server pack",
                "Also lists the pack the server sent.",
                true,
            ),
            range(
                "rows",
                "Rows",
                "How many packs are listed at most.",
                (1.0, 10.0, 1.0),
                5.0,
            ),
            key(
                "Organizer key",
                "Opens the resource pack organizer, where you turn packs on and off and change their order.",
                KeyBind::NONE,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::SERVER_ADDRESS,
        name: "Server address",
        description: "Shows the address of the server you joined.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.0, 0.93)),
        settings: &[
            toggle(
                "show_logo",
                "Show Logo",
                "Shows the server logo from the address.",
                false,
            ),
            toggle(
                "hide_port",
                "Hide Port",
                "Hides the port number from the address.",
                false,
            ),
            toggle(
                "singleplayer",
                "Show Singleplayer",
                "Shows the word Singleplayer when you play alone.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::MEMORY,
        name: "Memory",
        description: "Shows how much memory the game process uses.",
        category: Category::Performance,
        new: true,
        hud: Some((1.0, 0.5)),
        settings: &[
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::TOGGLE_SNEAK,
        name: "Toggle sneak",
        description: "Press sneak once to keep sneaking.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.0, 0.5375)),
        settings: &[
            toggle(
                "status",
                "Show status text",
                "Shows a short line on screen while the toggle is on.",
                true,
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::HURT_CAM,
        name: "Hurt cam",
        description: "Scales the camera tilt when you take damage.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[range(
            "strength",
            "Tilt strength",
            "100 % is the normal tilt, 0 % turns it off.",
            (0.0, 100.0, 5.0),
            100.0,
        )],
    },
    ModInfo {
        id: crate::BLOCK_OUTLINE,
        name: "Block outline",
        description: "Changes the colour, thickness and fill of the block selection outline.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            color(
                "color",
                "Outline color",
                "Color of the lines around the block you look at.",
                0x00000066,
                true,
            ),
            range(
                "thickness",
                "Line thickness",
                "How thick the outline lines are.",
                (1.0, 5.0, 0.5),
                2.0,
            ),
            toggle(
                "fill",
                "Fill selected faces",
                "Tints the faces of the block you look at.",
                false,
            ),
            color(
                "fill_color",
                "Fill color",
                "Color of the tint on the faces.",
                0xffffff33,
                true,
            ),
        ],
    },
    ModInfo {
        id: crate::FOV_CHANGER,
        name: "FOV changer",
        description: "Sets a custom field of view up to 150 and stops sprinting and speed effects from changing it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "custom_fov",
                "Use custom FOV",
                "Use the field of view below instead of the Options one.",
                false,
            ),
            range(
                "fov",
                "Field of view",
                "Your field of view in degrees.",
                (30.0, 150.0, 1.0),
                90.0,
            ),
            toggle(
                "no_sprint",
                "Hide sprint FOV change",
                "Your view does not widen when you sprint.",
                true,
            ),
            toggle(
                "no_effects",
                "Hide speed and slowness FOV change",
                "Your view does not change with speed or slowness effects.",
                true,
            ),
        ],
    },
    ModInfo {
        id: crate::HIT_COLOUR,
        name: "Hit colour",
        description: "Changes the colour and strength of the red flash on hurt entities.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            color(
                "color",
                "Flash color",
                "Color of the flash on a hurt player or mob.",
                0xff0000ff,
                false,
            ),
            range(
                "strength",
                "Flash strength",
                "How strong the flash is. 30 % is the normal flash.",
                (0.0, 100.0, 5.0),
                30.0,
            ),
        ],
    },
    ModInfo {
        id: crate::NICK_HIDER,
        name: "Nick hider",
        description: "Replaces your own name with a custom text on your screen. Servers never see it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[toggle(
            "skin",
            "Hide skin (show Steve or Alex)",
            "Shows the default skin for you instead of your own.",
            false,
        )],
    },
    ModInfo {
        id: crate::NAMETAG,
        name: "Nametag",
        description: "Changes how name tags are drawn: the dark box, a text shadow and the size. Drawing only.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "background",
                "Background",
                "Draws the dark box behind the name tag text, like vanilla.",
                true,
            ),
            toggle(
                "shadow",
                "Text shadow",
                "Draws a dark shadow behind the name tag text.",
                false,
            ),
            range(
                "scale",
                "Scale",
                "How big name tags are. 1.0 is the vanilla size.",
                (0.5, 2.0, 0.1),
                1.0,
            ),
        ],
    },
    ModInfo {
        id: crate::GLINT_COLOR,
        name: "Glint color",
        description: "Changes the color and speed of the enchantment glint.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            color(
                "color",
                "Color",
                "Color of the shine on enchanted items.",
                crate::glint::DEFAULT_COLOR,
                false,
            ),
            range(
                "strength",
                "Strength",
                "How bright the shine is.",
                (20.0, 200.0, 10.0),
                crate::glint::DEFAULT_STRENGTH,
            ),
            range(
                "speed",
                "Speed",
                "How fast the shine moves. 100 % is the normal speed, 0 % stops it.",
                (0.0, crate::glint::MAX_SPEED, 10.0),
                crate::glint::DEFAULT_SPEED,
            ),
            toggle(
                "shiny_potions",
                "Shiny potions",
                "Adds the shine to every potion.",
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::MOTION_BLUR,
        name: "Motion blur",
        description: "Blends each frame of the world with the one before it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[range(
            "strength",
            "Strength",
            "How long the trail of old frames stays.",
            (
                crate::motion_blur::MIN_STRENGTH,
                crate::motion_blur::MAX_STRENGTH,
                1.0,
            ),
            crate::motion_blur::DEFAULT_STRENGTH,
        )],
    },
    ModInfo {
        id: crate::SHADERS,
        name: "Shaders",
        description: "Runs a shader pack over the drawn world.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "strength",
                "Strength",
                "How strong the effect is, in packs that support it.",
                (0.0, 1.0, 0.05),
                crate::shaders::DEFAULT_STRENGTH,
            ),
            toggle(
                "debug_view",
                "Debug view",
                "Asks the pack to show its debug picture.",
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::PARTICLE_CHANGER,
        name: "Particle changer",
        description: "Shows more or bigger crit and sharpness particles when hits land.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "crit_multiplier",
                "Crit particles",
                "How many times the crit particles of a hit are drawn.",
                (1.0, crate::hit_particles::MAX_MULTIPLIER, 1.0),
                1.0,
            ),
            range(
                "sharpness_multiplier",
                "Sharpness particles",
                "How many times the sharpness particles of a hit are drawn.",
                (1.0, crate::hit_particles::MAX_MULTIPLIER, 1.0),
                1.0,
            ),
            toggle(
                "always_show",
                "Always show on your hits",
                "Your own crits show once per hit, whether the server sends them or not.",
                false,
            ),
            range(
                "size",
                "Particle size",
                "Size of crit and sharpness particles. 100 % is the normal size.",
                (
                    crate::hit_particles::MIN_SIZE,
                    crate::hit_particles::MAX_SIZE,
                    10.0,
                ),
                100.0,
            ),
        ],
    },
    ModInfo {
        id: crate::MENU_BLUR,
        name: "Menu blur",
        description: "Blurs the game behind menus and inventories and sets its colour strength.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "strength",
                "Blur strength",
                "How far the blur spreads.",
                (
                    crate::menu_blur::MIN_STRENGTH,
                    crate::menu_blur::MAX_STRENGTH,
                    1.0,
                ),
                crate::menu_blur::DEFAULT_STRENGTH,
            ),
            range(
                "saturation",
                "Saturation",
                "Colour strength behind menus. 0 % is grey, 100 % is normal.",
                (0.0, crate::menu_blur::MAX_SATURATION, 10.0),
                crate::menu_blur::DEFAULT_SATURATION,
            ),
        ],
    },
    ModInfo {
        id: crate::SPEEDOMETER,
        name: "Speedometer",
        description: "Shows how fast you move.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.25, 0.21)),
        settings: &[
            choice(
                "unit",
                "Unit",
                "Blocks per second or kilometres per hour. One block is one metre.",
                &["b/s", "km/h"],
            ),
            toggle(
                "vertical",
                "Count height",
                "Adds falling and jumping to the speed.",
                false,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::SATURATION,
        name: "Saturation",
        description: "Shows the saturation the server sent with your food level.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.0, 0.85)),
        settings: &[
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::COMPASS,
        name: "Compass",
        description: "A compass strip that turns with you.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.5, 0.0)),
        settings: &[
            range(
                "width",
                "Width",
                "How wide the strip is.",
                (80.0, 240.0, 10.0),
                120.0,
            ),
            toggle(
                "degrees",
                "Show degrees",
                "Writes your heading in degrees under the strip.",
                false,
            ),
            toggle("corners", "Show corners", "Adds NE, SE, SW and NW.", true),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::INVENTORY_HUD,
        name: "Inventory HUD",
        description: "Shows the items of your inventory on the screen.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.54, 0.6)),
        settings: &[
            toggle(
                "slots",
                "Slot boxes",
                "Draws a box behind every slot.",
                true,
            ),
            toggle(
                "hide_empty",
                "Hide when empty",
                "Hides the panel while the inventory is empty.",
                true,
            ),
            BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::PAPER_DOLL,
        name: "Paper doll",
        description: "Shows your own player model on the screen.",
        category: Category::PvpHud,
        new: true,
        hud: Some((0.8, 0.43)),
        settings: &[
            choice(
                "show",
                "Show",
                "Always, or only while you sprint, sneak, fly or burn.",
                &["Always", "While moving fast"],
            ),
            choice(
                "side",
                "Looks to",
                "Which way the model looks.",
                &["Right", "Left"],
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::LOW_FIRE,
        name: "Low fire",
        description: "Lowers the flames on your screen while you burn.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "lower",
                "Lower by",
                "How far the flames move down. 0 % is vanilla.",
                (0.0, 100.0, 5.0),
                50.0,
            ),
            range(
                "opacity",
                "Opacity",
                "How solid the flames are. 100 % is vanilla.",
                (20.0, 100.0, 5.0),
                100.0,
            ),
        ],
    },
    ModInfo {
        id: crate::VIEW_MODEL,
        name: "View model",
        description: "Moves and resizes your hand and the item in it. Drawing only.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "size",
                "Size",
                "Size of the hand and the held item. 100 % is vanilla.",
                (40.0, 160.0, 5.0),
                100.0,
            ),
            range(
                "x",
                "Left and right",
                "Moves the hand. Negative is left.",
                (-60.0, 60.0, 2.0),
                0.0,
            ),
            range(
                "y",
                "Up and down",
                "Moves the hand. Negative is down.",
                (-60.0, 60.0, 2.0),
                0.0,
            ),
            range(
                "z",
                "Near and far",
                "Moves the hand. Negative is farther away.",
                (-60.0, 60.0, 2.0),
                0.0,
            ),
        ],
    },
    ModInfo {
        id: crate::LOW_HEALTH,
        name: "Low health warning",
        description: "Tints the edges of the screen red while your health is low.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "hearts",
                "Below hearts",
                "The warning starts below this many hearts.",
                (1.0, 10.0, 0.5),
                4.0,
            ),
            range(
                "strength",
                "Strength",
                "How strong the red edges are.",
                (10.0, 100.0, 5.0),
                70.0,
            ),
            toggle("pulse", "Pulse", "Lets the warning beat slowly.", true),
        ],
    },
    ModInfo {
        id: crate::SCOREBOARD,
        name: "Scoreboard",
        description: "Changes the scoreboard on the side of the screen.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "hide_numbers",
                "Hide numbers",
                "Hides the red numbers.",
                true,
            ),
            toggle(
                "hide",
                "Hide scoreboard",
                "Hides the whole scoreboard.",
                false,
            ),
            toggle(
                "shadow",
                "Text shadow",
                "Draws the text with a shadow.",
                false,
            ),
            choice(
                "side",
                "Default side",
                "Which side of the screen the scoreboard starts on before you move it.",
                &["Right", "Left"],
            ),
            range(
                "scale",
                "Default size",
                "Size of the scoreboard before you move it. 100 % is vanilla.",
                (50.0, 150.0, 5.0),
                100.0,
            ),
            range(
                "background",
                "Background",
                "How dark the background is. 100 % is vanilla, 0 % hides it.",
                (0.0, 200.0, 10.0),
                100.0,
            ),
            range(
                "offset",
                "Default vertical offset",
                "Moves the default scoreboard in % of the screen. Negative is up.",
                (-45.0, 45.0, 1.0),
                0.0,
            ),
        ],
    },
    ModInfo {
        id: crate::CHAT,
        name: "Chat",
        description: "Adds times, stacked repeats and a smooth chat.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "stack",
                "Stack repeats",
                "Shows a repeated message once with a counter.",
                true,
            ),
            toggle(
                "timestamps",
                "Timestamps",
                "Writes the local time in front of new messages.",
                false,
            ),
            toggle("smooth", "Smooth messages", "New messages slide in.", true),
            range(
                "background",
                "Background",
                "How dark the background is. 100 % is vanilla, 0 % hides it.",
                (0.0, 200.0, 10.0),
                100.0,
            ),
            range(
                "history",
                "History",
                "How many lines the chat keeps. Vanilla keeps 100.",
                (100.0, 1000.0, 100.0),
                500.0,
            ),
        ],
    },
    ModInfo {
        id: crate::TAB_LIST,
        name: "Tab list",
        description: "Changes the player list that the Tab key opens.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "ping_numbers",
                "Ping as numbers",
                "Shows the ping in milliseconds instead of bars.",
                true,
            ),
            toggle(
                "header",
                "Show header",
                "Shows the text above the list.",
                true,
            ),
            toggle(
                "footer",
                "Show footer",
                "Shows the text below the list.",
                true,
            ),
            toggle("heads", "Show heads", "Shows the player skin heads.", true),
            range(
                "scale",
                "Size",
                "Size of the list. 100 % is vanilla.",
                (50.0, 150.0, 5.0),
                100.0,
            ),
            range(
                "background",
                "Background",
                "How dark the background is. 100 % is vanilla, 0 % hides it.",
                (0.0, 200.0, 10.0),
                100.0,
            ),
        ],
    },
    ModInfo {
        id: crate::TITLES,
        name: "Titles",
        description: "Changes the big titles and the text above the hotbar.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle("titles", "Show titles", "Shows titles and subtitles.", true),
            toggle(
                "action_bar",
                "Show action bar",
                "Shows the text above the hotbar.",
                true,
            ),
            range(
                "scale",
                "Title size",
                "Size of titles and subtitles. 100 % is vanilla.",
                (30.0, 150.0, 5.0),
                70.0,
            ),
            range(
                "opacity",
                "Title opacity",
                "How solid titles are. 100 % is vanilla.",
                (20.0, 100.0, 5.0),
                100.0,
            ),
            range(
                "offset",
                "Up and down",
                "Moves titles in % of the screen. Negative is up.",
                (-40.0, 40.0, 1.0),
                0.0,
            ),
        ],
    },
    ModInfo {
        id: crate::BOSS_BAR,
        name: "Boss bar",
        description: "Changes the boss bar at the top of the screen.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "hide",
                "Hide boss bar",
                "Hides the bar and its name.",
                false,
            ),
            toggle("name", "Show name", "Shows the name above the bar.", true),
            range(
                "scale",
                "Default size",
                "Size of the bar before you move it. 100 % is vanilla.",
                (50.0, 150.0, 5.0),
                100.0,
            ),
            range(
                "offset",
                "Default vertical offset",
                "Moves the default bar down.",
                (0.0, 100.0, 2.0),
                0.0,
            ),
        ],
    },
    ModInfo {
        id: crate::ACTION_BAR,
        name: "Action bar",
        description: "Moves and resizes the text above the hotbar that servers send. Drawing only.",
        category: Category::Visual,
        new: true,
        hud: Some((0.5, 0.73)),
        settings: &[
            toggle(
                "shadow",
                "Text shadow",
                "Draws a shadow behind the text. Vanilla has none.",
                false,
            ),
            NO_BACKGROUND,
            BLUR,
            BACKGROUND_COLOR,
            TEXT_COLOR,
            BORDER,
            BORDER_COLOR,
            MATCH_THEME,
        ],
    },
    ModInfo {
        id: crate::TNT_COUNTDOWN,
        name: "TNT countdown",
        description: "Shows the seconds left above lit TNT.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[],
    },
    ModInfo {
        id: crate::CHUNK_BORDERS,
        name: "Chunk borders",
        description: "Draws lines on the edges of the chunk you stand in, like F3+G.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            color(
                "color",
                "Line color",
                "Color of the lines around your chunk.",
                0xffff55ff,
                false,
            ),
            toggle(
                "grid",
                "Grid",
                "Adds lines every 2 blocks on the walls of your chunk.",
                true,
            ),
            toggle(
                "nearby",
                "Nearby chunks",
                "Also marks the corners of the chunks around you.",
                false,
            ),
            range(
                "radius",
                "Nearby radius",
                "How many chunks around you get corner lines.",
                (1.0, 8.0, 1.0),
                2.0,
            ),
            color(
                "nearby_color",
                "Nearby color",
                "Color of the corner lines of nearby chunks.",
                0xff5555ff,
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::HITBOX,
        name: "Hitbox",
        description: "Colors the F3+B hitboxes. The boxes keep the vanilla size and never show whether a target is in reach.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            color(
                "players",
                "Players",
                "Color of player hitboxes.",
                0xffffffff,
                false,
            ),
            color(
                "mobs",
                "Mobs",
                "Color of mob and animal hitboxes.",
                0xffffffff,
                false,
            ),
            color(
                "other",
                "Other",
                "Color of dropped items, arrows and other objects.",
                0xffffffff,
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::ITEMS_2D,
        name: "2D items",
        description: "Draws dropped items as flat pictures that face you, one per stack. Blocks stay 3D. Drawing only.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[],
    },
    ModInfo {
        id: crate::ITEM_PHYSICS,
        name: "Item physics",
        description: "Dropped items lie flat on the ground instead of floating and spinning. Drawing only: where items are and when you pick them up stays vanilla.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[],
    },
    ModInfo {
        id: crate::KILL_SOUNDS,
        name: "Kill sounds",
        description: "Plays a sound of your choice on your screen when a player you just hit dies. Only you hear it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            choice(
                "sound",
                "Sound",
                "Which sound plays when you get a kill.",
                KILL_SOUND_NAMES,
            ),
            range(
                "volume",
                "Volume",
                "How loud the kill sound is.",
                (10.0, 100.0, 5.0),
                80.0,
            ),
            toggle(
                "players_only",
                "Players only",
                "Plays the sound only for players. Turn it off to hear it for mobs and animals too.",
                true,
            ),
        ],
    },
    ModInfo {
        id: crate::SCROLL_TOOLTIPS,
        name: "Scrollable tooltips",
        description: "Scroll item tooltips that are taller than the screen with the mouse wheel.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[range(
            "lines",
            "Lines per notch",
            "How many lines one wheel notch scrolls.",
            (1.0, 5.0, 1.0),
            1.0,
        )],
    },
    ModInfo {
        id: crate::ENVIRONMENT,
        name: "Environment",
        description: "Sets your own time of day, weather, fog and clouds. Only you see it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            choice(
                "time",
                "Time",
                "Keeps the sky at one time of day.",
                &["Server", "Morning", "Noon", "Sunset", "Night", "Custom"],
            ),
            range(
                "custom_time",
                "Custom time",
                "Time for Custom, in game ticks: 0 sunrise, 6000 noon, 18000 midnight.",
                (0.0, 23_750.0, 250.0),
                6000.0,
            ),
            choice(
                "weather",
                "Weather",
                "Shows this weather instead of the server's.",
                &["Server", "Clear", "Rain", "Thunder"],
            ),
            choice(
                "fog",
                "Fog",
                "Starts the fog farther away.",
                &["Normal", "Less", "Minimal", "Custom"],
            ),
            range(
                "fog_distance",
                "Custom fog start",
                "For Custom: where fog starts, in % of the render distance.",
                (75.0, 99.0, 1.0),
                90.0,
            ),
            toggle("hide_clouds", "Hide clouds", "Removes the clouds.", false),
        ],
    },
    ModInfo {
        id: crate::CUSTOM_SKY,
        name: "Custom sky",
        description: "Draws a new sky: a built-in one or the sky from your resource pack. Only you see it.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            choice(
                "sky",
                "Sky",
                "Which sky to draw. Resource pack uses the sky files of your active pack.",
                &["Nebula", "Sunset", "Clean", "Resource pack"],
            ),
            range(
                "brightness",
                "Brightness",
                "How bright the sky is.",
                (10.0, 150.0, 5.0),
                100.0,
            ),
            range(
                "speed",
                "Rotation speed",
                "How fast the sky turns. 0 stops it.",
                (0.0, 300.0, 10.0),
                100.0,
            ),
            toggle(
                "sun",
                "Show sun",
                "Draws the normal sun over the sky.",
                true,
            ),
            toggle(
                "moon",
                "Show moon",
                "Draws the normal moon over the sky.",
                true,
            ),
            toggle(
                "stars",
                "Show stars",
                "Draws the normal stars over the sky.",
                false,
            ),
        ],
    },
    ModInfo {
        id: crate::FULLBRIGHT,
        name: "Fullbright",
        description: "Lights up dark caves and nights so you can see everything.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "brightness",
                "Brightness",
                "How much light is added. 100 % is full light.",
                (10.0, 100.0, 5.0),
                100.0,
            ),
            key(
                "Toggle key",
                "A key that turns fullbright on and off in game.",
                KeyBind::NONE,
            ),
        ],
    },
    ModInfo {
        id: crate::WAYPOINTS,
        name: "Waypoints",
        description: "Marks places you save yourself, with a name, a color, the distance and a beacon line. Saved per server and per world.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            key(
                "Waypoints key",
                "Opens the waypoint list, where you add a waypoint where you stand.",
                KeyBind::single(crate::keys::KEY_B),
            ),
            toggle(
                "beacon",
                "Beacon line",
                "Draws a colored line from the ground to the sky at each waypoint.",
                true,
            ),
            toggle(
                "distance",
                "Show distance",
                "Shows how many blocks away each waypoint is.",
                true,
            ),
            range(
                "max_distance",
                "Max distance",
                "Waypoints farther away than this are hidden. 0 shows all.",
                (0.0, 10000.0, 100.0),
                0.0,
            ),
        ],
    },
    ModInfo {
        id: crate::SMOOTH_SWAP,
        name: "Smooth item swap",
        description: "Your held item dips and rises smoothly when you switch items, instead of in straight steps.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            range(
                "speed",
                "Speed",
                "How fast the swap is. 100 % takes as long as vanilla.",
                (50.0, 300.0, 10.0),
                150.0,
            ),
            range(
                "depth",
                "Depth",
                "How far the item dips. 100 % goes all the way down, as in vanilla.",
                (10.0, 100.0, 5.0),
                60.0,
            ),
        ],
    },
    ModInfo {
        id: crate::OLD_ANIMATIONS,
        name: "1.7 animations",
        description: "Brings back the 1.7 look of blocking, the bow, held items, eating and the red armor flash. Drawing only.",
        category: Category::Visual,
        new: true,
        hud: None,
        settings: &[
            toggle(
                "block_hit",
                "Swing while blocking",
                "Your sword swings when you click while blocking.",
                true,
            ),
            toggle(
                "block_pose",
                "1.7 blocking (first person)",
                "Holds the sword lower and closer when you block, like in 1.7.",
                true,
            ),
            toggle(
                "bow_pose",
                "1.7 bow pose (first person)",
                "Holds and draws the bow at the 1.7 angle.",
                true,
            ),
            toggle(
                "first_person_items",
                "1.7 rod position (first person)",
                "Holds the fishing rod like in 1.7.",
                true,
            ),
            toggle(
                "third_person_item",
                "1.7 held item (third person)",
                "Other players hold items like in 1.7.",
                true,
            ),
            toggle(
                "armour_tint",
                "Red armor flash when hurt",
                "Armor flashes red with the body when hit.",
                false,
            ),
            toggle(
                "eating",
                "1.7 eating and drinking",
                "Uses the 1.7 eating and drinking motion.",
                true,
            ),
            toggle(
                "use_swing",
                "Swing while using items",
                "Arm keeps swinging while you hold attack and use an item. Client only.",
                false,
            ),
        ],
    },
];

pub fn find(id: &str) -> Option<&'static ModInfo> {
    BUILTIN.iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_and_setting_keys_are_unique_and_well_formed() {
        let ids: HashSet<_> = BUILTIN.iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), BUILTIN.len());
        for info in BUILTIN {
            assert!(crate::control::valid_id(info.id), "{}", info.id);
            let keys: HashSet<_> = info.settings.iter().map(|s| s.key).collect();
            assert_eq!(keys.len(), info.settings.len(), "{}", info.id);
            for setting in info.settings {
                assert!(
                    !setting.help.is_empty() && setting.help.len() <= 90,
                    "{} {}",
                    info.id,
                    setting.key
                );
                match setting.kind {
                    SettingKind::Choice { options, default } => assert!(default < options.len()),
                    SettingKind::Range {
                        min,
                        max,
                        default,
                        step,
                    } => assert!(min < max && (min..=max).contains(&default) && step > 0.0),
                    SettingKind::Toggle { .. } => {}
                    SettingKind::Key { default } => {
                        assert!(default.codes().all(crate::keys::valid_code))
                    }
                    SettingKind::Color { default, alpha } => {
                        assert!(alpha || default & 0xff == 0xff)
                    }
                }
            }
            if info.hud.is_some() {
                for style in STYLE_KEYS {
                    assert!(info.setting(style).is_some(), "{} {style}", info.id);
                }
            }
            if let Some((x, y)) = info.hud {
                assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
            }
        }
        assert_eq!(
            find(crate::FREELOOK).map(|m| m.category),
            Some(Category::Visual)
        );
        assert!(find("reach").is_none());
    }
}
