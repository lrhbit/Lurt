// Runs once in a page, when you ask for its simplified view. It decides whether this page
// is an article at all, and if it is, copies that article, cleans it and hands it to Lurt,
// which builds a page of its own from it. This never changes what you are looking at.
//
// Reading is the easy half. The hard half is telling an article from an application that
// happens to be full of text: a chat log, a mail thread, a document editor. Three passes:
//
//   1. the candidate body, scored: markup that names it a content region, prose-shaped
//      blocks, and what an article does not carry (action buttons, stamps, avatars);
//   2. the page as a whole, scored: a composer, a live region, control chrome, a scrolling
//      view inside an app shell - the things a reading page never has;
//   3. the cleaned text, checked: enough of it, mostly prose, not mostly links.
//
// A candidate the page marks as an article (or an `og:type=article`) skips pass 2, so an
// article served inside an application - a 公众号 piece, a published Notion page - still
// reads, while a chat log, which carries no such mark, does not.
(() => {
  try {
    const ipc = window.ipc;
    if (!ipc || !ipc.postMessage) return;
    const send = (m) => { try { ipc.postMessage(JSON.stringify(m)); } catch (_) {} };

    // The most one article may send back; Lurt keeps what fits.
    const CLIP = 1400000;
    // A box holding at least this much text is worth calling an article.
    const ARTICLE = 250;
    // Found by scoring rather than by its markup, a box needs this much to convince.
    const LONG = 400;
    // Below this, after cleaning, there is nothing left worth reading on its own page.
    const SHORT = 150;
    // What a candidate body must score to be treated as the article (see `score`).
    const BODY = 4;
    // What the page must score to be treated as an application (see `appScore`).
    const APP = 5;

    const text = (el) => (el.textContent || '').replace(/\s+/g, ' ').trim();
    // Script and style text is not reading matter, and some pages carry most of their
    // bytes in it, so a container is measured without them.
    const len = (el) => {
      if (!el.querySelector || !el.querySelector('script,style')) return (el.textContent || '').trim().length;
      const c = el.cloneNode(true);
      for (const s of c.querySelectorAll('script,style')) s.remove();
      return (c.textContent || '').trim().length;
    };
    // Chinese, Japanese and Korean prose packs a paragraph into fewer characters than a
    // Latin one, so the length that reads like prose is lower when the text is dense.
    const dense = (el) => {
      const t = text(el).slice(0, 3000);
      if (!t) return false;
      const han = t.match(/[\u3400-\u9fff\u3040-\u30ff\uac00-\ud7af]/g);
      return (han ? han.length : 0) / t.length > 0.4;
    };
    const mid = (ns) => {
      const v = ns.filter((n) => n > 0).sort((a, b) => a - b);
      return v.length ? v[v.length >> 1] : 0;
    };
    // A box's prose: paragraphs where a site uses them, and where it does not, the lines
    // its own <br>s break - novel chapters and older pages are written that way.
    const shape = (el) => {
      const ps = Array.from(el.querySelectorAll('p,pre,blockquote'));
      const lens = ps.map(len);
      const brs = el.getElementsByTagName('br').length;
      const total = len(el);
      const median = lens.length >= 3 ? mid(lens) : brs ? Math.round(total / (brs + 1)) : 0;
      let blocks = Math.max(lens.length, brs);
      // One unbroken wall of text is prose too, read as a single long block.
      if (!blocks && total >= 600) blocks = 1;
      return { ps, brs, total, median, blocks };
    };
    const abs = (u) => { try { return new URL(u, location.href).href; } catch (_) { return ''; } };
    const meta = (sel) => { const el = document.querySelector(sel); return el ? (el.getAttribute('content') || '').trim() : ''; };
    const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]));

    const title = meta('meta[property="og:title"]') || meta('meta[name="twitter:title"]') || (document.title || '').trim();
    const site = meta('meta[property="og:site_name"]') || location.hostname.replace(/^www\./, '');

    // ---- what an article does not have ---------------------------------------------
    // Stamps: a chat turn and a comment are dated; an article is dated once, at the top.
    const stamps = (el) => {
      const t = text(el);
      const m = t.match(/\b\d{1,2}:\d{2}\b/g);
      return el.querySelectorAll('time').length + (m ? m.length : 0);
    };
    // A row of tiny pictures is avatars, not illustrations.
    const small = (el) => {
      let n = 0;
      for (const i of el.querySelectorAll('img')) {
        const w = parseInt(i.getAttribute('width') || '0', 10);
        if (w > 0 && w <= 48) n += 1;
      }
      return n;
    };
    // A titled section: a heading inside the box, or one just before it.
    const headingBefore = (el) => {
      if (el.querySelector('h1,h2')) return true;
      let n = el;
      for (let up = 0; n && up < 3; up += 1, n = n.parentElement) {
        let prev = n.previousElementSibling;
        for (let step = 0; prev && step < 3; step += 1, prev = prev.previousElementSibling) {
          if (/^H[12]$/.test(prev.tagName)) return true;
          if (prev.querySelector && prev.querySelector('h1,h2')) return true;
        }
      }
      return false;
    };
    // Every control the browser can tab to, or type into.
    const CONTROLS = 'button,[role="button"],input,select,textarea,[contenteditable="true"],[tabindex]:not([tabindex="-1"])';
    // One element that scrolls on its own inside an app shell is a view, not a document.
    const scroller = (el) => {
      for (let n = el; n && n !== document.body; n = n.parentElement) {
        const s = getComputedStyle(n);
        if (/(auto|scroll)/.test(s.overflowY) && n.clientHeight > 200 && n.scrollHeight >= n.clientHeight * 2) return true;
      }
      return false;
    };

    // ---- pass 2: is this page an application? ---------------------------------------
    const appScore = (el) => {
      let s = 0;
      // A composer is a sign of an application: you write here. On its own it is not
      // enough - plenty of articles put a comment box at the foot.
      if (document.querySelector('[contenteditable="true"],[role="textbox"],textarea')) s += 2;
      if (document.querySelectorAll(CONTROLS).length >= 40) s += 2;
      let live = 0;
      for (const q of ['[role="log"]', '[role="feed"]', '[aria-live]', '[role="listbox"]']) live += document.querySelectorAll(q).length;
      if (live >= 2) s += 2;
      // A page that puts buttons on its paragraphs is doing something other than reading.
      if (el.querySelectorAll('button,[role="button"]').length >= 15) s += 2;
      if (small(el) >= 3) s += 1;
      if (stamps(el) >= 8) s += 1;
      if (document.querySelector('#app,#root,[data-reactroot]') && scroller(el)) s += 2;
      return s;
    };

    // The page itself says so: markup no application carries by accident.
    const semantic = (el) => {
      if (el.closest('article,[itemprop="articleBody"]')) return true;
      if ((meta('meta[property="og:type"]') || '').toLowerCase() === 'article') return true;
      for (const s of document.querySelectorAll('script[type="application/ld+json"]')) {
        if (/"@type"\s*:\s*"(Article|NewsArticle|BlogPosting|TechArticle|Report)"/.test((s.textContent || '').slice(0, 20000))) return true;
      }
      return false;
    };

    // ---- pass 1: is this box the article? -------------------------------------------
    const score = (el, strong, sem) => {
      let s = 0;
      const sh = shape(el);
      // What counts as a paragraph, and as prose, in this script.
      const para = dense(el) ? 40 : 60;
      const prose = dense(el) ? 34 : 45;
      // The page said outright that this is an article: believe it, and let the shape of
      // the prose decide the rest.
      if (sem) s += 2;
      // A box named as a content region, or prose shaped like one: paragraphs of some
      // length, or lines the box breaks itself.
      if (strong) s += 3;
      else if (sh.ps.length >= 4 && sh.median >= para) s += 2;
      else if (sh.brs >= 6 && sh.median >= 12) s += 2;
      else if (sh.blocks === 1) s += 2;
      if (headingBefore(el)) s += 1;
      if (sh.blocks >= 2) s += 1;
      if (sh.median >= prose) s += 1;
      if (sh.total >= (document.body.textContent || '').length * 0.25) s += 1;
      // Not \b: "book_9887950" is a chapter, and "_" would break a word boundary.
      if (/\/(article|post|news|story|blog|docs|wiki|detail|chapter|book|read|novel|txt)/i.test(location.pathname)) s += 1;
      // Against: buttons on the prose, stamps, an avatar wall, a column of short rows.
      if (el.querySelectorAll('button,[role="button"]').length >= 10) s -= 3;
      if (stamps(el) >= 8) s -= 1;
      if (small(el) >= 3) s -= 1;
      // Rows, not line breaks: a chapter broken by <br> is one column of prose, not a
      // list of short messages.
      // Paragraphs, lists and pictures are the article itself; only the other children
      // could be a column of short rows.
      const kids = Array.from(el.children)
        .filter((k) => !/^(BR|HR|P|PRE|BLOCKQUOTE|LI|UL|OL|DL|IMG|FIGURE|TABLE|H[1-6])$/.test(k.tagName))
        .map(len);
      if (kids.length >= 20 && mid(kids) < 120) s -= 2;
      return s;
    };

    // Containers a site names for its article, and the vaguer ones it names for a page.
    const STRONG = ['article', '[itemprop="articleBody"]', '.post-content', '.post-body', '.article-body',
      '.article-content', '.markdown-body', '.entry-content', '.rich_media_content', '#js_content'];
    const WEAK = ['main', '[role="main"]'];

    const pick = () => {
      for (const sel of STRONG) {
        let el = null;
        try { el = document.querySelector(sel); } catch (_) { continue; }
        if (el && len(el) > ARTICLE) return { el, strong: true };
      }
      for (const sel of WEAK) {
        let el = null;
        try { el = document.querySelector(sel); } catch (_) { continue; }
        if (el && len(el) > ARTICLE) return { el, strong: false };
      }
      // Nothing named: credit paragraph text to the boxes it sits in, a little less for
      // every level up. The article is where the most of it collects.
      const sc = new Map();
      let seen = 0;
      for (const p of document.querySelectorAll('p, pre, blockquote, td')) {
        if (++seen > 5000) break;
        const l = len(p);
        if (l < 40) continue;
        let node = p.parentElement;
        let depth = 0;
        while (node && depth < 4) {
          sc.set(node, (sc.get(node) || 0) + l * (1 - depth * 0.2));
          node = node.parentElement;
          depth += 1;
        }
      }
      // The same credit for boxes that write their prose in lines, not paragraphs.
      let n = 0;
      for (const el of document.querySelectorAll('div,section,article,td,dd')) {
        if (++n > 4000) break;
        let chars = 0;
        let brs = 0;
        for (const node of el.childNodes) {
          if (node.nodeType === 3) chars += (node.nodeValue || '').length;
          else if (node.nodeName === 'BR') brs += 1;
        }
        if (chars < 150 || (brs < 4 && chars < 400)) continue;
        let node = el;
        let depth = 0;
        while (node && depth < 4) {
          sc.set(node, (sc.get(node) || 0) + chars * (1 - depth * 0.2));
          node = node.parentElement;
          depth += 1;
        }
      }
      let box = null;
      let top = 0;
      for (const [el, worth] of sc) {
        const total = len(el) || 1;
        let links = 0;
        for (const a of el.querySelectorAll('a')) links += len(a);
        // A box that is mostly links is a menu, not an article.
        const v = worth * (1 - Math.min(links / total, 1) * 0.85);
        if (v > top) {
          top = v;
          box = el;
        }
      }
      // Prose is a run of paragraphs, not one stray line among links.
      if (!box || len(box) < LONG) return null;
      // A run of paragraphs, or a run of lines: either is prose.
      return shape(box).blocks >= 2 || (shape(box).blocks === 1 && len(box) >= 600) ? { el: box, strong: false } : null;
    };

    const DROP = 'script,style,noscript,link,meta,iframe,object,embed,canvas,svg,video,audio,form,input,button,select,textarea,nav,aside,footer,header,menu,dialog,[role="navigation"],[role="banner"],[role="complementary"],[role="dialog"],[aria-modal="true"]';
    const JUNK = /(^|[-_ ])(share|sharing|social|related|recommend|comment|advert|ads|banner|promo|subscribe|newsletter|cookie|consent|popup|modal|sidebar|breadcrumb|pager|pagination|toolbar|breadcrumbs|book_?list|tuijian)([-_ ]|$)/i;

    const clean = (root) => {
      const c = root.cloneNode(true);
      for (const el of c.querySelectorAll(DROP)) el.remove();
      // A box named for a widget: small ones are always noise, and a big one only when
      // it is mostly links - a "more like this" list, not the article's own paragraphs.
      const share = (el) => {
        const t = len(el);
        if (!t) return 0;
        let links = 0;
        for (const a of el.querySelectorAll('a')) links += len(a);
        return links / t;
      };
      for (const el of Array.from(c.querySelectorAll('[class],[id]'))) {
        if (!JUNK.test((el.getAttribute('class') || '') + ' ' + (el.id || ''))) continue;
        if (len(el) < 300 || share(el) > 0.5) el.remove();
      }
      // A block that is mostly links is navigation that happened to sit in the article:
      // the "more like this" list at the foot of a chapter, a tag cloud, a share bar.
      for (const el of Array.from(c.querySelectorAll('div,section,ul,ol,li,p,dl,table'))) {
        const t = len(el);
        if (t < 80) continue;
        let links = 0;
        for (const a of el.querySelectorAll('a')) links += len(a);
        if (links / t > 0.6) el.remove();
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

    // ---- pass 3: is what came out worth reading on its own? -------------------------
    const article = (el) => {
      const c = clean(el);
      const words = text(c);
      if (words.length < SHORT) return '';
      let links = 0;
      for (const a of c.querySelectorAll('a')) links += text(a).length;
      // An article is prose that happens to hold links, not a page of links.
      if (links / Math.max(1, words.length) > 0.35) return '';
      // With no blocks at all, a long unbroken run of text still reads.
      if (c.querySelectorAll('p,pre,blockquote,li').length < 1 && c.getElementsByTagName('br').length < 4
        && words.length < 600) return '';
      let html = c.innerHTML || '';
      if (html.length > CLIP) {
        // Too big to carry: the words alone still read fine in the template.
        html = words
          .split(/(?<=[.!?。！？])\s+/)
          .filter((s) => s.trim())
          .map((s) => '<p>' + esc(s) + '</p>')
          .join('');
      }
      return html;
    };

    const found = pick();
    let html = '';
    if (found) {
      // An article inside an application is still an article; a chat inside one is not.
      const sem = semantic(found.el);
      if (sem || appScore(found.el) < APP) {
        if (score(found.el, found.strong, sem) >= BODY) html = article(found.el);
      }
    }

    const base = { title, site, url: location.href };
    if (html) send({ ...base, t: 'reader', k: 'article', body: html });
    else send({ ...base, t: 'reader', k: 'none' });
  } catch (e) {
    try { window.ipc.postMessage(JSON.stringify({ t: 'reader', k: 'none' })); } catch (_) {}
  }
})();
