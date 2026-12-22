import { decorate } from "./icons.js";
import { filesView, rate } from "./files-ui.js";
import { startInfoTips } from "./info-tips.js";
import { lastResultText, resolveSection, useSegmented } from "./settings-ui.js";
import {
  ACTION_COMMANDS,
  UP_TO_DATE_MS,
  statusView,
  trackUpToDate,
} from "./update-status.js";
import { applyHero, DEFAULT_HERO, heroById } from "./heroes.js";
import { quickServers, serverFormError } from "./servers-ui.js";
import {
  actionFor,
  actionLabel,
  allMods,
  catalogNote,
  categoriesOf,
  countText,
  filterMods,
  packageRefusal,
  PACKAGE_PICKER,
  sortMods,
  stateText,
  tagsOf,
} from "./mods-ui.js";
import {
  actionFor as packAction,
  actionLabel as packActionLabel,
  cardsFor as packCards,
  countText as packCountText,
  downloadsText,
  emptyNote as packEmptyNote,
  installedText as packInstalledText,
  licenseText,
  pageInfo as packPageInfo,
  pageText as packPageText,
} from "./packs-ui.js";
import {
  changedIds,
  importErrorMessage,
  groupSummary,
  importedMessage,
  offerSources,
  offerText,
  rowModel,
} from "./import-ui.js";
import {
  API_NAMES,
  QUICK_SETUP_WAIT,
  canOfferQuickSetup,
  resultLine,
  validMode,
} from "./quick-setup-ui.js";

const $ = (selector) => document.querySelector(selector);
const invoke = window.__TAURI__?.core?.invoke;
const preview = !invoke;
const previewOptions = new URLSearchParams(location.search);
const appWindow = window.__TAURI__?.window?.getCurrentWindow?.();
let moveSettle;
appWindow?.onMoved?.(() => {
  document.body.dataset.moving = "true";
  clearTimeout(moveSettle);
  moveSettle = setTimeout(() => delete document.body.dataset.moving, 300);
});
const PAGES = ["play", "mods", "packs", "settings"];
const LOG_POLL = 1000;
const STATE_POLL = 1500;
const IMPORT_WAIT = 4000;
let state;
let pending = null;
let settingsWrites = Promise.resolve();
let savingSettings = 0;
let settingsError = null;
let toastTimer;
let logTimer = null;
let stateVersion = 0;
let pollFailed = false;
let polling = false;
let updateNotice = null;
let upToDateSince = null;
let upToDateTimer = null;
let updateEvents = 0;
let pillAction = null;
let sessionNotice = null;
let shownCrash = null;
let launchAfterSignIn = false;
let startAfterSignIn = null;
let startAfterDownload = null;
let fileSamples = [];
let savedServers = [];
const serverReach = new Map();

const defaults = {
  player_name: "MakoDev",
  checker: false,
  auto_update: true,
  update_channel: "stable",
  game_version: "1.8.9",
  enabled_mods: [],
  analytics: null,
  crash_reports: true,
  daily_count: true,
  graphics_api: null,
  start_server: null,
  keep_open: false,
  vertical_sync: true,
  failed_sessions: 0,
  safe_mode: false,
  quick_setup_offered: false,
  quick_setup_mode: "max",
  import_hint: "open",
};

const previewReleases = `
  26.3 26.2 26.1.2 26.1.1 26.1 1.21.11 1.21.10 1.21.9 1.21.8
  1.21.7 1.21.6 1.21.5 1.21.4 1.21.3 1.21.2 1.21.1 1.21 1.8.9
`
  .trim()
  .split(/\s+/);
const previewCatalogue = {
  versions: previewReleases.map((id) => ({
    id,
    name: `Minecraft ${id}`,
    summary: { "1.8.9": "Legacy PvP", "1.21.11": "Modern SMP" }[id] ?? "",
    // `?dev` mirrors a Dev build, where 1.21.11 is playable too.
    available: id === "1.8.9" || (id === "1.21.11" && previewOptions.has("dev")),
  })),
  graphics_apis: ["dx12", "vulkan"],
};

decorate();
startInfoTips();
applyHero(
  document.getElementById("hero"),
  heroById(preview ? previewOptions.get("hero") : DEFAULT_HERO),
);

const ART = {
  ocean: [480, 270],
  isle: [240, 135],
  dusk: [240, 135],
  storm: [240, 135],
  peaks: [240, 135],
};
function fitArt(element) {
  const size = ART[element.dataset.art];
  if (!size) return;
  const [width, height] = size;
  const ratio = window.devicePixelRatio || 1;
  const box = element.getBoundingClientRect();
  const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
  const least = Math.max(1, Math.round((rem / 16) * ratio));
  const cover = Math.max(box.width / width, box.height / height) * ratio;
  const pixel = Math.max(least, Math.ceil(cover - 0.001)) / ratio;
  const [fx, fy] = (element.dataset.focus ?? `${width / 2},${height / 2}`)
    .split(",")
    .map(Number);
  const top = Number(element.dataset.top ?? height);
  const place = (room, length, focus, keep = length) =>
    Math.round(
      Math.min(
        0,
        Math.max(
          room - length * pixel,
          room / 2 - focus * pixel,
          -keep * pixel,
        ),
      ) * ratio,
    ) / ratio;
  const artWidth = width * pixel;
  const artHeight = height * pixel;
  const left = place(box.width, width, fx);
  const artTop = place(box.height, height, fy, top);
  element.style.setProperty("background-size", `${artWidth}px ${artHeight}px`);
  element.style.setProperty("background-position", `${left}px ${artTop}px`);
}

const artObserver = new ResizeObserver((entries) => {
  for (const entry of entries) fitArt(entry.target);
});

document.querySelectorAll("[data-art]").forEach((element) => {
  artObserver.observe(element);
});

function notify(message, duration = 3500) {
  $("#toast-text").textContent = message;
  $("#toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    $("#toast").hidden = true;
  }, duration);
}

function notice(message, error = false) {
  $("#notice").hidden = !message;
  $("#notice").textContent = message ?? "";
  $("#notice").classList.toggle("error", error);
}

function errorText(error) {
  return error instanceof Error ? error.message : String(error);
}

function page(name) {
  if (!PAGES.includes(name)) return;
  document.querySelectorAll(".page").forEach((section) => {
    section.hidden = section.id !== `page-${name}`;
  });
  document.querySelectorAll(".nav-item[data-page]").forEach((button) => {
    const active = button.dataset.page === name;
    button.classList.toggle("active", active);
    if (active) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  });
  document.body.dataset.page = name;
  if (name === "settings") showSettingsSection("settings-game");
  if (name === "servers" && state) loadServers();
  if (name === "mods") loadMods();
  if (name === "packs" && !packs) loadPacks();
  renderUpdate();
  $("main").scrollTo(0, 0);
}

function settingInputs() {
  return document.querySelectorAll("#settings-form input, #settings-form select");
}

function fillSettings(includeName = true) {
  if (!state) return;
  const preferences = state.preferences;
  if (includeName) $("#player-name").value = preferences.player_name;
  $("#checker").checked = preferences.checker;
  $("#instance-vsync").checked = preferences.vertical_sync ?? true;
  $("#auto-update").checked = preferences.auto_update;
  $("#crash-reports").checked = preferences.crash_reports ?? true;
  $("#daily-count").checked = preferences.daily_count ?? true;
  $("#analytics").checked = analyticsAllowed(preferences);
  syncSendNothing();
  $("#graphics-api").value = preferences.graphics_api ?? "";
  fillLaunchSettings();
  const channel = preferences.update_channel ?? "stable";
  for (const radio of document.querySelectorAll("input[name=update-channel]"))
    radio.checked = radio.value === channel;
  syncSegmented();
}

function fillSelect(select, choices, value) {
  select.replaceChildren(
    ...choices.map(([choice, label]) => new Option(label, choice)),
  );
  select.value = value;
}

function fillLaunchSettings() {
  const { start_server, keep_open } = state.preferences;
  const servers = savedServers.map(({ name, address }) => [
    address,
    name || address,
  ]);
  if (start_server && !servers.some(([address]) => address === start_server))
    servers.push([start_server, start_server]);
  fillSelect(
    $("#start-server"),
    [["", "Title screen"], ...servers],
    start_server ?? "",
  );
  $("#keep-open").value = keep_open ? "keep" : "hide";
}

function syncSegmented() {
  for (const select of document.querySelectorAll("select[data-segmented]")) {
    const options = [...select.options];
    const segmented = useSegmented(options.length);
    let group = select.nextElementSibling;
    if (!group?.classList.contains("segmented")) {
      group = document.createElement("div");
      group.className = "segmented";
      group.setAttribute("role", "group");
      select.after(group);
    }
    select.hidden = segmented;
    group.hidden = !segmented;
    const name = document.querySelector(`label[for="${select.id}"]`)?.textContent;
    if (name) group.setAttribute("aria-label", name);
    if (!segmented) continue;
    group.replaceChildren(
      ...options.map((option) => {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = option.textContent;
        button.dataset.value = option.value;
        button.disabled = select.disabled;
        button.setAttribute("aria-pressed", String(option.value === select.value));
        return button;
      }),
    );
  }
}
document.addEventListener("click", (event) => {
  const button =
    event.target instanceof Element
      ? event.target.closest(".segmented > button[data-value]")
      : null;
  if (!button || button.disabled) return;
  const select = button.parentElement.previousElementSibling;
  if (select.value === button.dataset.value) return;
  select.value = button.dataset.value;
  select.dispatchEvent(new Event("change", { bubbles: true }));
  syncSegmented();
});

function showSettingsSection(wanted) {
  const links = [...$("#settings-menu").querySelectorAll("a[data-section]")];
  const id = resolveSection(
    links.filter((link) => !link.hidden).map((link) => link.dataset.section),
    wanted,
  );
  for (const link of links) {
    const on = link.dataset.section === id;
    link.classList.toggle("active", on);
    if (on) link.setAttribute("aria-current", "true");
    else link.removeAttribute("aria-current");
  }
  for (const section of document.querySelectorAll(".settings-section"))
    section.classList.toggle("current", section.id === id);
  $("main").scrollTo(0, 0);
}
$("#settings-menu").addEventListener("click", (event) => {
  const link = event.target.closest("a[data-section]");
  if (!link) return;
  event.preventDefault();
  showSettingsSection(link.dataset.section);
});

$("#see-sent").addEventListener("click", () => {
  const list = $("#data-list");
  const open = list.hidden;
  list.hidden = !open;
  $("#see-sent").setAttribute("aria-expanded", String(open));
  $("#see-sent").textContent = open
    ? "Hide the list"
    : "See everything we send";
  if (open) list.scrollIntoView({ block: "nearest", behavior: "smooth" });
});

function settingsFeedback(message, tone = "") {
  for (const feedback of [$("#settings-feedback")]) {
    feedback.textContent = message;
    feedback.dataset.tone = tone;
  }
}

function actionPending() {
  return pending !== null || savingSettings > 0;
}

function actionBusy() {
  return actionPending() || state?.update.phase === "installing";
}

function currentVersion() {
  return state.catalogue.versions.find(
    (version) => version.id === state.preferences.game_version,
  );
}

const MISSING_FILES_EXIT_CODE = 78;

function exitMessage(session) {
  if (session.failed && session.exit_code === MISSING_FILES_EXIT_CODE)
    return "The Minecraft 1.8.9 files are missing. Press Play to download them.";
  if (session.failed)
    return session.exit_code !== null
      ? `Game exited with code ${session.exit_code}. Open Client Log for details.`
      : "Game stopped unexpectedly. Open Client Log for details.";
  if (!state.client_available)
    return "Game executable not found. Built from source? Run: cargo build --release -p mako-client";
  return null;
}

function renderSessionNotice(session) {
  const message = session.running ? null : exitMessage(session);
  if (message === sessionNotice) return;
  if (message) notice(message, true);
  else if ($("#notice").textContent === sessionNotice) notice(null);
  sessionNotice = message;
}

function betaState() {
  const current = account();
  if (current.dev_build || current.phase !== "signed_in") return "open";
  return current.beta?.state ?? "open";
}

function renderBetaGate() {
  const gate = betaState();
  const locked = gate === "locked";
  $("#beta-gate").hidden = !locked;
  $(".launch-split").hidden = locked;
  $("#servers-launch").hidden = locked;
  $("#beta-gate-text").textContent = account().beta?.offline
    ? "Could not reach the beta server. Check your connection."
    : "Mako is not open for your account right now. Check again later.";
}

function gameFiles() {
  return state?.game_files ?? { ready: false, progress: { state: "idle" } };
}

function filesRunning() {
  return gameFiles().progress.state === "running";
}

