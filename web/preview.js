(function () {
  "use strict";

  const root = document.querySelector("[data-showcase]");
  const host = root && root.querySelector("[data-menu]");
  if (!host) return;

  const tabs = root.querySelector("[data-jumps]");
  let menu = null;

  const add = (tag, attributes) =>
    new Promise((resolve, reject) => {
      const element = Object.assign(document.createElement(tag), attributes, {
        onload: resolve,
        onerror: () => {
          element.remove();
          reject();
        },
      });
      document.head.append(element);
    });

  function load() {
    menu ||= add("link", { rel: "stylesheet", href: "menu/menu.css" })
      .then(() => add("script", { src: "menu/data.js" }))
      .then(() => add("script", { src: "menu/menu.js" }))
      .then(() => window.MakoMenu(host))
      .catch(() => (menu = null));
    return menu;
  }

  tabs.hidden = false;
  tabs.addEventListener("click", (event) => {
    const tab = event.target.closest("[data-jump]");
    if (!tab) return;
    for (const other of tabs.querySelectorAll("[data-jump]")) other.setAttribute("aria-pressed", other === tab);
    load().then((api) => api?.jump(tab.dataset.jump));
  });

  if (!("IntersectionObserver" in window)) {
    load();
    return;
  }
  const near = new IntersectionObserver((entries) => {
    if (!entries.some((entry) => entry.isIntersecting)) return;
    load().then((api) => api && near.disconnect());
  }, { rootMargin: "600px 0px" });
  near.observe(host);
})();
