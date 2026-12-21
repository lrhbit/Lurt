// Runs once in a page, when you ask for its simplified view. It reads the page and
// nothing else: the document is copied, cleaned and handed to Lurt, which builds a page
// of its own from it. This never changes what you are looking at.
(() => {
  try {
    const ipc = window.ipc;
    if (!ipc || !ipc.postMessage) return;
    const send = (m) => { try { ipc.postMessage(JSON.stringify(m)); } catch (_) {} };

    // The most one page may send back; Lurt keeps what fits.
    const CLIP = 1400000;
    // A text box is a better guess at the article than the whole page when the page
    // has at least this much text in it.
    const ARTICLE = 900;
    const MINIMAL = 250;

    const text = (el) => (el.textContent || '').replace(/\s+/g, ' ').trim();
    // Script and style text is not reading matter, and some pages carry most of their
    // bytes in it, so a container is measured without them.
    const len = (el) => {
      if (!el.querySelector || !el.querySelector('script,style')) return (el.textContent || '').trim().length;
      const c = el.cloneNode(true);
      for (const s of c.querySelectorAll('script,style')) s.remove();
      return (c.textContent || '').trim().length;
    };
    const abs = (u) => { try { return new URL(u, location.href).href; } catch (_) { return ''; } };
    const meta = (sel) => { const el = document.querySelector(sel); return el ? (el.getAttribute('content') || '').trim() : ''; };
    const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]));

    const title = meta('meta[property="og:title"]') || meta('meta[name="twitter:title"]') || (document.title || '').trim();
    const site = meta('meta[property="og:site_name"]') || location.hostname.replace(/^www\./, '');

    // ---- what kind of video is here, if any -------------------------------------
    // Only properties that cost nothing to read: src, duration, readyState, mediaKeys.
    // Reading a size or a position here would force the page to lay itself out again.
    const vids = Array.from(document.querySelectorAll('video'));
    const rank = (v) => (v.duration > 0 ? Math.min(v.duration, 7200) : 0) + (v.currentSrc || v.src ? 8 : 0) + (v.readyState >= 2 ? 4 : 0);
    const best = vids.length ? vids.slice().sort((a, b) => rank(b) - rank(a))[0] : null;
    const vsrc = best ? (best.currentSrc || best.src || '') : '';
    const locked = !!best && !!(best.mediaKeys || /^blob:/i.test(vsrc) || (!vsrc && vids.length));
    const direct = !locked && /^https?:/i.test(vsrc) ? vsrc : '';

    // A player the site already put in a frame of its own can simply be kept.
    let framed = '';
    for (const f of document.querySelectorAll('iframe')) {
      const s = f.src || f.getAttribute('data-src') || '';
      if (/^https:\/\/(www\.)?(youtube\.com\/embed|youtube-nocookie\.com\/embed|player\.bilibili\.com|player\.vimeo\.com|player\.twitch\.tv|v\.qq\.com\/txp\/iframe|player\.youku\.com)/i.test(s)) {
        framed = s;
        break;
      }
    }

    // ---- the article -------------------------------------------------------------
    const pick = () => {
      const marked = ['article', 'main', '[role="main"]', '[itemprop="articleBody"]', '.post-content', '.post-body',
        '.article-body', '.article-content', '.markdown-body', '.entry-content', '.rich_media_content', '#js_content'];
      for (const sel of marked) {
        let el = null;
        try { el = document.querySelector(sel); } catch (_) { continue; }
        if (el && len(el) > MINIMAL) return el;
      }
      // Paragraph text, credited to the boxes it sits in, a little less for every level
      // up: the article is where the most of it collects.
      const score = new Map();
      let seen = 0;
      for (const p of document.querySelectorAll('p, pre, blockquote, td')) {
        if (++seen > 5000) break;
        const l = len(p);
        if (l < 40) continue;
        let node = p.parentElement;
        let depth = 0;
        while (node && depth < 4) {
          score.set(node, (score.get(node) || 0) + l * (1 - depth * 0.2));
          node = node.parentElement;
          depth += 1;
        }
      }
      let bestBox = null;
      let top = 0;
      for (const [el, sc] of score) {
        const total = len(el) || 1;
        let links = 0;
        for (const a of el.querySelectorAll('a')) links += len(a);
        // A box that is mostly links is a menu, not an article.
        const worth = sc * (1 - Math.min(links / total, 1) * 0.85);
        if (worth > top) {
          top = worth;
          bestBox = el;
        }
      }
      return bestBox || document.body;
    };

    const DROP = 'script,style,noscript,link,meta,iframe,object,embed,canvas,svg,video,audio,form,input,button,select,textarea,nav,aside,footer,header,menu,dialog,[role="navigation"],[role="banner"],[role="complementary"],[role="dialog"],[aria-modal="true"]';
    const JUNK = /(^|[-_ ])(share|sharing|social|related|recommend|comment|advert|ads|banner|promo|subscribe|newsletter|cookie|consent|popup|modal|sidebar|breadcrumb|pager|pagination|toolbar|breadcrumbs)([-_ ]|$)/i;

    const clean = (root) => {
      const c = root.cloneNode(true);
      for (const el of c.querySelectorAll(DROP)) el.remove();
      for (const el of Array.from(c.querySelectorAll('[class],[id]'))) {
        // Only small boxes: a real article can carry a class that happens to say "ad".
        if (JUNK.test((el.getAttribute('class') || '') + ' ' + (el.id || '')) && len(el) < 300) el.remove();
      }
      for (const img of Array.from(c.querySelectorAll('img'))) {
        const alt = img.getAttribute('alt') || '';
        let s = img.getAttribute('src') || '';
        if (!s || /^(data|blob):/i.test(s)) {
          s = img.getAttribute('data-src') || img.getAttribute('data-original') || img.getAttribute('data-lazy-src')
            || img.getAttribute('data-actualsrc') || img.getAttribute('data-echo') || img.getAttribute('data-original-src') || '';
        }
        const href = s ? abs(s) : '';
        if (!href || !/^https?:/i.test(href)) {
          img.remove();
          continue;
        }
        for (const at of Array.from(img.attributes)) img.removeAttribute(at.name);
        img.setAttribute('src', href);
        if (alt) img.setAttribute('alt', alt);
        img.setAttribute('loading', 'lazy');
        img.setAttribute('referrerpolicy', 'no-referrer');
      }
      for (const a of Array.from(c.querySelectorAll('a'))) {
        const href = abs(a.getAttribute('href') || '');
        for (const at of Array.from(a.attributes)) a.removeAttribute(at.name);
        if (/^https?:/i.test(href)) {
          a.setAttribute('href', href);
          a.setAttribute('target', '_top');
          a.setAttribute('rel', 'noreferrer noopener');
        }
      }
      // Nothing left in a box means the box is noise.
      for (const el of Array.from(c.querySelectorAll('div,section,span,p,ul,ol'))) {
        if (!text(el) && !el.querySelector('img,video,iframe,br,hr')) el.remove();
      }
      return c;
    };

    const article = () => {
      const root = pick();
      if (!root) return '';
      const body = len(root);
      if (body < MINIMAL) return '';
      const c = clean(root);
      let html = c.innerHTML || '';
      if (html.length > CLIP) {
        // Too big to carry: the words alone still read fine in the template.
        html = text(c)
          .split(/(?<=[.!?。！？])\s+/)
          .filter((s) => s.trim())
          .map((s) => '<p>' + esc(s) + '</p>')
          .join('');
      }
      return html;
    };

    // ---- the whole page ---------------------------------------------------------
    // For a page with no reading matter and no video that could be carried: keep the
    // page's own shape and its stylesheets, drop everything that would run, and show it
    // as a page of Lurt's own. The site's scripts, its event listeners and its JavaScript
    // heap stay behind with the document.
    const SNAP = 4000000;
    const snapshot = () => {
      const root = document.documentElement.cloneNode(true);
      const gone = 'script,noscript,base,meta[http-equiv="refresh" i],link[rel="preload"],'
        + 'link[rel="modulepreload"],link[rel="prefetch"],link[rel="dns-prefetch"],link[rel="preconnect"]';
      for (const el of root.querySelectorAll(gone)) el.remove();
      // A stylesheet by address still works: a link is not a cross-origin read, and the
      // rules inside resolve their own relative addresses against the stylesheet.
      for (const el of root.querySelectorAll('link[href]')) {
        const h = abs(el.getAttribute('href') || '');
        if (h) el.setAttribute('href', h); else el.remove();
      }
      // A player fed in pieces has nothing to play here, so it would be an empty box.
      for (const el of root.querySelectorAll('video,audio')) el.remove();
      for (const img of Array.from(root.querySelectorAll('img'))) {
        let s = img.getAttribute('src') || '';
        if (!s || /^(data|blob):/i.test(s)) {
          s = img.getAttribute('data-src') || img.getAttribute('data-original') || img.getAttribute('data-lazy-src')
            || img.getAttribute('data-actualsrc') || img.getAttribute('data-echo') || '';
        }
        const h = /^data:/i.test(s) ? s : abs(s);
        if (h) img.setAttribute('src', h); else img.remove();
        for (const at of ['srcset', 'sizes', 'loading', 'decoding']) img.removeAttribute(at);
      }
      for (const el of root.querySelectorAll('[src]')) {
        const s = el.getAttribute('src') || '';
        if (!s || /^(data|blob|about):/i.test(s)) continue;
        const h = abs(s);
        if (h) el.setAttribute('src', h);
      }
      for (const el of root.querySelectorAll('[href]')) {
        const h = abs(el.getAttribute('href') || '');
        if (h) el.setAttribute('href', h);
      }
      for (const el of root.querySelectorAll('[action]')) {
        const h = abs(el.getAttribute('action') || '');
        if (h) el.setAttribute('action', h);
      }
      // A page laid out in quirks mode would be laid out again in the other one.
      const doctype = document.compatMode === 'BackCompat' ? '' : '<!doctype html>';
      const page = doctype + root.outerHTML;
      return page.length > SNAP ? '' : page;
    };

    const html = article();
    const have = html.replace(/<[^>]*>/g, '').trim().length;

    // ---- which view fits ---------------------------------------------------------
    // Every page gets one: an article, a player, or the page as it stands.
    const base = { title, site, url: location.href };
    if (have >= ARTICLE || (have >= MINIMAL && !direct && !framed && !locked)) {
      send({ ...base, t: 'reader', k: 'article', body: html });
    } else if (direct) {
      send({ ...base, t: 'reader', k: 'video', video: direct, body: html });
    } else if (framed) {
      send({ ...base, t: 'reader', k: 'video', video: framed, body: html });
    } else if (locked) {
      // A player fed in pieces cannot be carried, but the site may still have an embed
      // for this page; that is Lurt's call. Failing that, only the player is kept where
      // it is.
      send({ ...base, t: 'reader', k: 'video', video: '' });
    } else {
      const page = snapshot();
      if (page) send({ ...base, t: 'reader', k: 'snapshot', body: page });
      else send({ ...base, t: 'reader', k: 'none' });
    }
  } catch (e) {
    try { window.ipc.postMessage(JSON.stringify({ t: 'reader', k: 'none' })); } catch (_) {}
  }
})();
