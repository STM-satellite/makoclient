//! The expressions of `uniform.<type>.<name>` and `variable.<type>.<name>` in `shaders.properties`.
//!
//! An expression becomes a flat list of steps, each using the results of earlier ones. All of them run every
//! frame, so `smooth` goes on inside branches that are not taken, and nothing recurses but the parser.

use std::collections::HashMap;

use crate::layout::{CUSTOM_UNIFORM_SLOTS, CustomEntry, CustomUniformType, MakoPackGlobals};

/// How deep parentheses, calls and unary operators can go.
const MAX_NESTING: usize = 64;

/// A number is in all four components, so it combines with vectors as it is. Vectors have anything in the
/// components they lack.
type Vector = [f32; 4];
type Matrix4 = [[f32; 4]; 4];

type One = fn(f32) -> f32;
type Two = fn(f32, f32) -> f32;
type Three = fn(f32, f32, f32) -> f32;
type Read = fn(&ExprInputs<'_>) -> Vector;

/// What the built-in names stand for in one frame.
pub struct ExprInputs<'a> {
    /// Matrices, times, the screen size and so on.
    pub globals: &'a MakoPackGlobals,
    /// Seconds since the last frame.
    pub frame_time: f32,
    pub biome: i32,
    pub temperature: f32,
    pub rainfall: f32,
}

/// What carries over between frames: the values of `smooth` by id, and the random generator.
#[derive(Debug, Clone, Default)]
pub struct ExprState {
    smoothers: HashMap<i32, f32>,
    /// 0 before the first number.
    random: u32,
}

impl ExprState {
    /// From 0 to 1, without 1.
    fn random(&mut self) -> f32 {
        let mut bits = if self.random == 0 {
            0x9e37_79b9
        } else {
            self.random
        };
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        self.random = bits;
        (bits >> 8) as f32 / 16_777_216.0
    }

    fn smooth(&mut self, id: i32, target: f32, (up, down): (f32, f32), frame_time: f32) -> f32 {
        let known = self.smoothers.get(&id).copied();
        if !target.is_finite() {
            return known.unwrap_or(0.0);
        }
        let mut next = target;
        if let Some(value) = known {
            let fade = if target > value { up } else { down };
            let time = if frame_time > 0.0 { frame_time } else { 0.0 };
            if fade > 0.0 {
                next = value + (target - value) * (1.0 - (-time / fade).exp());
            }
        }
        if !next.is_finite() {
            next = target;
        }
        self.smoothers.insert(id, next);
        next
    }
}

#[derive(Debug, Clone, Copy)]
enum Matrix {
    Projection,
    ProjectionInverse,
    ModelView,
    ModelViewInverse,
    ShadowProjection,
    ShadowProjectionInverse,
    ShadowModelView,
    ShadowModelViewInverse,
}

/// The matrix with depth from -1 to 1 instead of from 0 to 1.
fn depth_to_gl(matrix: Matrix4) -> Matrix4 {
    matrix.map(|[x, y, z, w]| [x, y, 2.0 * z - w, w])
}

/// The inverse of [`depth_to_gl`]'s result, from the inverse of its argument.
fn depth_from_gl([first, second, third, mut fourth]: Matrix4) -> Matrix4 {
    let half = third.map(|value| 0.5 * value);
    for (value, half) in fourth.iter_mut().zip(half) {
        *value += half;
    }
    [first, second, half, fourth]
}

impl Matrix {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "gbufferProjection" => Self::Projection,
            "gbufferProjectionInverse" => Self::ProjectionInverse,
            "gbufferModelView" => Self::ModelView,
            "gbufferModelViewInverse" => Self::ModelViewInverse,
            "shadowProjection" => Self::ShadowProjection,
            "shadowProjectionInverse" => Self::ShadowProjectionInverse,
            "shadowModelView" => Self::ShadowModelView,
            "shadowModelViewInverse" => Self::ShadowModelViewInverse,
            _ => return None,
        })
    }

    fn read(self, globals: &MakoPackGlobals) -> Matrix4 {
        match self {
            Self::Projection => depth_to_gl(globals.proj),
            Self::ProjectionInverse => depth_from_gl(globals.proj_inv),
            Self::ModelView => globals.view,
            Self::ModelViewInverse => globals.view_inv,
            Self::ShadowProjection => depth_to_gl(globals.shadow_proj),
            Self::ShadowProjectionInverse => depth_from_gl(globals.shadow_proj_inv),
            Self::ShadowModelView => globals.shadow_model_view,
            Self::ShadowModelViewInverse => globals.shadow_model_view_inv,
        }
    }
}

