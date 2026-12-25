"use strict";
(() => {
  try {
    const dist = chrome.runtime.getURL("dist/");
    const config = {
      autoplay: "on",
      unmuteOverlay: "hidden",
      splashScreen: false,
      favorFlash: false
    };
    const id = Math.floor(Math.random() * 1e11);
    const s = document.createElement("script");
    s.src = dist + "ruffle.js";
    s.charset = "utf-8";
    s.addEventListener("load", () => {
      window.postMessage(
        { to: "ruffle_page", index: null, id, data: { type: "load", config, publicPath: dist } },
        "*"
      );
    });
    (document.head || document.documentElement).appendChild(s);
  } catch (_e) {}
})();
