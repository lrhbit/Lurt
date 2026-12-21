// Runs once in a page, when you ask for its simplified view. It looks for an article and
// nothing else: the article is copied, cleaned and handed to Lurt, which builds a page of
// its own from it. This never changes what you are looking at.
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
    const LONG = 600;
    // Below this, after cleaning, there is nothing left worth reading on its own page.
    const SHORT = 400;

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

    // ---- the article -------------------------------------------------------------
    // It is here when the page marks it as such, or when one box holds the most
    // paragraph text on the page by a wide margin. Anything else is not an article.
    const pick = () => {
      const marked = ['article', 'main', '[role="main"]', '[itemprop="articleBody"]', '.post-content', '.post-body',
        '.article-body', '.article-content', '.markdown-body', '.entry-content', '.rich_media_content', '#js_content'];
      for (const sel of marked) {
        let el = null;
        try { el = document.querySelector(sel); } catch (_) { continue; }
        if (el && len(el) > ARTICLE) return { el, marked: true };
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
      // Prose is a run of paragraphs, not one stray line in a list of links.
      if (!bestBox || len(bestBox) < LONG) return null;
      const blocks = bestBox.querySelectorAll('p, pre, blockquote').length;
      return blocks >= 3 ? { el: bestBox, marked: false } : null;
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
      const found = pick();
      if (!found) return '';
      const c = clean(found.el);
      let html = c.innerHTML || '';
      // Read the text once: it decides whether this is worth a page of its own.
      const words = text(c);
      if (words.length < SHORT) return '';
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

    const html = article();
    const base = { title, site, url: location.href };
    // Article pages get the view; everything else is told so, rather than carried over.
    if (html) send({ ...base, t: 'reader', k: 'article', body: html });
    else send({ ...base, t: 'reader', k: 'none' });
  } catch (e) {
    try { window.ipc.postMessage(JSON.stringify({ t: 'reader', k: 'none' })); } catch (_) {}
  }
})();
