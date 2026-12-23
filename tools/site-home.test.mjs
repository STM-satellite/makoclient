import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const file = (path) => readFileSync(new URL(`../web/${path}`, import.meta.url), "utf8");
const rows = [...file("server-control.html").matchAll(/<tr><td><code>([a-z0-9_]+)<\/code><\/td>/g)];

test("the page names the real number of mods", () => {
  const mods = rows.map(([, id]) => id).filter((id) => !["reconnect", "cosmetics"].includes(id));
  const named = [...file("index.html").matchAll(/(\d+) (?:built-in )?mods/g)].map(([, count]) => Number(count));
  assert.ok(named.length >= 2);
  assert.ok(named.every((count) => count === mods.length), `${named} should be ${mods.length}`);
});

test("the page links the server feature list", () => {
  assert.match(file("index.html"), /href="\/server-control">For servers/);
});

test("the page loads scripts and images only from this site", () => {
  const page = file("index.html");
  for (const [, url] of page.matchAll(/<(?:script|img|source)[^>]+(?:src|srcset)="([^"]+)"/g)) {
    assert.doesNotMatch(url, /^(https?:)?\/\//, url);
  }
});

test("no font shorthand in web/ mixes inherit with other values", () => {
  const pages = readdirSync(new URL("../web/", import.meta.url), { recursive: true }).filter((name) => /\.(css|html|js)$/.test(name));
  assert.ok(pages.length > 5);
  for (const name of pages) {
    for (const [rule, value] of file(name).matchAll(/(?<![-\w])font:([^;{}<]*)/g)) {
      const parts = value.replace(/!important|["']/g, "").trim();
      assert.ok(parts === "inherit" || !/\binherit\b/.test(parts), `${name}: ${rule}`);
    }
  }
});
