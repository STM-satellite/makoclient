const TARGETS = ["windows", "windows-arm64", "linux", "linux-arm64"];
const EVENTS = { click: "clicks", finished: "finished" };
const BOTS = /bot\b|bot\/|crawl|spider|slurp|headless|lighthouse|preview|facebookexternalhit|curl|wget|python|^$/i;
const COUNTER = "https://counter/";

export class DownloadCounter {
  constructor(ctx) {
    this.storage = ctx.storage;
  }

  async fetch(request) {
    if (request.method === "GET") {
      const total = await this.storage.get("total");
      return Response.json({ since: total?.since ?? null, pressed: total?.clicks ?? 0, finished: total?.finished ?? 0 });
    }
    const { target, event } = await request.json().catch(() => ({}));
    if (request.method !== "POST" || !TARGETS.includes(target) || !Object.hasOwn(EVENTS, event)) {
      return new Response(null, { status: 400 });
    }
    const today = new Date().toISOString().slice(0, 10);
    const key = `day:${today}:${target}`;
    const day = (await this.storage.get(key)) ?? { clicks: 0, finished: 0 };
    const total = (await this.storage.get("total")) ?? { since: today, clicks: 0, finished: 0 };
    day[EVENTS[event]]++;
    total[EVENTS[event]]++;
    await this.storage.put({ [key]: day, total });
    return new Response(null, { status: 204 });
  }
}

function counter(env) {
  return env.DOWNLOADS.get(env.DOWNLOADS.idFromName("downloads"), { locationHint: "weur" });
}

async function count(env, target, event) {
  try {
    const response = await counter(env).fetch(COUNTER, { method: "POST", body: JSON.stringify({ target, event }) });
    return response.ok;
  } catch {
    return false;
  }
}

function isCounted(request) {
  const headers = request.headers;
  return (
    request.method === "GET" &&
    headers.get("Sec-Fetch-Mode") === "navigate" &&
    !headers.has("Range") &&
    !/prefetch|prerender/i.test(`${headers.get("Sec-Purpose")} ${headers.get("Purpose")}`) &&
    !BOTS.test(headers.get("User-Agent") ?? "")
  );
}

// Returns null when the file should be answered with a plain redirect instead.
export async function countedDownload(request, env, ctx, target, fileUrl) {
  if (!env.DOWNLOADS || !isCounted(request)) return null;
  try {
    const name = new URL(fileUrl).pathname.split("/").pop();
    if (!/^[A-Za-z0-9._-]+$/.test(name)) return null;
    const upstream = await fetch(fileUrl, { headers: { "User-Agent": "mako-site", "Accept-Encoding": "identity" } });
    if (upstream.status !== 200 || !upstream.body) {
      ctx.waitUntil(upstream.body?.cancel().catch(() => {}) ?? Promise.resolve());
      return null;
    }
    const encoding = upstream.headers.get("Content-Encoding") ?? "identity";
    const length = encoding === "identity" ? Number(upstream.headers.get("Content-Length")) : 0;
    const known = Number.isSafeInteger(length) && length > 0;
    const { readable, writable } =
      known && globalThis.FixedLengthStream ? new globalThis.FixedLengthStream(length) : new TransformStream();
    const headers = new Headers({
      "Content-Type": "application/octet-stream",
      "Content-Disposition": `attachment; filename="${name}"`,
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
    });
    if (known) headers.set("Content-Length", String(length));
    const piped = upstream.body.pipeTo(writable);
    const clicked = count(env, target, "click");
    ctx.waitUntil(clicked);
    ctx.waitUntil(
      piped.then(
        () => clicked.then((saved) => saved && count(env, target, "finished")),
        () => {},
      ),
    );
    return new Response(readable, { status: 200, headers });
  } catch {
    return null;
  }
}

export async function downloadCounts(request, env) {
  try {
    const response = await counter(env).fetch(COUNTER);
    if (!response.ok) throw new Error("counter");
    const body = JSON.stringify(await response.json());
    return new Response(request.method === "HEAD" ? null : body, {
      headers: { "Content-Type": "application/json", "Cache-Control": "public, max-age=60" },
    });
  } catch {
    return new Response(null, { status: 503, headers: { "Cache-Control": "no-store" } });
  }
}
