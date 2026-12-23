//! Malformed packs from the #922 review, and more of the same kinds, have to end in a normal error or a bounded
//! result: no panic, abort or stack overflow, within a time, memory and output budget.
//!
//! Each case builds its pack in code and runs in a process of its own (this test binary again, with
//! [`CASE_ENV`] set), one at a time, so that one that aborts or stalls cannot take the others down with it and
//! the timings are not skewed by the other cases.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use mako_shaderpack::{CompileOptions, CompiledPack, GBUFFERS, Properties, ShaderPackError, load};

const CASE_ENV: &str = "MAKO_SHADERPACK_LIMITS_CASE";
const PACK: &str = "pack";

/// How long loading and compiling may take in a debug build, building the pack aside.
const TIME_BUDGET: Duration = Duration::from_secs(5);
/// After this the case's process stops itself.
const HARD_STOP: Duration = Duration::from_secs(20);
/// Peak resident memory of the case's process, the generated input included (Linux only).
const MEMORY_BUDGET: u64 = 1 << 30;
/// Over this the case's process stops itself rather than take the machine down.
const MEMORY_STOP: u64 = 3 << 30;
/// Bytes of WGSL, warnings, options and properties a case may produce.
const OUTPUT_BUDGET: usize = 16 << 20;
/// An error names the place; it does not need to repeat a whole comment or line of the pack.
const ERROR_BUDGET: usize = 4 << 10;
const WARNING_BUDGET: usize = 10_000;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Expect {
    /// The input is not valid GLSL, so it must not compile.
    Error,
    /// A bounded result or a normal error.
    Bounded,
}

type Build = fn(&Path) -> Expect;

fn isolated(name: &str, build: Build) {
    if std::env::var(CASE_ENV).as_deref() == Ok(name) {
        return case(name, build);
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(CASE_ENV, name)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            text
        })
    };
    let stdout = read(Box::new(child.stdout.take().unwrap()));
    let stderr = read(Box::new(child.stderr.take().unwrap()));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > HARD_STOP + Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let (stdout, stderr) = (stdout.join().unwrap(), stderr.join().unwrap());
    let report = stdout
        .lines()
        .chain(stderr.lines())
        // libtest prints `test name ... ` in front of the case's own first line.
        .filter_map(|line| match line.find("limits: ") {
            Some(at) => Some(&line[at..]),
            None => (line.contains("panicked") || line.contains("overflow")).then_some(line),
        })
        .take(20)
        .collect::<Vec<_>>()
        .join("\n");
    println!("{report}");
    let tail: String = {
        let chars: Vec<char> = stderr.chars().collect();
        chars[chars.len().saturating_sub(3000)..].iter().collect()
    };
    match status {
        Some(status) if status.success() => {}
        Some(status) => {
            panic!("{name}: the case's process ended with {status}\n{report}\n--- stderr\n{tail}")
        }
        None => panic!("{name}: the case's process did not stop and was killed\n{report}"),
    }
}

