// The Mods page lists only third-party mods: the Peakstone catalog and mods the player adds from disk.

// A short tag for each permission, and the plain sentence shown when the player points at it.
export const PERMISSION_NAMES = {
  hud: ["HUD", "Draws on screen"],
  input: ["Keys", "Reads your keys"],
  player_state: ["Position", "Reads your position"],
  config: ["Settings", "Saves its settings"],
  player_skin_mesh: ["3D skins", "Builds 3D shapes from player skins"],
};

export function permissionNames(permissions = []) {
  return permissions.map((p) => PERMISSION_NAMES[p] ?? [p, p]);
}

export function matches(mod, query) {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const text = [mod.name, mod.summary, mod.author, mod.id, ...(mod.categories ?? [])]
    .join(" ")
    .toLowerCase();
  return words.every((word) => text.includes(word));
}

// What the card's button does: "install", "update", "remove" or "none" (no version for this game version).
export function actionFor(mod) {
  if (mod.local) return "remove";
  if (!mod.installed) return mod.version ? "install" : "none";
  if (mod.version && mod.version !== mod.installed) return "update";
  return "remove";
}

export function actionLabel(action, gameVersion) {
  return {
    install: "Install",
    update: "Update",
    remove: "Remove",
    none: `Not for ${gameVersion}`,
  }[action];
}

export function allMods(result) {
  const own = result.installed.filter(
    (mod) => mod.local || !result.catalog.some((entry) => entry.id === mod.id),
  );
  return [...result.catalog, ...own];
}

export function uniqueLabels(labels) {
  const best = new Map();
  for (const label of labels) {
    const key = label.toLowerCase();
    const kept = best.get(key);
    if (kept === undefined || (kept === key && label !== key)) best.set(key, label);
  }
  return [...best.values()];
}

export function categoriesOf(list) {
  return uniqueLabels(list.flatMap((mod) => mod.categories ?? [])).sort((a, b) => a.localeCompare(b));
}

export function tagsOf(mod) {
  const permissions = permissionNames(mod.permissions);
  const labels = uniqueLabels([...(mod.categories ?? []), ...permissions.map(([name]) => name)]);
  return labels.map((label) => {
    const permission = permissions.find(([name]) => name.toLowerCase() === label.toLowerCase());
    const category = (mod.categories ?? []).some((c) => c.toLowerCase() === label.toLowerCase());
    return { label, title: permission?.[1] ?? "", category: category && !permission };
  });
}

export function stateOf(mod) {
  if (!mod.installed) return "not-installed";
  return actionFor(mod) === "update" ? "updates" : "installed";
}

export function filterMods(list, { query = "", state = "all", category = "all" } = {}) {
  return list.filter((mod) => {
    if (!matches(mod, query)) return false;
    if (category !== "all" && !(mod.categories ?? []).some((c) => c.toLowerCase() === category.toLowerCase())) {
      return false;
    }
    if (state === "all") return true;
    const current = stateOf(mod);
    return state === "installed" ? current !== "not-installed" : current === state;
  });
}

export function sortMods(list, sort = "catalog") {
  const byName = (a, b) => a.name.localeCompare(b.name);
  const sorted = [...list];
  if (sort === "name") sorted.sort(byName);
  else if (sort === "name-desc") sorted.sort((a, b) => byName(b, a));
  else if (sort === "author") {
    sorted.sort((a, b) => (a.author || "￿").localeCompare(b.author || "￿") || byName(a, b));
  } else if (sort === "installed") {
    sorted.sort((a, b) => Number(Boolean(b.installed)) - Number(Boolean(a.installed)));
  }
  return sorted;
}

export function stateText(mod) {
  if (mod.local) return `Your mod ${mod.installed ?? ""}`.trim();
  if (!mod.installed) return mod.version ? `Version ${mod.version}` : "";
  if (actionFor(mod) === "update") return `Installed ${mod.installed}, update to ${mod.version}`;
  return `Installed ${mod.installed}`;
}

export function countText(shown, total) {
  if (!total) return "";
  const noun = (n) => `${n} ${n === 1 ? "mod" : "mods"}`;
  return shown === total ? noun(total) : `${shown} of ${noun(total)}`;
}

export function catalogNote(result, shown, total = result.catalog.length) {
  if (result.reach === "unavailable") return "Peakstone is offline. Your own mods still work.";
  if (!total) return "No mods yet.";
  if (!shown) return "No matches.";
  return null;
}

export function isPackageName(name) {
  return /\.mpk$/i.test(name);
}

export function packageRefusal(name) {
  if (isPackageName(name)) return null;
  if (/\.jar$/i.test(name)) {
    return "That is a Java mod (.jar). Mako is not written in Java and cannot run it. It takes Mako mods (.mpk).";
  }
  return "Choose a Mako mod, a .mpk file.";
}

export const PACKAGE_PICKER = {
  types: [{ description: "Mako mod (.mpk)", accept: { "application/octet-stream": [".mpk"] } }],
};
