import CARD from "./stats-card-data.mjs";

export const PUBLIC_URL = "https://telemetry.makoclient.com/public";
const DAYS = 14;
const LIMIT = 1e12;
const SITE = "https://makoclient.com";

export function parseStats(raw) {
  try {
    const whole = (value) => (typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= LIMIT ? Math.round(value) : null);
    if (!raw || typeof raw !== "object" || !Array.isArray(raw.days)) return null;
    const days = [];
    for (const entry of raw.days) {
      const players = whole(entry?.players);
      const day = typeof entry?.day === "string" ? entry.day : "";
      if (players === null || !/^\d{4}-\d{2}-\d{2}$/.test(day)) continue;
      const parsed = new Date(`${day}T00:00:00Z`);
      if (Number.isNaN(parsed.getTime()) || parsed.toISOString().slice(0, 10) !== day) continue;
      days.push({ day, players });
    }
    if (days.length < DAYS) return null;
    const last = days.slice(-DAYS);
    const yesterday = whole(raw.yesterday);
    const hours = whole(raw.hours_played);
    if (yesterday === null || hours === null) return null;
    const best = whole(raw.peak) ?? Math.max(...last.map((d) => d.players));
    if (best === 0 && yesterday === 0 && hours === 0 && last.every((d) => d.players === 0)) return null;
    return { days: last, best, yesterday, hours, tag: tagOf(raw.tag, [best, yesterday, hours, ...last.map((d) => d.players)]) };
  } catch {
    return null;
  }
}

function tagOf(tag, numbers) {
  if (typeof tag === "string" && /^[A-Za-z0-9_-]{1,24}$/.test(tag)) return tag;
  let hash = 5381;
  for (const n of numbers) hash = (Math.imul(hash, 33) + n) | 0;
  return (hash >>> 0).toString(36);
}

