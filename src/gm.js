// The bridge a user script talks to. Pushed into the page before any script's own
// code, with the three JSON blobs below filled in: the saved values, each script's
// metadata, and the text (or bytes) of every `@resource` it asked for.
//
// Everything here follows what Tampermonkey and ScriptCat actually hand a script:
// the `GM_*` names, the promise-based `GM.*` namespace, and the same option bags —
// because a script written against either of those expects them to be there.
(function () {
  const VALUES = __LURT_VALUES_JSON__;
  const META = __LURT_META_JSON__;
  const RES = __LURT_RES_JSON__;

  // A page gets one bundle at document-start and another later, each carrying the
  // scripts that run at that moment. The second one folds into the one already here
  // rather than replacing it, so a script's values are the same at both ends.
  if (window.__lurtGm && window.__lurtGm.v === 2) {
    window.__lurtGm.merge(VALUES, META, RES);
    return;
  }

  const post = (m) => {
    try {
      window.ipc.postMessage(JSON.stringify(m));
    } catch (e) {}
  };
  const apis = {}; // script id -> its GM object
  const waiting = {}; // request id -> its handler
  const menus = {}; // script id -> { command id -> function }
  const listeners = {}; // "storage\0key" -> [{ id, fn }]
  const tabStore = {}; // script id -> that tab's object
  const notifs = {}; // notification id -> Notification
  let current = '';
  let lastGood = '';
  let menuSeq = 0;

  const uid = (p) => p + Math.random().toString(36).slice(2, 8) + Date.now().toString(36);
  const clone = (v) => {
    if (v === undefined) return undefined;
    try {
      return JSON.parse(JSON.stringify(v));
    } catch (e) {
      return v;
    }
  };
  const bytesOf = (b64) => {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  };
  const textOf = (b64) => {
    try {
      return new TextDecoder('utf-8').decode(bytesOf(b64));
    } catch (e) {
      return '';
    }
  };
  const b64Of = (s) => {
    try {
      return btoa(unescape(encodeURIComponent(s)));
    } catch (e) {
      return '';
    }
  };
  const UA = navigator.userAgent;

  window.__lurtGm = {
    v: 2,

    // Another bundle for the same page: take what it brought, keep what is here.
    merge(v, m, r) {
      if (v) for (const k of Object.keys(v)) if (!VALUES[k]) VALUES[k] = v[k];
      if (m) for (const k of Object.keys(m)) if (!META[k]) META[k] = m[k];
      if (r) for (const k of Object.keys(r)) if (!RES[k]) RES[k] = r[k];
    },

    // A script threw while it was starting. Say so where it can be seen: a script
    // that dies on its first line otherwise just never appears.
    fail(id, e) {
      try {
        console.error('[lurt script ' + id + ']', e);
      } catch (_) {}
      try {
        const msg = (e && (e.stack || e.message)) || String(e);
        post({ t: 'scriptFail', script: String(id), msg: String(msg).slice(0, 600) });
      } catch (_) {}
    },

    // An answer from Lurt to a request, a download or an open-tab call.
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

    // A tab was opened for a script: hand it the id so it can close it again.
    tabOpened(rid, tabId) {
      const fn = waiting[rid];
      if (!fn) return;
      delete waiting[rid];
      try {
        fn({ tabId: tabId });
      } catch (e) {
        console.error(e);
      }
    },

    // A menu command was picked in Settings.
    menu(script, cmd) {
      const fn = menus[script] && menus[script][cmd];
      if (typeof fn === 'function') {
        try {
          fn();
        } catch (e) {
          console.error(e);
        }
      }
    },

    // The value changed in another tab, the way a manager tells a page.
    changed(script, k, oldV, newV) {
      fire(script, k, oldV, newV, true);
    },

    // The GM object for one script: what the wrapper it runs in is handed.
    api(id) {
      if (apis[id]) {
        current = id;
        lastGood = id;
        return apis[id];
      }
      const M = META[id] || {};
      const storage = M.storage || id;
      const vals = VALUES[storage] || (VALUES[storage] = {});
      const res = RES[id] || {};

      const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);

      const info = {
        script: {
          name: M.name || id,
          namespace: M.namespace || '',
          version: M.version || '',
          description: M.desc || '',
          author: M.author || '',
          icon: M.icon || '',
          homepage: M.homepage || '',
          match: (M.matches || []).slice(),
          matches: (M.matches || []).slice(),
          include: (M.includes || []).slice(),
          includes: (M.includes || []).slice(),
          exclude: (M.excludes || []).slice(),
          excludes: (M.excludes || []).slice(),
          grant: (M.grant || []).slice(),
          requires: (M.requires || []).slice(),
          resources: (M.resources || []).slice(),
          runAt: M.runAt || 'document-end',
          'run-at': M.runAt || 'document-end',
        },
        scriptMetaStr: M.metaStr || '',
        scriptHandler: 'Lurt',
        scriptHandlerVersion: '2.0',
        version: '2.0',
        scriptWillUpdate: false,
        downloadMode: 'native',
        isIncognito: false,
        sandboxMode: 'raw',
        userAgentData: navigator.userAgentData || null,
      };

      const listenKey = (k) => storage + '\u0000' + String(k);

      const g = {
        GM_info: info,
        // Lurt runs a script in the page's own world, so there is nothing hidden
        // behind a wrapper to reach through.
        unsafeWindow: window,

        GM_addStyle(css) {
          const s = document.createElement('style');
          s.textContent = String(css);
          (document.head || document.documentElement).appendChild(s);
          return s;
        },

        // GM_addElement(tag, attrs) or GM_addElement(parent, tag, attrs).
        GM_addElement(a, b, c) {
          const parent = c ? a : null;
          const tag = c ? b : a;
          const attrs = c ? c : b;
          const el = document.createElement(String(tag));
          if (attrs && typeof attrs === 'object') {
            for (const k of Object.keys(attrs)) {
              const v = attrs[k];
              if (k === 'textContent' || k === 'text' || k === 'innerHTML') el[k] = String(v);
              else el.setAttribute(k, String(v));
            }
          }
          const into =
            parent && typeof parent.appendChild === 'function'
              ? parent
              : document.head || document.documentElement;
          into.appendChild(el);
          return el;
        },

        GM_getValue(k, d) {
          k = String(k);
          return has(vals, k) ? clone(vals[k]) : d;
        },
        GM_setValue(k, v) {
          k = String(k);
          // ScriptCat drops the key on undefined rather than storing a hole.
          if (v === undefined) return this.GM_deleteValue(k);
          const old = vals[k];
          const next = clone(v);
          vals[k] = next;
          post({ t: 'gmSet', script: storage, k: k, v: next, old: old === undefined ? null : old });
          fire(storage, k, old, next, false);
        },
        GM_deleteValue(k) {
          k = String(k);
          const old = vals[k];
          delete vals[k];
          post({ t: 'gmDel', script: storage, k: k });
          fire(storage, k, old, undefined, false);
        },
        GM_listValues() {
          return Object.keys(vals);
        },
        GM_getValues(keysOrDefaults) {
          const out = {};
          if (Array.isArray(keysOrDefaults) || keysOrDefaults === null || keysOrDefaults === undefined) {
            for (const k of keysOrDefaults || Object.keys(vals)) out[k] = this.GM_getValue(k, undefined);
          } else if (typeof keysOrDefaults === 'object') {
            for (const k of Object.keys(keysOrDefaults)) out[k] = this.GM_getValue(k, keysOrDefaults[k]);
          }
          return out;
        },
        GM_setValues(obj) {
          if (obj && typeof obj === 'object') {
            for (const k of Object.keys(obj)) this.GM_setValue(k, obj[k]);
          }
        },
        GM_deleteValues(keys) {
          for (const k of keys || []) this.GM_deleteValue(k);
        },

        // One object per tab, handed over as it is: a script keeps its own state
        // there while the page lives, and it goes with the page.
        GM_getTab(cb) {
          const t = tabStore[id] || (tabStore[id] = {});
          try {
            if (typeof cb === 'function') cb(t);
          } catch (e) {
            console.error(e);
          }
          return t;
        },
        GM_saveTab(obj, cb) {
          if (obj && typeof obj === 'object') tabStore[id] = obj;
          try {
            if (typeof cb === 'function') cb(tabStore[id]);
          } catch (e) {
            console.error(e);
          }
        },
        GM_getTabs(cb) {
          // Only this tab is known to the page; the id it is filed under is ours.
          const all = { 0: tabStore[id] || {} };
          try {
            if (typeof cb === 'function') cb(all);
          } catch (e) {
            console.error(e);
          }
          return all;
        },

        // A command in Settings. An empty name with no function is a separator.
        GM_registerMenuCommand(name, fn, opts) {
          const o = opts && typeof opts === 'object' ? opts : {};
          const cmd = o.id !== undefined && o.id !== null ? String(o.id) : 'm' + ++menuSeq;
          (menus[id] || (menus[id] = {}))[cmd] = fn;
          post({
            t: 'gmMenu',
            script: id,
            cmd: cmd,
            name: String(name === undefined || name === null ? '' : name),
            accessKey: o.accessKey ? String(o.accessKey) : '',
          });
          return cmd;
        },
        GM_unregisterMenuCommand(cmd) {
          cmd = String(cmd);
          if (menus[id]) delete menus[id][cmd];
          post({ t: 'gmMenu', script: id, cmd: cmd, remove: true });
        },

        GM_addValueChangeListener(k, fn) {
          const name = listenKey(k);
          const lid = 'l' + ++menuSeq;
          (listeners[name] || (listeners[name] = [])).push({ id: lid, fn: fn });
          return lid;
        },
        GM_removeValueChangeListener(lid) {
          for (const name of Object.keys(listeners)) {
            listeners[name] = listeners[name].filter((l) => l.id !== lid);
          }
        },

        GM_getResourceText(name) {
          const r = res[String(name)];
          if (!r) return undefined;
          if (r.text !== undefined) return r.text;
          return r.b64 ? textOf(r.b64) : '';
        },
        // A data URL, the way Tampermonkey answers; a blob URL when asked for one.
        GM_getResourceURL(name, isBlobUrl) {
          const r = res[String(name)];
          if (!r) return undefined;
          const mime = r.mime || 'text/plain';
          const b64 = r.b64 || b64Of(r.text || '');
          if (!isBlobUrl) return 'data:' + mime + ';base64,' + b64;
          try {
            return URL.createObjectURL(new Blob([bytesOf(b64)], { type: mime }));
          } catch (e) {
            return 'data:' + mime + ';base64,' + b64;
          }
        },

        GM_log(msg, level) {
          const fn = console[level] || console.log;
          try {
            fn.call(console, '[lurt script]', msg);
          } catch (e) {}
        },

        GM_openInTab(url, opts) {
          const o = typeof opts === 'boolean' ? { active: !opts } : opts || {};
          const rid = 'o' + ++menuSeq;
          const tab = {
            closed: false,
            onclose: null,
            close() {
              if (tab.closed) return;
              tab.closed = true;
              post({ t: 'gmTabClose', tabId: tab.id || -1 });
            },
            id: 0,
          };
          waiting[rid] = (r) => {
            if (r && typeof r.tabId === 'number') tab.id = r.tabId;
          };
          post({
            t: 'gmOpen',
            script: id,
            rid: rid,
            url: String(url),
            active: o.active !== undefined ? !!o.active : !o.loadInBackground,
          });
          return tab;
        },

        GM_notification(details, ondone) {
          let d;
          if (typeof details === 'string') {
            d = { text: details, title: ondone, image: arguments[2], onclick: arguments[3] };
          } else {
            d = details || {};
          }
          const key = d.tag ? String(d.tag) : 'n' + ++menuSeq;
          if (notifs[key]) {
            try {
              notifs[key].close();
            } catch (e) {}
            delete notifs[key];
          }
          const head = d.title ? String(d.title) : '';
          const body = d.text ? String(d.text) : head;
          let n = null;
          try {
            if (typeof Notification === 'function' && Notification.permission === 'granted') {
              n = new Notification(head || 'Lurt', { body: String(d.text || ''), tag: key, silent: !!d.silent });
            } else if (typeof Notification === 'function' && Notification.permission === 'default') {
              Notification.requestPermission();
            }
          } catch (e) {}
          if (n) {
            notifs[key] = n;
            n.onclick = () => {
              try {
                if (typeof d.onclick === 'function') d.onclick({ id: key, byUser: true });
              } catch (e) {
                console.error(e);
              }
              if (d.url) g.GM_openInTab(String(d.url));
            };
            n.onclose = () => {
              delete notifs[key];
              try {
                if (typeof d.ondone === 'function') d.ondone.call({ id: key }, true);
              } catch (e) {}
            };
          } else {
            // No permission to use the system's: fall back to the browser's own toast.
            post({ t: 'gmNote', text: (head ? head + ' — ' : '') + body });
          }
          return { id: key };
        },
        GM_closeNotification(key) {
          const n = notifs[String(key)];
          if (n) {
            try {
              n.close();
            } catch (e) {}
            delete notifs[String(key)];
          }
        },
        GM_updateNotification(key, details) {
          const d = details || {};
          if (notifs[String(key)] && d.text !== undefined) notifs[String(key)].body = String(d.text);
        },

        GM_setClipboard(data, info) {
          const text = data === undefined || data === null ? '' : String(data);
          const type =
            (typeof info === 'string' ? info : (info && (info.type || info.mimetype))) || 'text';
          const legacy = () => {
            try {
              const ta = document.createElement('textarea');
              ta.value = text;
              ta.setAttribute('data-lurt', 'clip');
              ta.style.cssText = 'position:fixed;top:-1000px;opacity:0';
              (document.body || document.documentElement).appendChild(ta);
              ta.select();
              document.execCommand('copy');
              ta.remove();
            } catch (e) {
              console.error(e);
            }
          };
          try {
            if (type === 'text' && navigator.clipboard && navigator.clipboard.writeText) {
              navigator.clipboard.writeText(text).catch(legacy);
              return;
            }
          } catch (e) {}
          legacy();
        },

        // Cross-site request: only the browser window can make one past CORS.
        GM_xmlhttpRequest(details) {
          const d = details || {};
          const rid = 'r' + ++menuSeq;
          const ms = Math.max(1000, Math.min(Number(d.timeout) || 20000, 120000));
          const rt = d.responseType || 'text';
          const h = { done: false, aborted: false, timer: 0 };
          const fire = (name, arg) => {
            const fn = d[name];
            if (typeof fn === 'function') {
              try {
                fn(arg);
              } catch (e) {
                console.error(e);
              }
            }
          };
          const shut = (err, r) => {
            if (h.done) return;
            h.done = true;
            if (h.timer) clearTimeout(h.timer);
          };
          waiting[rid] = (res) => {
            if (h.done || h.aborted) return;
            const base = {
              finalUrl: res.url || d.url,
              readyState: 4,
              status: Number(res.status) || 0,
              statusText: res.statusText || '',
              responseHeaders: res.headers || '',
            };
            if (res.failed) {
              fire('onreadystatechange', Object.assign({}, base, { responseText: '', response: null }));
              const err = {
                error: String(res.error || 'network error'),
                status: 0,
                readyState: 4,
                finalUrl: base.finalUrl,
                responseText: '',
              };
              shut(err);
              fire('onerror', err);
              fire('onloadend', Object.assign({}, base, { status: 0 }));
              return;
            }
            const text = res.body === undefined || res.body === null ? '' : String(res.body);
            let body = text;
            if (rt === 'arraybuffer' || rt === 'blob') {
              const bytes = res.b64 ? bytesOf(res.b64) : new TextEncoder().encode(text);
              body = rt === 'blob' ? new Blob([bytes], { type: base.responseHeaders.match(/content-type:\s*([^;\r\n]+)/i)?.[1] || 'application/octet-stream' }) : bytes.buffer;
            } else if (rt === 'json') {
              try {
                body = JSON.parse(text);
              } catch (e) {
                body = null;
              }
            } else if (rt === 'document') {
              try {
                body = new DOMParser().parseFromString(text, 'text/html');
              } catch (e) {
                body = null;
              }
            }
            const r = Object.assign({}, base, {
              responseText: text,
              response: body,
              responseXML: rt === 'document' ? body : null,
            });
            shut(null);
            fire('onreadystatechange', r);
            fire('onprogress', {
              lengthComputable: true,
              loaded: text.length,
              total: text.length,
              position: text.length,
              totalSize: text.length,
              done: true,
            });
            fire('onload', r);
            fire('onloadend', r);
          };
          h.timer = setTimeout(() => {
            if (h.done || h.aborted) return;
            h.done = true;
            fire('ontimeout', { readyState: 4, status: 0, finalUrl: d.url });
            fire('onloadend', { readyState: 4, status: 0, finalUrl: d.url });
          }, ms + 3000);
          setTimeout(() => {
            if (!h.done) fire('onloadstart', { readyState: 1, status: 0, finalUrl: d.url });
          }, 0);
          let data = null;
          if (d.data !== undefined && d.data !== null) {
            try {
              data = typeof d.data === 'string' ? d.data : String(d.data);
            } catch (e) {
              data = null;
            }
          }
          const headers = Object.assign({}, d.headers || {});
          if (d.nocache) {
            headers['Cache-Control'] = 'no-cache';
            headers['Pragma'] = 'no-cache';
          }
          if (d.cookie) headers['Cookie'] = String(d.cookie);
          post({
            t: 'gmXhr',
            script: id,
            rid: rid,
            method: String(d.method || 'GET').toUpperCase(),
            url: String(d.url || ''),
            headers: headers,
            data: data,
            timeout: ms,
            responseType: rt,
          });
          return {
            abort() {
              if (h.done) return;
              h.aborted = true;
              h.done = true;
              if (h.timer) clearTimeout(h.timer);
              delete waiting[rid];
              fire('onabort', { readyState: 4, status: 0, finalUrl: d.url });
              fire('onloadend', { readyState: 4, status: 0, finalUrl: d.url });
            },
          };
        },

        // Fetch it, then hand it to the browser as a file: the download manager
        // that already exists does the rest, name and all.
        GM_download(a, b) {
          const d = typeof a === 'string' ? { url: a, name: b || '' } : Object.assign({}, a || {});
          const name = d.name ? String(d.name) : '';
          let killed = false;
          const inner = g.GM_xmlhttpRequest({
            method: d.method === 'POST' ? 'POST' : 'GET',
            url: d.url,
            headers: d.headers,
            data: d.data,
            timeout: d.timeout,
            responseType: 'blob',
            onload(r) {
              if (killed) return;
              try {
                const u = URL.createObjectURL(r.response);
                const el = document.createElement('a');
                el.href = u;
                el.download = name;
                el.style.cssText = 'display:none';
                (document.body || document.documentElement).appendChild(el);
                el.click();
                setTimeout(() => {
                  try {
                    URL.revokeObjectURL(u);
                    el.remove();
                  } catch (e) {}
                }, 60000);
                if (typeof d.onload === 'function') d.onload({});
              } catch (e) {
                if (typeof d.onerror === 'function') d.onerror({ error: 'not_succeeded', details: String(e) });
              }
            },
            onerror(e) {
              if (killed) return;
              if (typeof d.onerror === 'function') d.onerror({ error: 'not_succeeded', details: e && e.error });
            },
            ontimeout() {
              if (killed) return;
              if (typeof d.ontimeout === 'function') d.ontimeout();
            },
          });
          return {
            abort() {
              killed = true;
              try {
                inner.abort();
              } catch (e) {}
            },
          };
        },

        // The page's own cookies. Another site's are the browser's business, and
        // a page cannot see across that line, so those answer with an error.
        GM_cookie(action, details, cb) {
          const d = details || {};
          const done = (cookies, err) => {
            try {
              if (typeof cb === 'function') cb(cookies, err);
            } catch (e) {
              console.error(e);
            }
          };
          const sameSite = (u) => {
            if (!u) return true;
            try {
              return new URL(String(u), location.href).host === location.host;
            } catch (e) {
              return false;
            }
          };
          const wanted = (name) => {
            const out = [];
            for (const part of String(document.cookie || '').split(';')) {
              const i = part.indexOf('=');
              if (i < 0) continue;
              const n = part.slice(0, i).trim();
              if (!n || (name && n !== name)) continue;
              out.push({
                domain: location.hostname,
                name: n,
                value: part.slice(i + 1).trim(),
                hostOnly: true,
                path: '/',
                secure: location.protocol === 'https:',
                httpOnly: false,
                session: true,
              });
            }
            return out;
          };
          try {
            if (action === 'list') {
              if (!sameSite(d.url)) return done(undefined, 'another site’s cookies are not readable from this page');
              return done(wanted(d.name ? String(d.name) : ''));
            }
            if (action === 'set' || action === 'delete') {
              const name = d.name ? String(d.name) : '';
              if (!name) return done(undefined, 'a cookie needs a name');
              if (!sameSite(d.url) || (d.domain && String(d.domain).replace(/^\./, '') !== location.hostname)) {
                return done(undefined, 'another site’s cookies are not writable from this page');
              }
              let text = name + '=' + (action === 'delete' ? '' : String(d.value === undefined ? '' : d.value));
              text += '; path=' + (d.path ? String(d.path) : '/');
              if (action === 'delete') {
                text += '; expires=Thu, 01 Jan 1970 00:00:00 GMT; max-age=0';
              } else if (d.expirationDate) {
                const when = new Date(Number(d.expirationDate) * 1000);
                if (!isNaN(when.getTime())) text += '; expires=' + when.toUTCString();
              }
              if (d.secure || location.protocol === 'https:') text += '; secure';
              document.cookie = text;
              return done(action === 'delete' ? null : null, undefined);
            }
            return done(undefined, 'unknown cookie action');
          } catch (e) {
            return done(undefined, String(e));
          }
        },
      };

      // The promise-based namespace both managers expose: GM.getValue and the rest.
      const G4 = {
        info: info,
        getValue: (k, d) => Promise.resolve(g.GM_getValue(k, d)),
        setValue: (k, v) => Promise.resolve(g.GM_setValue(k, v)),
        deleteValue: (k) => Promise.resolve(g.GM_deleteValue(k)),
        listValues: () => Promise.resolve(g.GM_listValues()),
        getValues: (k) => Promise.resolve(g.GM_getValues(k)),
        setValues: (o) => Promise.resolve(g.GM_setValues(o)),
        deleteValues: (k) => Promise.resolve(g.GM_deleteValues(k)),
        addValueChangeListener: (k, fn) => g.GM_addValueChangeListener(k, fn),
        removeValueChangeListener: (id) => g.GM_removeValueChangeListener(id),
        xmlHttpRequest: (d) =>
          new Promise((resolve, reject) => {
            const o = Object.assign({}, d);
            o.onload = (r) => resolve(r);
            o.onerror = (e) => reject(e || { error: 'network error' });
            o.ontimeout = () => reject({ error: 'timeout', timeout: true });
            o.onabort = () => reject({ error: 'abort', aborted: true });
            try {
              g.GM_xmlhttpRequest(o);
            } catch (e) {
              reject({ error: String(e) });
            }
          }),
        download: (d) =>
          new Promise((resolve, reject) => {
            const o = typeof d === 'string' ? { url: d } : Object.assign({}, d);
            o.onload = (r) => resolve(r);
            o.onerror = (e) => reject(e || { error: 'not_succeeded' });
            o.ontimeout = () => reject({ error: 'not_succeeded', details: 'timeout' });
            try {
              g.GM_download(o);
            } catch (e) {
              reject({ error: String(e) });
            }
          }),
        notification: (d) =>
          new Promise((resolve) => {
            try {
              g.GM_notification(d);
            } catch (e) {
              console.error(e);
            }
            resolve();
          }),
        openInTab: (u, o) => Promise.resolve(g.GM_openInTab(u, o)),
        setClipboard: (d, i) => Promise.resolve(g.GM_setClipboard(d, i)),
        registerMenuCommand: (n, fn, o) => Promise.resolve(g.GM_registerMenuCommand(n, fn, o)),
        unregisterMenuCommand: (id) => Promise.resolve(g.GM_unregisterMenuCommand(id)),
        addStyle: (css) => Promise.resolve(g.GM_addStyle(css)),
        addElement: (a, b, c) => Promise.resolve(g.GM_addElement(a, b, c)),
        getResourceText: (n) => Promise.resolve(g.GM_getResourceText(n)),
        getResourceUrl: (n, blob) => Promise.resolve(g.GM_getResourceURL(n, blob)),
        getTab: () => new Promise((resolve) => g.GM_getTab(resolve)),
        saveTab: (o) => new Promise((resolve) => g.GM_saveTab(o, resolve)),
        getTabs: () => new Promise((resolve) => g.GM_getTabs(resolve)),
        cookie: (action, d) =>
          new Promise((resolve, reject) => {
            g.GM_cookie(action, d, (cookies, err) => (err ? reject(err) : resolve(cookies)));
          }),
        log: (m, l) => g.GM_log(m, l),
      };
      g.GM = G4;

      apis[id] = g;
      current = id;
      lastGood = id;
      // Scripts call the bare names, as they would under a manager. Each one goes
      // to the script that is running now, so two scripts on one page never write
      // into each other's storage.
      for (const k of Object.keys(g)) {
        if (k === 'GM_info' || k === 'unsafeWindow' || k === 'GM') continue;
        if (k in window) continue;
        if (typeof g[k] !== 'function') continue;
        const name = k;
        window[name] = function () {
          const a = apis[current] || apis[lastGood];
          const fn = a && a[name];
          if (typeof fn === 'function') return fn.apply(a, arguments);
        };
      }
      if (!('GM' in window)) {
        window.GM = G4;
      }
      return g;
    },
  };

  // Everyone listening for this key on this page, whoever asked.
  function fire(storage, k, oldV, newV, remote) {
    const list = listeners[storage + '\u0000' + String(k)] || [];
    for (const l of list.slice()) {
      try {
        l.fn(String(k), oldV, newV, remote);
      } catch (e) {
        console.error(e);
      }
    }
  }
})();
