import assert from "node:assert/strict";
import test from "node:test";

import {
  actionFor,
  actionLabel,
  catalogNote,
  isPackageName,
  matches,
  packageRefusal,
  permissionNames,
} from "../mods-ui.js";

const mod = {
  id: "travel-stats",
  name: "Travel stats",
  summary: "Distance walked and flown",
  author: "Peakstone",
  categories: ["hud"],
};

test("search matches every word in name, summary, author, id and categories", () => {
  assert.ok(matches(mod, ""));
  assert.ok(matches(mod, "  travel  "));
  assert.ok(matches(mod, "DISTANCE peakstone"));
  assert.ok(matches(mod, "hud"));
  assert.ok(!matches(mod, "travel keystrokes"));
});

test("the card button follows what is installed", () => {
  assert.equal(actionFor({ version: "1.1.0" }), "install");
  assert.equal(actionFor({ version: null }), "none");
  assert.equal(actionFor({ version: "1.1.0", installed: "1.0.0" }), "update");
  assert.equal(actionFor({ version: "1.1.0", installed: "1.1.0" }), "remove");
  assert.equal(actionFor({ version: null, installed: "1.0.0" }), "remove");
  assert.equal(actionFor({ local: true, installed: "0.1.0" }), "remove");
  assert.equal(actionLabel("none", "1.8.9"), "Not for 1.8.9");
});

test("permissions and notes read as plain words", () => {
  assert.deepEqual(permissionNames(["hud", "input", "other"]), [
    ["HUD", "Draws on screen"],
    ["Keys", "Reads your keys"],
    ["other", "other"],
  ]);
  assert.match(catalogNote({ reach: "unavailable", catalog: [] }, 0), /offline/);
  assert.match(catalogNote({ reach: "fresh", catalog: [] }, 0), /No mods yet/);
  assert.match(catalogNote({ reach: "fresh", catalog: [mod] }, 0), /No matches/);
  assert.equal(catalogNote({ reach: "offline", catalog: [mod] }, 1), null);
  assert.ok(isPackageName("My.MPK"));
  assert.ok(!isPackageName("mod.wasm"));
});

test("a Java mod is refused with the reason", () => {
  assert.equal(packageRefusal("my.mpk"), null);
  assert.match(packageRefusal("OptiFine_1.8.9.JAR"), /Java mod.*\.mpk/);
  assert.match(packageRefusal("mod.zip"), /Mako mod.*\.mpk/);
});
