// The bridge a user script talks to. Pushed into the page before the script's own
// code, with __VALUES__ replaced by that page's saved values.
(function () {
  if (window.__lurtGm) return;
  const post = (m) => {
    try {
      window.ipc.postMessage(JSON.stringify(m));
    } catch (e) {}
  };
  const values = __VALUES__;
  const res = __RES__;
  const waiting = {};
  const menus = {};
  const listeners = {};
  window.__lurtGm = {
    // An answer from Lurt to GM_xmlhttpRequest.
    reply(rid, res) {
      const fn = waiting[rid];
      if (!fn) return;
      delete waiting[rid];
      try {
        fn(res || {});
      } catch (e) {
        console.error(e);
      }
    },
    // A menu command was picked in Settings.
    menu(script, cmd) {
      const fn = menus[script] && menus[script][cmd];
      if (fn) {
        try {
          fn();
        } catch (e) {
          console.error(e);
        }
      }
    },
    // The value changed in another tab, or in Settings.
    changed(script, k, oldV, newV) {
      for (const fn of listeners[script + '\u0000' + k] || []) {
        try {
          fn(k, oldV, newV, true);
        } catch (e) {
          console.error(e);
        }
      }
    },
    api(id) {
      const vals = values[id] || (values[id] = {});
      const mine = res[id] || {};
      const copy = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
      const fire = (script, k, oldV, newV, remote) => {
        for (const fn of listeners[script + '\u0000' + k] || []) {
          try {
            fn(k, oldV, newV, remote);
          } catch (e) {
            console.error(e);
          }
        }
      };
      const g = {
        GM_info: {
          script: { name: id, version: '', description: '', matches: [] },
          scriptHandler: 'Lurt',
          version: '1.0',
        },
        GM_addStyle(css) {
          const s = document.createElement('style');
          s.textContent = String(css);
          (document.head || document.documentElement).appendChild(s);
          return s;
        },
        GM_getValue(k, d) {
          k = String(k);
          return Object.prototype.hasOwnProperty.call(vals, k) ? copy(vals[k]) : d;
        },
        GM_setValue(k, v) {
          k = String(k);
          const old = vals[k];
          vals[k] = copy(v);
          post({ t: 'gmSet', script: id, k, v: vals[k], old: old === undefined ? null : old });
          fire(id, k, old, vals[k], false);
        },
        GM_deleteValue(k) {
          k = String(k);
          delete vals[k];
          post({ t: 'gmDel', script: id, k });
        },
        GM_listValues() {
          return Object.keys(vals);
        },
        GM_registerMenuCommand(name, fn, cmd) {
          const key = String(cmd || name);
          (menus[id] || (menus[id] = {}))[key] = fn;
          post({ t: 'gmMenu', script: id, cmd: key, name: String(name) });
        },
        GM_unregisterMenuCommand(cmd) {
          if (menus[id]) delete menus[id][String(cmd)];
        },
        GM_addValueChangeListener(key, fn) {
          key = String(key);
          const name = id + '\u0000' + key;
          (listeners[name] || (listeners[name] = [])).push(fn);
          return listeners[name].length;
        },
        GM_removeValueChangeListener(n) {
          for (const name of Object.keys(listeners)) {
            if (listeners[name].length >= n) listeners[name][n - 1] = () => {};
          }
        },
        GM_getResourceText(name) {
          return Object.prototype.hasOwnProperty.call(mine, name) ? String(mine[name]) : undefined;
        },
        GM_getResourceURL(name) {
          if (!Object.prototype.hasOwnProperty.call(mine, name)) return undefined;
          const blob = new Blob([mine[name]], { type: 'text/plain' });
          return URL.createObjectURL(blob);
        },
        GM_log(...a) {
          console.log('[lurt script]', ...a);
        },
        GM_openInTab(u) {
          post({ t: 'gmOpen', url: String(u) });
        },
        GM_notification(o) {
          const text = typeof o === 'string' ? o : (o && (o.text || o.title)) || '';
          if (text) post({ t: 'gmNote', text: String(text).slice(0, 300) });
        },
        // Lurt hands the clipboard work back to the browser window.
        GM_setClipboard(t) {
          post({ t: 'gmClip', text: String(t).slice(0, 100000) });
        },
        GM_xmlhttpRequest(o) {
          const rid = 'r' + Date.now().toString(36) + Math.random().toString(36).slice(2, 8);
          waiting[rid] = (res) => {
            const r = {
              readyState: 4,
              status: res.status || 0,
              statusText: res.statusText || '',
              responseText: res.body || '',
              response: res.body || '',
              finalUrl: res.url || o.url,
              responseHeaders: res.headers || '',
            };
            try {
              if (o.onreadystatechange) o.onreadystatechange(r);
              if (res.failed) {
                if (o.onerror) o.onerror(r);
              } else if (o.onload) o.onload(r);
            } catch (e) {
              console.error(e);
            }
          };
          post({
            t: 'gmXhr',
            script: id,
            rid,
            method: (o.method || 'GET').toUpperCase(),
            url: String(o.url),
            headers: o.headers || {},
            data: o.data == null ? null : typeof o.data === 'string' ? o.data : JSON.stringify(o.data),
          });
        },
      };
      // Scripts call the bare names, as they would under Tampermonkey.
      for (const k of Object.keys(g)) if (!(k in window)) window[k] = g[k];
      return g;
    },
  };
})();