function filesFailed() {
  return !gameFiles().ready && gameFiles().progress.state === "failed";
}

function fileSpeed() {
  const { state: step, phase, bytes_done: bytes } = gameFiles().progress;
  const now = performance.now();
  if (step !== "running" || phase !== "asset_objects") {
    fileSamples = [];
    return 0;
  }
  if (fileSamples.at(-1)?.bytes !== bytes) fileSamples.push({ at: now, bytes });
  fileSamples = fileSamples.slice(-20);
  return rate(fileSamples, now);
}

function renderGameFiles() {
  const running = filesRunning();
  const failed = filesFailed() && !state.session.running;
  $("#files-status").hidden = !(running || failed);
  const view = filesView(gameFiles().progress, fileSpeed());
  $("#files-text").textContent = view?.title ?? "";
  $("#files-detail").textContent = view?.detail ?? "";
  $("#files-bar").hidden = view?.percent == null;
  $("#files-fill").style.width = `${view?.percent ?? 0}%`;
  $("#files-retry").hidden = !failed;
  $("#files-cancel").hidden = !running;
}

function launchLabel(session) {
  if (session.running) return ["running", "Running"];
  if (filesRunning()) {
    const { phase, percent } = gameFiles().progress;
    return [
      "starting",
      phase === "asset_objects" ? `Downloading… ${percent}%` : "Downloading…",
    ];
  }
  if (betaState() === "checking") return ["starting", "Checking beta access..."];
  if (pending === "launch" || pending === "files" || launchAfterSignIn)
    return ["starting", "Launching..."];
  return ["idle", "Play"];
}

function updateSession() {
  if (!state) return;
  const session = state.session;
  const busy = actionBusy();
  const [phase, label] = launchLabel(session);
  $("#safe-mode").hidden = !state.preferences.safe_mode;
  $("#safe-mode-leave").disabled = busy || session.running;
  const launch = $("#launch");
  renderBetaGate();
  launch.disabled =
    (busy && !launchAfterSignIn) ||
    !state.client_available ||
    session.running ||
    filesRunning() ||
    betaState() === "checking";
  launch.dataset.state = phase;
  $("#launch-label").textContent = label;
  $("#servers-launch").disabled = launch.disabled;
  $("#launch-status").hidden = !session.running;
  renderGameFiles();
  $("#session-status").textContent = `Running • ${state.preferences.game_version}`;
  $("#stop").disabled = busy;
  $("#game-version").disabled = busy || session.running || filesRunning();
  document.querySelectorAll(".quick-server").forEach((button) => {
    button.disabled = launch.disabled;
  });
  const locked = serversLocked();
  document.querySelectorAll("#server-add, .server-change").forEach((button) => {
    button.disabled = locked;
    button.title = locked
      ? "Close the game to change saved servers"
      : (button.getAttribute("aria-label") ?? "");
  });
  renderSessionNotice(session);
  maybeShowCrash();
  renderUpdate();
  for (const input of settingInputs()) {
    const devOnly = ["player-name", "checker"].includes(
      input.id,
    );
    input.disabled =
      pending !== null ||
      state.update.phase === "installing" ||
      (devOnly && !state.account?.dev_build);
  }
  syncSegmented();
}

function percent(update) {
  return update.total
    ? Math.min(100, Math.floor((update.downloaded / update.total) * 100))
    : null;
}

function updateText(update) {
  switch (update.phase) {
    case "checking":
      return "Checking…";
    case "up_to_date":
      return "Up to date";
    case "available":
      return `${update.version} available`;
    case "downloading": {
      const done = percent(update);
      if (done === 100) return "Verifying…";
      return done === null ? "Downloading…" : `Downloading ${done}%`;
    }
    case "ready":
      if (state.preferences.auto_update)
        return state.session.running || pending === "launch"
          ? "After game closes"
          : "Restarting shortly…";
      return `${update.version} ready`;
    case "installing":
      return "Installing…";
    case "failed":
      return update.message;
    default:
      return "";
  }
}

function environment(version) {
  if (state.account?.dev_build)
    return ["DEV", "Dev build: no sign-in needed, no updates"];
  if (/^0\.|-/.test(version)) return ["BETA", "Beta build"];
  return null;
}

function renderUpdatePill(update) {
  const now = Date.now();
  upToDateSince = trackUpToDate(upToDateSince, update.phase, now);
  const view = statusView(update, {
    auto: state.preferences.auto_update,
    running: state.session.running,
    upToDateSince,
    now,
  });
  const pill = $("#update-pill");
  pill.hidden = view.kind === "hidden";
  pill.dataset.kind = view.kind;
  pill.title = view.title;
  if ($("#update-pill-text").textContent !== view.text)
    $("#update-pill-text").textContent = view.text;
  const bar = $("#update-pill-bar");
  bar.hidden = view.kind !== "downloading";
  if (view.progress === null) bar.setAttribute("data-indeterminate", "");
  else bar.removeAttribute("data-indeterminate");
  bar.firstElementChild.style.width = view.progress === null ? "" : `${view.progress}%`;
  const button = $("#update-pill-action");
  pillAction = view.action?.id ?? null;
  button.hidden = !view.action;
  if (view.action) {
    button.textContent = view.action.label;
    button.disabled = view.action.disabled || actionBusy();
    button.title = view.action.title;
  }
  clearTimeout(upToDateTimer);
  if (view.kind === "up_to_date")
    upToDateTimer = setTimeout(
      renderUpdate,
      Math.max(0, upToDateSince + UP_TO_DATE_MS - now) + 50,
    );
}

$("#update-pill-action").addEventListener("click", () => {
  if (!pillAction) return;
  const name = pillAction === "restart" ? "install" : "check";
  run(name, ACTION_COMMANDS[pillAction]);
});

if (!preview) {
  window.__TAURI__?.event?.listen?.("update-status", (event) => {
    if (!state || !event.payload) return;
    updateEvents += 1;
    state.update = event.payload;
    renderUpdate();
  });
}

function renderUpdate() {
  const update = state?.update;
  if (!update) return;
  const version = update.current_version;
  $("#about-version").textContent = version;
  $("#footer-version").textContent = `Mako Launcher ${version}`;
  $("#build-title").textContent = `Changelog · ${version}`;
  const badge = environment(version);
  $("#env-badge").hidden = !badge;
  if (badge) {
    $("#env-badge").textContent = badge[0];
    $("#env-badge").title = badge[1];
    $("#env-badge").dataset.kind = badge[0].toLowerCase();
  }
  for (const element of document.querySelectorAll(
    "#update-section, [data-updates]",
  ))
    element.hidden = !update.enabled;
  if (!update.enabled && $("#settings-updates").classList.contains("current"))
    showSettingsSection("settings-game");
  const phase =
    pending === "install"
      ? "installing"
      : pending === "check"
        ? "checking"
        : update.phase;
  renderUpdatePill({ ...update, phase });
  if (!update.enabled) return;
  $("#update-version").textContent = version;
  const status = $("#update-status");
  const detail = updateText({ ...update, phase });
  if (status.textContent !== detail) status.textContent = detail;
  status.title = detail;
  status.classList.toggle("error", phase === "failed");
  const ready = phase === "ready";
  const running = state.session.running;
  const auto = state.preferences.auto_update;
  const manualRestart = ready && !auto;
  $("#check-updates").hidden = manualRestart;
  $("#check-updates").disabled =
    actionBusy() || ready || phase === "checking" || phase === "downloading";
  $("#restart-update").hidden = !manualRestart;
  $("#restart-update").disabled = actionBusy() || running;
  $("#restart-update").title = running ? "Close the game first." : "";
  let message = null;
  if (document.body.dataset.page !== "settings") {
    if (ready && auto && !running && pending !== "launch")
      message = `Update ${update.version} ready. Restarting shortly…`;
    if (phase === "installing")
      message = "Installing update. Mako Launcher will reopen.";
  }
  if (message !== updateNotice) {
    updateNotice = message;
    if (message) notify(message, 8000);
  }
}

const BUSY_BUTTONS = {
  check: "#check-updates",
  install: "#restart-update",
  stop: "#stop",
  cancel: "#files-cancel",
};

function setBusy(button, busy) {
  if (!button) return;
  if (busy) button.setAttribute("aria-busy", "true");
  else button.removeAttribute("aria-busy");
}

async function busyWhile(button, action) {
  if (button.getAttribute("aria-busy") === "true") return;
  setBusy(button, true);
  try {
    await action();
  } finally {
    setBusy(button, false);
  }
}

async function run(name, command, args, done) {
  if (preview || actionBusy()) return;
  const button = BUSY_BUTTONS[name] && $(BUSY_BUTTONS[name]);
  setBusy(button, true);
  pending = name;
  updateSession();
  try {
    state = await invoke(command, args);
    stateVersion += 1;
    done?.();
  } catch (error) {
    notice(errorText(error), true);
  } finally {
    setBusy(button, false);
    pending = null;
    renderAccount();
    updateSession();
  }
}

$("#check-updates").addEventListener("click", () =>
  run("check", "check_for_updates"),
);
$("#restart-update").addEventListener("click", () =>
  run("install", "install_update"),
);

function popover(button, panel, allowed = () => true) {
  const items = () => [
    ...panel.querySelectorAll("[role=option], [role=menuitem]"),
  ];
  const close = (returnFocus = true) => {
    if (panel.hidden) return;
    panel.hidden = true;
    button.setAttribute("aria-expanded", "false");
    if (returnFocus) button.focus();
  };
  const open = (last = false) => {
    panel.classList.remove("up");
    panel.hidden = false;
    button.setAttribute("aria-expanded", "true");
    const room = $("main").getBoundingClientRect().bottom;
    if (
      panel.getBoundingClientRect().bottom > room &&
      button.getBoundingClientRect().top - panel.offsetHeight > 0
    )
      panel.classList.add("up");
    const list = items();
    const chosen = list.find(
      (item) => item.getAttribute("aria-selected") === "true",
    );
    (chosen ?? list[last ? list.length - 1 : 0])?.focus();
  };
  button.addEventListener("click", () => {
    if (!allowed()) return;
    if (panel.hidden) open();
    else close();
  });
  button.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (!allowed()) return;
    event.preventDefault();
    open(event.key === "ArrowUp");
  });
  panel.addEventListener("keydown", (event) => {
    const list = items();
    const at = list.indexOf(document.activeElement);
    const next = {
      ArrowDown: at + 1,
      ArrowUp: at - 1,
      Home: 0,
      End: list.length - 1,
    }[event.key];
    if (next !== undefined) {
      event.preventDefault();
      list[(next + list.length) % list.length]?.focus();
    } else if (event.key === "Escape") {
      event.preventDefault();
      close();
    } else if (event.key === "Tab") close(false);
    else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      document.activeElement?.click();
    }
  });
  document.addEventListener("pointerdown", (event) => {
    if (!panel.contains(event.target) && !button.contains(event.target))
      close(false);
  });
  return { close };
}

const versionDialog = $("#version-dialog");
$("#game-version").addEventListener("click", () => {
  showVersionLine(null);
  versionDialog.showModal();
  $("#version-list [aria-current=true]")?.focus();
});
$("#close-versions").addEventListener("click", () => versionDialog.close());
$("#version-back").addEventListener("click", () => {
  const line = $("#version-exact").dataset.line;
  showVersionLine(null);
  $(`#version-list [data-line="${line}"]`)?.focus();
});

const VERSION_ART = {
  1.8: ["peaks", "120,70"],
  26: ["storm", "120,70"],
  1.21: ["isle", "124,70"],
};

function artFor(line) {
  return VERSION_ART[line] ?? ["dusk", "120,70"];
}

// Patch-note art from Mojang's launcher feed, fetched by the launcher at run time (version_art.rs). Only the version
// picker shows it; until it arrives, or when it cannot be had, the picker keeps Mako's own art.
const versionArtCache = new Map();

function versionArt(line) {
  if (preview) return Promise.resolve(null);
  if (!versionArtCache.has(line)) {
    versionArtCache.set(
      line,
      invoke("version_art", { line }).catch(() => null),
    );
  }
  return versionArtCache.get(line);
}

function showVersionArt(element, line) {
  element.classList.remove("photo");
  element.style.removeProperty("--photo");
  [element.dataset.art, element.dataset.focus] = artFor(line);
  element.dataset.artLine = line;
  versionArt(line).then((url) => {
    if (!url || element.dataset.artLine !== line) return;
    delete element.dataset.art;
    element.classList.add("photo");
    element.style.removeProperty("background-size");
    element.style.removeProperty("background-position");
    element.style.setProperty("--photo", `url("${url}")`);
  });
}

