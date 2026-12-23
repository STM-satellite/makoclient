import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import { build, output } from "./gen-site-menu.mjs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const context = { window: {} };
vm.runInNewContext(read(output), context);
const { mods } = context.window.MAKO_MENU;
const rows = [...read("web/server-control.html").matchAll(/<tr><td><code>([a-z0-9_]+)<\/code><\/td><td>([^<]+)<\/td><td>([^<]+)<\/td>/g)];

test("the menu data is up to date with the client", () => {
  assert.ok(read(output) === build(), "run node tools/gen-site-menu.mjs");
});

test("every built-in mod is in the menu with its real name and description", () => {
  const catalog = read("crates/mako-mods/src/catalog.rs");
  assert.equal(mods.length, [...catalog.matchAll(/^ {8}id: crate::/gm)].length);
  assert.equal(mods.length, 63);
  const features = new Map(rows.map(([, id, name, description]) => [id, [name, description]]));
  for (const mod of mods) {
    assert.ok(catalog.includes(`name: "${mod.name}",`), mod.name);
    assert.ok(catalog.includes(`description: "${mod.description}",`), mod.description);
    assert.equal(features.get(mod.id)?.[0], mod.name);
    assert.ok(mod.icon.includes("<path"), mod.id);
  }
});

test("the menu loads nothing from other hosts and keeps no visitor data", () => {
  for (const path of ["web/preview.js", "web/menu/menu.js", "web/menu/menu.css", "web/menu/data.js"]) {
    assert.doesNotMatch(read(path), /https?:\/\/|localStorage|sessionStorage|document\.cookie|fetch\(|sendBeacon/, path);
  }
});

test("the home page has the pictures and files the menu needs", () => {
  const page = read("web/index.html");
  assert.match(page, /<script src="preview\.js"><\/script>/);
  for (const [, path] of page.matchAll(/(?:src|href)="(assets\/menu\/[^"]+)"/g)) assert.ok(existsSync(new URL(`../web/${path}`, import.meta.url)), path);
  for (const theme of ["graphite", "sakura", "autumn", "winter"]) {
    assert.ok(existsSync(new URL(`../web/assets/wallpapers/${theme}.webp`, import.meta.url)), theme);
  }
});