fn truth(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

/// The built-in numbers and vectors, with their sizes.
fn built_in(name: &str) -> Option<(usize, Read)> {
    let found: (usize, Read) = match name {
        "viewWidth" => (1, |from| [from.globals.screen_size[0]; 4]),
        "viewHeight" => (1, |from| [from.globals.screen_size[1]; 4]),
        "aspectRatio" => (1, |from| [from.globals.misc_params[0]; 4]),
        "frameTimeCounter" => (1, |from| [from.globals.time[0]; 4]),
        "worldTime" => (1, |from| [from.globals.time[1].trunc(); 4]),
        "frameCounter" => (1, |from| [from.globals.time[2].trunc(); 4]),
        "sunAngle" => (1, |from| [from.globals.time[3]; 4]),
        "shadowAngle" => (1, |from| {
            let angle = from.globals.time[3];
            [if angle < 0.5 { angle } else { angle - 0.5 }; 4]
        }),
        "rainStrength" => (1, |from| [from.globals.env[0]; 4]),
        "wetness" => (1, |from| [from.globals.env[1]; 4]),
        "fogStart" => (1, |from| [from.globals.fog_params[0]; 4]),
        "fogEnd" => (1, |from| [from.globals.fog_params[1]; 4]),
        "fogDensity" => (1, |from| [from.globals.fog_params[2]; 4]),
        "isEyeInWater" => (1, |from| [from.globals.fog_params[3].trunc(); 4]),
        "nightVision" => (1, |from| [from.globals.vision_params[0]; 4]),
        "blindness" => (1, |from| [from.globals.vision_params[1]; 4]),
        "near" => (1, |from| [from.globals.vision_params[2]; 4]),
        "far" => (1, |from| [from.globals.vision_params[3]; 4]),
        "heldItemId" => (1, |from| [from.globals.misc_params[1].trunc(); 4]),
        "heldBlockLightValue" => (1, |from| [from.globals.misc_params[2].trunc(); 4]),
        "hideGUI" => (1, |from| [truth(from.globals.misc_params[3] > 0.5); 4]),
        "shadowDistance" => (1, |from| [from.globals.shadow_params[1]; 4]),
        "frameTime" => (1, |from| [from.frame_time; 4]),
        "biome" => (1, |from| [from.biome as f32; 4]),
        "temperature" => (1, |from| [from.temperature; 4]),
        "rainfall" => (1, |from| [from.rainfall; 4]),
        "eyeBrightness" => (2, |from| from.globals.eye_params.map(f32::trunc)),
        "eyeBrightnessSmooth" => (2, |from| {
            let [_, _, block, sky] = from.globals.eye_params.map(f32::trunc);
            [block, sky, 0.0, 0.0]
        }),
        "cameraPosition" => (3, |from| from.globals.camera_pos),
        "previousCameraPosition" => (3, |from| from.globals.prev_camera_pos),
        "sunPosition" => (3, |from| from.globals.sun_pos),
        "moonPosition" => (3, |from| from.globals.moon_pos),
        "shadowLightPosition" => (3, |from| from.globals.shadow_light_pos),
        "upPosition" => (3, |from| from.globals.up_pos),
        "fogColor" => (3, |from| from.globals.fog_color),
        "skyColor" => (3, |from| from.globals.sky_color),
        _ => return None,
    };
    Some(found)
}

/// The names after `BIOME_`: those of 1.8.9 first, then what later versions call the same biome.
const BIOMES: &[(i32, &str)] = &[
    (0, "OCEAN"),
    (1, "PLAINS"),
    (2, "DESERT"),
    (3, "EXTREME_HILLS MOUNTAINS WINDSWEPT_HILLS"),
    (4, "FOREST"),
    (5, "TAIGA"),
    (6, "SWAMPLAND SWAMP"),
    (7, "RIVER"),
    (8, "HELL NETHER NETHER_WASTES"),
    (9, "THE_END SKY END"),
    (10, "FROZEN_OCEAN"),
    (11, "FROZEN_RIVER"),
    (12, "ICE_PLAINS ICE_FLATS SNOWY_TUNDRA SNOWY_PLAINS"),
    (13, "ICE_MOUNTAINS SNOWY_MOUNTAINS"),
    (14, "MUSHROOM_ISLAND MUSHROOM_FIELDS"),
    (15, "MUSHROOM_ISLAND_SHORE MUSHROOM_FIELD_SHORE"),
    (16, "BEACH BEACHES"),
    (17, "DESERT_HILLS"),
    (18, "FOREST_HILLS WOODED_HILLS"),
    (19, "TAIGA_HILLS"),
    (20, "EXTREME_HILLS_EDGE SMALLER_EXTREME_HILLS MOUNTAIN_EDGE"),
    (21, "JUNGLE"),
    (22, "JUNGLE_HILLS"),
    (23, "JUNGLE_EDGE SPARSE_JUNGLE"),
    (24, "DEEP_OCEAN"),
    (25, "STONE_BEACH STONE_SHORE STONY_SHORE"),
    (26, "COLD_BEACH SNOWY_BEACH"),
    (27, "BIRCH_FOREST"),
    (28, "BIRCH_FOREST_HILLS"),
    (29, "ROOFED_FOREST DARK_FOREST"),
    (30, "COLD_TAIGA TAIGA_COLD SNOWY_TAIGA"),
    (31, "COLD_TAIGA_HILLS TAIGA_COLD_HILLS SNOWY_TAIGA_HILLS"),
    (
        32,
        "MEGA_TAIGA REDWOOD_TAIGA GIANT_TREE_TAIGA OLD_GROWTH_PINE_TAIGA",
    ),
    (
        33,
        "MEGA_TAIGA_HILLS REDWOOD_TAIGA_HILLS GIANT_TREE_TAIGA_HILLS",
    ),
    (
        34,
        "EXTREME_HILLS_PLUS EXTREME_HILLS_WITH_TREES WOODED_MOUNTAINS WINDSWEPT_FOREST",
    ),
    (35, "SAVANNA"),
    (36, "SAVANNA_PLATEAU SAVANNA_ROCK"),
    (37, "MESA BADLANDS"),
    (
        38,
        "MESA_PLATEAU_F MESA_ROCK WOODED_BADLANDS_PLATEAU WOODED_BADLANDS",
    ),
    (39, "MESA_PLATEAU MESA_CLEAR_ROCK BADLANDS_PLATEAU"),
    // Only later versions have it, but its number was free.
    (127, "THE_VOID VOID"),
    (129, "SUNFLOWER_PLAINS PLAINS_M MUTATED_PLAINS"),
    (130, "DESERT_M MUTATED_DESERT DESERT_LAKES"),
    (
        131,
        "EXTREME_HILLS_M MUTATED_EXTREME_HILLS GRAVELLY_MOUNTAINS WINDSWEPT_GRAVELLY_HILLS",
    ),
    (132, "FLOWER_FOREST FOREST_M MUTATED_FOREST"),
    (133, "TAIGA_M MUTATED_TAIGA TAIGA_MOUNTAINS"),
    (134, "SWAMPLAND_M MUTATED_SWAMPLAND SWAMP_HILLS"),
    (140, "ICE_PLAINS_SPIKES MUTATED_ICE_FLATS ICE_SPIKES"),
    (149, "JUNGLE_M MUTATED_JUNGLE MODIFIED_JUNGLE"),
    (
        151,
        "JUNGLE_EDGE_M MUTATED_JUNGLE_EDGE MODIFIED_JUNGLE_EDGE",
    ),
    (
        155,
        "BIRCH_FOREST_M MUTATED_BIRCH_FOREST TALL_BIRCH_FOREST OLD_GROWTH_BIRCH_FOREST",
    ),
    (
        156,
        "BIRCH_FOREST_HILLS_M MUTATED_BIRCH_FOREST_HILLS TALL_BIRCH_HILLS",
    ),
    (
        157,
        "ROOFED_FOREST_M MUTATED_ROOFED_FOREST DARK_FOREST_HILLS",
    ),
    (158, "COLD_TAIGA_M MUTATED_TAIGA_COLD SNOWY_TAIGA_MOUNTAINS"),
    (
        160,
        "MEGA_SPRUCE_TAIGA MUTATED_REDWOOD_TAIGA GIANT_SPRUCE_TAIGA OLD_GROWTH_SPRUCE_TAIGA",
    ),
    (
        161,
        "MEGA_SPRUCE_TAIGA_HILLS MUTATED_REDWOOD_TAIGA_HILLS GIANT_SPRUCE_TAIGA_HILLS",
    ),
    (
        162,
        "EXTREME_HILLS_PLUS_M MUTATED_EXTREME_HILLS_WITH_TREES MODIFIED_GRAVELLY_MOUNTAINS",
    ),
    (
        163,
        "SAVANNA_M MUTATED_SAVANNA SHATTERED_SAVANNA WINDSWEPT_SAVANNA",
    ),
    (
        164,
        "SAVANNA_PLATEAU_M MUTATED_SAVANNA_ROCK SHATTERED_SAVANNA_PLATEAU",
    ),
    (165, "MESA_BRYCE MESA_M MUTATED_MESA ERODED_BADLANDS"),
    (
        166,
        "MESA_PLATEAU_F_M MUTATED_MESA_ROCK MODIFIED_WOODED_BADLANDS_PLATEAU",
    ),
    (
        167,
        "MESA_PLATEAU_M MUTATED_MESA_CLEAR_ROCK MODIFIED_BADLANDS_PLATEAU",
    ),
];

fn biome(name: &str) -> Option<i32> {
    BIOMES
        .iter()
        .find(|(_, names)| names.split(' ').any(|known| known == name))
        .map(|(id, _)| *id)
}

/// Up to this precedence, operators only take numbers.
const LAST_LOGIC: u8 = 4;

/// The operators between two values with their precedence. `<=` has to come before `<`.
const OPERATORS: [(&str, u8, Two); 13] = [
    ("||", 1, either),
    ("&&", 2, |a, b| truth(a != 0.0 && b != 0.0)),
    ("==", 3, same),
    ("!=", 3, |a, b| truth(a != b)),
    ("<=", 4, |a, b| truth(a <= b)),
    (">=", 4, |a, b| truth(a >= b)),
    ("<", 4, |a, b| truth(a < b)),
    (">", 4, |a, b| truth(a > b)),
    ("+", 5, |a, b| a + b),
    ("-", 5, |a, b| a - b),
    ("*", 6, |a, b| a * b),
    ("/", 6, |a, b| a / b),
    // Has the sign of `a`, unlike `fmod`.
    ("%", 6, |a, b| a % b),
];

fn either(a: f32, b: f32) -> f32 {
    truth(a != 0.0 || b != 0.0)
}

fn same(a: f32, b: f32) -> f32 {
    truth(a == b)
}

fn choose(condition: f32, yes: f32, no: f32) -> f32 {
    if condition != 0.0 { yes } else { no }
}

/// Not `f32::clamp`, which panics if the limits are the wrong way round.
fn clamp(value: f32, low: f32, high: f32) -> f32 {
    value.max(low).min(high)
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let t = clamp((value - from) / (to - from), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sign(value: f32) -> f32 {
    if value > 0.0 {
        1.0
    } else if value < 0.0 {
        -1.0
    } else {
        value
    }
}

fn one_argument(name: &str) -> Option<One> {
    let function: One = match name {
        "abs" => f32::abs,
        "floor" => f32::floor,
        "ceil" => f32::ceil,
        "round" => f32::round,
        "fract" | "frac" => |x| x - x.floor(),
        "sqrt" => f32::sqrt,
        "exp" => f32::exp,
        "exp2" => f32::exp2,
        "exp10" => |x| 10.0_f32.powf(x),
        "log" => f32::ln,
        "log2" => f32::log2,
        "log10" => f32::log10,
        "sin" => f32::sin,
        "cos" => f32::cos,
        "tan" => f32::tan,
        "asin" => f32::asin,
        "acos" => f32::acos,
        "atan" => f32::atan,
        "signum" | "sign" => sign,
        "torad" => f32::to_radians,
        "todeg" => f32::to_degrees,
        _ => return None,
    };
    Some(function)
}

fn two_arguments(name: &str) -> Option<Two> {
    let function: Two = match name {
        "pow" => f32::powf,
        "atan" | "atan2" => f32::atan2,
        "fmod" | "mod" => |x, y| x - y * (x / y).floor(),
        _ => return None,
    };
    Some(function)
}

/// Whether they take vectors comes second.
fn three_arguments(name: &str) -> Option<(Three, bool)> {
    let function: (Three, bool) = match name {
        "clamp" => (clamp, true),
        "mix" => (|a, b, t| a * (1.0 - t) + b * t, true),
        "smoothstep" => (smoothstep, true),
        "between" => (|x, a, b| truth((a..=b).contains(&x)), false),
        "equals" => (|a, b, by| truth((a - b).abs() <= by), false),
        _ => return None,
    };
    Some(function)
}

/// One step of an expression. The `usize` are the numbers of earlier steps, unless it says otherwise.
#[derive(Debug, Clone, Copy)]
enum Step {
    Constant(f32),
    /// By the number of the entry.
    Custom(usize),
    Input(Read),
    /// The second is the number of the column.
    Column(Matrix, usize),
    One(One, usize),
    Two(Two, usize, usize),
    Three(Three, usize, usize, usize),
    /// Every component from a step and the number of a component there.
    Pick([(usize, usize); 4]),
    Smooth {
        id: i32,
        target: usize,
        up: usize,
        down: usize,
    },
    Random,
}

impl Step {
    fn run(
        self,
        values: &[Vector],
        customs: &[Vector],
        state: &mut ExprState,
        inputs: &ExprInputs<'_>,
    ) -> Vector {
        let get = |step: usize| values.get(step).copied().unwrap_or_default();
        match self {
            Self::Constant(value) => [value; 4],
            Self::Custom(index) => customs.get(index).copied().unwrap_or_default(),
            Self::Input(read) => read(inputs),
            Self::Column(matrix, column) => {
                let columns = matrix.read(inputs.globals);
                columns.get(column).copied().unwrap_or_default()
            }
            Self::One(function, a) => get(a).map(function),
            Self::Two(function, a, b) => {
                let mut result = get(a);
                for (value, b) in result.iter_mut().zip(get(b)) {
                    *value = function(*value, b);
                }
                result
            }
            Self::Three(function, a, b, c) => {
                let mut result = get(a);
                for ((value, b), c) in result.iter_mut().zip(get(b)).zip(get(c)) {
                    *value = function(*value, b, c);
                }
                result
            }
            Self::Pick(parts) => parts.map(|(step, component)| {
                let value = get(step);
                value.get(component).copied().unwrap_or_default()
            }),
            Self::Smooth {
                id,
                target,
                up,
                down,
            } => {
                let fades = (get(up)[0], get(down)[0]);
                [state.smooth(id, get(target)[0], fades, inputs.frame_time); 4]
            }
            Self::Random => [state.random(); 4],
        }
    }
}

/// The result of a step, as far as it is known before it runs.
#[derive(Debug, Clone, Copy)]
struct Value {
    step: usize,
    /// 1 is a number or truth value.
    size: usize,
    /// If it is written as a whole number.
    literal: Option<i32>,
}

/// Matrices are only there to read their elements.
#[derive(Clone, Copy)]
enum Operand {
    Value(Value),
    Matrix(Matrix),
}

impl Operand {
    fn value(self) -> Result<Value, String> {
        match self {
            Self::Value(value) => Ok(value),
            Self::Matrix(_) => Err("a matrix can only be used by its elements".to_owned()),
        }
    }
}

/// The size of what comes out when numbers and vectors are combined.
fn common_size(values: &[Value]) -> Result<usize, String> {
    let size = values.iter().map(|value| value.size).max().unwrap_or(1);
    if values.iter().all(|value| [1, size].contains(&value.size)) {
        Ok(size)
    } else {
        Err("the vectors have different sizes".to_owned())
    }
}

fn numbers_only(values: &[Value]) -> Result<(), String> {
    if values.iter().all(|value| value.size == 1) {
        Ok(())
    } else {
        Err("a vector is where a number has to be".to_owned())
    }
}

/// The components `.xy` and the like name in a vector of `size`.
fn swizzle(member: &str, size: usize) -> Option<Vec<usize>> {
    ["xyzw", "rgba", "stpq"].iter().find_map(|set| {
        let parts: Option<Vec<usize>> = member.chars().map(|c| set.find(c)).collect();
        parts.filter(|parts| {
            (1..=4).contains(&parts.len()) && parts.iter().all(|component| *component < size)
        })
    })
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn skip_digits(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_ascii_digit())
}

/// Reads one expression and writes its steps.
struct Compiler<'a> {
    rest: &'a str,
    depth: usize,
    steps: Vec<Step>,
    /// The number and size of the entries before this one.
    customs: &'a HashMap<&'a str, (usize, usize)>,
    /// The last id given to a `smooth` without one. They are negative, those in packs are not.
    automatic_id: &'a mut i32,
    unknown_biomes: Vec<&'a str>,
}

impl<'a> Compiler<'a> {
    /// The step with the result.
    fn entry(&mut self, ty: CustomUniformType) -> Result<usize, String> {
        let value = self.binary(0)?.value()?;
        if !self.rest.trim_start().is_empty() {
            return Err(self.unexpected());
        }
        if value.size != ty.components() {
            return Err(format!("the result is no {}", ty.name()));
        }
        Ok(value.step)
    }

    fn unexpected(&self) -> String {
        let text: String = self.rest.trim_start().chars().take(20).collect();
        if text.is_empty() {
            "it ends too early".to_owned()
        } else {
            format!("did not expect \"{text}\"")
        }
    }

    fn eat(&mut self, text: &str) -> bool {
        let rest = self.rest.trim_start().strip_prefix(text);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn word(&mut self) -> &'a str {
        let text = self.rest.trim_start();
        self.rest = text.trim_start_matches(is_word);
        text.strip_suffix(self.rest).unwrap_or(text)
    }

    fn push(&mut self, step: Step, size: usize) -> Value {
        self.steps.push(step);
        Value {
            step: self.steps.len() - 1,
            size,
            literal: None,
        }
    }

    fn constant(&mut self, value: f32) -> Value {
        self.push(Step::Constant(value), 1)
    }

    fn one(&mut self, function: One, a: Value) -> Value {
        self.push(Step::One(function, a.step), a.size)
    }

    fn two(&mut self, function: Two, a: Value, b: Value) -> Result<Value, String> {
        let size = common_size(&[a, b])?;
        Ok(self.push(Step::Two(function, a.step, b.step), size))
    }

    fn three(&mut self, function: Three, [a, b, c]: [Value; 3]) -> Result<Value, String> {
        let size = common_size(&[a, b, c])?;
        Ok(self.push(Step::Three(function, a.step, b.step, c.step), size))
    }

    fn pick(&mut self, parts: &[(usize, usize)]) -> Value {
        let mut all = [parts.first().copied().unwrap_or_default(); 4];
        for (to, part) in all.iter_mut().zip(parts) {
            *to = *part;
        }
        self.push(Step::Pick(all), parts.len())
    }

    /// The next operator, if it binds at least as tightly as `lowest`.
    fn operator(&mut self, lowest: u8) -> Option<(u8, Two)> {
        let text = self.rest.trim_start();
        let (rest, precedence, function) =
            OPERATORS.iter().find_map(|(name, precedence, function)| {
                Some((text.strip_prefix(name)?, *precedence, *function))
            })?;
        if precedence < lowest {
            return None;
        }
        self.rest = rest;
        Some((precedence, function))
    }

    fn binary(&mut self, lowest: u8) -> Result<Operand, String> {
        let mut left = self.unary()?;
        while let Some((precedence, function)) = self.operator(lowest) {
            let a = left.value()?;
            // A tighter RHS may itself contain a nested call or group. Count the
            // live binary frames too, but not the length of a flat left fold.
            self.depth += 1;
            let b = self.binary(precedence + 1)?.value()?;
            self.depth -= 1;
            if precedence <= LAST_LOGIC {
                numbers_only(&[a, b])?;
            }
            left = Operand::Value(self.two(function, a, b)?);
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Operand, String> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err("it is nested too deeply".to_owned());
        }
        let result = if self.eat("-") {
            let value = self.unary()?.value()?;
            Operand::Value(self.one(|x| -x, value))
        } else if self.eat("+") {
            Operand::Value(self.unary()?.value()?)
        } else if self.eat("!") {
            let value = self.unary()?.value()?;
            numbers_only(&[value])?;
            Operand::Value(self.one(|x| truth(x == 0.0), value))
        } else {
            self.postfix()?
        };
        self.depth -= 1;
        Ok(result)
    }

    fn postfix(&mut self) -> Result<Operand, String> {
        let text = self.rest.trim_start();
        if text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return self.number().map(Operand::Value);
        }
        let mut result = if self.eat("(") {
            let inner = self.binary(0)?;
            if !self.eat(")") {
                return Err(self.unexpected());
            }
            inner
        } else {
            self.name()?
        };
        // A number cannot get here, so in `matrix.1.1` no `.` belongs to one.
        while self.eat(".") {
            let member = self.word();
            result = Operand::Value(self.member(result, member)?);
        }
        Ok(result)
    }

    fn number(&mut self) -> Result<Value, String> {
        let text = self.rest.trim_start();
        let mut rest = skip_digits(text);
        if let Some(fraction) = rest.strip_prefix('.') {
            rest = skip_digits(fraction);
        }
        if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
            let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            let end = skip_digits(digits);
            if end.len() < digits.len() {
                rest = end;
            }
        }
        let digits = text.strip_suffix(rest).unwrap_or(text);
        let value: f32 = digits.parse().map_err(|_| self.unexpected())?;
        let end = rest.strip_prefix(['f', 'F']).unwrap_or(rest);
        if end.starts_with(is_word) {
            return Err(self.unexpected());
        }
        self.rest = end;
        let mut result = self.constant(value);
        if end.len() == rest.len() {
            result.literal = digits.parse().ok();
        }
        Ok(result)
    }

    fn name(&mut self) -> Result<Operand, String> {
        let name = self.word();
        if name.is_empty() {
            return Err(self.unexpected());
        }
        if self.eat("(") {
            let arguments = self.arguments()?;
            return self.call(name, &arguments).map(Operand::Value);
        }
        let value = if name == "true" {
            self.constant(1.0)
        } else if name == "false" {
            self.constant(0.0)
        } else if let Some(&(index, size)) = self.customs.get(name) {
            self.push(Step::Custom(index), size)
        } else if let Some(matrix) = Matrix::parse(name) {
            return Ok(Operand::Matrix(matrix));
        } else if let Some((size, read)) = built_in(name) {
            self.push(Step::Input(read), size)
        } else if name == "pi" {
            self.constant(std::f32::consts::PI)
        } else if let Some(short) = name.strip_prefix("BIOME_") {
            let id = biome(short);
            if id.is_none() && !self.unknown_biomes.contains(&name) {
                self.unknown_biomes.push(name);
            }
            self.constant(id.unwrap_or(-1) as f32)
        } else {
            return Err(format!("there is no {name}"));
        };
        Ok(Operand::Value(value))
    }

    fn member(&mut self, of: Operand, member: &str) -> Result<Value, String> {
        let index = member.parse::<usize>().ok().filter(|index| *index < 4);
        let unknown = || format!("there is no element \"{member}\"");
        match of {
            Operand::Matrix(matrix) => {
                let column = index.ok_or_else(unknown)?;
                Ok(self.push(Step::Column(matrix, column), 4))
            }
            Operand::Value(value) => {
                let parts = match index {
                    Some(index) => (index < value.size).then(|| vec![index]),
                    None => swizzle(member, value.size),
                };
                let parts = parts.filter(|_| value.size > 1).ok_or_else(unknown)?;
                let parts: Vec<_> = parts.into_iter().map(|part| (value.step, part)).collect();
                Ok(self.pick(&parts))
            }
        }
    }

    /// Up to the `)`.
    fn arguments(&mut self) -> Result<Vec<Value>, String> {
        let mut arguments = Vec::new();
        if self.eat(")") {
            return Ok(arguments);
        }
        loop {
            arguments.push(self.binary(0)?.value()?);
            if self.eat(")") {
                return Ok(arguments);
            }
            if !self.eat(",") {
                return Err(self.unexpected());
            }
        }
    }

    fn call(&mut self, name: &str, arguments: &[Value]) -> Result<Value, String> {
        match (name, arguments) {
            ("vec2", _) => return self.vector(2, arguments),
            ("vec3", _) => return self.vector(3, arguments),
            ("vec4", _) => return self.vector(4, arguments),
            ("if", _) => return self.choice(arguments),
            ("smooth", _) => return self.smooth(arguments),
            ("random", []) => return Ok(self.push(Step::Random, 1)),
            ("in", [value, options @ ..]) if !options.is_empty() => {
                numbers_only(arguments)?;
                let mut found = self.constant(0.0);
                for option in options {
                    let equal = self.two(same, *value, *option)?;
                    found = self.two(either, found, equal)?;
                }
                return Ok(found);
            }
            ("min" | "max", [first, others @ ..]) if !others.is_empty() => {
                let function: Two = if name == "min" { f32::min } else { f32::max };
                let mut result = *first;
                for other in others {
                    result = self.two(function, result, *other)?;
                }
                return Ok(result);
            }
            _ => {}
        }
        let known = match *arguments {
            [a] => one_argument(name).map(|function| Ok(self.one(function, a))),
            [a, b] => two_arguments(name).map(|function| self.two(function, a, b)),
            [a, b, c] => three_arguments(name).map(|(function, vectors)| {
                if !vectors {
                    numbers_only(arguments)?;
                }
                self.three(function, [a, b, c])
            }),
            _ => None,
        };
        known.unwrap_or_else(|| {
            let count = arguments.len();
            Err(format!("there is no function {name} for {count} values"))
        })
    }

    fn vector(&mut self, size: usize, arguments: &[Value]) -> Result<Value, String> {
        if let [value] = arguments
            && value.size == 1
        {
            // Numbers are in all components already.
            return Ok(Value {
                step: value.step,
                size,
                literal: None,
            });
        }
        let parts: Vec<_> = arguments
            .iter()
            .flat_map(|value| (0..value.size).map(move |component| (value.step, component)))
            .collect();
        if parts.len() != size {
            return Err(format!("vec{size} cannot have {} components", parts.len()));
        }
        Ok(self.pick(&parts))
    }

    /// `if(condition, value, condition, value, ..., default)`
    fn choice(&mut self, arguments: &[Value]) -> Result<Value, String> {
        let wrong = || "\"if\" needs pairs of a condition and a value, then a default".to_owned();
        let [pairs @ .., default] = arguments else {
            return Err(wrong());
        };
        if pairs.is_empty() {
            return Err(wrong());
        }
        let mut pairs = pairs;
        let mut result = *default;
        while let [others @ .., condition, value] = pairs {
            numbers_only(&[*condition])?;
            result = self.three(choose, [*condition, *value, result])?;
            pairs = others;
        }
        if pairs.is_empty() {
            Ok(result)
        } else {
            Err(wrong())
        }
    }

    /// `smooth([id,] target [, fade up [, fade down]])`
    fn smooth(&mut self, arguments: &[Value]) -> Result<Value, String> {
        let (id, arguments) = match arguments {
            [first, others @ ..] if !others.is_empty() && first.literal.is_some() => {
                (first.literal, others)
            }
            _ => (None, arguments),
        };
        numbers_only(arguments)?;
        let (target, up, down) = match *arguments {
            [target] => {
                let second = self.constant(1.0);
                (target, second, second)
            }
            [target, fade] => (target, fade, fade),
            [target, up, down] => (target, up, down),
            _ => return Err("\"smooth\" needs a target and at most two times".to_owned()),
        };
        let id = id.unwrap_or_else(|| {
            *self.automatic_id -= 1;
            *self.automatic_id
        });
        let step = Step::Smooth {
            id,
            target: target.step,
            up: up.step,
            down: down.step,
        };
        Ok(self.push(step, 1))
    }
}

