import assert from "node:assert/strict";
import { inflateSync } from "node:zlib";
import { test } from "node:test";
import worker from "./worker.js";
import { createStatsSource, describe, parseStats, renderCard, rewriteStatsHtml, shortNumber } from "./stats-card.mjs";

const day = (offset) => new Date(Date.UTC(2026, 11, 22 + offset)).toISOString().slice(0, 10);
const raw = (over = {}) => ({
  updated: "2026-12-22T10:00:00Z",
  today: 7,
  yesterday: 36,
  peak: 48,
  hours_played: 1432,
  tag: "k3j9",
  days: Array.from({ length: 30 }, (_, i) => ({ day: day(i - 29), players: i < 12 ? 0 : (i * 7) % 49 })),
  ...over,
});
const html = (await import("node:fs")).readFileSync(new URL("../../web/stats.html", import.meta.url), "utf8");

test("the card is a 1200 x 630 palette PNG", async () => {
  const png = Buffer.from(await renderCard(parseStats(raw())));
  assert.deepEqual([...png.subarray(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10]);
  const view = new DataView(png.buffer, png.byteOffset, png.length);
  assert.equal(view.getUint32(16), 1200);
  assert.equal(view.getUint32(20), 630);
  assert.equal(png[25], 3);
  const idat = png.indexOf("IDAT");
  const length = view.getUint32(idat - 4);
  const pixels = inflateSync(png.subarray(idat + 4, idat + 4 + length));
  assert.equal(pixels.length, 1201 * 630);
  assert.ok(png.length < 120_000);
});

test("very large numbers and a single busy day still draw", async () => {
  const stats = parseStats(raw({ peak: 123456789012, yesterday: 999999, hours_played: 5e11, days: raw().days.map((d, i) => ({ ...d, players: i === 29 ? 3e10 : d.players })) }));
  assert.ok(stats);
  assert.equal((await renderCard(stats)).length > 1000, true);
  assert.equal(shortNumber(1234567), "1.2M");
  assert.equal(shortNumber(999999), "999,999");
  assert.equal(shortNumber(5e11), "500B");
});

test("bad data is refused", () => {
  const bad = [
    null,
    "text",
    [],
    {},
    raw({ days: "x" }),
    raw({ days: raw().days.slice(-13) }),
    raw({ yesterday: "36" }),
    raw({ yesterday: -1 }),
    raw({ hours_played: Infinity }),
    raw({ hours_played: null }),
    raw({ days: raw().days.map((d) => ({ ...d, players: "5" })) }),
    raw({ days: raw().days.map((d) => ({ ...d, day: "yesterday" })) }),
    raw({ peak: 0, yesterday: 0, hours_played: 0, days: raw().days.map((d) => ({ ...d, players: 0 })) }),
  ];
  for (const value of bad) assert.equal(parseStats(value), null, JSON.stringify(value)?.slice(0, 60));
});

test("a missing best day is taken from the days and a hostile tag is replaced", () => {
  const stats = parseStats(raw({ peak: undefined, tag: '"><script>' }));
  assert.ok(stats.best > 0);
  assert.match(stats.tag, /^[a-z0-9]+$/);
});

test("the page tags are rewritten from the numbers", () => {
  const out = rewriteStatsHtml(html, parseStats(raw()));
  assert.match(out, /<meta property="og:image" content="https:\/\/makoclient\.com\/stats\/card\.png\?v=k3j9">/);
  assert.match(out, /<meta name="twitter:image" content="https:\/\/makoclient\.com\/stats\/card\.png\?v=k3j9">/);
  assert.match(out, /<meta property="og:description" content="48 players on the best day, 36 yesterday, 1,432 hours played\.">/);
  assert.match(out, /<meta property="og:image:alt" content="Players per day on Mako Client\. 48 players/);
  assert.equal(rewriteStatsHtml(html, null), html);
  assert.equal(rewriteStatsHtml("<html></html>", parseStats(raw())), "<html></html>");
  assert.equal(describe({ best: 1, yesterday: 0, hours: 1 }), "1 player on the best day, 0 yesterday, 1 hour played.");
});

test("a failed or slow source gives nothing and is not asked again at once", async () => {
  let calls = 0;
  let clock = 0;
  const source = createStatsSource({
    now: () => clock,
    fetchImpl: async () => {
      calls++;
      throw new Error("down");
    },
  });
  assert.equal(await source(50), null);
  assert.equal(await source(50), null);
  assert.equal(calls, 1);
  clock = 31_000;
  assert.equal(await source(50), null);
  assert.equal(calls, 2);
  const connection = setTimeout(() => {}, 5000);
  const slow = createStatsSource({ fetchImpl: (url, { signal }) => new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason))) });
  const started = Date.now();
  assert.equal(await slow(40), null);
  assert.ok(Date.now() - started < 1000);
  clearTimeout(connection);
});

function site(data) {
  const original = globalThis.fetch;
  globalThis.fetch = async (url) => {
    if (data === "down") throw new Error("down");
    return new Response(JSON.stringify(data), { status: 200 });
  };
  const env = {
    ASSETS: {
      fetch: async (request) => {
        const path = new URL(request.url).pathname;
        if (path === "/stats") return new Response(html, { headers: { "Content-Type": "text/html; charset=utf-8" } });
        if (path === "/assets/og-image-1200x630.png") return new Response("og", { headers: { "Content-Type": "image/png" } });
        return new Response("none", { status: 404 });
      },
    },
  };
  return { env, restore: () => (globalThis.fetch = original) };
}

test("the worker serves the card and rewrites the page", async () => {
  const { env, restore } = site(raw({ tag: "w1" }));
  try {
    const ctx = { waitUntil() {} };
    const card = await worker.fetch(new Request("https://makoclient.com/stats/card.png?v=whatever"), env, ctx);
    assert.equal(card.status, 200);
    assert.equal(card.headers.get("Content-Type"), "image/png");
    assert.equal((await card.arrayBuffer()).byteLength > 5000, true);
    const page = await worker.fetch(new Request("https://makoclient.com/stats"), env, ctx);
    assert.match(await page.text(), /card\.png\?v=w1/);
  } finally {
    restore();
  }
});

test("the worker falls back to the normal picture and an unchanged page when the numbers are down", async () => {
  const fresh = (await import("./worker.js?down")).default;
  const { env, restore } = site("down");
  try {
    const ctx = { waitUntil() {} };
    const card = await fresh.fetch(new Request("https://makoclient.com/stats/card.png"), env, ctx);
    assert.equal(card.status, 200);
    assert.equal(card.headers.get("Content-Type"), "image/png");
    assert.equal(await card.text(), "og");
    const page = await fresh.fetch(new Request("https://makoclient.com/stats?v=1"), env, ctx);
    assert.equal(await page.text(), html);
  } finally {
    restore();
  }
});
