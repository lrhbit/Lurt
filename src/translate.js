// Page translator: a button on pages in another language (or translation straight away),
// with the original one click away. Lurt does the requests: pages' own rules would block them.
((cfg) => {
  if (window.__lurtTr || !window.ipc) return;
  const target = cfg.to.split('-')[0];
  // The bubble speaks the browser's language too.
  const ZH = cfg.ui === 'zh';
  const W = ZH
    ? { to: `翻译成${cfg.name}`, show: '显示原文', busy: '正在翻译…', fail: '翻译失败，重试', hide: '隐藏' }
    : { to: `Translate to ${cfg.name}`, show: 'Show original', busy: 'Translating…', fail: 'Translation failed. Try again', hide: 'Hide' };
  const lang = (document.documentElement.lang || '').toLowerCase().split(/[-_]/)[0];
  const tell = (s) => window.ipc.postMessage(JSON.stringify({ t: 'trState', s }));
  if (lang === target) { tell('same'); return; }

  const SKIP = 'script,style,textarea,input,code,pre,noscript,svg,[translate="no"],.notranslate,[contenteditable]:not([contenteditable="false"]),#lurt-translate';
  const original = new Map(); // text node -> what it said
  const waiting = new Map(); // request -> text nodes
  let queue = [];
  let on = false;
  let sent = 0;
  let next = Math.floor(Math.random() * 1e9);

  const host = document.createElement('div');
  host.id = 'lurt-translate';
  const root = host.attachShadow({ mode: 'closed' });
  // Built piece by piece: sites with Trusted Types refuse HTML in a string.
  const make = (tag, text, name) => Object.assign(document.createElement(tag), { textContent: text, className: name || '' });
  const style = make('style', `
    div{position:fixed;right:18px;bottom:18px;z-index:2147483647;display:flex;align-items:center;gap:2px;padding:4px;border-radius:999px;
      background:rgba(22,24,30,.92);box-shadow:0 6px 24px rgba(0,0,0,.35);font:600 12.5px "Segoe UI",sans-serif}
    button{border:0;border-radius:999px;padding:7px 13px;background:transparent;color:#fff;font:inherit;cursor:pointer}
    button:hover{background:rgba(255,255,255,.14)}
    .x{padding:7px 10px;color:#aab}
    @media print{div{display:none}}`);
  const go = make('button', '', 'go');
  const hide = make('button', '✕', 'x');
  hide.title = W.hide;
  const pill = make('div', '');
  pill.append(go, hide);
  root.append(style, pill);
  const label = (t) => { go.textContent = t; };
  const idle = () => { label(on ? W.show : W.to); tell(on ? 'done' : 'idle'); };

  const wanted = (n) => {
    const el = n.parentElement;
    return el && !original.has(n) && /\p{L}{2}/u.test(n.nodeValue) && n.nodeValue.length < 4000 && !el.closest(SKIP);
  };
  const collect = (from) => {
    if (from.nodeType === 3) { if (wanted(from)) queue.push(from); return; }
    if (from.nodeType !== 1) return;
    const walk = document.createTreeWalker(from, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) if (wanted(walk.currentNode)) queue.push(walk.currentNode);
  };
  // Two requests at a time, a few thousand characters each.
  const pump = () => {
    while (on && waiting.size < 2 && queue.length && sent < 200000) {
      const nodes = [];
      const q = [];
      let size = 0;
      while (queue.length && nodes.length < 50) {
        const n = queue[0];
        if (!wanted(n)) { queue.shift(); continue; }
        const t = n.nodeValue.trim();
        if (nodes.length && size + t.length > 4000) break;
        queue.shift();
        original.set(n, n.nodeValue);
        nodes.push(n);
        q.push(t);
        size += t.length;
      }
      if (!nodes.length) break;
      sent += size;
      const id = ++next;
      waiting.set(id, nodes);
      window.ipc.postMessage(JSON.stringify({ t: 'tr', id, q }));
    }
    if (on && waiting.size) { label(W.busy); tell('busy'); }
    else if (on) idle();
  };

  const observer = new MutationObserver((changes) => {
    for (const c of changes) c.addedNodes.forEach(collect);
    pump();
  });
  const start = () => {
    on = true;
    queue = [];
    collect(document.body);
    observer.observe(document.body, { subtree: true, childList: true });
    pump();
  };
  const restore = () => {
    on = false;
    observer.disconnect();
    for (const [n, was] of original) n.nodeValue = was;
    original.clear();
    waiting.clear();
    queue = [];
    sent = 0;
  };
  const stop = () => { restore(); idle(); };

  Object.defineProperty(window, '__lurtTr', {
    configurable: true,
    value: {
      // The toolbar menu.
      toggle() { if (on) stop(); else start(); },
      // Switched off or set differently: leave the page as it was.
      off() { restore(); host.remove(); delete window.__lurtTr; },
      reply(id, list) {
        const nodes = waiting.get(id);
        if (!nodes) return;
        waiting.delete(id);
        if (!list) { stop(); label(W.fail); tell('failed'); return; }
        // Pages that don't say their language: stop if it turns out to be yours.
        const mine = list.filter((x) => x[1] && x[1].split('-')[0] === target).length;
        if (!lang && sent < 6000 && mine > list.length * 0.8) { stop(); host.remove(); tell('same'); return; }
        nodes.forEach((n, i) => {
          const was = original.get(n);
          // Leave what the page changed meanwhile.
          if (!list[i] || n.nodeValue !== was) return;
          n.nodeValue = was.match(/^\s*/)[0] + list[i][0] + was.match(/\s*$/)[0];
        });
        pump();
      },
    },
  });

  go.addEventListener('click', () => (on ? stop() : start()));
  hide.addEventListener('click', () => host.remove());
  idle();
  document.documentElement.appendChild(host);
  if (cfg.auto && lang) start();
})(__CFG__);