function versionLine(id) {
  const [major, minor] = id.split(".");
  return major === "1" ? `1.${minor}` : major;
}

function lineName(line, versions) {
  return versions.length === 1 ? versions[0].id : `${line}.x`;
}

function versionLines() {
  const lines = new Map();
  for (const version of state.catalogue.versions) {
    const line = versionLine(version.id);
    if (!lines.has(line)) lines.set(line, []);
    lines.get(line).push(version);
  }
  // Oldest family on the left: 1.8, then 1.21.x, then 26.x.
  const key = (line) => line.split(".").map(Number);
  const older = ([a], [b]) => {
    const [x, y] = [key(a), key(b)];
    return x[0] - y[0] || (x[1] ?? 0) - (y[1] ?? 0);
  };
  return new Map([...lines].sort(older));
}

function span(className, textContent = "") {
  return Object.assign(document.createElement("span"), {
    className,
    textContent,
  });
}

function versionCard(line, versions, selected) {
  const ready = versions.some((version) => version.available);
  const item = document.createElement("li");
  const card = document.createElement("button");
  card.type = "button";
  card.className = "version-card";
  card.dataset.line = line;
  card.classList.toggle("soon", !ready);
  card.setAttribute("aria-current", String(versionLine(selected) === line));
  const picture = span("version-art");
  showVersionArt(picture, line);
  const summary =
    versions.length === 1 ? versions[0].summary : `${versions.length} versions`;
  const info = span("version-info");
  info.append(
    span("option-name", `Mako ${lineName(line, versions)}`),
    span("option-summary", summary),
  );
  card.append(picture, info);
  if (!ready) card.append(span("version-soon", "Coming soon"));
  item.append(card);
  return item;
}

function versionOption(version, selected) {
  const item = document.createElement("li");
  item.className = "exact-option";
  item.setAttribute("role", "option");
  item.tabIndex = 0;
  item.dataset.value = version.id;
  item.setAttribute("aria-selected", String(version.id === selected));
  if (!version.available) item.setAttribute("aria-disabled", "true");
  item.append(span("option-name", version.id));
  if (version.available) {
    const mark = span("option-state");
    mark.dataset.icon = version.id === selected ? "check" : "play";
    item.append(mark);
  }
  return item;
}

function showVersionLine(line) {
  const exact = $("#version-exact");
  const versions = versionLines().get(line) ?? [];
  $("#version-title").textContent = line
    ? `Mako ${lineName(line, versions)}`
    : "Choose a version";
  $("#version-back").hidden = !line;
  $("#version-list").hidden = Boolean(line);
  $("#version-detail").hidden = !line;
  if (!line) return;
  const ready = versions.some((version) => version.available);
  const poster = $("#version-poster");
  showVersionArt(poster, line);
  poster.classList.toggle("soon", !ready);
  fitArt(poster);
  exact.hidden = versions.length === 1;
  $("#version-detail").classList.toggle("upcoming", !ready);
  $("#version-note").hidden = ready;
  exact.dataset.line = line;
  exact.replaceChildren(
    ...versions.map((version) =>
      versionOption(version, state.preferences.game_version),
    ),
  );
  decorate(exact);
  settingsFeedback("");
  fillSettings(false);
}

function renderVersions() {
  const selected = state.preferences.game_version;
  $("#version-list").replaceChildren(
    ...[...versionLines()].map(([line, versions]) =>
      versionCard(line, versions, selected),
    ),
  );
  document
    .querySelectorAll("#version-list [data-art]")
    .forEach((art) => artObserver.observe(art));
  $("#game-version").dataset.value = selected;
  $("#launch-version").textContent = `Mako Client ${selected}`;
  $("#about-game").textContent = selected;
}

$("#version-list").addEventListener("click", (event) => {
  const card = event.target.closest("[data-line]");
  if (!card) return;
  const { line } = card.dataset;
  const versions = versionLines().get(line);
  const playable = versions.filter((version) => version.available);
  // One playable version in the family (1.8.9, 1.21.11 today): pick it and close, no second screen.
  if (playable.length === 1) {
    pickAndClose(playable[0].id);
    return;
  }
  showVersionLine(line);
  if (versions.length === 1) {
    $("#version-back").focus();
    return;
  }
  (
    $("#version-exact [aria-selected=true]") ??
    $("#version-exact [role=option]")
  )?.focus();
});

$("#version-exact").addEventListener("keydown", (event) => {
  const options = [...$("#version-exact").children];
  const at = options.indexOf(document.activeElement);
  if (at < 0) return;
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    options[at].click();
    return;
  }
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[
    event.key
  ];
  if (!step) return;
  event.preventDefault();
  options[(at + step + options.length) % options.length].focus();
});

$("#version-exact").addEventListener("click", (event) => {
  const item = event.target.closest("[role=option]");
  if (!item || item.getAttribute("aria-disabled") === "true") return;
  pickAndClose(item.dataset.value);
});

function pickAndClose(id) {
  versionDialog.close();
  chooseVersion(id);
}

async function chooseVersion(id) {
  if (actionBusy() || id === state.preferences.game_version) return;
  pending = "version";
  updateSession();
  try {
    await save({ ...state.preferences, game_version: id });
    showVersionLine(versionLine(id));
    notify(`${currentVersion().name} selected.`);
  } catch (error) {
    notice(errorText(error), true);
    renderVersions();
  } finally {
    pending = null;
    updateSession();
  }
}

let lastAccountError = null;
const accountDrawer = $("#account-drawer");

function account() {
  return (
    state?.account ?? {
      available: false,
      dev_build: false,
      phase: "signed_out",
    }
  );
}

function accountList() {
  return account().accounts ?? [];
}

function hasAccounts() {
  return accountList().length > 0;
}

function signedIn() {
  return account().phase === "signed_in";
}

function offlineOnly() {
  const current = account();
  return current.dev_build && !current.available;
}

function needsSignIn() {
  const current = account();
  return !current.dev_build && current.available && !signedIn();
}

const accountMenu = popover(
  $("#account-button"),
  $("#account-menu"),
  hasAccounts,
);

function setHead(image, url) {
  image.hidden = !url;
  if (url && image.getAttribute("src") !== url) image.src = url;
}

function renderAccountList() {
  const rows = accountList().map((entry) => {
    const row = document.createElement("div");
    row.className = "account-entry";
    const pick = document.createElement("button");
    pick.type = "button";
    pick.className = "menu-item";
    pick.setAttribute("role", "menuitem");
    pick.tabIndex = -1;
    pick.dataset.uuid = entry.uuid;
    pick.dataset.action = "switch";
    if (entry.active) pick.setAttribute("aria-current", "true");
    const name = document.createElement("span");
    name.className = "account-entry-name";
    name.textContent = entry.name;
    pick.append(name);
    if (entry.active) {
      const mark = document.createElement("span");
      mark.dataset.icon = "check";
      pick.append(mark);
    }
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "account-remove";
    remove.setAttribute("role", "menuitem");
    remove.tabIndex = -1;
    remove.dataset.uuid = entry.uuid;
    remove.dataset.action = "remove";
    remove.setAttribute("aria-label", `Remove ${entry.name}`);
    remove.title = "Remove account";
    const cross = document.createElement("span");
    cross.dataset.icon = "close";
    remove.append(cross);
    row.append(pick, remove);
    decorate(row);
    return row;
  });
  $("#account-list").replaceChildren(...rows);
}

function accountLabel(current) {
  if (current.phase === "signed_in") return current.name;
  if (offlineOnly()) return state.preferences.player_name;
  if (
    pending === "sign_in" ||
    ["starting", "checking", "waiting", "browser"].includes(current.phase)
  )
    return "Signing in…";
  return "Sign in";
}

function resumeLaunch(current) {
  if (!launchAfterSignIn || pending !== null) return;
  if (current.phase === "signed_in") {
    launchAfterSignIn = false;
    const next = startAfterSignIn ?? { command: "launch_client" };
    startAfterSignIn = null;
    if (accountDrawer.open) accountDrawer.close();
    setTimeout(() => launch(next.command, next.args));
  } else if (["signed_out", "failed"].includes(current.phase)) {
    launchAfterSignIn = false;
  }
}

function renderAccount() {
  const current = account();
  const isSignedIn = current.phase === "signed_in";
  const waiting = current.phase === "waiting";
  const browser = current.phase === "browser";
  const busy =
    pending === "sign_in" || ["starting", "checking"].includes(current.phase);
  $("#checker-setting").hidden = !current.dev_build;
  $("#player-name-setting").hidden = !current.dev_build;

  const button = $("#account-button");
  button.hidden = !current.available && !current.dev_build;
  button.dataset.signedIn = String(isSignedIn);
  $("#account-name").textContent = accountLabel(current);
  button.setAttribute(
    "aria-label",
    isSignedIn
      ? `Account: ${current.name}`
      : offlineOnly()
        ? "Player settings"
        : "Sign in",
  );
  button.setAttribute(
    "aria-haspopup",
    hasAccounts() ? "menu" : offlineOnly() ? "false" : "dialog",
  );
  $("#account-chevron").hidden = !hasAccounts();
  setHead($("#account-head"), isSignedIn ? current.head : null);
  renderAccountList();
  if (!hasAccounts()) accountMenu.close(false);

  $("#account").hidden = !current.available;
  $("#account-empty").hidden = waiting;
  const signIn = $("#account-sign-in");
  signIn.hidden = waiting;
  signIn.disabled = busy || browser;
  $("#account-sign-in-label").textContent = browser
    ? "Finish in your browser"
    : busy
      ? "Signing in…"
      : "Sign in with Microsoft";
  $("#account-sign-in-link").hidden = waiting || busy || browser;
  $("#account-cancel").hidden = !waiting && !browser;
  $("#account-cancel").disabled = pending === "cancel_sign_in";
  $("#account-cancel").textContent =
    pending === "cancel_sign_in" ? "Canceling…" : "Cancel";
  const code = $("#account-code");
  code.hidden = !waiting;
  if (waiting) {
    code.replaceChildren(
      "Enter ",
      Object.assign(document.createElement("strong"), {
        textContent: current.user_code,
      }),
      ` at ${current.verification_uri.replace(/^https:\/\/(www\.)?/, "")}`,
    );
  }
  if (isSignedIn && accountDrawer.open && !launchAfterSignIn)
    accountDrawer.close();
  const error = current.phase === "failed" ? current.message : current.warning;
  if (error && error !== lastAccountError) notice(error, true);
  lastAccountError = error ?? null;
  resumeLaunch(current);
}

function openAccountDrawer() {
  if (!accountDrawer.open) accountDrawer.showModal();
  $("#account-button").setAttribute("aria-expanded", "true");
}

accountDrawer.addEventListener("close", () =>
  $("#account-button").setAttribute("aria-expanded", "false"),
);
accountDrawer.addEventListener("click", (event) => {
  if (event.target === accountDrawer) accountDrawer.close();
});
$("#account-button").addEventListener("click", () => {
  if (hasAccounts()) return;
  if (offlineOnly()) page("settings");
  else openAccountDrawer();
});
$("#close-account-drawer").addEventListener("click", () =>
  accountDrawer.close(),
);

function previewHead() {
  const colors = {
    1: "#0b2b5c",
    2: "#1554a8",
    3: "#d9a57f",
    4: "#1e3a8a",
    5: "#9a5b47",
  };
  const rows = [
    "11111111",
    "12222221",
    "23333332",
    "34433443",
    "33333333",
    "33355333",
    "33333333",
    "33333333",
  ];
  const canvas = Object.assign(document.createElement("canvas"), {
    width: 8,
    height: 8,
  });
  const context = canvas.getContext("2d");
  rows.forEach((row, y) =>
    [...row].forEach((cell, x) => {
      context.fillStyle = colors[cell];
      context.fillRect(x, y, 1, 1);
    }),
  );
  return canvas.toDataURL();
}

function previewAccount(command) {
  if (command === "sign_in")
    return {
      phase: "signed_in",
      name: "MakoPlayer",
      head: previewHead(),
      accounts: [{ uuid: "preview", name: "MakoPlayer", active: true }],
    };
  if (command === "failed")
    return {
      phase: "failed",
      message: "Your Microsoft sign-in expired. Sign in again.",
      accounts: [],
    };
  if (command === "waiting")
    return {
      phase: "waiting",
      user_code: "ABCD-1234",
      verification_uri: "https://www.microsoft.com/link",
    };
  return { phase: "signed_out", accounts: [] };
}

const accountNotes = {
  cancel_sign_in: "Sign-in canceled.",
  switch_account: "Account changed.",
  remove_account: "Account removed.",
};