#[derive(Debug, Clone)]
struct CompiledEntry {
    ty: CustomUniformType,
    slot: Option<usize>,
    /// Empty if the expression is wrong, which makes it 0.
    steps: Vec<Step>,
    result: usize,
}

impl CompiledEntry {
    /// What the type makes of the last step's value.
    fn convert(&self, value: f32) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        match self.ty {
            CustomUniformType::Int => value.trunc(),
            CustomUniformType::Bool => truth(value != 0.0),
            _ => value,
        }
    }
}

/// The uniforms and variables of a pack, compiled once.
#[derive(Debug, Clone, Default)]
pub struct CustomUniforms {
    entries: Vec<CompiledEntry>,
}

impl CustomUniforms {
    /// An entry that makes no sense is always 0, and the log says why.
    pub fn new(entries: &[CustomEntry]) -> Self {
        let mut customs = HashMap::new();
        let mut automatic_id = 0;
        let mut compiled = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let name = entry.name.as_str();
            let mut compiler = Compiler {
                rest: &entry.expression,
                depth: 0,
                steps: Vec::new(),
                customs: &customs,
                automatic_id: &mut automatic_id,
                unknown_biomes: Vec::new(),
            };
            let (steps, result) = match compiler.entry(entry.ty) {
                Ok(result) => {
                    if !compiler.unknown_biomes.is_empty() {
                        let biomes = compiler.unknown_biomes.join(", ");
                        log::warn!("shaders.properties: {name}: this version has no {biomes}");
                    }
                    (compiler.steps, result)
                }
                Err(error) => {
                    log::warn!("shaders.properties: {name} is always 0: {error}");
                    (Vec::new(), 0)
                }
            };
            compiled.push(CompiledEntry {
                ty: entry.ty,
                slot: entry.slot,
                steps,
                result,
            });
            customs.insert(name, (index, entry.ty.components()));
        }
        Self { entries: compiled }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// [`MakoPackGlobals::custom_uniforms`] for this frame. Call it once per frame, because of `smooth`.
    pub fn evaluate(
        &self,
        state: &mut ExprState,
        inputs: &ExprInputs<'_>,
    ) -> [[f32; 4]; CUSTOM_UNIFORM_SLOTS] {
        let mut uniforms = [[0.0; 4]; CUSTOM_UNIFORM_SLOTS];
        let mut customs: Vec<Vector> = Vec::with_capacity(self.entries.len());
        let mut values: Vec<Vector> = Vec::new();
        for entry in &self.entries {
            values.clear();
            for step in &entry.steps {
                let value = step.run(&values, &customs, state, inputs);
                values.push(value);
            }
            let result = values.get(entry.result).copied().unwrap_or_default();
            let result = result.map(|value| entry.convert(value));
            customs.push(result);
            if let Some(uniform) = entry.slot.and_then(|slot| uniforms.get_mut(slot)) {
                let components = uniform.iter_mut().take(entry.ty.components());
                for (to, value) in components.zip(result) {
                    *to = value;
                }
            }
        }
        uniforms
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::properties::Properties;

    fn globals() -> MakoPackGlobals {
        bytemuck::Zeroable::zeroed()
    }

    fn inputs(globals: &MakoPackGlobals) -> ExprInputs<'_> {
        ExprInputs {
            globals,
            frame_time: 0.5,
            biome: 0,
            temperature: 0.8,
            rainfall: 0.4,
        }
    }

