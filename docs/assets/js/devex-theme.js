(function () {
  "use strict";

  var DEVEX_KEY = "tidalfast-docs-theme-v1";
  var VP_KEY = "vitepress-theme-appearance";
  var root = document.documentElement;

  function readPreferredMode() {
    try {
      var saved = window.localStorage.getItem(DEVEX_KEY);
      if (saved === "light" || saved === "dark") return saved;
      var legacy = window.localStorage.getItem(VP_KEY);
      if (legacy === "light" || legacy === "dark") return legacy;
    } catch (_) {}
    return "dark";
  }

  function persistMode(mode) {
    try {
      window.localStorage.setItem(DEVEX_KEY, mode);
      window.localStorage.setItem(VP_KEY, mode);
    } catch (_) {}
  }

  function syncThemeColor(mode) {
    var meta = document.querySelector('meta[name="theme-color"]');
    if (meta) {
      meta.setAttribute("content", mode === "light" ? "#f5f5f5" : "#0f0f0f");
    }
  }

  function syncToggleButtons(mode) {
    var isDark = mode === "dark";
    var label = isDark ? "Switch to light mode" : "Switch to dark mode";
    var title = isDark ? "Light mode" : "Dark mode";
    var buttons = document.querySelectorAll(".theme-toggle");
    for (var i = 0; i < buttons.length; i++) {
      buttons[i].setAttribute("aria-checked", String(isDark));
      buttons[i].setAttribute("data-appearance-mode", mode);
      buttons[i].setAttribute("aria-label", label);
      buttons[i].setAttribute("title", title);
    }
  }

  function applyTheme(mode, suppressTransitions, emitEvent) {
    var normalized = mode === "light" ? "light" : "dark";
    var isDark = normalized === "dark";

    if (suppressTransitions) {
      root.classList.add("vp-appearance-switching");
    }

    root.classList.toggle("dark", isDark);
    root.classList.toggle("light", !isDark);
    root.setAttribute("data-theme", normalized);
    root.setAttribute("data-appearance-mode", normalized);
    root.style.colorScheme = normalized;

    persistMode(normalized);
    syncThemeColor(normalized);
    syncToggleButtons(normalized);

    if (emitEvent) {
      try {
        window.dispatchEvent(
          new CustomEvent("vp:appearance-change", {
            detail: { dark: isDark, mode: normalized },
          })
        );
      } catch (_) {}
    }

    if (suppressTransitions) {
      window.requestAnimationFrame(function () {
        window.requestAnimationFrame(function () {
          root.classList.remove("vp-appearance-switching");
        });
      });
    }
  }

  // Apply synchronously in <head> before first paint so there is zero white flash.
  applyTheme(readPreferredMode(), false, false);
  if (/Mac|iPhone|iPad|iPod/.test(navigator.platform || "")) {
    root.classList.add("mac");
  }

  // Intercept toggle clicks in capture phase so VitePress's auto-reset cycle never clears preference.
  document.addEventListener(
    "click",
    function (event) {
      var target = event.target;
      var btn = target && target.closest ? target.closest(".theme-toggle") : null;
      if (!btn) return;
      event.preventDefault();
      event.stopPropagation();
      if (typeof event.stopImmediatePropagation === "function") {
        event.stopImmediatePropagation();
      }
      var next = root.classList.contains("dark") ? "light" : "dark";
      applyTheme(next, true, true);
    },
    true
  );

  function syncAfterRender() {
    applyTheme(readPreferredMode(), false, false);
  }

  document.addEventListener("DOMContentLoaded", syncAfterRender);
  document.addEventListener("turbo:load", syncAfterRender);
  document.addEventListener("turbo:frame-load", function () {
    syncToggleButtons(readPreferredMode());
  });
})();
