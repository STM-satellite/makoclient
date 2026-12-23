(function () {
  "use strict";

  const data = window.MAKO_MENU;
  const byId = new Map(data.mods.map((mod) => [mod.id, mod]));
  const themes = [["graphite", "Mako"], ["sakura", "Sakura"], ["autumn", "Autumn"], ["winter", "Winter"]];
  const filters = [
    ["All", "all", () => true, "No mods match your search."],
    ["Favorites", "heart", (mod, s) => s.fav.has(mod.id), "Click the heart on a mod to add it here."],
    ["Enabled", "check", (mod, s) => s.on.has(mod.id), "Turn a mod on to see it here."],
    ["HUD", "hud", (mod) => mod.category === 0, "No mods match your search."],
    ["Visual", "eye", (mod) => mod.category === 2, "No mods match your search."],
    ["Server", "server", () => false, "No mod is limited by this server."],
  ];
  const sections = [
    ["General", "sliders"], ["Performance", "gauge"], ["HUD", "hud"], ["Import", "import"],
    ["Chat", "chat"], ["Privacy", "shield"], ["Developer", "gear"],
  ];
  const tabs = [["mods", "Mods", "all"], ["peak", "Peakstone", "peak"], ["settings", "Settings", "gear"], ["store", "Store", "cart"]];

  const stroke = (body) => `<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
  const glyphs = {
    all: stroke('<rect x="3" y="3" width="7.5" height="7.5" rx="2"/><circle cx="17.2" cy="6.8" r="3.8"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="2"/>'),
    peak: stroke('<path d="M2 19 9 7l4 6.5L16 9l6 10zM7 11l2 1.5 1.8-1"/>'),
    gear: stroke('<circle cx="12" cy="12" r="6.6" stroke-width="2.6"/><circle cx="12" cy="12" r="2.3" stroke-width="2.4"/><path d="M18.7 14.8L21.4 15.9M14.8 18.7L15.9 21.4M9.2 18.7L8.1 21.4M5.3 14.8L2.6 15.9M5.3 9.2L2.6 8.1M9.2 5.3L8.1 2.6M14.8 5.3L15.9 2.6M18.7 9.2L21.4 8.1" stroke-width="3.8" stroke-linecap="butt"/>'),
    cart: stroke('<path d="M2 4h3l3 11h10l2.5-8H6"/><circle cx="9" cy="20" r="1"/><circle cx="17.5" cy="20" r="1"/>'),
    heart: stroke('<path d="M12 21 3.8 12.6a5 5 0 0 1 7.1-7l1.1 1.1 1.1-1.1a5 5 0 0 1 7.1 7z"/>'),
    check: stroke('<path d="M3 12.5 9 18.5 21 5.5"/>'),
    hud: stroke('<rect x="2.5" y="4.5" width="19" height="15" rx="2.5"/><path d="M6.5 9h4M14 15h3.5"/>'),
    eye: stroke('<path d="M2 12c2.500-4.500 6-6.500 10-6.500s7.500 2 10 6.500c-2.500 4.500-6 6.500-10 6.500S4.5 16.500 2 12z"/><circle cx="12" cy="12" r="2.500" fill="currentColor"/>'),
    server: stroke('<rect x="3" y="4" width="18" height="7" rx="1.500"/><rect x="3" y="13" width="18" height="7" rx="1.500"/><path d="M7 7.500h.01M7 16.500h.01"/>'),
    sliders: stroke('<path d="M3 6h18M3 12h18M3 18h18"/><path d="M15 4.500v3M8 10.500v3M13 16.500v3" stroke-width="4"/>'),
    gauge: stroke('<path d="M4 19a10 10 0 1 1 16 0M12 14l5-6"/>'),
    import: stroke('<path d="M12 3v11M8 10.500l4 4 4-4M4 16v4h16v-4"/>'),
    chat: stroke('<path d="M3 5h18v12H11l-5 4v-4H3z"/>'),
    shield: stroke('<path d="M12 3 20 6v6c-1 5-4 7.500-8 9-4-1.500-7-4-8-9V6z"/>'),
    left: stroke('<path d="M15 4 7 12l8 8"/>'),
    right: stroke('<path d="M9 4l8 8-8 8"/>'),
    down: stroke('<path d="M4 8l8 8 8-8"/>'),
    close: stroke('<path d="M4 4l16 16M20 4 4 20"/>'),
    search: stroke('<circle cx="10" cy="10" r="6.500"/><path d="M15 15l6 6"/>'),
  };
  const shark = '<svg viewBox="0 -2 462 302" aria-hidden="true"><path fill="#eef4fa" d="M1.5 216.2C21.8 189.5 48 166.5 74.3 145.5C100.7 124.5 130 105.9 159.9 90.7C165.7 60.3 153.9 27.5 138.8 0.6C181.6-3 225.8 26.2 256 56C289.4 49.5 325.2 44.3 359 46.3C391.4 48.1 431.1 52.2 459 69.1C424.4 87.8 383.4 106.8 344.7 106.7C304.3 106.6 263.9 112.4 224.5 121.3C185 130.3 146.1 142.8 108.8 158.2C71.3 173.7 36 194.6 1.5 216.2Z"/><path fill="#0772fe" d="M31.3 212.4C79.2 185.1 133.2 166.1 186.9 153.1C180.6 175.6 182.1 193.3 195.3 212.2C200.9 192.2 212.2 173.2 227.5 158.9C242.8 144.8 260.6 132.2 281.2 127.7C301.5 123.3 322.4 119.2 343.2 119.3C363.2 119.4 383.8 107.4 401.6 98.1C420 88.5 438.7 78.5 457.6 70C441.7 93.9 416.2 112.2 391 127.2C365.8 142.3 338.1 153.9 309.8 162.5C282.2 171 255.2 191.6 242.8 217.8C230.7 243.2 248.9 277.1 268.2 297.4C240.8 287.4 216 269.2 193 251C170 232.8 148 207.8 119 203.2C90 198.5 59.8 207.1 31.3 212.4Z"/></svg>';

  const esc = (text) => String(text).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
  const art = (mod) => `<svg viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">${mod.icon}</svg>`;
  const rgba = (hex) => `#${hex}`;

  const SMALLEST_TEXT = 0.86;

  window.MakoMenu = function (host) {
    const state = {
      open: true, page: "mods", mod: null, wide: false, filter: 0, query: "", section: 0, settingsQuery: "",
      theme: 0, wallpaper: true, accent: data.accents[0], opacity: 0, blur: true,
      on: new Set(["keystrokes", "cps", "fps", "armor_status", "potion_status", "coordinates", "toggle_sprint"]),
      fav: new Set(), values: new Map(), scale: new Map(),
    };
    const held = new Set();
    const clicks = [[], []];
    let capture = null;
    let hovered = false;
    let gridTop = 0;

    const value = (mod, key) => {
      const stored = state.values.get(`${mod.id}.${key}`);
      if (stored !== undefined) return stored;
      const def = mod.settings.find((s) => s[0] === key);
      if (!def) return undefined;
      if (def[1] === "r") return def[6];
      if (def[1] === "c") return def[3][0];
      return def[3];
    };
    const assign = (mod, key, next) => state.values.set(`${mod.id}.${key}`, next);

    const root = document.createElement("div");
    root.className = "mk";
    root.innerHTML = `<div class="mk-stage" tabindex="0" role="group" aria-label="Clickable copy of the Mako mod menu. Right Shift opens and closes it.">
      <div class="mk-world" aria-hidden="true"></div>
      <div class="mk-hud" aria-hidden="true"></div>
      <div class="mk-cross" aria-hidden="true"></div>
      <div class="mk-panel">
        <div class="mk-side">
          <div class="mk-brand" aria-hidden="true">${shark}<b>MAKO <i>CLIENT</i></b></div>
          <div class="mk-items"></div>
          <button type="button" class="mk-pin" data-act="pin" aria-expanded="false" aria-label="Sidebar labels">${glyphs.right}</button>
        </div>
        <div class="mk-main">
          <div class="mk-head">
            ${tabs.map(([id, label, glyph]) => `<button type="button" class="mk-tab" data-act="page" data-arg="${id}" aria-label="${label}">${glyphs[glyph]}<span>${label}</span></button>`).join("")}
            <button type="button" class="mk-close" data-act="close" aria-label="Close menu">${glyphs.close}</button>
          </div>
          <div class="mk-body"></div>
        </div>
      </div>
      <button type="button" class="mk-open" data-act="open" hidden>Open menu (Right Shift)</button>
      <p class="visually-hidden" aria-live="polite"></p>
    </div>`;

    const stage = root.firstElementChild;
    const $ = (selector) => stage.querySelector(selector);
    const world = $(".mk-world");
    const hud = $(".mk-hud");
    const panel = $(".mk-panel");
    const side = $(".mk-items");
    const body = $(".mk-body");
    const live = $("[aria-live]");
    const make = (html) => {
      const template = document.createElement("template");
      template.innerHTML = html.trim();
      return template.content.firstElementChild;
    };

    const stateButton = (mod) => {
      const on = state.on.has(mod.id);
      return `<button type="button" class="mk-state" data-act="toggle" data-id="${mod.id}" aria-pressed="${on}"><span class="visually-hidden">${esc(mod.name)} </span>${on ? "Enabled" : "Disabled"}</button>`;
    };

    const cards = new Map(data.mods.map((mod) => [mod.id, make(`<article class="mk-card">
      <button type="button" class="mk-heart" data-act="fav" data-id="${mod.id}" aria-pressed="false" aria-label="Favorite ${esc(mod.name)}">${glyphs.heart}</button>
      <div class="mk-art">${art(mod)}</div>
      <h3>${esc(mod.name)}</h3>
      <p title="${esc(mod.description)}">${esc(mod.description)}</p>
      <div class="mk-row">${stateButton(mod)}<button type="button" class="mk-gear" data-act="gear" data-id="${mod.id}" aria-label="${esc(mod.name)} settings">${glyphs.gear}</button></div>
    </article>`)]));

    const modsView = make(`<div style="display:contents">
      <div class="mk-bar">
        <label class="mk-search">${glyphs.search}<input type="search" maxlength="32" placeholder="Search mods" aria-label="Search mods" autocomplete="off" spellcheck="false"></label>
        <div class="mk-profile" aria-hidden="true">Profile <b>Default</b>${glyphs.down}</div>
      </div>
      <div class="mk-chips" role="group" aria-label="Filter mods">${filters.map(([label], i) => `<button type="button" class="mk-chip" data-act="filter" data-arg="${i}">${label}</button>`).join("")}</div>
      <div class="mk-scroll"><div class="mk-grid"></div></div>
      <p class="mk-empty" hidden></p>
    </div>`);
    const grid = modsView.querySelector(".mk-grid");

    const fitted = new WeakMap();
    const fit = new ResizeObserver((entries) => {
      for (const { target } of entries) {
        if (!target.clientWidth || fitted.get(target) === target.clientWidth) continue;
        fitted.set(target, target.clientWidth);
        target.style.fontSize = "";
        if (target.scrollWidth <= target.clientWidth) continue;
        const base = parseFloat(getComputedStyle(target).fontSize);
        const size = (base * target.clientWidth) / (target.scrollWidth + 1);
        if (size >= base * SMALLEST_TEXT) target.style.fontSize = `${size}px`;
      }
    });
    const refit = () => {
      for (const card of cards.values()) {
        const about = card.querySelector("p");
        fitted.delete(about);
        fit.unobserve(about);
        fit.observe(about);
      }
    };
    refit();
    document.fonts?.ready.then(refit);
    document.fonts?.addEventListener("loadingdone", refit);
    const scroller = modsView.querySelector(".mk-scroll");
    const empty = modsView.querySelector(".mk-empty");
    modsView.querySelector("input").addEventListener("input", (event) => {
      state.query = event.target.value.trim().toLowerCase();
      scroller.scrollTop = 0;
      renderGrid();
      live.textContent = `${grid.childElementCount} mods shown`;
    });

    function renderGrid() {
      const matches = filters[state.filter][2];
      const shown = data.mods
        .filter((mod) => matches(mod, state) && (!state.query || `${mod.name} ${mod.description}`.toLowerCase().includes(state.query)))
        .sort((a, b) => state.fav.has(b.id) - state.fav.has(a.id));
      const focused = document.activeElement;
      grid.replaceChildren(...shown.map((mod) => cards.get(mod.id)));
      if (focused && focused !== document.activeElement && grid.contains(focused)) focused.focus({ preventScroll: true });
      for (const mod of shown) {
        const card = cards.get(mod.id);
        const on = state.on.has(mod.id);
        card.classList.toggle("on", on);
        card.querySelector(".mk-heart").setAttribute("aria-pressed", state.fav.has(mod.id));
        const button = card.querySelector(".mk-state");
        button.setAttribute("aria-pressed", on);
        button.lastChild.textContent = on ? "Enabled" : "Disabled";
      }
      scroller.hidden = !shown.length;
      empty.hidden = shown.length > 0;
      empty.textContent = state.query ? "No mods match your search." : filters[state.filter][3];
      for (const chip of modsView.querySelectorAll(".mk-chip")) chip.setAttribute("aria-pressed", Number(chip.dataset.arg) === state.filter);
    }

    function renderSide() {
      let entries = [];
      if (state.page === "mods" || state.page === "mod") {
        entries = filters.map(([label, glyph, matches], i) => [label, glyph, "filter", i, state.filter === i, data.mods.filter((mod) => matches(mod, state)).length]);
      } else if (state.page === "settings") {
        entries = sections.map(([label, glyph], i) => [label, glyph, "section", i, state.section === i, ""]);
      }
      if (side.childElementCount !== entries.length || side.dataset.page !== state.page) {
        side.dataset.page = state.page;
        side.innerHTML = entries.map(([label, glyph, act, i]) => `<button type="button" class="mk-item" data-act="${act}" data-arg="${i}" aria-label="${label}">${glyphs[glyph]}<span>${label}</span><em></em></button>`).join("");
      }
      entries.forEach(([label, , , , pressed, count], i) => {
        const item = side.children[i];
        item.setAttribute("aria-pressed", pressed);
        item.setAttribute("aria-label", count === "" ? label : `${label}, ${count}`);
        item.lastElementChild.textContent = count;
      });
      for (const tab of stage.querySelectorAll(".mk-tab")) {
        tab.setAttribute("aria-pressed", tab.dataset.arg === (state.page === "mod" ? "mods" : state.page));
      }
    }

    function control(mod, def) {
      const [key, kind, label] = def;
      const current = value(mod, key);
      const tag = `data-id="${mod.id}" data-key="${key}"`;
      if (kind === "t") return `<button type="button" class="mk-switch" role="switch" aria-checked="${current}" aria-label="${esc(label)}" data-act="flag" ${tag}></button>`;
      if (kind === "c") {
        return `<div class="mk-stepper"><button type="button" data-act="step" data-arg="-1" ${tag} aria-label="${esc(label)}: previous">${glyphs.left}</button><output>${esc(current)}</output><button type="button" data-act="step" data-arg="1" ${tag} aria-label="${esc(label)}: next">${glyphs.right}</button></div>`;
      }
      if (kind === "r") {
        const fill = ((current - def[3]) / (def[4] - def[3])) * 100;
        return `<output class="mk-num">${number(mod, key, current)}</output><input type="range" min="${def[3]}" max="${def[4]}" step="${def[5]}" value="${current}" style="--fill:${fill}%" aria-label="${esc(label)}" ${tag}>`;
      }
      if (kind === "o") {
        const hex = current.slice(0, 6);
        return `<span class="mk-hex">#${hex.toUpperCase()}</span><input type="color" value="#${hex}" aria-label="${esc(label)}" ${tag}>`;
      }
      return `<button type="button" class="mk-key" data-act="bind" ${tag} aria-label="${esc(label)}: ${esc(current)}">${esc(current)}</button>`;
    }

    const percent = (mod, key) => (mod.id === "zoom" && key === "fov_percent") || (mod.id === "kill_sounds" && key === "volume") || mod.id === "custom_sky";
    const number = (mod, key, n) => (percent(mod, key) ? `${Math.round(n)}%` : Number(n).toFixed(1));

    const row = (label, hint, html, name) => `<div class="mk-set"${name ? ` data-row="${name}"` : ""}><div class="mk-label">${label}${hint ? `<small>${hint}</small>` : ""}</div><div class="mk-ctl">${html}</div></div>`;

    function modPage() {
      const mod = byId.get(state.mod);
      const options = mod.settings.filter((s) => !data.styleKeys.includes(s[0]));
      const style = mod.settings.filter((s) => data.styleKeys.includes(s[0]));
      const rows = (list) => list.map((def) => row(esc(def[2]), "", control(mod, def))).join("");
      let list = options.length ? `<h4 class="mk-section">Options</h4>${rows(options)}` : "";
      if (style.length || mod.hud) {
        const scale = state.scale.get(mod.id) ?? 1;
        list += `<h4 class="mk-section">Style</h4>${rows(style)}`;
        if (mod.hud) {
          list += row("Scale", "", `<output class="mk-num">${Math.round(scale * 100)}%</output><input type="range" min="0.5" max="2" step="0.05" value="${scale}" style="--fill:${((scale - 0.5) / 1.5) * 100}%" aria-label="Scale" data-id="${mod.id}" data-key="scale">`);
        }
      }
      body.innerHTML = `<div class="mk-modhead">
          <button type="button" class="mk-back" data-act="back" aria-label="Back to all mods">${glyphs.left}</button>
          ${art(mod)}
          <div class="mk-title"><h3>${esc(mod.name)}</h3><p>${esc(mod.description)}</p></div>
          ${stateButton(mod)}
        </div>
        <div class="mk-cols">
          <div class="mk-scroll">${list || `<p class="mk-empty">No options. Turn it on or off.</p>`}</div>
          <div class="mk-side-preview">
            <div class="mk-well" aria-hidden="true"></div>
            <button type="button" class="mk-wide-button" data-act="reset" data-id="${mod.id}">Reset</button>
          </div>
        </div>`;
      renderPreview();
    }

    function renderPreview() {
      const well = body.querySelector(".mk-well");
      if (!well) return;
      const mod = byId.get(state.mod);
      const crosshair = mod.id === "custom_crosshair";
      well.classList.toggle("gray", crosshair);
      const widget = crosshair ? null : build(mod);
      if (widget) widget.removeAttribute("data-mod");
      well.replaceChildren(make("<small>Preview</small>"), widget || make(crosshair ? `<svg class="mk-cross-art" viewBox="-12 -12 24 24">${crossShape(true)}</svg>` : art(mod)));
      paint();
    }

    function settingsPage() {
      const [title] = sections[state.section];
      const general = state.section === 0;
      body.innerHTML = `<label class="mk-search">${glyphs.search}<input type="search" maxlength="32" placeholder="Search settings" aria-label="Search settings" autocomplete="off" spellcheck="false" value="${esc(state.settingsQuery)}"></label>
        <h3 class="mk-page-title">${title}</h3>
        <div class="mk-scroll"></div>`;
      const list = body.querySelector(".mk-scroll");
      if (!general) {
        list.innerHTML = `<p class="mk-empty">Change these in the client.</p>`;
        return;
      }
      const seg = (act, options, current) => `<div class="mk-seg">${options.map(([arg, label]) => `<button type="button" data-act="${act}" data-arg="${arg}" aria-pressed="${arg === current}">${label}</button>`).join("")}</div>`;
      const dots = data.accents.map((color, i) => `<button type="button" class="mk-dot" data-act="accent" data-arg="${color}" aria-pressed="${color === state.accent}" aria-label="Accent preset ${i + 1}" style="background:${color}"></button>`).join("");
      const rows = [
        row("Theme", "Picks the menu picture", seg("theme", themes.map(([, label], i) => [i, label]), state.theme), "theme"),
        row("Wallpaper", "The theme picture, or none", seg("wallpaper", [[1, "Picture"], [0, "Off"]], Number(state.wallpaper))),
        row("Accent color", "Color of switches and highlights", `<div class="mk-dots">${dots}</div><input type="color" value="${state.accent}" aria-label="Custom accent color" data-key="accent">`, "accent"),
        row("Panel opacity", "0 % shows only the picture", `<output class="mk-num">${state.opacity}%</output><input type="range" min="0" max="100" step="1" value="${state.opacity}" style="--fill:${state.opacity}%" aria-label="Panel opacity" data-key="opacity">`),
        row("Blur behind menus", "Blur the game while a menu is open", `<button type="button" class="mk-switch" role="switch" aria-checked="${state.blur}" aria-label="Blur behind menus" data-act="blur"></button>`),
      ];
      list.innerHTML = rows.join("");
      const search = body.querySelector("input[type=search]");
      const narrow = () => {
        state.settingsQuery = search.value.trim().toLowerCase();
        for (const item of list.children) item.hidden = !item.querySelector(".mk-label").textContent.toLowerCase().includes(state.settingsQuery);
      };
      search.addEventListener("input", narrow);
      narrow();
    }

    function renderBody() {
      const list = body.querySelector(".mk-scroll");
      const scrolled = list ? list.scrollTop : 0;
      const focused = body.contains(document.activeElement) ? document.activeElement : null;
      const marker = focused && ["act", "arg", "key"].map((k) => (focused.dataset[k] === undefined ? "" : `[data-${k}="${focused.dataset[k]}"]`)).join("");
      const view = `${state.page}:${state.mod}:${state.section}`;
      const same = body.dataset.view === view;
      body.dataset.view = view;
      if (state.page === "mods") {
        if (!same) body.replaceChildren(modsView);
        renderGrid();
        return;
      }
      if (state.page === "mod") modPage();
      else if (state.page === "settings") settingsPage();
      else body.innerHTML = `<p class="mk-empty">${state.page === "store" ? "Capes are in the Store in the client." : "Peakstone mods show here in the client."}</p>`;
      if (!same) return;
      const next = body.querySelector(".mk-scroll");
      if (next) next.scrollTop = scrolled;
      if (marker) body.querySelector(marker)?.focus({ preventScroll: true });
    }

    const lines = (...text) => text.join("<br>");
    const samples = {
      fps: () => "240 FPS",
      cps: (mod) => `${clicks[0].length}${value(mod, "right") ? ` | ${clicks[1].length}` : ""} CPS`,
      ping: (mod) => `${value(mod, "label") ? "Ping " : ""}<span class="${value(mod, "latency_colors") ? "good" : ""}">42 ms</span>`,
      coordinates: (mod) => lines("<b>X</b> 1", "<b>Y</b> 61", "<b>Z</b> 0", ...(value(mod, "facing") ? ["<b>F</b> South"] : [])),
      direction: (mod) => ({ Compass: "S", Degrees: "0°" })[value(mod, "format")] || "South +Z",
      armor_status: (mod) => {
        const worn = [["Helmet", 323, 363], ["Chestplate", 516, 528], ["Leggings", 365, 495], ["Boots", 429, 429], ...(value(mod, "held") ? [["Sword", 1261, 1561]] : [])];
        const shown = value(mod, "durability");
        return lines(...worn.map(([name, left, max]) => {
          const text = { "Remaining": left, "Remaining + Max": `${left}/${max}`, "Percentage": `${Math.round((left / max) * 100)}%`, "Bar": "▮▮▮▮▯", "None": "" }[shown];
          return `${name}<br><span class="${value(mod, "durability_color") ? "good" : ""}">${text}</span>`;
        }));
      },
      potion_status: () => lines("Speed 1:30", "Fire resistance 3:00"),
      toggle_sprint: (mod) => (value(mod, "status") ? "[Sprinting (Toggled)]" : ""),
      toggle_sneak: (mod) => (value(mod, "status") ? "[Sneaking (Toggled)]" : ""),
      item_counter: (mod) => `${value(mod, "item")} 64`,
      playtime: () => "0:12:34",
      day_counter: () => "Day 12",
      stopwatch: () => "0:00.00",
      combo_counter: () => "3 Combo",
      clock: (mod) => {
        const seconds = value(mod, "seconds") ? ":00" : "";
        return value(mod, "format") === "12-hour" ? `2:30${seconds} PM` : `14:30${seconds}`;
      },
      memory: () => "412 MB",
      server_address: (mod) => (value(mod, "hide_port") ? "play.example.net" : "play.example.net:25565"),
      speedometer: (mod) => (value(mod, "unit") === "km/h" ? "20.2 km/h" : "5.61 b/s"),
      saturation: () => "Saturation 5.0",
      compass: (mod) => (value(mod, "corners") ? ["SE", "|", "<b>S</b>", "|", "SW"] : ["E", "|", "<b>S</b>", "|", "W"]).map((t) => `<span>${t}</span>`).join(""),
      block_info: () => "Stone",
      cooldowns: (mod) => `Ender pearl ${Number(value(mod, "pearl_seconds")).toFixed(1)}s`,
      pack_display: () => "Default",
      action_bar: () => "Action bar",
      inventory_hud: () => "<i></i>".repeat(27),
      paper_doll: () => art(byId.get("freelook")),
    };
    const extraClass = { compass: " mk-strip", inventory_hud: " mk-slots", paper_doll: " mk-doll" };

    function build(mod) {
      let element;
      if (mod.id === "keystrokes") {
        const key = (name, label, cls) => `<i class="${cls}" data-held="${name}">${label}</i>`;
        const mouse = (name, label, i) => key(name, value(mod, "mouse_cps") ? `${clicks[i].length} CPS` : label, "mouse");
        element = make(`<div class="mk-w mk-keys">${key("KeyW", "W", "w")}${key("KeyA", "A", "a")}${key("KeyS", "S", "")}${key("KeyD", "D", "")}
          ${value(mod, "mouse") ? mouse("Mouse0", "LMB", 0) + mouse("Mouse2", "RMB", 1) : ""}
          ${value(mod, "space") ? '<i class="space" data-held="Space"></i>' : ""}</div>`);
        for (const cap of element.children) cap.classList.toggle("lit", held.has(cap.dataset.held));
      } else if (samples[mod.id]) {
        const html = samples[mod.id](mod);
        if (!html) return null;
        element = make(`<div class="mk-w${extraClass[mod.id] || ""}">${html}</div>`);
      } else {
        return null;
      }
      element.dataset.mod = mod.id;
      const style = element.style;
      if (value(mod, "background") === false) style.setProperty("--back", "transparent");
      else if (value(mod, "background_color")) style.setProperty("--back", rgba(value(mod, "background_color")));
      if (value(mod, "text_color")) style.setProperty("--ink", rgba(value(mod, "text_color")));
      if (value(mod, "border")) style.setProperty("--frame", rgba(value(mod, "border_color")));
      if (value(mod, "match_theme")) {
        style.setProperty("--tint", "var(--acc)");
        if (value(mod, "border")) style.setProperty("--frame", "var(--acc)");
      }
      element.classList.toggle("blur", Boolean(value(mod, "blur")));
      return element;
    }

    function crossShape(preview) {
      const mod = byId.get("custom_crosshair");
      if (!preview && !state.on.has(mod.id)) return '<path d="M-4 0H4M0-4V4" stroke="#fff" stroke-width="1" fill="none"/>';
      const v = (key) => value(mod, key);
      const size = v("size") * v("scale");
      const width = v("thickness");
      const gap = v("gap");
      const color = { White: "#fff", Red: "#f55", Green: "#5f5", Cyan: "#5ff", Yellow: "#ff5", Custom: `#${v("custom_color").slice(0, 6)}` }[v("color")];
      const cross = `M${-size} 0H${size}M0 ${-size}V${size}`;
      const circle = `M${-size} 0a${size} ${size} 0 1 0 ${2 * size} 0a${size} ${size} 0 1 0 ${-2 * size} 0`;
      const d = {
        "Cross": cross,
        "Gapped cross": `M${-size - gap} 0H${-gap}M${gap} 0H${size + gap}M0 ${-size - gap}V${-gap}M0 ${gap}V${size + gap}`,
        "Dot": "",
        "Circle": circle,
        "Circle with dot": circle,
        "Cross with dot": cross,
        "T-shape": `M${-size} 0H${size}M0 0V${size}`,
        "X": `M${-size} ${-size}L${size} ${size}M${size} ${-size}L${-size} ${size}`,
        "Square": `M${-size} ${-size}H${size}V${size}H${-size}Z`,
        "Arrow": `M${-size} ${size}L0 0L${size} ${size}`,
      }[v("shape")];
      const dot = v("dot") || /dot/i.test(v("shape")) ? v("dot_size") : 0;
      const layer = (paint, extra) => `<g opacity="${v("opacity") / 100}"><path d="${d}" fill="none" stroke="${paint}" stroke-width="${width + extra}"/>${dot ? `<rect x="${-(dot + extra) / 2}" y="${-(dot + extra) / 2}" width="${dot + extra}" height="${dot + extra}" fill="${paint}"/>` : ""}</g>`;
      return (v("outline") ? layer(`#${v("outline_color").slice(0, 6)}`, v("outline_thickness") * 2) : "") + layer(color, 0);
    }

    function renderHud() {
      hud.replaceChildren();
      for (const mod of data.mods) {
        if (!mod.hud || !state.on.has(mod.id)) continue;
        const element = build(mod);
        if (!element) continue;
        const [x, y] = mod.hud;
        const scale = state.scale.get(mod.id) ?? 1;
        element.style.left = `${x * 100}%`;
        element.style.top = `${y * 100}%`;
        element.style.transform = `translate(${-x * 100}%, ${-y * 100}%) scale(${scale})`;
        element.style.transformOrigin = `${x * 100}% ${y * 100}%`;
        hud.append(element);
      }
      $(".mk-cross").innerHTML = `<svg viewBox="-12 -12 24 24">${crossShape(false)}</svg>`;
    }

    function paint() {
      for (const cap of stage.querySelectorAll("[data-held]")) cap.classList.toggle("lit", held.has(cap.dataset.held));
    }

    function renderCounters() {
      for (const id of ["cps", "keystrokes"]) {
        const element = hud.querySelector(`[data-mod="${id}"]`);
        if (!element) continue;
        const mod = byId.get(id);
        if (id === "cps") element.innerHTML = samples.cps(mod);
        else if (value(mod, "mouse_cps")) element.querySelectorAll(".mouse").forEach((cap, i) => (cap.textContent = `${clicks[i].length} CPS`));
      }
    }

    function renderLook() {
      stage.style.setProperty("--acc", state.accent);
      panel.style.setProperty("--glass", state.opacity / 100);
      stage.classList.toggle("mk-blur", state.blur);
      world.style.backgroundImage = state.wallpaper ? `url("assets/wallpapers/${themes[state.theme][0]}.webp")` : "none";
    }

    function render() {
      capture = null;
      stage.classList.toggle("mk-wide", state.wide);
      stage.classList.toggle("mk-closed", !state.open);
      panel.hidden = !state.open;
      $(".mk-open").hidden = state.open;
      $(".mk-pin").setAttribute("aria-expanded", state.wide);
      renderLook();
      renderSide();
      renderBody();
      renderHud();
    }

    function setOpen(open, focus) {
      state.open = open;
      render();
      live.textContent = open ? "Menu open" : "Menu closed. Press Right Shift to open it.";
      if (focus) (open ? $(".mk-close") : $(".mk-open")).focus({ preventScroll: true });
    }

    const actions = {
      pin: () => (state.wide = !state.wide),
      page: (arg) => Object.assign(state, { page: arg, mod: null }),
      filter: (arg) => {
        Object.assign(state, { filter: Number(arg), page: "mods", mod: null });
        scroller.scrollTop = 0;
      },
      section: (arg) => (state.section = Number(arg)),
      toggle: (arg, id) => (state.on.has(id) ? state.on.delete(id) : state.on.add(id)),
      fav: (arg, id) => (state.fav.has(id) ? state.fav.delete(id) : state.fav.add(id)),
      flag: (arg, id, key) => assign(byId.get(id), key, !value(byId.get(id), key)),
      step: (arg, id, key) => {
        const mod = byId.get(id);
        const options = mod.settings.find((s) => s[0] === key)[3];
        assign(mod, key, options[(options.indexOf(value(mod, key)) + Number(arg) + options.length) % options.length]);
      },
      reset: (arg, id) => {
        for (const def of byId.get(id).settings) state.values.delete(`${id}.${def[0]}`);
        state.scale.delete(id);
      },
      theme: (arg) => (state.theme = Number(arg)),
      wallpaper: (arg) => (state.wallpaper = arg === "1"),
      accent: (arg) => (state.accent = arg),
      blur: () => (state.blur = !state.blur),
    };

    stage.addEventListener("click", (event) => {
      const button = event.target.closest("[data-act]");
      if (!button) return;
      const { act, arg, id, key } = button.dataset;
      const keyboard = event.detail === 0;
      if (act === "close" || act === "open") return setOpen(act === "open", true);
      if (act === "bind") {
        capture = { id, key, button };
        button.textContent = "Press a key...";
        button.focus();
        return;
      }
      if (act === "gear") {
        if (state.page === "mods") gridTop = scroller.scrollTop;
        Object.assign(state, { page: "mod", mod: id });
        render();
        body.querySelector(".mk-back").focus({ preventScroll: true });
        return;
      }
      if (act === "back") {
        const from = state.mod;
        Object.assign(state, { page: "mods", mod: null });
        render();
        scroller.scrollTop = gridTop;
        const gear = cards.get(from).querySelector(".mk-gear");
        if (keyboard && gear.isConnected) gear.focus({ preventScroll: true });
        return;
      }
      actions[act](arg, id, key);
      render();
      if ((act === "toggle" || act === "fav") && !button.isConnected) modsView.querySelector("input").focus({ preventScroll: true });
    });

    stage.addEventListener("input", (event) => {
      const input = event.target;
      const { id, key } = input.dataset;
      if (!key) return;
      if (input.type === "range") input.style.setProperty("--fill", `${((input.value - input.min) / (input.max - input.min)) * 100}%`);
      if (!id) {
        if (key === "accent") state.accent = input.value;
        else state.opacity = Number(input.value);
        if (key === "opacity") input.previousElementSibling.textContent = `${state.opacity}%`;
        else for (const dot of body.querySelectorAll(".mk-dot")) dot.setAttribute("aria-pressed", dot.dataset.arg === state.accent);
        renderLook();
        return;
      }
      const mod = byId.get(id);
      if (input.type === "color") {
        const def = mod.settings.find((s) => s[0] === key);
        assign(mod, key, input.value.slice(1) + def[3].slice(6));
        input.previousElementSibling.textContent = input.value.toUpperCase();
      } else if (key === "scale" && !mod.settings.some((s) => s[0] === "scale")) {
        state.scale.set(id, Number(input.value));
        input.previousElementSibling.textContent = `${Math.round(input.value * 100)}%`;
        body.querySelector(".mk-well").style.setProperty("--scale", input.value);
      } else {
        assign(mod, key, Number(input.value));
        input.previousElementSibling.textContent = number(mod, key, Number(input.value));
      }
      renderPreview();
      renderHud();
    });

    const active = () => hovered || stage.contains(document.activeElement);
    const release = () => {
      held.clear();
      paint();
    };
    stage.addEventListener("pointerenter", (event) => (hovered = event.pointerType === "mouse"));
    stage.addEventListener("pointerleave", () => {
      hovered = false;
      release();
    });
    stage.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 && event.button !== 2) return;
      const index = event.button === 0 ? 0 : 1;
      held.add(`Mouse${event.button}`);
      const now = performance.now();
      clicks[index].push(now);
      setTimeout(() => {
        clicks[index].splice(clicks[index].indexOf(now), 1);
        renderCounters();
      }, 1000);
      renderCounters();
      paint();
    });
    for (const type of ["pointerup", "pointercancel"]) {
      window.addEventListener(type, (event) => {
        held.delete(`Mouse${event.button < 0 ? 0 : event.button}`);
        paint();
      });
    }
    stage.addEventListener("contextmenu", (event) => {
      if (!event.target.closest(".mk-panel, button")) event.preventDefault();
    });
    document.addEventListener("keydown", (event) => {
      if (capture && document.activeElement !== capture.button) capture = null;
      if (capture) {
        event.preventDefault();
        const mod = byId.get(capture.id);
        if (event.key !== "Escape") {
          const name = event.key === "Backspace" ? "None" : event.code.replace(/^Key|^Digit/, "").replace(/([a-z])([A-Z])/g, "$1 $2");
          assign(mod, capture.key, name);
        }
        capture = null;
        renderBody();
        return;
      }
      if (!active()) return;
      if (event.code === "ShiftRight") {
        if (!event.repeat) setOpen(!state.open, stage.contains(document.activeElement));
        return;
      }
      if (["KeyW", "KeyA", "KeyS", "KeyD", "Space"].includes(event.code) && !event.target.closest?.("input")) {
        held.add(event.code);
        paint();
      }
    });
    document.addEventListener("keyup", (event) => {
      held.delete(event.code);
      paint();
    });
    window.addEventListener("blur", release);

    host.replaceChildren(root);
    render();

    return {
      jump(target) {
        Object.assign(state, { open: true, mod: null, page: target === "mods" ? "mods" : "settings", section: 0, settingsQuery: "" });
        render();
        if (target === "mods") return;
        const wanted = body.querySelector(`[data-row="${target === "themes" ? "theme" : "accent"}"]`);
        const list = wanted.parentElement;
        list.scrollTop += wanted.getBoundingClientRect().top - list.getBoundingClientRect().top;
        wanted.classList.add("flash");
      },
    };
  };
})();