    fn compile(lines: &[&str]) -> CustomUniforms {
        let lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
        CustomUniforms::new(&Properties::parse(&lines).custom)
    }

    fn run(lines: &[&str], globals: &MakoPackGlobals) -> [[f32; 4]; CUSTOM_UNIFORM_SLOTS] {
        compile(lines).evaluate(&mut ExprState::default(), &inputs(globals))
    }

    fn number_with(expression: &str, globals: &MakoPackGlobals) -> f32 {
        run(&[&format!("uniform.float.x={expression}")], globals)[0][0]
    }

    fn number(expression: &str) -> f32 {
        number_with(expression, &globals())
    }

    fn assert_close(value: f32, expected: f32, what: &str) {
        assert!(
            (value - expected).abs() < 1e-5,
            "{what}: {value} is not {expected}"
        );
    }

    #[test]
    fn numbers_and_precedence() {
        for (text, expected) in [
            ("1", 1.0),
            (".5", 0.5),
            ("1e-3", 0.001),
            ("2.5E+1f", 25.0),
            ("1.f", 1.0),
            ("1 + 2 * 3", 7.0),
            ("(1 + 2) * 3", 9.0),
            ("10 - 4 - 3", 3.0),
            ("24 / 4 / 2", 3.0),
            ("7 % 4 * 2", 6.0),
            ("-7 % 4", -3.0),
            ("- -2 + +1", 3.0),
            ("1 - -1", 2.0),
            ("2 < 3 == true", 1.0),
            ("1 + 1 <= 2", 1.0),
            ("true || false && false", 1.0),
            ("(true || false) && false", 0.0),
            ("!true || 3 != 3", 0.0),
            ("!0", 1.0),
            ("1/4>=.25", 1.0),
        ] {
            assert_close(number(text), expected, text);
        }
    }