async function accountAction(command, viaLink = false, uuid = null) {
  if (actionBusy()) return;
  if (preview) {
    state.account = {
      ...state.account,
      ...previewAccount(
        viaLink ? "waiting" : command === "remove_account" ? "" : "sign_in",
      ),
    };
    renderAccount();
    updateSession();
    return;
  }
  await run(
    command,
    command,
    command === "sign_in"
      ? { viaLink }
      : uuid
        ? { uuid }
        : undefined,
    () => accountNotes[command] && notify(accountNotes[command]),
  );
}

$("#account-sign-in").addEventListener("click", () => accountAction("sign_in"));
$("#account-sign-in-link").addEventListener("click", () =>
  accountAction("sign_in", true),
);
$("#account-cancel").addEventListener("click", () =>
  accountAction("cancel_sign_in"),
);
$("#account-list").addEventListener("click", (event) => {
  const target = event.target.closest("[data-action]");
  if (!target) return;
  accountMenu.close(false);
  if (target.dataset.action === "remove")
    accountAction("remove_account", false, target.dataset.uuid);
  else if (target.getAttribute("aria-current") !== "true")
    accountAction("switch_account", false, target.dataset.uuid);
});
$("#account-add").addEventListener("click", async () => {
  accountMenu.close(false);
  await accountAction("sign_in");
  openAccountDrawer();
});

function renderPreferences() {
  renderAccount();
  renderVersions();
  updateSession();
}

async function save(preferences) {
  if (preview) {
    state.preferences = structuredClone(preferences);
  } else {
    state = await invoke("save_preferences", { preferences });
    stateVersion += 1;
  }
  renderPreferences();
  if (!state.warning && !preview) notice(null);
}

async function launch(command = "launch_client", args = undefined) {
  if (state.session.running) return;
  if (needsSignIn()) {
    launchAfterSignIn = true;
    startAfterSignIn = { command, args };
    openAccountDrawer();
    updateSession();
    if (["signed_out", "failed"].includes(account().phase))
      await accountAction("sign_in");
    return;
  }
  if (actionBusy() || betaState() !== "open") return;
  if (preview) {
    state.session = {
      running: true,
      exit_code: null,
      failed: false,
      crash: null,
    };
    updateSession();
    return;
  }
  if (!(await prepareGameFiles({ command, args }))) return;
  await run("launch", command, args, () => notice(null));
}

let previewServers = previewOptions.has("servers")
  ? [
      { name: "Local test server", address: "127.0.0.1:25570", icon: null },
      { name: "Practice", address: "practice.example", icon: null },
      { name: "Bridge duels", address: "duels.example", icon: null },
      { name: "Hypixel", address: "mc.hypixel.net", icon: null },
    ]
  : [];

function reachText(reach) {
  if (reach === undefined) return ["checking", "Checking…"];
  if (reach === null) return ["offline", "Offline"];
  if (reach.online === null) return ["online", "Online"];
  const players = reach.online.toLocaleString("en-US");
  return ["online", `${players} online`];
}

function serverButton(server) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "quick-server";
  const reach = serverReach.get(server.address);
  button.title =
    reach && reach.latency_ms !== null
      ? `Join ${server.address} · ${reach.latency_ms} ms`
      : `Join ${server.address}`;
  button.dataset.address = server.address;
  const icon = document.createElement(server.icon ? "img" : "span");
  icon.className = "server-icon";
  if (server.icon) {
    icon.src = server.icon;
    icon.alt = "";
  } else icon.dataset.icon = "server";
  const name = document.createElement("span");
  name.className = "server-name";
  name.textContent = server.name || server.address;
  const meta = document.createElement("span");
  meta.className = "server-meta";
  const [phase, label] = reachText(reach);
  meta.dataset.state = phase;
  meta.textContent = label;
  button.append(icon, name, meta);
  button.addEventListener("click", () =>
    launch("join_server", { address: server.address }),
  );
  return button;
}

function serverRow(server) {
  const row = document.createElement("li");
  row.className = "server-row";
  const join = serverButton(server);
  const address = document.createElement("span");
  address.className = "server-address";
  address.textContent = server.address;
  join.querySelector(".server-name").after(address);
  const edit = document.createElement("button");
  edit.type = "button";
  edit.className = "icon-button server-change";
  edit.setAttribute("aria-label", `Edit ${server.name || server.address}`);
  edit.title = "Edit";
  edit.innerHTML = '<span data-icon="pencil"></span>';
  edit.addEventListener("click", () => openServerForm(server));
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "icon-button server-change";
  remove.setAttribute("aria-label", `Remove ${server.name || server.address}`);
  remove.title = "Remove";
  remove.innerHTML = '<span data-icon="trash"></span>';
  remove.addEventListener("click", () => confirmServerRemove(server));
  row.append(join, edit, remove);
  return row;
}

function addServerButton(className) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = className;
  button.innerHTML = '<span data-icon="plus"></span><span>Add server</span>';
  button.addEventListener("click", () => openServerForm(null));
  return button;
}

function renderServers() {
  const box = $("#quick-servers");
  if (savedServers.length === 0) {
    const empty = document.createElement("div");
    empty.className = "quick-empty";
    const text = document.createElement("span");
    text.textContent = "No saved servers yet";
    empty.append(text, addServerButton("link accent"));
    box.replaceChildren(empty);
  } else box.replaceChildren(...quickServers(savedServers).map(serverButton));
  decorate(box);
  box.hidden = false;
  $("#servers-note").textContent = savedServers.length
    ? `${savedServers.length} saved`
    : "";
  const list = $("#server-list");
  if (savedServers.length === 0) {
    const empty = document.createElement("li");
    empty.className = "server-empty";
    const text = document.createElement("span");
    text.textContent = "No saved servers yet";
    empty.append(text, addServerButton("btn"));
    list.replaceChildren(empty);
  } else list.replaceChildren(...savedServers.map(serverRow));
  decorate(list);
  updateSession();
}

function serversLocked() {
  return Boolean(state?.session.running || pending === "launch");
}

const serverDialog = $("#server-dialog");
const serverRemoveDialog = $("#server-remove-dialog");
let editingServer = null;
let removingServer = null;
let savingServers = false;

function showServerError(message) {
  $("#server-error").hidden = !message;
  $("#server-error").textContent = message ?? "";
}

function openServerForm(server) {
  if (serversLocked()) {
    notify("Close the game first, or change servers in its Multiplayer screen.");
    return;
  }
  editingServer = server;
  $("#server-title").textContent = server ? "Edit server" : "Add server";
  $("#server-name").value = server ? server.name : "";
  $("#server-address").value = server ? server.address : "";
  showServerError(null);
  serverDialog.showModal();
  $("#server-name").focus();
}

function indexed(servers) {
  return servers.map((server, index) => ({ ...server, index }));
}

function previewServerChange(command, { index, current, name, address }) {
  const list = [...previewServers];
  if (command !== "add_server" && list[index]?.address !== current)
    throw new Error("The server list changed. Reload it and try again.");
  const entry = { name: name?.trim(), address: address?.trim() };
  if (command === "add_server") list.push({ ...entry, icon: null });
  else if (command === "edit_server") list[index] = { ...list[index], ...entry };
  else list.splice(index, 1);
  previewServers = list;
  return indexed(list);
}

async function changeServers(command, args, onError) {
  if (savingServers) return false;
  savingServers = true;
  try {
    savedServers = preview
      ? previewServerChange(command, args)
      : await invoke(command, args);
    renderServers();
    pingServers();
    return true;
  } catch (error) {
    onError(errorText(error));
    return false;
  } finally {
    savingServers = false;
  }
}

$("#server-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const name = $("#server-name").value;
  const address = $("#server-address").value;
  const problem = serverFormError(name, address);
  showServerError(problem);
  if (problem) return;
  const saved = editingServer
    ? await changeServers(
        "edit_server",
        {
          index: editingServer.index,
          current: editingServer.address,
          name,
          address,
        },
        showServerError,
      )
    : await changeServers("add_server", { name, address }, showServerError);
  if (saved) {
    serverDialog.close();
    notify(editingServer ? "Server saved." : "Server added.");
  }
});
$("#server-cancel").addEventListener("click", () => serverDialog.close());
$("#server-add").addEventListener("click", () => openServerForm(null));

function confirmServerRemove(server) {
  if (serversLocked()) {
    notify("Close the game first, or change servers in its Multiplayer screen.");
    return;
  }
  removingServer = server;
  $("#server-remove-text").textContent =
    `${server.name || server.address} (${server.address}) will be removed from your saved servers here and in the game.`;
  serverRemoveDialog.showModal();
}

$("#server-remove-cancel").addEventListener("click", () =>
  serverRemoveDialog.close(),
);
$("#server-remove-confirm").addEventListener("click", async () => {
  if (!removingServer) return;
  const { index, address } = removingServer;
  if (
    await changeServers("remove_server", { index, current: address }, (message) =>
      notify(message),
    )
  ) {
    serverRemoveDialog.close();
    notify("Server removed.");
  }
});

async function pingServers() {
  const shown =
    document.body.dataset.page === "servers"
      ? savedServers
      : quickServers(savedServers);
  await Promise.all(
    shown.map(async ({ address }) => {
      try {
        serverReach.set(
          address,
          preview
            ? { online: 3 + address.length * 37, max: 500, latency_ms: 24 }
            : await invoke("ping_server", { address }),
        );
      } catch {
        serverReach.set(address, null);
      }
    }),
  );
  renderServers();
}

async function loadServers() {
  try {
    savedServers = preview
      ? indexed(previewServers)
      : await invoke("saved_servers");
  } catch {
    savedServers = [];
  }
  renderServers();
  await pingServers();
}

async function prepareGameFiles(start) {
  let checked = false;
  await run("files", "ensure_game_files", undefined, () => {
    checked = true;
  });
  if (!checked) return false;
  if (gameFiles().ready) {
    startAfterDownload = null;
    return true;
  }
  startAfterDownload = start;
  notice(null);
  return false;
}

$("#files-retry").addEventListener("click", () =>
  launch(startAfterDownload?.command, startAfterDownload?.args),
);
$("#files-cancel").addEventListener("click", () => {
  startAfterDownload = null;
  run("cancel", "cancel_download", undefined, () => notify("Download cancelled."));
});

$("#launch").addEventListener("click", () => launch("launch_client"));
$("#servers-launch").addEventListener("click", () => launch("launch_client"));

$("#beta-recheck").addEventListener("click", (event) => {
  if (preview) {
    notify("The browser preview has no beta server.");
    return;
  }
  busyWhile(event.currentTarget, async () => {
    try {
      await invoke("recheck_beta");
      notify("Checking your beta access again.");
    } catch (error) {
      notice(errorText(error), true);
    }
  });
});

$("#stop").addEventListener("click", async () => {
  if (preview) {
    state.session = {
      running: false,
      exit_code: 0,
      failed: false,
      crash: null,
    };
    updateSession();
    return;
  }
  await run("stop", "stop_client", undefined, () => notify("Game stopped."));
});

async function readLog(manual = false) {
  const output = $("#client-log");
  if (preview) {
    output.textContent = "The browser preview has no client log.";
    return;
  }
  if (manual) $("#refresh-log").disabled = true;
  const following =
    output.scrollHeight - output.scrollTop - output.clientHeight < 24;
  try {
    const text = (await invoke("read_client_log")) || "No output yet.";
    if (output.textContent !== text) output.textContent = text;
  } catch (error) {
    output.textContent = errorText(error);
  } finally {
    if (manual) $("#refresh-log").disabled = false;
    if (following) output.scrollTop = output.scrollHeight;
  }
}

function stopLogPolling() {
  clearInterval(logTimer);
  logTimer = null;
}

$("#view-log").addEventListener("click", () => {
  $("#log-dialog").showModal();
  readLog(true);
  stopLogPolling();
  logTimer = setInterval(() => {
    if (!document.hidden) readLog();
  }, LOG_POLL);
});
$("#log-dialog").addEventListener("close", stopLogPolling);
$("#close-log").addEventListener("click", () => $("#log-dialog").close());
$("#refresh-log").addEventListener("click", (event) =>
  busyWhile(event.currentTarget, () => readLog(true)),
);

const previewCrash = {
  name: "crash-2026-11-18_12.00.00-client.txt",
  text: "---- Mako Client crash report ----\nMessage: preview",
  sharing: previewOptions.has("sharing"),
};
const crashDialog = $("#crash-dialog");
let crashView = null;

