// Runs from <head> before any stylesheet or module, so the first paint
// already has the right theme. The value is a cache of the Store setting
// `theme` (written by lib/theme.svelte.ts); the Store stays the source of
// truth and the app reconciles after it mounts. Same-origin file, because
// the CSP forbids inline scripts.
(function () {
  var theme = "dark";
  try {
    if (window.localStorage.getItem("barrage-gate.theme") === "light") theme = "light";
  } catch (e) {
    // Storage unavailable: keep the default.
  }
  document.documentElement.dataset.theme = theme;
})();