    #[test]
    fn functions() {
        for (text, expected) in [
            ("clamp(5, 0, 1)", 1.0),
            ("clamp(5, 1, 0)", 0.0),
            ("min(3, 1, 2)", 1.0),
            ("max(3, 1, 4, 2)", 4.0),
            ("abs(-2) + floor(1.5) + ceil(1.5) + round(1.6)", 7.0),
            ("fract(-0.25) + frac(1.25)", 1.0),
            ("sqrt(16) + pow(2, 3)", 12.0),
            ("log(exp(2)) + log2(8) + log10(100) + exp2(3)", 15.0),
            ("sin(0) + cos(0) + tan(0)", 1.0),
            ("asin(1) + acos(1)", std::f32::consts::FRAC_PI_2),
            ("atan(1) - atan(1, 1)", 0.0),
            ("atan2(1, -1) / pi", 0.75),
            ("fmod(-1, 4)", 3.0),
            ("mod(5.5, 2)", 1.5),
            ("mix(2, 4, 0.25)", 2.5),
            ("smoothstep(0, 2, 1)", 0.5),
            ("signum(-3) + sign(0)", -1.0),
            ("torad(180) - pi", 0.0),
            ("todeg(pi)", 180.0),
            ("between(2, 1, 3) + between(4, 1, 3)", 1.0),
            ("equals(1, 1.1, 0.2) + equals(1, 2, 0.2)", 1.0),
            ("in(3, 1, 2, 3) + in(4, 1, 2, 3)", 1.0),
            ("if(false, 1, true, 2, 3)", 2.0),
            ("if(0, 1, 0, 2, 0, 3, 4)", 4.0),
        ] {
            let value = number(text);
            assert!((value - expected).abs() < 1e-4, "{text}: {value}");
        }
    }