async function showCrash(name) {
  shownCrash = name;
  crashStatus("");
  try {
    crashView = preview ? previewCrash : await invoke("read_crash_report");
  } catch (error) {
    notice(errorText(error), true);
    return;
  }
  $("#crash-file").textContent = `Report: ${crashView.name}`;
  $("#crash-sharing").textContent = crashView.sharing
    ? "The error text and stack trace are sent to us at the next start, because Send crash reports automatically is on in Settings. We receive no name, account or IP address."
    : "This report is not sent to us. You can turn on Send crash reports automatically in Settings.";
  crashDialog.showModal();
}

function maybeShowCrash() {
  const name = state?.session.crash;
  if (name && name !== shownCrash && !crashDialog.open) showCrash(name);
}

function copyText(text) {
  const area = document.createElement("textarea");
  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.append(area);
  area.select();
  const copied = document.execCommand("copy");
  area.remove();
  if (!copied) throw new Error("Copy is not available.");
}

function crashStatus(message) {
  $("#crash-status").textContent = message;
}

$("#crash-copy").addEventListener("click", async () => {
  if (!crashView) return;
  try {
    if (navigator.clipboard?.writeText)
      await navigator.clipboard.writeText(crashView.text);
    else copyText(crashView.text);
    crashStatus("Crash report copied.");
  } catch {
    try {
      copyText(crashView.text);
      crashStatus("Crash report copied.");
    } catch (error) {
      crashStatus(errorText(error));
    }
  }
});
$("#crash-open").addEventListener("click", async () => {
  if (preview) {
    crashStatus("The browser preview cannot open files.");
    return;
  }
  try {
    await invoke("open_crash_report");
    crashStatus("Crash report opened.");
  } catch (error) {
    crashStatus(errorText(error));
  }
});
$("#close-crash").addEventListener("click", () => crashDialog.close());

$("#instance-settings").addEventListener("click", () => page("settings"));

for (const dialog of document.querySelectorAll("dialog")) {
  if (
    dialog === accountDrawer ||
    dialog.id === "consent-dialog" ||
    dialog.id === "quick-setup-dialog"
  )
    continue;
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) dialog.close();
  });
}

const modList = $("#mod-list");
const modSearch = $("#mod-search");
const modState = $("#mod-state");
const modCategory = $("#mod-category");
const modSort = $("#mod-sort");
const modFile = $("#mod-file");
const modDrop = $("#mods-drop");
const modIcons = new Map();
let mods = null;
let modsBusy = false;

const previewMods = {
  reach: "fresh",
  message: null,
  catalog: [
    { id: "travel-stats", name: "Travel stats", summary: "Distance walked, sprinted and flown this session.", author: "Peakstone", categories: ["hud"], permissions: ["hud", "player_state"], version: "1.1.0", installed: "1.0.0", local: false, has_icon: false },
    { id: "break-reminder", name: "Break reminder", summary: "A quiet note on screen after an hour of play.", author: "Peakstone", categories: ["utility"], permissions: ["hud", "config"], version: "1.0.0", installed: null, local: false, has_icon: false },
    { id: "nether-coords", name: "Nether coords", summary: "Shows where you would be in the other dimension.", author: "Peakstone", categories: ["hud"], permissions: ["hud", "player_state"], version: null, installed: null, local: false, has_icon: false },
  ],
  installed: [
    { id: "my-hud", name: "My HUD", summary: "", author: "", categories: [], permissions: ["hud"], version: "0.1.0", installed: "0.1.0", local: true, has_icon: false },
  ],
};

function gameVersion() {
  return state?.preferences?.game_version ?? "1.8.9";
}

function modIcon(mod) {
  const tile = span("mod-icon");
  tile.textContent = [...mod.name][0]?.toUpperCase() ?? "?";
  if (preview || !mod.has_icon) return tile;
  const key = `${mod.local ? "local" : "catalog"}:${mod.id}:${gameVersion()}`;
  if (!modIcons.has(key)) {
    modIcons.set(
      key,
      invoke("mod_icon", { id: mod.id, local: mod.local, gameVersion: gameVersion() }).catch(() => null),
    );
  }
  modIcons.get(key).then((url) => {
    if (!url) return;
    tile.textContent = "";
    tile.classList.add("photo");
    tile.style.setProperty("--photo", `url("${url}")`);
  });
  return tile;
}

function modRow(mod) {
  const item = document.createElement("li");
  item.className = "mod-row";
  item.dataset.id = mod.id;
  item.dataset.local = String(mod.local);
  const title = document.createElement("h3");
  title.textContent = mod.name;
  const by = span("mod-by", mod.local ? "Your mod" : mod.author ? `by ${mod.author}` : "");
  const top = span("mod-top");
  top.append(title, by);
  const body = span("mod-body");
  body.append(top);
  if (mod.summary) body.append(span("mod-summary", mod.summary));
  const tags = span("mod-tags");
  for (const { label, title, category } of tagsOf(mod)) {
    const tag = span(category ? "mod-tag category" : "mod-tag", label);
    if (title) tag.title = title;
    tags.append(tag);
  }
  if (tags.childElementCount) body.append(tags);
  const action = actionFor(mod);
  const side = span("mod-side");
  const status = stateText(mod);
  if (status) {
    const line = span("mod-state", status);
    line.dataset.state = action === "update" ? "update" : mod.installed ? "installed" : "available";
    side.append(line);
  }
  const button = document.createElement("button");
  button.type = "button";
  button.className = `btn mod-action${action === "install" || action === "update" ? " accent" : ""}`;
  button.dataset.action = action;
  button.textContent = actionLabel(action, gameVersion());
  button.disabled = action === "none";
  side.append(button);
  item.append(modIcon(mod), body, side);
  return item;
}

function renderCategories(all) {
  const names = categoriesOf(all);
  const current = names.includes(modCategory.value) ? modCategory.value : "all";
  modCategory.replaceChildren(
    new Option("All categories", "all"),
    ...names.map((name) => new Option(name, name)),
  );
  modCategory.value = current;
  $("#mod-category-wrap").hidden = !names.length;
}

function renderMods() {
  if (!mods) return;
  const all = allMods(mods);
  renderCategories(all);
  const shown = sortMods(
    filterMods(all, { query: modSearch.value, state: modState.value, category: modCategory.value }),
    modSort.value,
  );
  modList.replaceChildren(...shown.map(modRow));
  $("#mods-count").textContent = countText(shown.length, all.length);
  const note = catalogNote(mods, shown.length, all.length);
  $("#mods-empty").hidden = !note;
  $("#mods-empty").textContent = note ?? "";
}

async function loadMods() {
  if (preview) {
    mods = structuredClone(previewMods);
    renderMods();
    return;
  }
  try {
    mods = await invoke("mod_catalog", { gameVersion: gameVersion() });
  } catch (error) {
    mods = { reach: "unavailable", message: String(error), catalog: [], installed: [] };
  }
  renderMods();
}

async function modTask(work, done) {
  if (modsBusy) return;
  modsBusy = true;
  document.body.classList.add("mods-busy");
  try {
    notify(done(await work()));
    await loadMods();
  } catch (error) {
    notify(String(error), 6000);
  } finally {
    modsBusy = false;
    document.body.classList.remove("mods-busy");
  }
}

async function addOwnMod(file) {
  if (!file) return;
  const refusal = packageRefusal(file.name);
  if (refusal) {
    notify(refusal, 8000);
    return;
  }
  if (preview) {
    notify(`${file.name} added.`);
    return;
  }
  const bytes = new Uint8Array(await file.arrayBuffer());
  await modTask(
    () => invoke("add_own_mod", bytes, { headers: { "Mako-Game-Version": gameVersion() } }),
    (name) => `${name} added. It runs the next time you join a world.`,
  );
}

async function modAction(card, action) {
  const id = card.dataset.id;
  const local = card.dataset.local === "true";
  const name = card.querySelector("h3").textContent;
  if (preview) {
    notify(`${name}: ${action} in the real launcher.`);
    return;
  }
  if (action === "remove") {
    await modTask(
      () => invoke("remove_mod", { id, local, gameVersion: gameVersion() }),
      () => `${name} removed.`,
    );
  } else {
    await modTask(
      () => invoke("install_mod", { id, gameVersion: gameVersion() }),
      (installed) => `${installed} installed. It runs the next time you join a world.`,
    );
  }
}

modList.addEventListener("click", (event) => {
  const button = event.target.closest(".mod-action");
  if (!button || button.disabled) return;
  modAction(button.closest(".mod-row"), button.dataset.action);
});
for (const control of [modSearch, modState, modCategory, modSort]) {
  control.addEventListener("input", renderMods);
}
$("#mod-add").addEventListener("click", async () => {
  // A file input cannot name its filter, so Windows calls it "MPK File".
  if (!window.showOpenFilePicker) {
    modFile.click();
    return;
  }
  let file;
  try {
    const [handle] = await window.showOpenFilePicker(PACKAGE_PICKER);
    file = await handle.getFile();
  } catch (error) {
    if (error.name !== "AbortError") modFile.click();
    return;
  }
  await addOwnMod(file);
});
modFile.addEventListener("change", () => {
  addOwnMod(modFile.files?.[0]);
  modFile.value = "";
});
const modsPage = $("#page-mods");
let dragDepth = 0;
modsPage.addEventListener("dragenter", (event) => {
  if (!event.dataTransfer?.types.includes("Files")) return;
  event.preventDefault();
  dragDepth += 1;
  modDrop.hidden = false;
});
modsPage.addEventListener("dragover", (event) => {
  if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
});
modsPage.addEventListener("dragleave", () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (!dragDepth) modDrop.hidden = true;
});
modsPage.addEventListener("drop", (event) => {
  event.preventDefault();
  dragDepth = 0;
  modDrop.hidden = true;
  addOwnMod(event.dataTransfer?.files?.[0]);
});

// ---- Packs (resource packs from Modrinth; every request goes through the launcher's Rust side) ----

const packList = $("#pack-list");
const packSearch = $("#pack-search");
const packShow = $("#pack-show");
const packSort = $("#pack-sort");
const packIcons = new Map();
let packs = null;
let packsBusy = false;
let packOffset = 0;
let packRequest = 0;
let packSearchTimer;

const previewPacks = {
  reach: "fresh",
  message: null,
  packs: [
    { id: "faithful", title: "Faithful 32x", author: "faithful", description: "A higher-resolution take on the default look.", downloads: 2_400_000, license: "All rights reserved", license_id: "LicenseRef-All-Rights-Reserved", icon_url: null, installed: "Faithful 32x.zip" },
    { id: "clean-pvp", title: "Clean PvP", author: "someone", description: "Short swords and clear particles.", downloads: 18_200, license: "CC BY-NC-SA 4.0", license_id: "CC-BY-NC-SA-4.0", icon_url: null, installed: null },
  ],
  total: 42,
  offset: 0,
  limit: 20,
  installed: [{ id: "faithful", title: "Faithful 32x", file: "Faithful 32x.zip", version: "1.8.9", dir: "", license: "All rights reserved", license_id: "LicenseRef-All-Rights-Reserved" }],
};

function packIcon(pack) {
  const tile = span("mod-icon");
  tile.textContent = [...(pack.title || "?")][0]?.toUpperCase() ?? "?";
  if (preview || !pack.icon_url) return tile;
  if (!packIcons.has(pack.icon_url)) {
    packIcons.set(pack.icon_url, invoke("pack_icon", { url: pack.icon_url }).catch(() => null));
  }
  packIcons.get(pack.icon_url).then((url) => {
    if (!url) return;
    tile.textContent = "";
    tile.classList.add("photo");
    tile.style.setProperty("--photo", `url("${url}")`);
  });
  return tile;
}

function packRow(pack) {
  const item = document.createElement("li");
  item.className = "mod-row";
  item.dataset.id = pack.id;
  item.dataset.license = pack.license_id ?? "";
  const title = document.createElement("h3");
  title.textContent = pack.title;
  const top = span("mod-top");
  top.append(title);
  if (pack.author) top.append(span("mod-by", `by ${pack.author}`));
  const body = span("mod-body");
  body.append(top);
  if (pack.description) body.append(span("mod-summary", pack.description));
  const tags = span("mod-tags");
  {
    const license = span("mod-tag pack-license", licenseText(pack));
    if (pack.license_id) license.title = pack.license_id;
    tags.append(license);
  }
  if (pack.downloads != null) tags.append(span("mod-tag", downloadsText(pack.downloads)));
  if (tags.childElementCount) body.append(tags);
  const action = packAction(pack);
  const side = span("mod-side");
  const status = packInstalledText(pack);
  if (status) {
    const line = span("mod-state", status);
    line.dataset.state = "installed";
    side.append(line);
  }
  const button = document.createElement("button");
  button.type = "button";
  button.className = `btn mod-action pack-action${action === "install" ? " accent" : ""}`;
  button.dataset.action = action;
  button.textContent = packActionLabel(action);
  side.append(button);
  item.append(packIcon(pack), body, side);
  return item;
}

