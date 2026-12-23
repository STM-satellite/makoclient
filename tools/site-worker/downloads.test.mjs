import assert from "node:assert/strict";
import { test } from "node:test";
import worker, { DownloadCounter } from "./worker.js";

const FILE = "https://updates.makoclient.com/stable/MakoClient_1.2.3_x64-setup.exe";
const LATEST = "https://updates.makoclient.com/stable/latest.json";
const BYTES = new Uint8Array(300_000).map((_, i) => i % 251);
const BROWSER = {
  "Sec-Fetch-Mode": "navigate",
  "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36",
};

function memory() {
  const data = new Map();
  return {
    data,
    get: async (key) => structuredClone(data.get(key)),
    put: async (entries) => {
      for (const [key, value] of Object.entries(entries)) data.set(key, structuredClone(value));
    },
  };
}

function namespace(object) {
  return {
    idFromName: (name) => name,
    get: () => ({ fetch: async (url, init) => object.fetch(new Request(url, init)) }),
  };
}

function site({ file, env } = {}) {
  const original = globalThis.fetch;
  const storage = memory();
  const counter = new DownloadCounter({ storage });
  const jobs = [];
  globalThis.fetch = async (url) => {
    if (url === LATEST) return Response.json({ platforms: { "windows-x86_64-nsis": { url: FILE } } });
    if (url === FILE) return file ? file() : new Response(chunks(), { headers: { "Content-Length": String(BYTES.length) } });
    throw new Error(`unexpected ${url}`);
  };
  const bindings = env ?? { DOWNLOADS: namespace(counter) };
  const ctx = { waitUntil: (job) => jobs.push(job) };
  return {
    counter,
    storage,
    get: (headers = BROWSER, method = "GET", path = "/download/windows") =>
      worker.fetch(new Request(`https://makoclient.com${path}`, { method, headers }), bindings, ctx),
    settle: () => Promise.all(jobs),
    totals: () => storage.data.get("total"),
    restore: () => (globalThis.fetch = original),
  };
}

function chunks() {
  let at = 0;
  return new ReadableStream({
    pull(controller) {
      controller.enqueue(BYTES.slice(at, (at += 10_000)));
      if (at >= BYTES.length) controller.close();
    },
  });
}

function assertRedirect(response) {
  assert.equal(response.status, 302);
  assert.equal(response.headers.get("Location"), FILE);
  assert.equal(response.headers.get("Cache-Control"), "no-store");
}

test("a browser download counts click then finished and delivers the same bytes", async () => {
  const s = site();
  try {
    const response = await s.get();
    assert.equal(response.status, 200);
    assert.equal(response.headers.get("Content-Type"), "application/octet-stream");
    assert.equal(response.headers.get("Content-Disposition"), 'attachment; filename="MakoClient_1.2.3_x64-setup.exe"');
    assert.equal(response.headers.get("Content-Length"), String(BYTES.length));
    assert.equal(response.headers.get("Cache-Control"), "no-store");
    assert.equal(response.headers.get("X-Content-Type-Options"), "nosniff");
    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.deepEqual([s.totals().clicks, s.totals().finished], [1, 0]);
    assert.deepEqual(new Uint8Array(await response.arrayBuffer()), BYTES);
    await s.settle();
    assert.deepEqual([s.totals().clicks, s.totals().finished], [1, 1]);
  } finally {
    s.restore();
  }
});

test("a cancelled download counts the click only", async () => {
  const s = site();
  try {
    const response = await s.get();
    const reader = response.body.getReader();
    await reader.read();
    await reader.cancel();
    await s.settle();
    assert.deepEqual([s.totals().clicks, s.totals().finished], [1, 0]);
  } finally {
    s.restore();
  }
});

test("a file that breaks off upstream is not finished", async () => {
  let sent = false;
  const s = site({
    file: () =>
      new Response(
        new ReadableStream({
          pull(controller) {
            if (sent) return controller.error(new Error("cut"));
            sent = true;
            controller.enqueue(BYTES.slice(0, 1000));
          },
        }),
      ),
  });
  try {
    const response = await s.get();
    assert.equal(response.headers.get("Content-Length"), null);
    await assert.rejects(response.arrayBuffer());
    await s.settle();
    assert.deepEqual([s.totals().clicks, s.totals().finished], [1, 0]);
  } finally {
    s.restore();
  }
});