    #[test]
    fn built_in_values() {
        let mut globals = globals();
        globals.screen_size = [1920.0, 1080.0, 0.0, 0.0];
        globals.time = [12.5, 6000.0, 37.0, 0.75];
        globals.eye_params = [10.0, 20.0, 30.0, 40.0];
        globals.camera_pos = [1.0, 2.0, 3.0, 9.0];
        globals.misc_params = [1.5, 50.0, 14.0, 1.0];
        for (text, expected) in [
            ("1.0 / viewWidth", 1.0 / 1920.0),
            ("fmod(frameCounter, 16)", 5.0),
            ("frameTimeCounter", 12.5),
            ("shadowAngle", 0.25),
            ("eyeBrightness.y", 20.0),
            ("eyeBrightnessSmooth.x", 30.0),
            ("cameraPosition.z", 3.0),
            ("heldBlockLightValue * hideGUI", 14.0),
            ("frameTime + temperature + rainfall", 1.7),
        ] {
            assert_close(number_with(text, &globals), expected, text);
        }
        let pixel = run(&["uniform.float.pixelSizeX = 1.0 / viewWidth"], &globals);
        assert_eq!(pixel[0], [1.0 / 1920.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_chain_of_variables() {
        let uniforms = compile(&[
            "variable.float.hour=fmod(worldTime / 1000.0 + 6.0, 24.0)",
            "variable.float.dayMixer=clamp(if(hour < 12.0, hour - 5.0, 19.0 - hour), 0.0, 1.0)",
            "uniform.float.dayNightMix=1.0 - dayMixer * 0.5",
        ]);
        for (time, expected) in [(6000.0, 0.5), (12500.0, 0.75), (18000.0, 1.0)] {
            let mut globals = globals();
            globals.time[1] = time;
            let values = uniforms.evaluate(&mut ExprState::default(), &inputs(&globals));
            // The variables take no slot.
            assert_eq!(values[0], [expected, 0.0, 0.0, 0.0], "{time}");
            assert_eq!(values[1], [0.0; 4]);
        }
    }

    #[test]
    fn projections_have_the_depth_of_opengl() {
        let mut globals = globals();
        globals.proj[1][1] = 1.5;
        globals.proj[2] = [0.0, 0.0, -1.0, -1.0];
        globals.proj[3] = [0.0, 0.0, -0.5, 0.0];
        globals.proj_inv[2] = [0.0, 0.0, 0.0, -2.0];
        globals.proj_inv[3] = [0.0, 0.0, -1.0, 2.0];
        globals.view[3] = [4.0, 5.0, 6.0, 1.0];
        for (text, expected) in [
            ("atan(1.0 / gbufferProjection.1.1)", (1.0_f32 / 1.5).atan()),
            ("gbufferProjection.2.2", -1.0),
            ("gbufferProjection.2.3", -1.0),
            ("gbufferProjection.3.2", -1.0),
            ("gbufferModelView.3.1", 5.0),
            ("(gbufferModelView).3.z", 6.0),
            // Two elements of the product with the inverse.
            (
                "gbufferProjection.2.2 * gbufferProjectionInverse.2.2 \
                 + gbufferProjection.3.2 * gbufferProjectionInverse.2.3",
                1.0,
            ),
            (
                "gbufferProjection.2.2 * gbufferProjectionInverse.3.2 \
                 + gbufferProjection.3.2 * gbufferProjectionInverse.3.3",
                0.0,
            ),
        ] {
            assert_close(number_with(text, &globals), expected, text);
        }
    }

    #[test]
    fn vectors() {
        let values = run(
            &[
                "uniform.vec3.a=vec3(2)",
                "uniform.vec4.b=vec4(vec2(1, 2), 3, 4)",
                "uniform.vec2.c=b.wx * 2 + vec2(1, 0)",
                "uniform.vec3.d=clamp(b.rgb, 1.5, vec3(9, 9, 2.5))",
                "uniform.vec2.e=if(b.x > 5, vec2(1), b.st)",
                "uniform.float.f=(a * b.xyz).z",
                "uniform.int.g=-1.7",
                "uniform.bool.h=0.3",
            ],
            &globals(),
        );
        assert_eq!(values[0], [2.0, 2.0, 2.0, 0.0]);
        assert_eq!(values[1], [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(values[2], [9.0, 2.0, 0.0, 0.0]);
        assert_eq!(values[3], [1.5, 2.0, 2.5, 0.0]);
        assert_eq!(values[4], [1.0, 2.0, 0.0, 0.0]);
        assert_eq!(values[5], [6.0, 0.0, 0.0, 0.0]);
        assert_eq!(values[6], [-1.0, 0.0, 0.0, 0.0]);
        assert_eq!(values[7], [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn smooth_approaches_its_target() {
        let line = "uniform.float.cold=smooth(1, if(in(biome, 10, 11), 1, 0), 10, 10)";
        let uniforms = compile(&[line]);
        let globals = globals();
        let mut state = ExprState::default();
        let mut inputs = inputs(&globals);
        inputs.biome = 11;
        let first = uniforms.evaluate(&mut state.clone(), &inputs);
        assert_eq!(first[0][0], 1.0);
        inputs.biome = 0;
        assert_eq!(uniforms.evaluate(&mut state, &inputs)[0][0], 0.0);
        inputs.biome = 10;
        let mut last = 0.0;
        for frame in 1..=100 {
            let value = uniforms.evaluate(&mut state, &inputs)[0][0];
            assert!(value > last && value < 1.0, "{value} after {last}");
            assert_close(value, 1.0 - (-0.05_f32 * frame as f32).exp(), "smooth");
            last = value;
        }
        for time in [0.0, -1.0, f32::NAN] {
            inputs.frame_time = time;
            assert_eq!(uniforms.evaluate(&mut state, &inputs)[0][0], last);
        }
    }

    #[test]
    fn smooth_has_optional_arguments() {
        let uniforms = compile(&[
            "uniform.float.a=smooth(rainStrength)",
            "uniform.float.b=smooth(rainStrength * 2, 0)",
            "uniform.float.c=smooth(3, rainStrength, 1, 2)",
            // Goes on although it is not used.
            "uniform.float.d=if(true, 5, smooth(4, rainStrength))",
            "uniform.float.e=smooth(5, 1 / rainStrength, 0)",
        ]);
        let mut globals = globals();
        let mut state = ExprState::default();
        globals.env[0] = 1.0;
        let values = uniforms.evaluate(&mut state, &inputs(&globals));
        assert_eq!(values.map(|[x, ..]| x)[..5], [1.0, 2.0, 1.0, 5.0, 1.0]);
        globals.env[0] = 0.0;
        let values = uniforms.evaluate(&mut state, &inputs(&globals));
        assert_close(values[0][0], (-0.5_f32).exp(), "a");
        assert_eq!(values[1][0], 0.0);
        assert_close(values[2][0], (-0.25_f32).exp(), "c");
        // Infinity does not count as a target.
        assert_eq!(values[4][0], 1.0);
        let hidden = state.smoothers.get(&4).copied().unwrap_or_default();
        assert_close(hidden, (-0.5_f32).exp(), "d");
        assert_eq!(state.smoothers.len(), 5);
    }

    #[test]
    fn random_numbers() {
        let uniforms = compile(&["uniform.vec2.x=vec2(random(), random())"]);
        let mut state = ExprState::default();
        let mut seen = BTreeSet::new();
        for _ in 0..100 {
            let [x, y, ..] = uniforms.evaluate(&mut state, &inputs(&globals()))[0];
            assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y));
            seen.extend([x.to_bits(), y.to_bits()]);
        }
        assert!(seen.len() > 190);
    }

    #[test]
    fn biomes() {
        for (text, expected) in [
            ("BIOME_SWAMPLAND", 6.0),
            ("BIOME_SWAMP", 6.0),
            ("BIOME_SWAMP_HILLS", 134.0),
            ("BIOME_NETHER_WASTES", 8.0),
            ("BIOME_SNOWY_TUNDRA", 12.0),
            ("BIOME_CHERRY_GROVE", -1.0),
            ("in(biome, BIOME_CHERRY_GROVE, BIOME_OCEAN)", 1.0),
            ("in(biome, BIOME_CHERRY_GROVE, BIOME_PLAINS)", 0.0),
        ] {
            assert_eq!(number(text), expected, "{text}");
        }
        let ids: BTreeSet<i32> = BIOMES.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), BIOMES.len());
        assert!((0..40).all(|id| ids.contains(&id)));
        let names = || BIOMES.iter().flat_map(|(_, names)| names.split(' '));
        assert_eq!(names().collect::<BTreeSet<_>>().len(), names().count());
    }

    #[test]
    fn wrong_entries_are_zero() {
        for text in [
            "",
            "1 +",
            "(1",
            "1)",
            "1 2",
            "1abc",
            "1.0.5",
            ".",
            "$",
            "é",
            "missing",
            "missing(1)",
            "x",
            "min(1)",
            "sin(1, 2)",
            "random(1)",
            "if(1, 2)",
            "if(1, 2, 3, 4)",
            "if(1)",
            "smooth()",
            "smooth(1, 2, 3, 4, 5)",
            "clamp(1, 2,)",
            "vec2(1, 2)",
            "vec2(1, 2) + vec3(1)",
            "vec2(1, 2, 3).x",
            "vec2(1, 2).z",
            "vec2(1, 2).xg",
            "vec2(1, 2).",
            "vec2(1) == vec2(1)",
            "viewWidth.x",
            "gbufferProjection",
            "gbufferProjection.1",
            "gbufferProjection.4.0",
            "gbufferProjection + 1",
            // These are fine, but not finite.
            "1 / 0",
            "sqrt(-1)",
        ] {
            let bad = format!("uniform.float.x={text}");
            let lines = [
                "uniform.float.a=1",
                bad.as_str(),
                "uniform.float.b=x + a + 1",
            ];
            let values = run(&lines, &globals());
            assert_eq!(values.map(|[x, ..]| x)[..3], [1.0, 0.0, 2.0], "{text}");
        }
        assert_eq!(run(&["uniform.vec3.x=1"], &globals())[0], [0.0; 4]);
        assert!(compile(&[]).is_empty() && !compile(&["variable.int.x=1"]).is_empty());
    }

    #[test]
    fn long_and_deep_expressions() {
        let nested = |open: &str, close: &str, count: usize| {
            number(&format!("{}1{}", open.repeat(count), close.repeat(count)))
        };
        assert_eq!(nested("(", ")", MAX_NESTING - 1), 1.0);
        assert_eq!(nested("(", ")", MAX_NESTING), 0.0);
        for (open, close) in [
            ("(", ")"),
            ("-", ""),
            ("!", ""),
            ("abs(", ")"),
            ("1+(", ")"),
            ("1+2*abs(", ")"),
        ] {
            assert_eq!(nested(open, close, 100_000), 0.0, "{open}");
        }
        assert_eq!(nested("1+", "", 100_000), 100_001.0);
        assert_eq!(nested("1*", "", 100_000), 1.0);
    }

    #[test]
    fn uniforms_without_a_slot_still_have_a_value() {
        let mut lines: Vec<String> = (0..70).map(|n| format!("uniform.float.u{n}={n}")).collect();
        lines.insert(0, "uniform.float.first=1".to_owned());
        lines.push("uniform.float.first=2".to_owned());
        let entries = Properties::parse(&lines).custom;
        let mut state = ExprState::default();
        let values = CustomUniforms::new(&entries).evaluate(&mut state, &inputs(&globals()));
        assert_eq!(values[0][0], 2.0);
        assert_eq!(values[63][0], 62.0);
        lines.push("variable.float.first=u69".to_owned());
        lines.push("uniform.float.u0=5".to_owned());
        let entries = Properties::parse(&lines).custom;
        let values = CustomUniforms::new(&entries).evaluate(&mut state, &inputs(&globals()));
        assert_eq!(values[0][0], 5.0);
        assert_eq!(values[63][0], 63.0);
    }
}
