import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const KEY_NAMES = { KEY_C: "C", KEY_B: "B", LEFT_ALT: "Left Alt" };

function tokenize(source) {
  const pattern = /\s+|\/\/[^\n]*|"(?:\\.|[^"\\])*"|0x[0-9a-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?|[A-Za-z_]\w*(?:::\w+)*|[{}()[\]:,;=&.!<>+*/-]/y;
  const tokens = [];
  while (pattern.lastIndex < source.length) {
    const at = pattern.lastIndex;
    const match = pattern.exec(source);
    if (!match) throw new Error(`cannot read catalog.rs near: ${source.slice(at, at + 60)}`);
    const text = match[0];
    if (!/^(\s|\/\/)/.test(text)) tokens.push(text);
  }
  return tokens;
}

function parser(tokens, lookup) {
  let at = 0;
  const peek = () => tokens[at];
  const take = (wanted) => {
    const token = tokens[at++];
    if (wanted && token !== wanted) throw new Error(`expected ${wanted}, got ${token} after ${tokens.slice(at - 6, at - 1).join(" ")}`);
    return token;
  };
  const list = (open, close) => {
    const items = [];
    take(open);
    while (peek() !== close) {
      items.push(value());
      if (peek() === ",") take(",");
    }
    take(close);
    return items;
  };
  function value() {
    const token = peek();
    if (token === "-") {
      take();
      return -value();
    }
    if (token === "&") {
      take();
      return value();
    }
    if (token === "[") return list("[", "]");
    if (token === "(") return list("(", ")");
    take();
    if (token.startsWith('"')) return JSON.parse(token);
    if (/^\d/.test(token)) return Number(token.replaceAll("_", ""));
    if (token === "true") return true;
    if (token === "false") return false;
    if (token === "None") return null;
    if (token === "Some") return list("(", ")")[0];
    if (peek() === "(") return lookup.call(token, list("(", ")"));
    if (peek() === "{") {
      take("{");
      const fields = {};
      while (peek() !== "}") {
        const key = take();
        take(":");
        fields[key] = value();
        if (peek() === ",") take(",");
      }
      take("}");
      return fields;
    }
    return lookup.name(token);
  }
  return value;
}