export function groupDigits(value) {
  return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

export function shortNumber(value) {
  if (value < 1e6) return groupDigits(value);
  const units = [[1e12, "T"], [1e9, "B"], [1e6, "M"]];
  for (const [size, unit] of units) {
    if (value >= size) {
      const scaled = Math.floor((value / size) * 10) / 10;
      return `${scaled >= 100 ? Math.floor(scaled) : scaled}${unit}`.replace(".0", "");
    }
  }
  return String(value);
}

export function describe(stats) {
  const players = stats.best === 1 ? "player" : "players";
  const hours = stats.hours === 1 ? "hour" : "hours";
  return `${groupDigits(stats.best)} ${players} on the best day, ${groupDigits(stats.yesterday)} yesterday, ${groupDigits(stats.hours)} ${hours} played.`;
}

const META = [
  ["og:image", "property", (s) => `${SITE}/stats/card.png?v=${s.tag}`],
  ["twitter:image", "name", (s) => `${SITE}/stats/card.png?v=${s.tag}`],
  ["og:image:alt", "property", (s) => `Players per day on Mako Client. ${describe(s)}`],
  ["og:description", "property", (s) => describe(s)],
];

export function rewriteStatsHtml(html, stats) {
  if (!stats) return html;
  let out = html;
  for (const [key, attribute, value] of META) {
    const pattern = new RegExp(`<meta ${attribute}="${key}" content="[^"]*">`);
    if (!pattern.test(out)) return html;
    out = out.replace(pattern, () => `<meta ${attribute}="${key}" content="${value(stats)}">`);
  }
  return out;
}

export function createStatsSource({ fetchImpl = (...args) => fetch(...args), now = Date.now, freshMs = 60_000, failedMs = 30_000 } = {}) {
  let memo = null;
  return async function get(timeoutMs) {
    if (memo && now() - memo.at < (memo.stats ? freshMs : failedMs)) return memo.stats;
    let stats = null;
    try {
      const response = await fetchImpl(PUBLIC_URL, {
        signal: AbortSignal.timeout(timeoutMs),
        headers: { Accept: "application/json" },
        cf: { cacheTtl: 60, cacheEverything: true },
      });
      if (response.ok) stats = parseStats(await response.json());
    } catch {}
    memo = { at: now(), stats };
    return stats;
  };
}

async function pipe(stream, bytes) {
  const writer = stream.writable.getWriter();
  writer.write(bytes).catch(() => {});
  writer.close().catch(() => {});
  return new Uint8Array(await new Response(stream.readable).arrayBuffer());
}

function fromBase64(text) {
  const raw = atob(text);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

let prepared = null;
async function prepare() {
  prepared ??= (async () => {
    const all = await pipe(new DecompressionStream("deflate"), fromBase64(CARD.blob));
    return { background: all.subarray(0, CARD.bgLength), coverage: all.subarray(CARD.bgLength), palette: fromBase64(CARD.palette) };
  })();
  try {
    return await prepared;
  } catch (error) {
    prepared = null;
    throw error;
  }
}

const CRC = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function chunk(type, data) {
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length);
  for (let i = 0; i < 4; i++) out[4 + i] = type.charCodeAt(i);
  out.set(data, 8);
  let crc = 0xffffffff;
  for (let i = 4; i < 8 + data.length; i++) crc = CRC[(crc ^ out[i]) & 255] ^ (crc >>> 8);
  view.setUint32(8 + data.length, (crc ^ 0xffffffff) >>> 0);
  return out;
}

function pngBytes(width, height, palette, compressed) {
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, width);
  view.setUint32(4, height);
  header.set([8, 3, 0, 0, 0], 8);
  const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", header), chunk("PLTE", palette), chunk("IDAT", compressed), chunk("IEND", new Uint8Array(0))];
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

function dateLabel(day) {
  const [, month, date] = day.split("-").map(Number);
  return `${date} ${["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month - 1]}`;
}

export async function renderCard(stats) {
  const { background, coverage, palette: base } = await prepare();
  const { width, height, stride, layout, glyphs, colors } = CARD;
  const pixels = background.slice();
  const palette = new Uint8Array(768);
  palette.set(base);
  let size = base.length / 3;
  const blends = new Map();

  const blend = (fg, bg, level) => {
    const key = (fg << 12) | (bg << 4) | level;
    let found = blends.get(key);
    if (found !== undefined) return found;
    const fgRgb = [palette[fg * 3], palette[fg * 3 + 1], palette[fg * 3 + 2]];
    if (size >= 256) {
      found = level >= 3 ? fg : bg;
    } else {
      for (let i = 0; i < 3; i++) palette[size * 3 + i] = Math.round(palette[bg * 3 + i] + ((fgRgb[i] - palette[bg * 3 + i]) * level) / 4);
      found = size++;
    }
    blends.set(key, found);
    return found;
  };

  const measure = (font, text) => {
    let width = 0;
    for (const ch of text) width += glyphs[font][ch]?.[0] ?? 0;
    return width;
  };

  const text = (font, value, x, baseline, fg, align = "left") => {
    const set = glyphs[font];
    let pen = align === "left" ? x : align === "center" ? x - measure(font, value) / 2 : x - measure(font, value);
    for (const ch of value) {
      const glyph = set[ch];
      if (!glyph) continue;
      const [advance, ox, oy, w, h, offset] = glyph;
      const left = Math.round(pen) + ox;
      const top = baseline + oy;
      for (let row = 0; row < h; row++) {
        const y = top + row;
        if (y < 0 || y >= height) continue;
        for (let col = 0; col < w; col++) {
          const level = coverage[offset + row * w + col];
          const px = left + col;
          if (level === 0 || px < 0 || px >= width) continue;
          const at = y * stride + 1 + px;
          pixels[at] = level >= 4 ? fg : blend(fg, pixels[at], level);
        }
      }
      pen += advance;
    }
  };

  const chart = layout.chart;
  const days = stats.days;
  const top = Math.max(1, ...days.map((d) => d.players));
  const centers = [];
  const tops = [];
  days.forEach((d, i) => {
    const barHeight = Math.max(3, Math.round((d.players / top) * chart.maxH));
    const x = chart.x0 + i * chart.pitch;
    const color = i === days.length - 1 ? colors.light : colors.blue;
    for (let y = chart.base - barHeight; y < chart.base; y++) pixels.fill(color, y * stride + 1 + x, y * stride + 1 + x + chart.bar);
    centers.push(x + chart.bar / 2);
    tops.push(chart.base - barHeight);
  });

  const peak = days.reduce((best, d, i) => (d.players > days[best].players ? i : best), 0);
  const last = days.length - 1;
  const labelled = [];
  const label = (i) => {
    const value = shortNumber(days[i].players);
    const half = measure("value", value) / 2;
    if (labelled.some((l) => Math.abs(l.center - centers[i]) < l.half + half + 10)) return;
    labelled.push({ center: centers[i], half });
    text("value", value, centers[i], tops[i] - chart.valueGap, i === last ? colors.light : colors.white, "center");
  };
  label(peak);
  label(last);

  text("date", dateLabel(days[0].day), chart.x0, chart.dateBase, colors.muted, "left");
  text("date", dateLabel(days[last].day), centers[last] + chart.bar / 2, chart.dateBase, colors.muted, "right");

  layout.stats.forEach((entry, i) => {
    const value = [stats.best, stats.yesterday, stats.hours][i];
    text("big", shortNumber(value), layout.stats_x, entry.numBase, colors.white);
  });

  const compressed = await pipe(new CompressionStream("deflate"), pixels);
  return pngBytes(width, height, palette.subarray(0, size * 3), compressed);
}
