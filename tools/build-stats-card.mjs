import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { deflateSync } from "node:zlib";

const root = new URL("../", import.meta.url);
const rootPath = (path) => fileURLToPath(new URL(path, root));

const LAYOUT = {
  W: 1200,
  H: 630,
  horizon: 0.95,
  finX: 0.36,
  logo: { x: 60, y: 44, h: 64 },
  title: { text: "Players per day", x: 504, base: 92, size: 52 },
  label: { size: 32 },
  stats_x: 60,
  stats: [
    { label: "Best day", numBase: 214, labelBase: 257 },
    { label: "Yesterday", numBase: 369, labelBase: 412 },
    { label: "Hours played", numBase: 524, labelBase: 567 },
  ],
  chart: { x0: 504, pitch: 46, bar: 34, base: 480, maxH: 290, valueGap: 14, dateBase: 524 },
};
const FONTS = {
  big: { weight: 600, size: 96 },
  value: { weight: 600, size: 36 },
  date: { weight: 400, size: 30 },
};
const CHARS = "0123456789 ,.KMBADFJNOSabcegilnoprtuvy";
const COLORS = { white: "#eef4fa", blue: "#0772fe", light: "#5aa2ff", muted: "#b0c7e4", dim: "#7b93b5", stub: "#16355f" };
const BASE_COLORS = 176;

const browser = [
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/microsoft-edge",
].find((path) => existsSync(path));
if (!browser) throw new Error("Edge or Chrome not found");

const dir = mkdtempSync(join(tmpdir(), "mako-stats-card-"));
let dump;
try {
  const logo = readFileSync(rootPath("web/assets/mako-logo-on-dark.svg"));
  const page = readFileSync(rootPath("brand/stats-card.html"), "utf8")
    .replaceAll("__ROOT__", pathToFileURL(rootPath("")).href.replace(/\/$/, ""))
    .replace("__LAYOUT__", JSON.stringify(LAYOUT))
    .replace("__LOGO__", `data:image/svg+xml;base64,${logo.toString("base64")}`)
    .replace("__FONTS__", JSON.stringify(FONTS))
    .replace("__CHARS__", CHARS);
  const file = join(dir, "page.html");
  writeFileSync(file, page);
  const html = execFileSync(
    browser,
    [
      "--headless=new",
      "--disable-gpu",
      "--force-device-scale-factor=1",
      "--allow-file-access-from-files",
      `--user-data-dir=${join(dir, "profile")}`,
      "--virtual-time-budget=8000",
      "--dump-dom",
      pathToFileURL(file).href,
    ],
    { maxBuffer: 256 * 1024 * 1024, stdio: ["ignore", "pipe", "ignore"] },
  ).toString("utf8");
  const match = /<pre id="out">([^<]+)<\/pre>/.exec(html);
  if (!match) throw new Error("the page produced no data");
  dump = JSON.parse(match[1]);
} finally {
  rmSync(dir, { recursive: true, force: true });
}

const { W, H } = LAYOUT;
const rgba = Buffer.from(dump.rgba, "base64");
const hex = (value) => [1, 3, 5].map((i) => parseInt(value.slice(i, i + 2), 16));

function medianCut(colors, target) {
  let boxes = [colors];
  const spread = (box) => {
    const lo = [255, 255, 255];
    const hi = [0, 0, 0];
    for (const [rgb] of box) {
      for (let i = 0; i < 3; i++) {
        lo[i] = Math.min(lo[i], rgb[i]);
        hi[i] = Math.max(hi[i], rgb[i]);
      }
    }
    return hi.map((v, i) => v - lo[i]);
  };
  const weight = (box) => box.reduce((sum, [, n]) => sum + n, 0) * Math.max(...spread(box));
  while (boxes.length < target) {
    boxes.sort((a, b) => weight(b) - weight(a));
    const box = boxes.shift();
    if (box.length < 2) {
      boxes.push(box);
      break;
    }
    const channel = spread(box).indexOf(Math.max(...spread(box)));
    box.sort((a, b) => a[0][channel] - b[0][channel]);
    const half = box.reduce((sum, [, n]) => sum + n, 0) / 2;
    let acc = 0;
    let cut = 1;
    for (let i = 0; i < box.length - 1; i++) {
      acc += box[i][1];
      cut = i + 1;
      if (acc >= half) break;
    }
    boxes.push(box.slice(0, cut), box.slice(cut));
  }
  return boxes.map((box) => {
    const total = box.reduce((sum, [, n]) => sum + n, 0);
    return [0, 1, 2].map((i) => Math.round(box.reduce((sum, [rgb, n]) => sum + rgb[i] * n, 0) / total));
  });
}

const counts = new Map();
for (let i = 0; i < W * H; i++) {
  const key = (rgba[i * 4] << 16) | (rgba[i * 4 + 1] << 8) | rgba[i * 4 + 2];
  counts.set(key, (counts.get(key) ?? 0) + 1);
}
const unique = [...counts].map(([key, n]) => [[key >> 16, (key >> 8) & 255, key & 255], n]);
const palette = medianCut(unique, BASE_COLORS);
const colorIndex = {};
for (const [name, value] of Object.entries(COLORS)) {
  colorIndex[name] = palette.length;
  palette.push(hex(value));
}

const nearest = new Map();
const lookup = (key) => {
  let found = nearest.get(key);
  if (found === undefined) {
    const r = key >> 16;
    const g = (key >> 8) & 255;
    const b = key & 255;
    let best = Infinity;
    for (let i = 0; i < BASE_COLORS; i++) {
      const d = (palette[i][0] - r) ** 2 + (palette[i][1] - g) ** 2 + (palette[i][2] - b) ** 2;
      if (d < best) {
        best = d;
        found = i;
      }
    }
    nearest.set(key, found);
  }
  return found;
};
const stride = W + 1;
const index = Buffer.alloc(stride * H);
for (let y = 0; y < H; y++) {
  for (let x = 0; x < W; x++) {
    const i = (y * W + x) * 4;
    index[y * stride + 1 + x] = lookup((rgba[i] << 16) | (rgba[i + 1] << 8) | rgba[i + 2]);
  }
}

const cov = Buffer.from(dump.cov, "base64");
const blob = deflateSync(Buffer.concat([index, cov]), { level: 9 });

const card = {
  width: W,
  height: H,
  stride,
  palette: Buffer.from(palette.flat()).toString("base64"),
  colors: colorIndex,
  bgLength: index.length,
  layout: LAYOUT,
  glyphs: dump.glyphs,
  blob: blob.toString("base64"),
};
const out = rootPath("tools/site-worker/stats-card-data.mjs");
writeFileSync(out, `export default ${JSON.stringify(card)};\n`);
console.log(`${out}: ${palette.length} colours, ${blob.length} bytes packed`);