function catalog() {
  const source = read("crates/mako-mods/src/catalog.rs");
  const lib = read("crates/mako-mods/src/lib.rs");
  const ids = new Map([...lib.matchAll(/pub const (\w+): &str = "([^"]*)";/g)].map(([, name, id]) => [name, id]));
  const consts = new Map(
    [...source.matchAll(/^(?:pub )?const (\w+): [^=]+=\s*([\s\S]*?);\n/gm)].map(([, name, body]) => [name, body]),
  );
  const parse = (text) => parser(tokenize(text), lookup)();
  const lookup = {
    name(path) {
      if (path === "Category::PvpHud") return 0;
      if (path === "Category::Performance") return 1;
      if (path === "Category::Visual") return 2;
      if (path === "KeyBind::NONE") return "None";
      if (consts.has(path)) return parse(consts.get(path));
      const [root, module, name] = path.split("::");
      if (root !== "crate") throw new Error(`unknown name ${path}`);
      if (!name) {
        if (!ids.has(module)) throw new Error(`unknown mod id ${path}`);
        return ids.get(module);
      }
      if (module === "keys") {
        if (!KEY_NAMES[name]) throw new Error(`add a key name for ${name}`);
        return KEY_NAMES[name];
      }
      const found = read(`crates/mako-mods/src/${module}.rs`).match(new RegExp(`const ${name}: \\w+ = ([^;]+);`));
      if (!found) throw new Error(`unknown constant ${path}`);
      return parse(found[1]);
    },
    call(name, args) {
      if (name === "toggle") return [args[0], "t", args[1], args[3]];
      if (name === "color") return [args[0], "o", args[1], args[3].toString(16).padStart(8, "0"), args[4]];
      if (name === "key") return ["key", "k", args[0], args[2]];
      if (name === "range") return [args[0], "r", args[1], ...args[3], args[4]];
      if (name === "choice") return [args[0], "c", args[1], args[3]];
      if (name === "KeyBind::single") return args[0];
      throw new Error(`unknown call ${name}`);
    },
  };
  const start = source.indexOf("pub const BUILTIN");
  return parse(source.slice(source.indexOf("&[\n    ModInfo", start), source.indexOf("\n];", start) + 3));
}

function iconFiles() {
  const table = read("crates/mako-client/src/mod_menu/icons.rs");
  const lib = read("crates/mako-mods/src/lib.rs");
  return new Map(
    [...table.matchAll(/^ {4}(\w+) => "([\w-]+)",$/gm)].map(([, name, file]) => [
      lib.match(new RegExp(`pub const ${name}: &str = "([^"]*)";`))[1],
      file,
    ]),
  );
}

function pixels(rects) {
  const cells = new Set();
  for (const [, x, y, w, h] of rects.matchAll(/<rect x="(\d+)" y="(\d+)" width="(\d+)" height="(\d+)"\/>/g)) {
    for (let row = 0; row < Number(h); row++) {
      for (let col = 0; col < Number(w); col++) cells.add(`${Number(x) + col},${Number(y) + row}`);
    }
  }
  const sorted = [...cells].map((cell) => cell.split(",").map(Number)).sort((a, b) => a[1] - b[1] || a[0] - b[0]);
  const runs = [];
  for (const [x, y] of sorted) {
    const last = runs.at(-1);
    if (last && last.y === y && last.x + last.w === x) last.w++;
    else runs.push({ x, y, w: 1 });
  }
  return runs.map(({ x, y, w }) => `M${x} ${y}h${w}v1h-${w}z`).join("");
}

function icon(file) {
  const svg = read(`brand/icons/${file}.svg`);
  const move = svg.match(/<g transform="translate\((\d+) (\d+)\)">/);
  const fill = svg.match(/<g fill="#eef4fa" shape-rendering="crispEdges">([\s\S]*?)<\/g>/);
  const line = svg.match(/<g fill="none" stroke="#eef4fa"[^>]*>([\s\S]*?)<\/g>/);
  if (!move || !fill) throw new Error(`unexpected icon layout: ${file}.svg`);
  const strokes = line ? line[1].replace(/\s*\n\s*/g, "").replaceAll("#eef4fa", "currentColor").trim() : "";
  return (
    `<g transform="translate(${move[1]} ${move[2]})"><path shape-rendering="crispEdges" d="${pixels(fill[1])}"/>` +
    (strokes ? `<g fill="none" stroke="currentColor" stroke-width=".4" stroke-linecap="round" stroke-linejoin="round">${strokes}</g>` : "") +
    "</g>"
  );
}

export function build() {
  const files = iconFiles();
  const styleKeys = read("crates/mako-mods/src/catalog.rs")
    .match(/pub const STYLE_KEYS: &\[&str\] = &\[([^\]]*)\]/)[1]
    .match(/\w+/g);
  const menu = read("crates/mako-client/src/mod_menu.rs");
  const accent = read("crates/mako-mods/src/config.rs").match(/DEFAULT_ACCENT: u32 = 0x([0-9a-f]{6})/)[1];
  const accents = menu
    .match(/const ACCENTS: \[u32; \d+\] = \[([^\]]*)\]/)[1]
    .split(",")
    .map((part) => part.trim())
    .filter(Boolean)
    .map((part) => `#${part === "mako_mods::DEFAULT_ACCENT" ? accent : part.replace("0x", "")}`);
  const mods = catalog().map((mod) => {
    if (!files.has(mod.id)) throw new Error(`no icon for ${mod.id}`);
    return {
      id: mod.id,
      name: mod.name,
      description: mod.description,
      category: mod.category,
      hud: mod.hud,
      settings: mod.settings,
      icon: icon(files.get(mod.id)),
    };
  });
  return [
    "// Made by tools/gen-site-menu.mjs. Do not edit.",
    "window.MAKO_MENU = {",
    `accents: ${JSON.stringify(accents)},`,
    `styleKeys: ${JSON.stringify(styleKeys)},`,
    "mods: [",
    ...mods.map((mod) => `${JSON.stringify(mod)},`),
    "],",
    "};",
    "",
  ].join("\n");
}

export const output = "web/menu/data.js";

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  writeFileSync(new URL(`../${output}`, import.meta.url), build());
}
