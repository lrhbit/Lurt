"use strict";
(() => {
  // 4399 swaps the game frame for a "Flash is unsupported" page once its probe
  // decides the plugin is gone; the stub keeps that fallback from firing.
  try {
    Object.defineProperty(window, "showBlockFlash", { value: () => {}, writable: false });
  } catch (_e) {}
})();