/// Runs in the case's own process.
fn case(name: &str, build: Build) {
    let packs = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("limits")
        .join(name);
    let _ = std::fs::remove_dir_all(&packs);
    std::fs::create_dir_all(&packs).unwrap();
    let expect = build(&packs);
    let started = Instant::now();
    let label = name.to_owned();
    std::thread::spawn(move || {
        loop {
            if started.elapsed() > HARD_STOP {
                eprintln!("limits: {label}: STOPPED, still running after {HARD_STOP:?}");
                std::process::exit(3);
            }
            if let Some(resident) = status_kib("VmRSS:").map(|kib| kib << 10)
                && resident > MEMORY_STOP
            {
                eprintln!("limits: {label}: STOPPED, {} MiB resident", resident >> 20);
                std::process::exit(4);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let (output, failed) = exercise(&packs);
    let elapsed = started.elapsed();
    let peak = status_kib("VmHWM:").map(|kib| kib << 10);
    println!(
        "limits: {name}: {} in {} ms, output {output} bytes, peak {} MiB",
        failed.as_deref().map_or("ok".to_owned(), |error| format!(
            "error \"{}\"",
            clip(error, 160)
        )),
        elapsed.as_millis(),
        peak.map_or("?".to_owned(), |bytes| (bytes >> 20).to_string()),
    );
    assert!(elapsed <= TIME_BUDGET, "{name}: took {elapsed:?}");
    assert!(output <= OUTPUT_BUDGET, "{name}: {output} bytes of output");
    if let Some(peak) = peak {
        assert!(peak <= MEMORY_BUDGET, "{name}: peak {} MiB", peak >> 20);
    }
    if expect == Expect::Error {
        assert!(failed.is_some(), "{name}: compiled, but it is not valid");
    }
}

fn clip(text: &str, max: usize) -> String {
    let short: String = text.chars().take(max).collect();
    if short.len() < text.len() {
        format!("{short}…")
    } else {
        short
    }
}

fn status_kib(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with(field))?;
    line[field.len()..]
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()
}

/// Loads the pack and reads everything a player's game would: options, a language, properties, programs.
/// The bytes all that came to, and the error it stopped at.
fn exercise(packs: &Path) -> (usize, Option<String>) {
    let pack = match load(packs, PACK) {
        Ok(pack) => pack,
        Err(error) => return failure(0, &error),
    };
    let mut output: usize = pack
        .options()
        .values()
        .map(|option| {
            option.name.len()
                + option.default.len()
                + option.values.iter().map(String::len).sum::<usize>()
        })
        .sum();
    output += pack.language("en_US").option_name("O0").map_or(0, str::len);
    let options = CompileOptions::default();
    match pack.properties(&options) {
        Ok(properties) => output += properties_size(&properties),
        Err(error) => return failure(output, &error),
    }
    match pack.compile(&options) {
        Ok(compiled) => (output + compiled_size(&compiled), None),
        Err(error) => failure(output, &error),
    }
}

fn failure(output: usize, error: &ShaderPackError) -> (usize, Option<String>) {
    let text = error.to_string();
    assert!(text.len() <= ERROR_BUDGET, "a {} byte error", text.len());
    (output + text.len(), Some(text))
}

fn properties_size(properties: &Properties) -> usize {
    let entries: usize = properties
        .entries
        .iter()
        .map(|(k, v)| k.len() + v.len())
        .sum();
    let profiles: usize = properties
        .profiles
        .iter()
        .map(|(name, profile)| {
            name.len()
                + profile
                    .options
                    .iter()
                    .map(|(k, v)| k.len() + v.len())
                    .sum::<usize>()
                + profile
                    .disabled_programs
                    .iter()
                    .map(String::len)
                    .sum::<usize>()
        })
        .sum();
    entries
        + profiles
        + properties
            .profile_order
            .iter()
            .map(String::len)
            .sum::<usize>()
}

fn compiled_size(pack: &CompiledPack) -> usize {
    let warnings: usize = pack
        .programs
        .iter()
        .map(|program| program.warnings.len())
        .sum();
    assert!(warnings <= WARNING_BUDGET, "{warnings} warnings");
    let programs: usize = pack
        .programs
        .iter()
        .map(|program| {
            program.vertex_wgsl.len()
                + program.fragment_wgsl.len()
                + program.warnings.iter().map(String::len).sum::<usize>()
        })
        .sum();
    programs + properties_size(&pack.properties)
}

fn write(packs: &Path, file: &str, text: &str) -> PathBuf {
    let path = packs.join(PACK).join("shaders").join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

const PLAIN_MAIN: &str = "void main() {\n    gl_FragColor = vec4(1.0);\n}\n";

fn plain_final(packs: &Path) {
    write(packs, "final.fsh", &format!("#version 120\n{PLAIN_MAIN}"));
}

/// `main` of a `final.fsh` around `body`.
fn final_main(packs: &Path, version: u32, globals: &str, body: &str) {
    let source = format!(
        "#version {version}\nuniform sampler2D colortex0;\n{globals}\nvoid main() {{\n    float x = 0.0;\n    \
         vec4 v = vec4(0.0);\n{body}\n    gl_FragColor = vec4(x) + v;\n}}\n"
    );
    write(packs, "final.fsh", &source);
}

fn lines(count: usize, line: impl Fn(usize) -> String) -> String {
    (0..count).map(|n| line(n) + "\n").collect()
}

/// Every program file name the crate knows of, for the root folder.
fn every_program() -> Vec<String> {
    fn numbered(stem: &'static str) -> impl Iterator<Item = String> {
        (0..16).map(move |n| match n {
            0 => stem.to_owned(),
            n => format!("{stem}{n}"),
        })
    }
    let mut names = vec!["shadow".to_owned()];
    names.extend(numbered("shadowcomp"));
    names.extend(numbered("prepare"));
    names.extend(GBUFFERS.iter().map(|(name, _)| (*name).to_owned()));
    names.extend(numbered("deferred"));
    names.extend(numbered("composite"));
    names.push("final".to_owned());
    names
}

#[cfg(unix)]
fn link(target: &str, at: &Path) {
    std::os::unix::fs::symlink(target, at).unwrap();
}

macro_rules! cases {
    ($($(#[$meta:meta])* $name:ident => $build:expr;)*) => {$(
        $(#[$meta])*
        #[test]
        fn $name() {
            isolated(stringify!($name), $build);
        }
    )*};
}

cases! {
    // ---- The reviewer's items (pr922-review-2.md) ----

    /// Item 1: `if … do …; while (…) else` 50,000 times; the nesting count reset at each `;`.
    review_01_do_while_else_chain => |packs| {
        final_main(packs, 120, "", &"    if (x > 0.0) do x++; while (x < 1.0) else\n".repeat(50_000));
        Expect::Error
    };

    /// Item 2: mutually recursive functions made naga panic.
    review_02_mutual_recursion => |packs| {
        final_main(packs, 120, "void g();\nvoid f() { g(); }\nvoid g() { f(); }", "    f();");
        Expect::Error
    };

    /// Item 3: 10,000 structs, each holding the one before.
    review_03_struct_chain => |packs| {
        let mut globals = "struct S0 { float x; };\n".to_owned();
        globals += &lines(10_000, |n| format!("struct S{} {{ S{n} x; }};", n + 1));
        final_main(packs, 120, &globals, "    S10000 s;");
        Expect::Bounded
    };

    /// Item 4: texelFetch in the LOD of texelFetch, 20 deep; the LOD was written out twice per level.
    review_04_nested_texel_fetch => |packs| {
        let mut lod = "0".to_owned();
        for _ in 0..20 {
            lod = format!("int(texelFetch(colortex0, ivec2(0), {lod}).x)");
        }
        final_main(packs, 130, "", &format!("    x = float({lod});"));
        Expect::Bounded
    };

    /// Item 5: every program (90) includes the same file of 1.9 million tokens, so the tokens of all of them
    /// were held at once.
    review_05_many_programs_near_the_token_limit => |packs| {
        write(packs, "lib/big.glsl", &"a ".repeat(1_900_000));
        for program in every_program() {
            write(packs, &format!("{program}.fsh"), "#version 120\n#include \"/lib/big.glsl\"\nvoid main() {}\n");
        }
        Expect::Error
    };

    /// Item 6: a shadow program's DRAWBUFFERS comment with 60,000 digits (under the 64 KiB token limit) naming a
    /// buffer that is not there; one warning per digit, each with the whole comment.
    review_06_huge_drawbuffers => |packs| {
        let digits = "9".repeat(60_000);
        write(
            packs,
            "shadow.fsh",
            &format!("#version 120\n/* DRAWBUFFERS:{digits} */\nvoid main() {{\n    gl_FragData[0] = vec4(1.0);\n}}\n"),
        );
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 6 kind: a composite's DRAWBUFFERS comment of 60,000 digits is an error, which must not repeat it all.
    extra_error_repeats_huge_comment => |packs| {
        let digits = "0123456789".repeat(6_000);
        write(
            packs,
            "composite.fsh",
            &format!("#version 120\n/* DRAWBUFFERS:{digits} */\nvoid main() {{\n    gl_FragData[0] = vec4(1.0);\n}}\n"),
        );
        plain_final(packs);
        Expect::Error
    };

    /// Item 7: one array size of 8,000 tokens shared by 5,000 unknown uniforms (each becomes a private global) was
    /// copied to each. The size is a flat comma
    /// list so that the nesting check does not stop it first.
    review_07_shared_array_declaration => |packs| {
        let size = format!("({}1)", "0, ".repeat(4_000));
        let names: Vec<String> = (0..5_000).map(|n| format!("a{n}")).collect();
        final_main(packs, 120, &format!("uniform float[{size}] {};", names.join(", ")), "");
        Expect::Bounded
    };

    /// Item 8: 300 profiles, each naming all before it and 500 options of its own; each got a copy of all.
    review_08_profiles_referencing_each_other => |packs| {
        let properties = lines(300, |n| {
            let earlier: String = (0..n).map(|m| format!("profile.P{m} ")).collect();
            let own: String = (0..500).map(|k| format!("O{n}_{k}=1 ")).collect();
            format!("profile.P{n}={earlier}{own}")
        });
        write(packs, "shaders.properties", &properties);
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 9: no limit on the number of options; 12 files of 140,000 options each (each file under 4 MiB).
    review_09_very_many_options => |packs| {
        for file in 0..12 {
            let text = lines(140_000, |n| format!("#define O{file}_{n} 1 // [0 1]"));
            write(packs, &format!("lib/options{file}.glsl"), &text);
        }
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 10: 100,000 `const` without `;`, read in quadratic time.
    review_10_const_without_semicolon => |packs| {
        let globals = lines(100_000, |n| format!("const float c{n} = 1.0"));
        final_main(packs, 120, &globals, "");
        Expect::Error
    };

    /// Item 11: folders d0 … d14, each with 8 links to the next, so 8^14 paths lead to the last one, and every
    /// path stays under the depth limit. Nothing in them is a file, so no other limit is reached.
    #[cfg(unix)]
    review_11_symlink_fan_out => |packs| {
        plain_final(packs);
        let shaders = packs.join(PACK).join("shaders");
        for level in 0..15 {
            let dir = shaders.join(format!("d{level}"));
            std::fs::create_dir_all(&dir).unwrap();
            if level < 14 {
                for n in 0..8 {
                    link(&format!("../d{}", level + 1), &dir.join(format!("l{n}")));
                }
            }
        }
        Expect::Bounded
    };

    /// Item 12: one profile disabling 100,000 different programs, each checked against all before it.
    review_12_profile_disabling_100k_programs => |packs| {
        let words: String = (0..100_000).map(|n| format!("!program.p{n} ")).collect();
        write(packs, "shaders.properties", &format!("profile.P={words}\n"));
        plain_final(packs);
        Expect::Bounded
    };

    // ---- More of the same kinds ----

    /// Item 2 kind: a function calling itself.
    extra_direct_recursion => |packs| {
        final_main(packs, 120, "float f(float y) { return f(y); }", "    x = f(x);");
        Expect::Error
    };

    /// Item 2 kind: a cycle of three, with prototypes, reached from a function `main` calls only indirectly.
    extra_recursion_through_three_functions => |packs| {
        let globals = "float b(float y);\nfloat c(float y);\nfloat a(float y) { return b(y); }\n\
                       float b(float y) { return c(y); }\nfloat c(float y) { return a(y) + 1.0; }\n\
                       float outer(float y) { return a(y); }";
        final_main(packs, 120, globals, "    x = outer(x);");
        Expect::Error
    };

    /// Item 1 kind, valid GLSL: an `else if` chain of 50,000.
    extra_long_else_if_chain => |packs| {
        let mut body = "    if (x < 0.0) x = 1.0;\n".to_owned();
        body += &"    else if (x < 0.0) x = 1.0;\n".repeat(50_000);
        final_main(packs, 120, "", &body);
        Expect::Bounded
    };

    /// Item 1 kind: 100,000 nested blocks.
    extra_deep_blocks => |packs| {
        final_main(packs, 120, "", &format!("{}x = 1.0;{}", "{".repeat(100_000), "}".repeat(100_000)));
        Expect::Bounded
    };

    /// Item 1 kind: `x + x + …` 500,000 long; parsed in a loop, but lowered recursively.
    extra_long_operator_chain => |packs| {
        final_main(packs, 120, "", &format!("    x = x{};", " + x".repeat(500_000)));
        Expect::Bounded
    };

    /// Item 1 kind: a swizzle chain `v.xyzw.xyzw…` 200,000 long.
    extra_long_swizzle_chain => |packs| {
        final_main(packs, 120, "", &format!("    v = v{};", ".xyzw".repeat(200_000)));
        Expect::Bounded
    };

    /// Item 1 kind: `-` 100,000 times in front of a value.
    extra_long_unary_chain => |packs| {
        final_main(packs, 120, "", &format!("    x = {}x;", "- ".repeat(100_000)));
        Expect::Bounded
    };

    /// Item 4 kind: the offset path of texelFetchOffset, nested 20 deep in the LOD.
    extra_nested_texel_fetch_offset => |packs| {
        let mut lod = "0".to_owned();
        for _ in 0..20 {
            lod = format!("int(texelFetchOffset(colortex0, ivec2(0), {lod}, ivec2(1)).x)");
        }
        final_main(packs, 130, "", &format!("    x = float({lod});"));
        Expect::Bounded
    };

    /// Item 4 kind: the LOD of texture2DLod and the gradients of textureGrad, nested 20 deep.
    extra_nested_lod_and_grad => |packs| {
        let mut lod = "0.0".to_owned();
        for _ in 0..20 {
            lod = format!("texture2DLod(colortex0, vec2(0.0), {lod}).x");
        }
        let mut grad = "0.0".to_owned();
        for _ in 0..20 {
            grad = format!("textureGrad(colortex0, vec2(0.0), vec2({grad}), vec2(0.0)).x");
        }
        final_main(packs, 130, "", &format!("    x = {lod} + {grad};"));
        Expect::Bounded
    };

    /// Item 5 kind: `#define A40` doubles 40 times, so it is 2^40 tokens.
    extra_object_macro_bomb => |packs| {
        let mut globals = "#define A0 x\n".to_owned();
        globals += &lines(40, |n| format!("#define A{} A{n} A{n}", n + 1));
        final_main(packs, 120, &globals, "    x = A40;");
        Expect::Error
    };

    /// Item 5 kind: the same in an `#if`, where macros are expanded by another path.
    extra_macro_bomb_in_if => |packs| {
        let mut globals = "#define B0 1\n".to_owned();
        globals += &lines(40, |n| format!("#define B{} (B{n} + B{n})", n + 1));
        globals += "#if B40 > 0\nfloat y;\n#endif\n";
        final_main(packs, 120, &globals, "");
        Expect::Bounded
    };

    /// Item 5 kind: `F(F(F(…)))` with `#define F(a) a a`, 30 deep.
    extra_function_macro_bomb => |packs| {
        let call = format!("{}y{}", "F(".repeat(30), ")".repeat(30));
        final_main(packs, 120, "#define F(a) a a", &format!("    x = {call};"));
        Expect::Error
    };

    /// Item 5 kind: 21 files each including the next twice, without guards (2^20 inclusions of a 1 MB file).
    extra_include_diamond => |packs| {
        for n in 0..20 {
            let next = n + 1;
            write(packs, &format!("lib/i{n}.glsl"), &format!("#include \"i{next}.glsl\"\n#include \"i{next}.glsl\"\n"));
        }
        write(packs, "lib/i20.glsl", &"float z;\n".repeat(110_000));
        final_main(packs, 120, "#include \"/lib/i0.glsl\"", "");
        Expect::Error
    };

    /// Item 6 kind: a shadow program's RENDERTARGETS list of 30,000 missing buffers (under the 64 KiB token limit).
    extra_huge_rendertargets => |packs| {
        let list = "9,".repeat(30_000);
        write(
            packs,
            "shadow.fsh",
            &format!("#version 120\n/* RENDERTARGETS: {list}0 */\nvoid main() {{\n    gl_FragData[0] = vec4(1.0);\n}}\n"),
        );
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 6 kind: 100,000 DRAWBUFFERS comments in one program.
    extra_many_drawbuffers_comments => |packs| {
        let comments = "/* DRAWBUFFERS:0 */\n".repeat(100_000);
        write(
            packs,
            "composite.fsh",
            &format!("#version 120\n{comments}void main() {{\n    gl_FragData[0] = vec4(1.0);\n}}\n"),
        );
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 9 kind: 60 options of 10,000 values each, in a file no program includes.
    extra_options_with_huge_value_lists => |packs| {
        let values: Vec<String> = (0..10_000).map(|n| n.to_string()).collect();
        let values = values.join(" ");
        write(packs, "lib/settings.glsl", &lines(60, |n| format!("#define BIG{n} 0 // [{values}]")));
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 9 kind: a language file of nearly 4 MiB.
    extra_huge_language_file => |packs| {
        write(packs, "lang/en_US.lang", &lines(140_000, |n| format!("option.O{n}=Option {n}")));
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 8/12 kind: properties expressions 100,000 deep.
    extra_deep_properties_expressions => |packs| {
        let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        let not = format!("{}true", "!".repeat(100_000));
        write(
            packs,
            "shaders.properties",
            &format!("uniform.float.u={deep}\nvariable.float.v={deep}\nprogram.final.enabled={not}\n"),
        );
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 8 kind: 600 screens, each listing all the others, and a cycle through the main screen.
    extra_screens_referencing_each_other => |packs| {
        let all: String = (0..600).map(|n| format!("[S{n}] ")).collect();
        let mut properties = "screen=[S0]\n".to_owned();
        properties += &lines(600, |n| format!("screen.S{n}={all}"));
        write(packs, "shaders.properties", &properties);
        plain_final(packs);
        Expect::Bounded
    };

    /// Item 11 kind: a folder with 8 links to itself and one to its parent.
    #[cfg(unix)]
    extra_symlink_loops => |packs| {
        plain_final(packs);
        let dir = packs.join(PACK).join("shaders/loop");
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..8 {
            link(".", &dir.join(format!("l{n}")));
        }
        link("..", &dir.join("up"));
        Expect::Bounded
    };

    /// Item 11 kind: 300 links to the same file of nearly 4 MB.
    #[cfg(unix)]
    extra_symlinks_to_one_big_file => |packs| {
        plain_final(packs);
        write(packs, "lib/big.glsl", &"// nothing here\n".repeat(250_000));
        let lib = packs.join(PACK).join("shaders/lib");
        for n in 0..300 {
            link("big.glsl", &lib.join(format!("link{n}.glsl")));
        }
        Expect::Bounded
    };
}