function renderPacks() {
  if (!packs) return;
  const show = packShow.value;
  const cards = packCards(packs, show);
  packList.replaceChildren(...cards.map(packRow));
  $("#packs-count").textContent = packCountText(packs, show);
  const note = packEmptyNote(packs, show, packSearch.value);
  $("#packs-empty").hidden = !note;
  $("#packs-empty").textContent = note ?? "";
  $("#pack-sort-wrap").hidden = show === "installed";
  packSearch.disabled = show === "installed";
  const info = packPageInfo(packs);
  $("#packs-pager").hidden = show === "installed" || info.pages <= 1;
  $("#packs-page").textContent = packPageText(packs);
  $("#packs-prev").disabled = !info.hasPrev;
  $("#packs-next").disabled = !info.hasNext;
}

async function loadPacks(offset = packOffset) {
  packOffset = offset;
  const request = ++packRequest;
  if (preview) {
    packs = structuredClone(previewPacks);
    renderPacks();
    return;
  }
  let result;
  try {
    result = await invoke("pack_search", { query: packSearch.value, sort: packSort.value, offset });
  } catch (error) {
    result = { reach: "unavailable", message: String(error), packs: [], total: 0, offset, limit: 20, installed: packs?.installed ?? [] };
  }
  if (request !== packRequest) return;
  packs = result;
  renderPacks();
}

async function packTask(work, done) {
  if (packsBusy) return;
  packsBusy = true;
  document.body.classList.add("packs-busy");
  try {
    notify(done(await work()));
    await loadPacks();
  } catch (error) {
    notify(String(error), 6000);
  } finally {
    packsBusy = false;
    document.body.classList.remove("packs-busy");
  }
}

packList.addEventListener("click", (event) => {
  const button = event.target.closest(".pack-action");
  if (!button || button.disabled) return;
  const card = button.closest(".mod-row");
  const id = card.dataset.id;
  const license = card.dataset.license ?? "";
  const title = card.querySelector("h3").textContent;
  if (preview) {
    notify(`${title}: ${button.dataset.action} in the real launcher.`);
    return;
  }
  if (button.dataset.action === "remove") {
    packTask(() => invoke("remove_pack", { id }), () => `${title} removed.`);
  } else {
    button.textContent = "Installing...";
    packTask(
      () => invoke("install_pack", { id, title, license }),
      (file) => `${file} installed. Turn it on in the game under Options, Resource Packs.`,
    );
  }
});
packSearch.addEventListener("input", () => {
  clearTimeout(packSearchTimer);
  packSearchTimer = setTimeout(() => loadPacks(0), 350);
});
packSort.addEventListener("input", () => loadPacks(0));
packShow.addEventListener("input", renderPacks);
$("#packs-prev").addEventListener("click", () => {
  if (packs) loadPacks(packPageInfo(packs).prevOffset);
});
$("#packs-next").addEventListener("click", () => {
  if (packs) loadPacks(packPageInfo(packs).nextOffset);
});

document.querySelectorAll("[data-page]").forEach((button) => {
  button.addEventListener("click", () => page(button.dataset.page));
});
$(".brand").addEventListener("click", (event) => {
  event.preventDefault();
  page("play");
});
if (appWindow) {
  document.body.dataset.frame = "custom";
  $("#window-controls").hidden = false;
  $("#window-minimize").addEventListener("click", () => appWindow.minimize());
  $("#window-maximize").addEventListener("click", () =>
    appWindow.toggleMaximize(),
  );
  $("#window-close").addEventListener("click", () => appWindow.close());
}
$("#whats-new").addEventListener("click", () => $("#build-dialog").showModal());
$("#close-build").addEventListener("click", () => $("#build-dialog").close());
$("#build-done").addEventListener("click", () => $("#build-dialog").close());

const consent = $("#consent-dialog");
function answerConsent(analytics) {
  consent.close();
  saveAnalytics(analytics);
  continueFirstRun();
}
$("#consent-allow").addEventListener("click", () => answerConsent(true));
$("#consent-decline").addEventListener("click", () => answerConsent(false));

function analyticsAllowed(preferences) {
  return (
    preferences.analytics === true &&
    (preferences.analytics_version ?? 0) >= (state?.analytics_version ?? 0)
  );
}

function analyticsUnanswered(preferences) {
  return (
    preferences.analytics == null ||
    (preferences.analytics === true && !analyticsAllowed(preferences))
  );
}

function saveAnalytics(share) {
  saveSettings(
    { analytics: share, analytics_version: state.analytics_version ?? 0 },
    "usage statistics and benchmark results",
  );
}

function saveSetting(key, value, label) {
  saveSettings({ [key]: value }, label);
}

function changes(patch) {
  return Object.entries(patch).some(
    ([key, value]) => state.preferences[key] !== value,
  );
}

function saveSettings(patch, label) {
  if (!state || pending !== null) return;
  if (!savingSettings) {
    if (!changes(patch)) return;
    settingsError = null;
  }
  savingSettings += 1;
  settingsFeedback("Saving…");
  updateSession();
  settingsWrites = settingsWrites.then(async () => {
    try {
      if (changes(patch)) {
        await save({ ...state.preferences, ...patch });
      }
    } catch (error) {
      settingsError = `Could not save ${label}. ${errorText(error)}`;
    } finally {
      savingSettings -= 1;
      if (!savingSettings) {
        fillSettings(false);
        if (settingsError) settingsFeedback(settingsError, "error");
        else
          settingsFeedback(
            preview ? "Saved for this preview." : "Saved.",
            "saved",
          );
        updateSession();
      }
    }
  });
}

// One switch for everything the game may send on its own (wishlist: "one visible switch to turn off all
// telemetry"). Update checks and the beta access check are not telemetry and stay as they are.
const SEND_NOTHING = { crash_reports: false, daily_count: false, analytics: false };
function syncSendNothing() {
  if (!state) return;
  const off = !changes(SEND_NOTHING);
  const button = $("#send-nothing");
  button.disabled = off;
  button.textContent = off ? "All off" : "Turn all off";
  $("#send-nothing-summary").textContent = off
    ? "Nothing is sent: crash reports, the player count and usage statistics are off"
    : "Turn off crash reports, the player count and usage statistics in one click";
}
$("#send-nothing").addEventListener("click", () =>
  saveSettings(SEND_NOTHING, "the privacy settings"),
);

const settings = {
  checker: ["checker", "checker textures"],
  "instance-vsync": ["vertical_sync", "vertical sync"],
  "auto-update": ["auto_update", "automatic updates"],
  "crash-reports": ["crash_reports", "crash reports"],
  "daily-count": ["daily_count", "the player count"],
};
document
  .getElementById("analytics")
  .addEventListener("change", (event) => saveAnalytics(event.target.checked));
for (const [id, [key, label]] of Object.entries(settings)) {
  const control = document.getElementById(id);
  control.addEventListener("change", () => {
    saveSetting(key, control.checked, label);
  });
}
for (const [id, key, label, read] of [
  ["start-server", "start_server", "where PLAY starts", (v) => v || null],
  ["keep-open", "keep_open", "the launcher window", (v) => v === "keep"],
]) {
  const control = document.getElementById(id);
  control.addEventListener("change", () =>
    saveSetting(key, read(control.value), label),
  );
}
for (const radio of document.querySelectorAll("input[name=update-channel]")) {
  radio.addEventListener("change", () => {
    if (radio.checked)
      saveSetting("update_channel", radio.value, "the update channel");
  });
}

const playerName = $("#player-name");
function savePlayerName() {
  if (playerName.disabled) return;
  playerName.value = playerName.value.trim();
  if (!playerName.validity.valid) {
    playerName.setAttribute("aria-invalid", "true");
    settingsFeedback(
      "Use 3–16 letters, numbers or underscores for the player name.",
      "error",
    );
    return;
  }
  if (playerName.hasAttribute("aria-invalid")) settingsFeedback("");
  playerName.removeAttribute("aria-invalid");
  saveSetting("player_name", playerName.value, "the player name");
}
playerName.addEventListener("change", savePlayerName);
$("#settings-form").addEventListener("submit", (event) => {
  event.preventDefault();
  savePlayerName();
});

function quickSetup() {
  return (
    state?.quick_setup ?? {
      progress: { state: "idle" },
      can_undo: false,
      on_battery: false,
      apis: ["vulkan", "gl"],
    }
  );
}

function quickSetupReady() {
  return canOfferQuickSetup({
    clientAvailable: state?.client_available,
    signedIn: signedIn(),
    devBuild: account().dev_build,
    filesPresent: gameFiles().present,
  });
}

function quickSetupRunning() {
  return quickSetup().progress.state === "running";
}

const quickDialog = $("#quick-setup-dialog");
let quickStage = "intro";

function setQuickStage(stage) {
  quickStage = stage;
  quickDialog.dataset.stage = stage;
  for (const section of quickDialog.querySelectorAll("section[data-stage]"))
    section.hidden = section.dataset.stage !== stage;
}

function fillQuickSetupChoices() {
  const info = quickSetup();
  const api = $("#graphics-api");
  for (const option of [...api.options].slice(1)) option.remove();
  for (const id of info.apis) api.add(new Option(API_NAMES[id] ?? id, id));
  api.value = state?.preferences.graphics_api ?? "";
  syncSegmented();
  const mode = validMode(state?.preferences.quick_setup_mode);
  for (const input of quickDialog.querySelectorAll('input[name="quick-setup-mode"]'))
    input.checked = input.value === mode;
}

function renderQuickSetup() {
  const info = quickSetup();
  const progress = info.progress;
  $("#quick-setup-not-working").hidden = !info.can_undo;
  const result = lastResultText(progress, API_NAMES);
  $("#quick-setup-summary").textContent = result;
  $("#open-quick-setup").textContent = result ? "Run again" : "Optimize";
  const ready = quickSetupReady();
  $("#open-quick-setup").disabled =
    quickSetupRunning() || state?.session.running || !ready;
  $("#open-quick-setup").title = ready ? "" : QUICK_SETUP_WAIT;
  $("#quick-setup-battery").hidden = !info.on_battery;
  if (!quickDialog.open) return;
  if (progress.state === "running") {
    setQuickStage("running");
    const total = Math.max(progress.total, 1);
    $("#quick-setup-fill").style.width = `${Math.round((progress.done / total) * 100)}%`;
    $("#quick-setup-step").textContent =
      `Testing ${API_NAMES[progress.api] ?? progress.api}… step ${progress.done + 1} of ${total}. Please do not touch the keyboard or mouse.`;
  } else if (progress.state === "finished" && quickStage === "running") {
    renderQuickResult(progress);
    setQuickStage("done");
  } else if (progress.state === "failed" && quickStage === "running") {
    showQuickError(`Quick setup failed. ${progress.message}`);
  } else if (progress.state === "cancelled" && quickStage === "running") {
    setQuickStage("intro");
  }
}

function renderQuickResult(report) {
  const list = $("#quick-setup-apis");
  list.replaceChildren();
  const best = new Map();
  for (const run of report.runs) {
    const current = best.get(run.api);
    if (!current || (run.outcome === "ok" && run.fps > current.fps))
      best.set(run.api, run);
  }
  for (const [api, run] of best) {
    const item = document.createElement("li");
    const name = document.createElement("span");
    name.textContent = API_NAMES[api] ?? api;
    const value = document.createElement("span");
    value.textContent =
      run.outcome === "ok"
        ? `${Math.round(run.fps)} FPS`
        : { crashed: "Crashed", timeout: "Did not start", failed: "Not working" }[
            run.outcome
          ];
    if (run.outcome !== "ok") item.dataset.failed = "";
    if (report.choice?.api === api) item.dataset.best = "";
    item.append(name, value);
    list.append(item);
  }
  $("#quick-setup-choice").textContent = resultLine(report);
  $("#quick-setup-undo").hidden = !report.applied;
}

function openQuickSetup() {
  if (!state) return;
  fillQuickSetupChoices();
  setQuickStage(quickSetupRunning() ? "running" : "intro");
  renderQuickSetup();
  quickDialog.showModal();
}

function showQuickError(message) {
  $("#quick-setup-error").textContent = message;
  setQuickStage("error");
  if (!quickDialog.open) quickDialog.showModal();
}

async function quickAction(command, args = {}) {
  if (preview) return true;
  try {
    state = await invoke(command, args);
    stateVersion += 1;
    fillSettings(false);
    renderQuickSetup();
    return true;
  } catch (error) {
    const text = errorText(error);
    showQuickError(/[.!?]$/.test(text) ? text : `${text}.`);
    return false;
  }
}

