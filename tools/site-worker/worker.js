import { countedDownload, downloadCounts } from "./downloads.mjs";
import { createStatsSource, renderCard, rewriteStatsHtml } from "./stats-card.mjs";

export { DownloadCounter } from "./downloads.mjs";

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.hostname === "www.makoclient.com") {
      url.hostname = "makoclient.com";
      return Response.redirect(url.toString(), 301);
    }
    if (url.pathname === "/beta" || url.pathname === "/beta.html") {
      return Response.redirect("https://makoclient.com/#download", 301);
    }
    if (url.pathname === "/download/windows") {
      return download(request, env, ctx, "windows", windowsInstaller());
    }
    if (url.pathname === "/download/linux") {
      return download(request, env, ctx, "linux", releaseFile(/-linux-x86_64\.AppImage$/));
    }
    if (url.pathname === "/download/linux-arm64") {
      return download(request, env, ctx, "linux-arm64", releaseFile(/-linux-aarch64\.AppImage$/));
    }
    if (url.pathname === "/download/windows-arm64") {
      return download(request, env, ctx, "windows-arm64", releaseFile(/-windows-arm64-setup\.exe$/));
    }
    if ((request.method === "GET" || request.method === "HEAD") && url.pathname === "/download/count.json") {
      return downloadCounts(request, env);
    }
    if ((request.method === "GET" || request.method === "HEAD") && url.pathname === "/stats/card.png") {
      return statsCard(request, env, ctx);
    }
    if ((request.method === "GET" || request.method === "HEAD") && url.pathname === "/stats") {
      return statsPage(request, env);
    }
    if (/^\/google[0-9a-f]+\.html$/.test(url.pathname)) {
      url.pathname = url.pathname.slice(0, -".html".length);
      return env.ASSETS.fetch(new Request(url, request));
    }
    const response = await env.ASSETS.fetch(request);
    if (!url.pathname.endsWith(".mp4")) {
      return response;
    }
    const range = request.headers.get("Range");
    if (response.status !== 200 || request.method !== "GET" || !range) {
      return withAcceptRanges(response);
    }
    const body = await response.arrayBuffer();
    const size = body.byteLength;
    const bounds = parseRange(range, size);
    const headers = new Headers(response.headers);
    headers.set("Accept-Ranges", "bytes");
    if (!bounds) {
      headers.set("Content-Range", `bytes */${size}`);
      headers.delete("Content-Length");
      return new Response(null, { status: 416, headers });
    }
    const [start, end] = bounds;
    headers.set("Content-Range", `bytes ${start}-${end}/${size}`);
    headers.set("Content-Length", String(end - start + 1));
    return new Response(body.slice(start, end + 1), { status: 206, headers });
  },
};

const statsSource = createStatsSource();
const CARD_KEY = "https://makoclient.com/stats/card.png";

async function statsPage(request, env) {
  const [asset, stats] = await Promise.all([env.ASSETS.fetch(request), statsSource(800)]);
  const type = asset.headers.get("Content-Type") ?? "";
  if (!stats || asset.status !== 200 || request.method !== "GET" || !type.startsWith("text/html")) return asset;
  try {
    const html = await asset.text();
    const rewritten = rewriteStatsHtml(html, stats);
    const headers = new Headers(asset.headers);
    headers.delete("Content-Length");
    headers.delete("ETag");
    headers.set("Cache-Control", "public, max-age=60");
    return new Response(rewritten, { status: 200, headers });
  } catch {
    return env.ASSETS.fetch(request);
  }
}

async function statsCard(request, env, ctx) {
  const cache = globalThis.caches?.default;
  const stats = await statsSource(3000);
  try {
    const hit = cache ? await cache.match(CARD_KEY) : undefined;
    if (hit && (!stats || hit.headers.get("X-Card-Tag") === stats.tag)) return hit;
    if (stats) {
      const png = await renderCard(stats);
      const response = new Response(png, {
        headers: { "Content-Type": "image/png", "Cache-Control": "public, max-age=300", "X-Card-Tag": stats.tag },
      });
      if (cache) ctx.waitUntil(cache.put(CARD_KEY, response.clone()));
      return response;
    }
  } catch {}
  const url = new URL(request.url);
  const fallback = await env.ASSETS.fetch(new Request(new URL("/assets/og-image-1200x630.png", url)));
  const headers = new Headers(fallback.headers);
  headers.set("Cache-Control", "public, max-age=60");
  return new Response(fallback.body, { status: fallback.status, headers });
}

const LATEST = "https://updates.makoclient.com/stable/latest.json";
const UPDATES = "https://updates.makoclient.com/";

async function download(request, env, ctx, target, found) {
  const file = await found;
  if (!file) return Response.redirect("https://makoclient.com/download", 302);
  return (
    (await countedDownload(request, env, ctx, target, file)) ??
    new Response(null, { status: 302, headers: { Location: file, "Cache-Control": "no-store" } })
  );
}

async function windowsInstaller() {
  try {
    const response = await fetch(LATEST, { cf: { cacheTtl: 300 } });
    if (response.ok) {
      const latest = await response.json();
      const platform = latest?.platforms?.["windows-x86_64-nsis"] ?? latest?.platforms?.["windows-x86_64"];
      const target = typeof platform?.url === "string" ? platform.url : "";
      if (target.startsWith(UPDATES) && target.endsWith(".exe")) {
        return target;
      }
    }
  } catch {}
  return null;
}

const RELEASES = "https://api.github.com/repos/makoclient/makoclient/releases?per_page=20";
const RELEASE_FILES = "https://github.com/makoclient/makoclient/releases/download/";

// The newest GitHub release file whose name matches `pattern` (releases come newest first).
async function releaseFile(pattern) {
  try {
    const response = await fetch(RELEASES, {
      headers: { "User-Agent": "mako-site", Accept: "application/vnd.github+json" },
      cf: { cacheTtl: 300 },
    });
    if (response.ok) {
      const releases = await response.json();
      for (const release of Array.isArray(releases) ? releases : []) {
        const asset = (release?.assets ?? []).find((a) => pattern.test(a?.name ?? ""));
        const target = typeof asset?.browser_download_url === "string" ? asset.browser_download_url : "";
        if (target.startsWith(RELEASE_FILES)) {
          return target;
        }
      }
    }
  } catch {}
  return null;
}

function withAcceptRanges(response) {
  const headers = new Headers(response.headers);
  headers.set("Accept-Ranges", "bytes");
  return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
}

function parseRange(header, size) {
  const match = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!match || size === 0 || (match[1] === "" && match[2] === "")) return null;
  if (match[1] === "") {
    const length = Math.min(Number(match[2]), size);
    return length > 0 ? [size - length, size - 1] : null;
  }
  const start = Number(match[1]);
  const end = match[2] === "" ? size - 1 : Math.min(Number(match[2]), size - 1);
  return start <= end && start < size ? [start, end] : null;
}