test("tools, bots, HEAD, prefetch and ranges get the redirect and count nothing", async () => {
  const s = site();
  try {
    const requests = [
      [{ "User-Agent": "curl/8.5.0" }],
      [{ "User-Agent": BROWSER["User-Agent"] }],
      [{ ...BROWSER, "Sec-Fetch-Mode": "cors" }],
      [BROWSER, "HEAD"],
      [{ ...BROWSER, "Sec-Purpose": "prefetch;prerender" }],
      [{ ...BROWSER, Purpose: "prefetch" }],
      [{ ...BROWSER, "User-Agent": "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)" }],
      [{ ...BROWSER, "User-Agent": "Mozilla/5.0 HeadlessChrome/140.0" }],
      [{ "Sec-Fetch-Mode": "navigate" }],
      [{ ...BROWSER, Range: "bytes=0-99" }],
    ];
    for (const [headers, method] of requests) assertRedirect(await s.get(headers, method));
    await s.settle();
    assert.equal(s.storage.data.size, 0);
  } finally {
    s.restore();
  }
});

test("a failed upstream file falls back to the redirect and counts nothing", async () => {
  const failures = [
    () => new Response("no", { status: 500 }),
    () => new Response(null, { status: 200 }),
    () => {
      throw new Error("down");
    },
  ];
  for (const file of failures) {
    const s = site({ file });
    try {
      assertRedirect(await s.get());
      await s.settle();
      assert.equal(s.storage.data.size, 0);
    } finally {
      s.restore();
    }
  }
});

test("a broken or missing counter never breaks a download", async () => {
  const boom = () => {
    throw new Error("counter down");
  };
  const counters = [
    { idFromName: boom },
    { idFromName: (name) => name, get: () => ({ fetch: async () => boom() }) },
    { idFromName: (name) => name, get: () => ({ fetch: () => new Promise(() => {}) }) },
  ];
  for (const DOWNLOADS of counters) {
    const s = site({ env: { DOWNLOADS } });
    try {
      const response = await s.get();
      assert.equal(response.status, 200);
      assert.equal((await response.arrayBuffer()).byteLength, BYTES.length);
    } finally {
      s.restore();
    }
  }
  const s = site({ env: {} });
  try {
    assertRedirect(await s.get());
    const counts = await s.get({}, "GET", "/download/count.json");
    assert.equal(counts.status, 503);
    assert.equal(counts.headers.get("Cache-Control"), "no-store");
  } finally {
    s.restore();
  }
});

test("a download whose press was not saved is never counted as finished", async () => {
  const failures = [
    () => new Response(null, { status: 500 }),
    () => {
      throw new Error("not ready");
    },
  ];
  for (const fail of failures) {
    const storage = memory();
    const object = new DownloadCounter({ storage });
    let calls = 0;
    const s = site({ env: { DOWNLOADS: namespace({ fetch: (request) => (calls++ ? object.fetch(request) : fail()) }) } });
    try {
      const response = await s.get();
      assert.deepEqual(new Uint8Array(await response.arrayBuffer()), BYTES);
      await s.settle();
      assert.equal(calls, 1);
      assert.equal(storage.data.size, 0);
    } finally {
      s.restore();
    }
  }
});

test("the counter adds up over days and rejects unknown names", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: Date.UTC(2026, 11, 23, 23, 59) });
  const storage = memory();
  const counter = new DownloadCounter({ storage });
  const add = (target, event) =>
    counter.fetch(new Request("https://counter/", { method: "POST", body: JSON.stringify({ target, event }) }));
  assert.equal((await add("linux", "click")).status, 204);
  await add("linux", "click");
  await add("linux", "finished");
  t.mock.timers.setTime(Date.UTC(2026, 11, 24, 0, 1));
  await add("windows-arm64", "click");
  for (const [target, event] of [["mac", "click"], ["linux", "clicks"], ["linux", "toString"], [undefined, undefined]]) {
    assert.equal((await add(target, event)).status, 400);
  }
  assert.deepEqual(storage.data.get("day:2026-12-23:linux"), { clicks: 2, finished: 1 });
  assert.deepEqual(storage.data.get("day:2026-12-24:windows-arm64"), { clicks: 1, finished: 0 });
  assert.equal(storage.data.size, 3);
  const read = await counter.fetch(new Request("https://counter/"));
  assert.deepEqual(await read.json(), { since: "2026-12-23", pressed: 3, finished: 1 });
});

test("count.json has the totals", async () => {
  const s = site();
  try {
    const empty = await s.get({}, "GET", "/download/count.json");
    assert.deepEqual(await empty.json(), { since: null, pressed: 0, finished: 0 });
    await (await s.get()).arrayBuffer();
    await s.settle();
    const response = await s.get({}, "GET", "/download/count.json");
    assert.equal(response.headers.get("Cache-Control"), "public, max-age=60");
    assert.deepEqual(await response.json(), { since: new Date().toISOString().slice(0, 10), pressed: 1, finished: 1 });
    const head = await s.get({}, "HEAD", "/download/count.json");
    assert.equal(head.status, 200);
    assert.equal(await head.text(), "");
  } finally {
    s.restore();
  }
});