function markQuickSetupOffered() {
  if (state && !state.preferences.quick_setup_offered)
    saveSetting("quick_setup_offered", true, "the Quick setup choice");
}

$("#open-quick-setup").addEventListener("click", openQuickSetup);
$("#quick-setup-later").addEventListener("click", () => {
  markQuickSetupOffered();
  quickDialog.close();
});
$("#quick-setup-start").addEventListener("click", async () => {
  markQuickSetupOffered();
  await settingsWrites;
  const mode = validMode(
    quickDialog.querySelector('input[name="quick-setup-mode"]:checked')?.value,
  );
  setQuickStage("running");
  $("#quick-setup-fill").style.width = "0";
  $("#quick-setup-step").textContent = "Starting…";
  const started = await quickAction("start_quick_setup", { mode });
  if (
    started &&
    quickStage === "running" &&
    !quickSetupRunning() &&
    quickSetup().progress.state !== "finished"
  )
    setQuickStage("intro");
});
$("#quick-setup-retry").addEventListener("click", () =>
  $("#quick-setup-start").click(),
);
$("#quick-setup-close").addEventListener("click", () => quickDialog.close());
$("#quick-setup-cancel").addEventListener("click", () =>
  quickAction("cancel_quick_setup"),
);
$("#quick-setup-done").addEventListener("click", () => quickDialog.close());
$("#quick-setup-undo").addEventListener("click", async () => {
  if (!(await quickAction("undo_quick_setup"))) return;
  quickDialog.close();
  notify("Your previous graphics settings are back.");
});
$("#quick-setup-not-working").addEventListener("click", async () => {
  if (await quickAction("undo_quick_setup"))
    notify("Your previous graphics settings are back.");
});
quickDialog.addEventListener("cancel", (event) => {
  if (quickSetupRunning()) event.preventDefault();
  else markQuickSetupOffered();
});
$("#graphics-api").addEventListener("change", (event) => {
  saveSetting("graphics_api", event.target.value || null, "the graphics API");
});

async function refresh() {
  if (preview || actionPending() || polling) return;
  polling = true;
  const version = stateVersion;
  const eventsBefore = updateEvents;
  const presentedUpdate =
    !document.hidden &&
    !$("dialog[open]") &&
    !state.session.running &&
    state.preferences.auto_update &&
    state.update.phase === "ready"
      ? state.update.version
      : null;
  try {
    const fresh = await invoke("get_state", { presentedUpdate });
    if (actionPending() || version !== stateVersion) return;
    state.session = fresh.session;
    state.client_available = fresh.client_available;
    if (eventsBefore === updateEvents) state.update = fresh.update;
    state.account = fresh.account;
    const wasRunning = quickSetupRunning();
    state.quick_setup = fresh.quick_setup;
    const downloading = filesRunning();
    state.game_files = fresh.game_files;
    if (downloading && !filesRunning() && startAfterDownload) {
      const next = startAfterDownload;
      const outcome = gameFiles().progress.state;
      if (outcome === "finished") {
        startAfterDownload = null;
        setTimeout(() => launch(next.command, next.args));
      } else if (outcome === "cancelled") {
        startAfterDownload = null;
      }
    }
    if (wasRunning && !quickSetupRunning() && !savingSettings) {
      state.preferences = fresh.preferences;
      fillSettings(false);
    }
    if (fresh.warning && fresh.warning !== state.warning) {
      state.warning = fresh.warning;
      notice(fresh.warning, true);
    }
    renderQuickSetup();
    if (pollFailed) {
      pollFailed = false;
      notice(state.warning, Boolean(state.warning));
    }
    renderAccount();
    updateSession();
    offerQuickSetup();
  } catch (error) {
    if (actionPending() || version !== stateVersion) return;
    pollFailed = true;
    notice(errorText(error), true);
    $("#launch").disabled = true;
  } finally {
    polling = false;
  }
}

function previewGameFiles(mode) {
  if (mode === "downloading")
    return {
      ready: false,
      present: false,
      progress: {
        state: "running",
        version: "1.8.9",
        phase: "asset_objects",
        done: 420,
        total: 726,
        bytes_done: 44040192,
        bytes_total: 104857600,
        percent: 45,
      },
    };
  if (mode === "failed")
    return {
      ready: false,
      present: false,
      progress: {
        state: "failed",
        version: "1.8.9",
        message: "network error while downloading: connection refused",
      },
    };
  return { ready: true, present: true, progress: { state: "idle" } };
}

function previewUpdate() {
  const phase = previewOptions.get("update");
  const view = {
    enabled: Boolean(phase),
    can_install: !previewOptions.has("portable"),
    current_version: "0.1.4",
    phase: phase ?? "idle",
  };
  if (["available", "ready", "installing"].includes(phase))
    return { ...view, version: "0.1.5" };
  if (phase === "downloading")
    return { ...view, version: "0.1.5", downloaded: 47185920, total: 104857600 };
  if (phase === "failed")
    return { ...view, message: "Could not reach the update server." };
  return view;
}

function previewState() {
  const session = previewOptions.get("session");
  return {
    preferences: {
      ...structuredClone(defaults),
      auto_update: previewOptions.get("autoupdate") !== "off",
    },
    catalogue: previewCatalogue,
    client_available: true,
    session: {
      running: session === "running",
      exit_code: ["failed", "crashed"].includes(session) ? 1 : null,
      failed: ["failed", "crashed"].includes(session),
      crash: session === "crashed" ? previewCrash.name : null,
    },
    warning: null,
    game_files: previewGameFiles(previewOptions.get("files")),
    quick_setup: {
      progress: { state: "idle" },
      can_undo: false,
      on_battery: previewOptions.has("battery"),
      apis: ["vulkan", "gl"],
      targets: [240, 500, 1000],
    },
    update: previewUpdate(),
    account: {
      available: true,
      dev_build: previewOptions.has("dev"),
      warning: null,
      beta: {
        state: ["locked", "checking"].includes(previewOptions.get("beta"))
          ? previewOptions.get("beta")
          : "open",
        offline: previewOptions.has("offline"),
      },
      ...previewAccount(
        { "signed-in": "sign_in", waiting: "waiting", failed: "failed" }[
          previewOptions.get("account")
        ],
      ),
    },
  };
}

const previewLogo = (() => {
  if (!preview) return null;
  const canvas = document.createElement("canvas");
  canvas.width = 64;
  canvas.height = 64;
  const context = canvas.getContext("2d");
  context.fillStyle = "#7a4dff";
  context.beginPath();
  context.arc(32, 32, 30, 0, Math.PI * 2);
  context.fill();
  context.fillStyle = "#fff";
  context.font = "bold 36px sans-serif";
  context.textAlign = "center";
  context.fillText("L", 32, 45);
  return canvas.toDataURL("image/png");
})();

const previewImport = {
  applied: new Set(),
  backups: [],
  sources() {
    if (previewOptions.get("import") === "none") return [];
    return [
      { source: "lunar", label: "Lunar Client", profile: "default", minecraft_version: "1.8.9", supported: true, icon: previewLogo },
      { source: "badlion", label: "Badlion Client", profile: null, minecraft_version: "1.8.9", supported: true },
      { source: "labymod", label: "LabyMod", profile: null, minecraft_version: null, supported: true },
      { source: "vanilla", label: "Minecraft", profile: null, minecraft_version: "1.8.9", supported: true },
    ];
  },
  plan(source) {
    const item = (id, group, label, current, imported, best_effort = false) => {
      const done = previewImport.applied.has(id);
      return {
        id, group, label, imported, best_effort, selected: true,
        current: done ? imported : current,
        unchanged: done || JSON.stringify(current) === JSON.stringify(imported),
      };
    };
    const text = (value, shown) => ({ kind: "text", text: value, shown });
    const key = (...codes) => ({ kind: "key", codes });
    const place = (x, y, scale) => ({ kind: "placement", x, y, scale });
    const groups = [
      ["video", [
        item("option:fov", "video", "FOV", text("70.0", "70°"), text("95.0", "95°")),
        item("option:renderDistance", "video", "Render distance", text("12", "12 chunks"), text("8", "8 chunks")),
        item("option:gamma", "video", "Brightness", null, text("1.0", "Bright")),
        item("option:enableVsync", "video", "VSync", text("true", "On"), text("true", "On")),
      ]],
      ["controls", [
        item("key:key.drop", "controls", "key.drop", key(16), key(45)),
        item("key:key.jump", "controls", "key.jump", key(57), key(57)),
        item("option:mouseSensitivity", "controls", "Mouse sensitivity", text("0.5", "100%"), text("0.42", "84%")),
        item("mod:zoom:key", "controls", "Zoom: Key", key(46), key(29)),
      ]],
      ["sound", [
        item("sound:music", "sound", "Music", text("1", "100%"), text("0.25", "25%")),
      ]],
      ["packs", [
        item("option:resourcePacks", "packs", "Resource pack order", text("[]", "Default only"), text('["Faithful.zip"]', "Faithful.zip")),
      ]],
      ["servers", [
        item("server:mc.hypixel.net", "servers", "Hypixel", null, text("mc.hypixel.net", "mc.hypixel.net")),
      ]],
      ["mods", [
        item("mod:keystrokes", "mods", "Keystrokes", { kind: "switch", on: false }, { kind: "switch", on: true }),
        item("mod:block_outline:color", "mods", "Block outline: Color", { kind: "color", rgba: "#000000ff" }, { kind: "color", rgba: "#ff3355cc" }),
        item("mod:direction:style", "mods", "Direction: Style", { kind: "choice", index: 0, name: "Compass" }, { kind: "choice", index: 2, name: "Degrees" }),
      ]],
      ["hud", [
        item("hud:keystrokes", "hud", "Keystrokes", null, place(0.02, 0.1, 1), true),
        item("hud:cps", "hud", "CPS", place(0.5, 0.5, 1), place(0.02, 0.24, 1.25), true),
      ]],
    ];
    return {
      source,
      label: source === "vanilla" ? "Minecraft" : "Lunar Client",
      profile: source === "vanilla" ? null : "default",
      minecraft_version: "1.8.9",
      groups: groups.map(([group, items]) => ({ group, items })),
      unmapped: [
        { item: "Hitboxes", reason: { kind: "not_allowed" } },
        { item: "Waypoints", reason: { kind: "no_mako_mod" } },
        { item: "Custom crosshair", reason: { kind: "needs_check", mod: "crosshair" } },
        { item: "accounts.json", reason: { kind: "refused" } },
      ],
    };
  },
  call(command, args = {}) {
    const fail = previewOptions.get("import");
    if (command === "import_detect") return this.sources();
    if (command === "import_hint") return previewOptions.get("hint") ?? "open";
    if (command === "import_hint_mark") return null;
    if (command === "import_preview") {
      if (fail === "signin")
        throw "Sign in first, so the import knows which player to set up.";
      return this.plan(args.source);
    }
    if (fail === "running") throw "Mako Client is running. Close it first.";
    if (command === "import_apply") {
      const plan = this.plan(args.source);
      const created = new Date().toISOString();
      const backup = {
        id: `${created.replace(/[-:]|\.\d+/g, "")}-${args.source}`,
        source: args.source,
        label: plan.label,
        profile: plan.profile,
        created,
        files: ["options.txt"],
        items: [...args.selectedIds],
      };
      args.selectedIds.forEach((id) => this.applied.add(id));
      this.backups.unshift(backup);
      return { backup, applied: [...args.selectedIds] };
    }
    if (command === "import_undo") {
      const backup = this.backups.find((entry) => entry.id === args.backupId);
      if (!backup) throw "the backup does not exist";
      this.backups = this.backups.filter((entry) => entry !== backup);
      backup.items.forEach((id) => this.applied.delete(id));
      return backup;
    }
    throw `Unknown command ${command}`;
  },
};

const importView = {
  sources: null,
  plans: new Map(),
  entries: new Map(),
  dismissed: new Set(),
  busy: false,
};

function importNode(tag, className = "", text = null) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== null) node.textContent = text;
  return node;
}

function importIcon(name, className = "") {
  const node = importNode("span", className);
  node.dataset.icon = name;
  return node;
}

async function importCall(command, args) {
  if (preview) return previewImport.call(command, args);
  return invoke(command, args);
}

function importError(error) {
  return importErrorMessage(errorText(error));
}

function importStatus(message, tone = "") {
  $("#import-status").textContent = message;
  $("#import-status").dataset.tone = tone;
}

function syncImportBusy() {
  for (const control of document.querySelectorAll(
    "#import-section button, #import-welcome button",
  ))
    control.disabled = importView.busy;
}

