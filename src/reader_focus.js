// Runs in a page whose player cannot be carried to another document: the video is fed in
// pieces by the page's own script, so only the page itself can play it. Everything beside
// the player is hidden instead, and the player is pinned to the window. Nothing is
// unloaded - this costs no memory - and reloading the page brings it all back.
(() => {
  try {
    const ipc = window.ipc;
    if (!ipc || !ipc.postMessage) return;
    const send = (m) => { try { ipc.postMessage(JSON.stringify(m)); } catch (_) {} };

    // Asked twice: the mask is already on, so leave it and say so.
    if (document.getElementById('lurt-focus')) {
      send({ t: 'reader', k: 'focused', title: (document.title || '').trim(), again: true });
      return;
    }

    const vids = Array.from(document.querySelectorAll('video'));
    if (!vids.length) {
      send({ t: 'reader', k: 'nofocus' });
      return;
    }
    // The same guess reader.js makes: the one that lasts longest and is already loaded.
    const rank = (v) => (v.duration > 0 ? Math.min(v.duration, 7200) : 0)
      + (v.currentSrc || v.src ? 8 : 0) + (v.readyState >= 2 ? 4 : 0);
    const v = vids.slice().sort((a, b) => rank(b) - rank(a))[0];

    // Everything beside the player, from it up to the body. The chain is capped: a page
    // that nests its player a hundred boxes deep is not worth walking.
    let node = v;
    let depth = 0;
    while (node && node.parentElement && node !== document.body && depth < 24) {
      const p = node.parentElement;
      for (const s of Array.from(p.children)) {
        if (s === node || /^(SCRIPT|STYLE|LINK|META|NOSCRIPT|TEMPLATE|TITLE)$/.test(s.tagName)) continue;
        s.style.setProperty('display', 'none', 'important');
      }
      // A fixed element is only fixed while nothing above it transforms: clear the
      // usual traps on the way up.
      node.style.setProperty('display', 'block', 'important');
      node.style.setProperty('visibility', 'visible', 'important');
      node.style.setProperty('opacity', '1', 'important');
      node.style.setProperty('transform', 'none', 'important');
      node.style.setProperty('filter', 'none', 'important');
      node.style.setProperty('overflow', 'visible', 'important');
      node.style.setProperty('clip-path', 'none', 'important');
      node = p;
      depth += 1;
    }

    const css = document.createElement('style');
    css.id = 'lurt-focus';
    css.textContent = 'html,body{overflow:hidden!important;background:#000!important;height:100%!important}'
      + 'video{position:fixed!important;inset:0!important;width:100vw!important;height:100vh!important;'
      + 'object-fit:contain!important;background:#000!important;z-index:2147483646!important}';
    (document.head || document.documentElement).appendChild(css);

    send({ t: 'reader', k: 'focused', title: (document.title || '').trim() });
  } catch (_) {
    try { window.ipc.postMessage(JSON.stringify({ t: 'reader', k: 'nofocus' })); } catch (_) {}
  }
})();