const ACTION_LABELS = {
  import: (label) => `Import settings from ${label}`,
  later: (label) => `Hide the ${label} import offer`,
  undo: (label) => `Undo the ${label} import`,
  retry: (label) => `Try importing from ${label} again`,
};

function sourceRow(source) {
  const model = rowModel(source, importView.entries.get(source.source));
  const row = importNode("li", "import-row import-source");
  row.dataset.state = model.state;
  const text = importNode("span", "option-text entry-text");
  text.append(importNode("span", "", model.text));
  if (model.summary)
    text.append(importNode("span", "option-summary", model.summary));
  const fallback = importIcon(model.icon, "entry-icon");
  if (model.image) {
    const logo = importNode("img", "entry-icon client-logo");
    logo.alt = "";
    logo.src = model.image;
    logo.addEventListener("error", () => {
      logo.replaceWith(fallback);
      decorate(row);
    });
    row.append(logo, text);
  } else row.append(fallback, text);
  for (const action of model.actions) {
    const control = importNode(
      "button",
      action.button ? "btn accent" : action.id === "undo" ? "link accent" : "link",
    );
    control.type = "button";
    control.dataset.act = action.id;
    control.dataset.source = source.source;
    if (ACTION_LABELS[action.id])
      control.setAttribute("aria-label", ACTION_LABELS[action.id](source.label));
    if (action.icon) control.append(importIcon(action.icon));
    control.append(action.label);
    if (action.id === "busy") control.disabled = true;
    row.append(control);
  }
  return row;
}

function visibleOffers() {
  const offered = new Set(
    offerSources(importView.sources ?? [], importView.plans).map(
      (source) => source.source,
    ),
  );
  return (importView.sources ?? []).filter(
    (source) =>
      importView.entries.has(source.source) ||
      (offered.has(source.source) && !importView.dismissed.has(source.source)),
  );
}

function setImportEntry(source, entry) {
  if (entry) importView.entries.set(source, entry);
  else importView.entries.delete(source);
  renderImportSources();
}

function renderImportSources() {
  const offers = visibleOffers();
  $("#import-empty").hidden = importView.sources === null || offers.length > 0;
  for (const list of [$("#import-sources"), $("#import-welcome-sources")]) {
    list.replaceChildren(...offers.map(sourceRow));
    decorate(list);
  }
  const imported = offers.some(
    (source) => importView.entries.get(source.source)?.kind === "done",
  );
  $("#import-welcome-done").textContent = imported ? "Continue" : "Not now";
  $("#import-welcome-done").classList.toggle("accent", imported);
  syncImportBusy();
}

const importWelcome = $("#import-welcome");

async function continueFirstRun() {
  await importReady;
  const offer =
    state.preferences.import_hint === "open" &&
    (await savedImportHint()) === "open" &&
    visibleOffers().length > 0;
  if (offer && !document.querySelector("dialog[open]")) {
    importHint.closed = true;
    importWelcome.showModal();
  } else continueToQuickSetup();
}

let firstRunReached = false;

function quickSetupBlocked() {
  return (
    !state ||
    document.body.dataset.page !== "play" ||
    Boolean(document.querySelector("dialog[open]")) ||
    pending === "launch" ||
    launchAfterSignIn ||
    state.session.running ||
    filesRunning() ||
    quickSetupRunning()
  );
}

function continueToQuickSetup() {
  firstRunReached = true;
  offerQuickSetup();
}

function offerQuickSetup() {
  if (!firstRunReached || state.preferences.quick_setup_offered) return;
  if (!quickSetupReady() || quickSetupBlocked()) return;
  openQuickSetup();
}

async function savedImportHint() {
  try {
    return await importCall("import_hint");
  } catch {
    return null;
  }
}

$("#import-welcome-done").addEventListener("click", () => importWelcome.close());
importWelcome.addEventListener("cancel", (event) => {
  if (importView.busy) event.preventDefault();
});
importWelcome.addEventListener("close", () => {
  markImportHint("dismissed");
  continueToQuickSetup();
});

const importHint = {
  result: null,
  backup: null,
  source: null,
  shown: false,
  closed: false,
  checking: false,
  signedIn: null,
};

function importHintBlocked() {
  return (
    !state ||
    document.body.dataset.page !== "play" ||
    Boolean(document.querySelector("dialog[open]")) ||
    pending === "launch" ||
    launchAfterSignIn ||
    state.session.running
  );
}

function renderImportHint() {
  const source = importHint.source;
  const result = importHint.result;
  const show =
    (Boolean(result) || (Boolean(source) && !importHint.closed)) &&
    !importHintBlocked();
  $("#import-hint").hidden = !show;
  if (!show) return;
  const working = Boolean(result) && !result.error && !result.backup && importView.busy;
  $("#import-hint").classList.toggle("error", Boolean(result?.error));
  $("#import-hint-text").textContent = result
    ? result.message
    : offerText(source.label);
  $("#import-hint-open").hidden = Boolean(result);
  $("#import-hint-undo").hidden = !importHint.backup;
  $("#import-hint-dismiss").textContent = result ? "Done" : "Not now";
  for (const button of $("#import-hint").querySelectorAll("button"))
    button.disabled = working;
  if (result) return;
  if (!importHint.shown) {
    importHint.shown = true;
    markImportHint("shown");
  }
}

async function evaluateImportHint() {
  if (importHint.source || importHint.closed || importHint.checking || !state)
    return;
  importHint.signedIn = signedIn();
  if (state.preferences.import_hint !== "open") return;
  const found = (importView.sources ?? []).filter((source) => source.supported);
  const candidate =
    found.find((source) => source.source !== "vanilla") ?? found[0];
  if (!candidate) return;
  importHint.checking = true;
  try {
    const saved = await importCall("import_hint");
    if (saved !== "open") {
      importHint.closed = true;
      markImportHint(saved);
      return;
    }
    const plan = await importCall("import_preview", { source: candidate.source });
    if (changedIds(plan).length > 0) importHint.source = candidate;
  } catch {
    importHint.source = null;
  } finally {
    importHint.checking = false;
  }
  renderImportHint();
}

function markImportHint(value) {
  if (value !== "shown") {
    importHint.closed = true;
    $("#import-hint").hidden = true;
  }
  if (!state) return;
  const current = state.preferences.import_hint;
  if (current === value || current === "imported" || value === "open") return;
  importCall("import_hint_mark", { state: value }).catch(() => {});
  settingsWrites = settingsWrites
    .then(() => save({ ...state.preferences, import_hint: value }))
    .catch((error) => notice(errorText(error), true));
}

async function loadImportSources() {
  if (importView.busy) return;
  importView.busy = true;
  syncImportBusy();
  if (importView.sources === null) importStatus("Looking for other clients…");
  try {
    const sources = await importCall("import_detect");
    const plans = new Map();
    await Promise.all(
      sources
        .filter((source) => source.supported)
        .map(async (source) => {
          try {
            plans.set(
              source.source,
              await importCall("import_preview", { source: source.source }),
            );
          } catch {}
        }),
    );
    importView.sources = sources;
    importView.plans = plans;
    importStatus("");
  } catch (error) {
    importView.sources = importView.sources ?? [];
    importStatus(importError(error), "error");
  } finally {
    importView.busy = false;
    renderImportSources();
    evaluateImportHint();
  }
}

async function runImport(source) {
  if (importView.busy) return null;
  importView.busy = true;
  importStatus("");
  setImportEntry(source, { kind: "importing" });
  try {
    const plan = await importCall("import_preview", { source });
    const selectedIds = changedIds(plan);
    if (selectedIds.length === 0) {
      const message = "Nothing to import. Your settings already match.";
      importView.entries.set(source, { kind: "done", message });
      return { message };
    }
    const result = await importCall("import_apply", { source, selectedIds });
    const message = result.applied.length
      ? importedMessage(plan.label, result.applied.length)
      : "Nothing changed. Your settings already match.";
    importView.entries.set(source, {
      kind: "done",
      message,
      summary: groupSummary(plan, result.applied),
      backup: result.backup,
    });
    markImportHint("imported");
    return { message, backup: result.backup };
  } catch (error) {
    const message = importError(error);
    importView.entries.set(source, { kind: "error", message });
    return { message, error: true };
  } finally {
    importView.busy = false;
    renderImportSources();
    renderImportHint();
  }
}

async function runImportUndo(backup, source = null) {
  if (importView.busy) return null;
  importView.busy = true;
  importStatus("");
  const previous = source ? importView.entries.get(source) : null;
  if (source) setImportEntry(source, { kind: "undoing" });
  let message = "Settings restored";
  let error = false;
  try {
    await importCall("import_undo", { backupId: backup.id });
    if (source) {
      importView.entries.set(source, { kind: "restored" });
      setTimeout(() => {
        if (importView.entries.get(source)?.kind === "restored")
          setImportEntry(source, null);
      }, 4000);
    }
  } catch (failure) {
    message = importError(failure);
    error = true;
    importStatus(message, "error");
    if (source && previous) importView.entries.set(source, previous);
  } finally {
    importView.busy = false;
  }
  if (error) renderImportSources();
  else await loadImportSources();
  return { message, error };
}

function importClick(event) {
  const control = event.target.closest("[data-act]");
  if (!control || control.disabled) return;
  const source = control.dataset.source;
  switch (control.dataset.act) {
    case "import":
    case "retry":
      runImport(source);
      break;
    case "undo": {
      const entry = importView.entries.get(source);
      if (entry?.backup) runImportUndo(entry.backup, source);
      break;
    }
    case "later":
      importView.dismissed.add(source);
      markImportHint("dismissed");
      renderImportSources();
      if (importWelcome.open && visibleOffers().length === 0)
        importWelcome.close();
      break;
  }
}
for (const list of [$("#import-sources"), $("#import-welcome-sources")])
  list.addEventListener("click", importClick);

function showHintResult(result, backup = null) {
  importHint.result = result;
  importHint.backup = backup;
  renderImportHint();
}
$("#import-hint-open").addEventListener("click", async () => {
  const source = importHint.source;
  if (!source) return;
  markImportHint("dismissed");
  showHintResult({ message: "Importing…" });
  const result = (await runImport(source.source)) ?? {
    message: "Another import is still running. Wait for it to finish.",
    error: true,
  };
  showHintResult(result, result.backup ?? null);
});
$("#import-hint-undo").addEventListener("click", async () => {
  const backup = importHint.backup;
  if (!backup) return;
  showHintResult({ message: "Undoing…" });
  const result = (await runImportUndo(backup, importHint.source?.source)) ?? {
    message: "Another import is still running. Wait for it to finish.",
    error: true,
  };
  showHintResult(result, result.error ? backup : null);
});
$("#safe-mode-leave").addEventListener("click", async () => {
  try {
    await save({ ...state.preferences, safe_mode: false });
    notify("Your mods and graphics settings are back on.");
  } catch (error) {
    notice(errorText(error), true);
  }
});
$("#import-hint-dismiss").addEventListener("click", () => {
  if (importHint.result) showHintResult(null);
  markImportHint("dismissed");
});
for (const button of document.querySelectorAll('[data-page="settings"]'))
  button.addEventListener("click", () => {
    const found = (importView.sources ?? []).some((source) => source.supported);
    if (found || importHint.shown) markImportHint("dismissed");
    loadImportSources();
  });
for (const dialog of document.querySelectorAll("dialog"))
  dialog.addEventListener("close", () => setTimeout(renderImportHint));
for (const button of document.querySelectorAll('[data-page="play"]'))
  button.addEventListener("click", () => setTimeout(renderImportHint));

let importReady = Promise.resolve();
function startImport() {
  importReady = Promise.race([
    loadImportSources(),
    new Promise((resolve) => setTimeout(resolve, IMPORT_WAIT)),
  ]);
  setInterval(() => {
    if (document.hidden) return;
    renderImportHint();
    if (!importHint.source && importHint.signedIn !== signedIn())
      evaluateImportHint();
  }, STATE_POLL);
}

try {
  state = preview ? previewState() : await invoke("get_state");
  if (state.warning) notice(state.warning, true);
  renderPreferences();
  fillSettings();
  fillQuickSetupChoices();
  fillSettings();
  renderQuickSetup();
  startImport();
  if (analyticsUnanswered(state.preferences)) consent.showModal();
  else continueFirstRun();
  if (state.updated_to)
    notify(`Updated to Mako Launcher ${state.updated_to}.`, 8000);
  document.body.dataset.ready = "true";
  setInterval(() => {
    if (!document.hidden) refresh();
  }, STATE_POLL);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) return;
    refresh();
    if (betaState() === "locked" && !preview)
      invoke("recheck_beta").catch(() => {});
  });
} catch (error) {
  notice(`Launcher could not initialize: ${errorText(error)}`, true);
}
