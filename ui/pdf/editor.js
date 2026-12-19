// Lurt's PDF editor: pages drawn by PDF.js, your marks on an SVG layer over each,
// and "Save a copy" writes them into a new PDF with pdf-lib.
import * as pdfjs from './pdf.min.mjs';

pdfjs.GlobalWorkerOptions.workerSrc = './pdf.worker.min.mjs';

const $ = (s) => document.querySelector(s);
// ---- language ---------------------------------------------------------------
// Lurt opens this page with ?lang=zh when the browser UI is Chinese. Every word
// on this page comes from the two blocks below, so nothing is left in English.
const ZH = new URLSearchParams(location.search).get('lang') === 'zh';
const WORDS = {
  'Edit PDF': '编辑 PDF',
  'Save a copy': '另存一份',
  'Save a copy (Ctrl+S)': '另存一份（Ctrl+S）',
  'Pen (P)': '画笔（P）',
  'Highlighter (H)': '荧光笔（H）',
  'Text (T)': '文字（T）',
  'Eraser (E)': '橡皮（E）',
  'Small': '小',
  'Medium': '中',
  'Large': '大',
  'Undo (Ctrl+Z)': '撤销（Ctrl+Z）',
  'Redo (Ctrl+Y)': '重做（Ctrl+Y）',
  'Zoom out (Ctrl -)': '缩小（Ctrl -）',
  'Zoom in (Ctrl +)': '放大（Ctrl +）',
  'Choose the PDF file': '选择 PDF 文件',
  'Opening…': '正在打开…',
  'This PDF needs a password. Lurt can’t edit protected files.': '这个 PDF 需要密码，受保护的文件 Lurt 改不了。',
  'Couldn’t open this PDF: ': '打不开这个 PDF：',
  'Couldn’t fetch this PDF. If the site needs you to sign in, download it first, then choose it here.':
    '取不到这个 PDF。如果网站要登录，先把它下载下来，再在这里选它。',
  'This PDF is protected, so edits can’t be saved into it.': '这个 PDF 是受保护的，改动存不进去。',
  'Couldn’t save: ': '保存失败：',
  'Saved to your downloads': '已保存到“下载”文件夹',
};
const t = (s) => (ZH ? WORDS[s] ?? s : s);
function translateDom() {
  if (!ZH) return;
  document.documentElement.lang = 'zh-CN';
  document.title = '编辑 PDF';
  for (const el of document.querySelectorAll('[title]')) {
    const w = WORDS[el.getAttribute('title')];
    if (w) el.setAttribute('title', w);
  }
  const save = $('#save');
  save.textContent = t('Save a copy');
  const msg = $('#message');
  if (WORDS[msg.textContent.trim()]) msg.textContent = t(msg.textContent.trim());
  const lab = $('#choose');
  for (const n of lab.childNodes) if (n.nodeType === 3 && n.textContent.trim()) n.textContent = '选择 PDF 文件';
}
translateDom();


const NS = 'http://www.w3.org/2000/svg';
const COLORS = ['#111111', '#e5383b', '#1d6fe0', '#1a9c4b', '#f77f00', '#8b3fd9', '#ffd60a'];
const WIDTHS = { pen: [1.2, 2.4, 5], marker: [8, 14, 24] };
const FONTS = [11, 16, 24];
const LINE = 1.25;

let tool = 'pen';
let size = 1;
// The highlighter keeps its own color: it starts yellow, the others black.
const color = { pen: COLORS[0], marker: COLORS[6], text: COLORS[0] };
let bytes = null; // the PDF as opened
let saidPassword = false;
let name = 'document.pdf';
let zoom = 1;
const pages = []; // { page, view, el, svg, canvas, items, drawn, task }
const undone = [];
const done = [];
let version = 0;
let savedVersion = 0;
let savingVersion = 0;

const say = (text) => { $('#message').textContent = t(text); };
const post = (m) => { try { window.ipc.postMessage(JSON.stringify(m)); } catch (_) {} };

// ---- opening ----------------------------------------------------------------

async function open(data, fileName) {
  bytes = data;
  name = fileName || name;
  document.title = (ZH ? '编辑 · ' : 'Edit · ') + name;
  say('Opening…');
  let doc;
  try {
    const task = pdfjs.getDocument({ data: bytes.slice(), wasmUrl: './', isEvalSupported: false });
    task.onPassword = () => { task.destroy(); saidPassword = true; say('This PDF needs a password. Lurt can’t edit protected files.'); };
    doc = await task.promise;
  } catch (e) {
    if (!saidPassword) say(t('Couldn’t open this PDF: ') + e.message);
    return;
  }
  for (let n = 1; n <= doc.numPages; n++) {
    const page = await doc.getPage(n);
    const view = page.getViewport({ scale: 1 });
    const el = document.createElement('div');
    el.className = 'page';
    const canvas = document.createElement('canvas');
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('viewBox', `0 0 ${view.width} ${view.height}`);
    el.append(canvas, svg);
    const p = { page, view, el, svg, canvas, items: [], drawn: 0, task: null };
    pages.push(p);
    bind(p);
    $('#pages').append(el);
    if (n === 1) {
      // Start with the page filling a comfortable width.
      zoom = Math.min(1.6, Math.max(0.5, ($('#pages').clientWidth - 60) / view.width));
    }
    sizePage(p);
    watch.observe(el);
  }
  showZoom();
  say('');
}

// Only pages near the screen hold a rendered picture.
const near = new Set();
const watch = new IntersectionObserver((entries) => {
  for (const e of entries) {
    const p = pages.find((x) => x.el === e.target);
    if (!p) continue;
    if (e.isIntersecting) { near.add(p); render(p); }
    else { near.delete(p); p.task?.cancel(); p.canvas.width = p.canvas.height = 0; p.drawn = 0; }
  }
}, { root: $('#pages'), rootMargin: '600px' });

async function render(p) {
  // Capped so a huge page at high zoom doesn't run out of memory.
  const want = Math.min(zoom * devicePixelRatio, Math.sqrt(16e6 / (p.view.width * p.view.height)));
  if (p.drawn === want) return;
  p.drawn = want;
  p.task?.cancel();
  const viewport = p.page.getViewport({ scale: want });
  // Drawn aside and swapped in, so zooming doesn't flash white.
  const next = document.createElement('canvas');
  next.width = Math.ceil(viewport.width);
  next.height = Math.ceil(viewport.height);
  p.task = p.page.render({ canvas: next, viewport });
  try { await p.task.promise; } catch (_) { return; }
  p.canvas.replaceWith(next);
  p.canvas = next;
}

function sizePage(p) {
  p.el.style.width = p.view.width * zoom + 'px';
  p.el.style.height = p.view.height * zoom + 'px';
}

function showZoom() { $('#zoom').textContent = Math.round(zoom * 100) + '%'; }

let zoomT;
function setZoom(z) {
  commitText();
  z = Math.min(4, Math.max(0.25, z));
  if (z === zoom) return;
  const box = $('#pages');
  const at = (box.scrollTop + box.clientHeight / 2) / box.scrollHeight;
  zoom = z;
  pages.forEach(sizePage);
  box.scrollTop = at * box.scrollHeight - box.clientHeight / 2;
  showZoom();
  clearTimeout(zoomT);
  zoomT = setTimeout(() => near.forEach(render), 150);
}

// ---- marks ------------------------------------------------------------------

/** A smooth path through the points; `map` turns page coordinates into output ones. */
function pathOf(points, map = (x, y) => [x, y]) {
  const q = points.map(([x, y]) => map(x, y).map((n) => +n.toFixed(2)));
  let d = `M ${q[0][0]} ${q[0][1]}`;
  if (q.length === 1) return d + ` L ${q[0][0] + 0.01} ${q[0][1]}`;
  for (let i = 1; i < q.length - 1; i++) {
    d += ` Q ${q[i][0]} ${q[i][1]} ${(q[i][0] + q[i + 1][0]) / 2} ${(q[i][1] + q[i + 1][1]) / 2}`;
  }
  const end = q[q.length - 1];
  return d + ` L ${end[0]} ${end[1]}`;
}

function draw(item) {
  if (item.kind === 'text') {
    const t = document.createElementNS(NS, 'text');
    t.setAttribute('font-size', item.size);
    t.setAttribute('fill', item.color);
    item.text.split('\n').forEach((line, i) => {
      const s = document.createElementNS(NS, 'tspan');
      s.setAttribute('x', item.x);
      s.setAttribute('y', item.y + item.size * (0.98 + i * LINE));
      s.textContent = line || ' ';
      t.append(s);
    });
    return t;
  }
  const path = document.createElementNS(NS, 'path');
  path.setAttribute('d', pathOf(item.points));
  path.setAttribute('stroke', item.color);
  path.setAttribute('stroke-width', item.width);
  if (item.kind === 'marker') { path.setAttribute('class', 'marker'); path.setAttribute('stroke-opacity', '0.45'); }
  return path;
}

function add(p, item) {
  item.el = draw(item);
  p.items.push(item);
  p.svg.append(item.el);
}

function remove(p, item) {
  p.items.splice(p.items.indexOf(item), 1);
  item.el.remove();
}

// Every change is a list of steps, each adding or removing one mark, so undo and
// redo replay it backwards or forwards.
function apply(change, forward) {
  const steps = forward ? change : [...change].reverse();
  for (const s of steps) {
    if (s.add === forward) add(s.p, s.item); else remove(s.p, s.item);
  }
}

function commit(change) {
  done.push(change);
  undone.length = 0;
  changed(++version);
}

function step(from, to, forward) {
  commitText();
  const change = from.pop();
  if (!change) return;
  apply(change, forward);
  to.push(change);
  changed(version + 1);
  version++;
}

let dirty = false;
function changed() {
  const marks = pages.some((p) => p.items.length);
  // Nothing to lose once every mark is gone and no copy has them either.
  const now = (done.length > 0 || undone.length > 0) && version !== savedVersion && (marks || savedVersion > 0);
  $('#undo').disabled = !done.length;
  $('#redo').disabled = !undone.length;
  $('#save').disabled = !marks;
  if (now !== dirty) { dirty = now; post({ t: 'pdfDirty', d: dirty }); }
}

// ---- pointer ----------------------------------------------------------------

function bind(p) {
  const at = (e) => {
    const r = p.svg.getBoundingClientRect();
    return [((e.clientX - r.left) / r.width) * p.view.width, ((e.clientY - r.top) / r.height) * p.view.height];
  };
  p.svg.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    // Keeps focus where it is, so a new text box isn't closed by this same click.
    e.preventDefault();
    const writing = !!editing;
    commitText();
    if (tool === 'text') {
      const hit = p.items.find((i) => i.el === e.target.closest('text'));
      if (hit) dragText(p, hit, at, e);
      // A click elsewhere while typing just finishes that text.
      else if (!writing) writeText(p, ...at(e));
      return;
    }
    p.svg.setPointerCapture(e.pointerId);
    if (tool === 'eraser') { erase(p, e); return; }
    const item = { kind: tool, color: color[tool], width: WIDTHS[tool][size], points: [at(e)] };
    add(p, item);
    const move = (ev) => {
      for (const c of ev.getCoalescedEvents?.() || [ev]) item.points.push(at(c));
      item.el.setAttribute('d', pathOf(item.points));
    };
    const end = () => {
      p.svg.removeEventListener('pointermove', move);
      commit([{ p, item, add: true }]);
    };
    p.svg.addEventListener('pointermove', move);
    p.svg.addEventListener('lostpointercapture', end, { once: true });
  });
}

/** Removes every mark the pointer touches until it's released. */
function erase(p, first) {
  const change = [];
  const hit = (e) => {
    for (const [dx, dy] of [[0, 0], [5, 0], [-5, 0], [0, 5], [0, -5]]) {
      const el = document.elementFromPoint(e.clientX + dx, e.clientY + dy)?.closest('path, text');
      const item = el && p.items.find((i) => i.el === el);
      if (item) { remove(p, item); change.push({ p, item, add: false }); }
    }
  };
  hit(first);
  p.svg.addEventListener('pointermove', hit);
  p.svg.addEventListener('lostpointercapture', () => {
    p.svg.removeEventListener('pointermove', hit);
    if (change.length) commit(change);
  }, { once: true });
}

/** Drag a text to move it; click it without moving to change it. */
function dragText(p, item, at, down) {
  p.svg.setPointerCapture(down.pointerId);
  const start = at(down);
  let moved = null;
  const move = (e) => {
    const now = at(e);
    const dx = now[0] - start[0];
    const dy = now[1] - start[1];
    if (!moved && Math.hypot(dx, dy) * zoom < 4) return;
    moved = { ...item, x: item.x + dx, y: item.y + dy };
    item.el.setAttribute('transform', `translate(${dx} ${dy})`);
  };
  p.svg.addEventListener('pointermove', move);
  p.svg.addEventListener('lostpointercapture', () => {
    p.svg.removeEventListener('pointermove', move);
    item.el.removeAttribute('transform');
    if (!moved) { writeText(p, item.x, item.y, item); return; }
    const change = [{ p, item, add: false }, { p, item: moved, add: true }];
    apply(change, true);
    commit(change);
  }, { once: true });
}

// ---- typing -----------------------------------------------------------------

let editing = null; // { p, area, old, x, y, size, color }

function writeText(p, x, y, old) {
  const font = old ? old.size : FONTS[size];
  if (!old) y -= font * LINE / 2;
  const area = document.createElement('textarea');
  area.spellcheck = false;
  area.value = old ? old.text : '';
  editing = { p, area, old, x, y, size: font, color: old ? old.color : color.text };
  if (old) old.el.style.visibility = 'hidden';
  Object.assign(area.style, { left: x * zoom + 'px', top: y * zoom + 'px', fontSize: font * zoom + 'px', color: editing.color });
  const fit = () => {
    area.style.width = area.style.height = '0';
    area.style.width = Math.max(area.scrollWidth + font * zoom, 40) + 'px';
    area.style.height = area.scrollHeight + 'px';
  };
  area.addEventListener('input', () => {
    fit();
    // Words still being typed count as unsaved too.
    if (!dirty && area.value.trim()) { dirty = true; post({ t: 'pdfDirty', d: true }); }
  });
  area.addEventListener('blur', commitText);
  area.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' || (e.key === 'Enter' && e.ctrlKey)) { e.preventDefault(); commitText(); }
    e.stopPropagation();
  });
  p.el.append(area);
  fit();
  area.focus();
  $('#save').disabled = false;
}

function commitText() {
  if (!editing) return;
  const { p, area, old, x, y, size: font, color: c } = editing;
  editing = null;
  const text = area.value.replace(/\s+$/, '');
  area.remove();
  if (old) old.el.style.visibility = '';
  const change = [];
  if (old && (text !== old.text || c !== old.color)) change.push({ p, item: old, add: false });
  if (text && (!old || change.length)) change.push({ p, item: { kind: 'text', x, y, size: font, color: c, text }, add: true });
  if (change.length) { apply(change, true); commit(change); } else changed();
}

// ---- saving -----------------------------------------------------------------

/** Text becomes a picture, so every language and emoji comes out as typed. */
function textImage(item) {
  const scale = 4;
  const c = document.createElement('canvas');
  const g = c.getContext('2d');
  const font = `${item.size * scale}px "Segoe UI", sans-serif`;
  const lines = item.text.split('\n');
  g.font = font;
  const width = Math.max(1, ...lines.map((l) => g.measureText(l).width)) / scale + 2;
  const height = item.size * (lines.length * LINE + 0.2);
  c.width = Math.ceil(width * scale);
  c.height = Math.ceil(height * scale);
  g.font = font;
  g.fillStyle = item.color;
  g.direction = /^[^A-Za-z]*[֐-ࣿ]/.test(item.text) ? 'rtl' : 'ltr';
  g.textAlign = 'left';
  lines.forEach((l, i) => g.fillText(l, 0, item.size * (0.98 + i * LINE) * scale));
  return { url: c.toDataURL('image/png'), width: c.width / scale, height: c.height / scale };
}

async function save() {
  commitText();
  if (!pages.some((p) => p.items.length)) return;
  const L = window.PDFLib;
  savingVersion = version;
  $('#save').disabled = true;
  say('Saving…');
  try {
    const doc = await L.PDFDocument.load(bytes, { updateMetadata: false });
    const out = doc.getPages();
    for (const [n, p] of pages.entries()) {
      const page = out[n];
      const toPdf = (x, y) => p.view.convertToPdfPoint(x * p.view.scale, y * p.view.scale);
      // PDF units per screen unit.
      const a = toPdf(0, 0);
      const b = toPdf(1, 0);
      const unit = Math.hypot(b[0] - a[0], b[1] - a[1]);
      for (const item of p.items) {
        if (item.kind === 'text') {
          const img = textImage(item);
          const [x, y] = toPdf(item.x, item.y + img.height);
          page.drawImage(await doc.embedPng(img.url), {
            x, y, width: img.width * unit, height: img.height * unit, rotate: L.degrees(p.view.rotation),
          });
        } else {
          const marker = item.kind === 'marker';
          const [r, g, bl] = [1, 3, 5].map((i) => parseInt(item.color.slice(i, i + 2), 16) / 255);
          page.pushOperators(L.setLineJoin(L.LineJoinStyle.Round));
          // drawSvgPath counts y downwards, PDF pages upwards.
          page.drawSvgPath(pathOf(item.points, (x, y) => { const [px, py] = toPdf(x, y); return [px, -py]; }), {
            x: 0, y: 0, borderColor: L.rgb(r, g, bl), borderWidth: item.width * unit,
            borderLineCap: L.LineCapStyle.Round, borderOpacity: marker ? 0.45 : 1,
            blendMode: marker ? L.BlendMode.Multiply : L.BlendMode.Normal,
          });
        }
      }
    }
    const blob = new Blob([await doc.save()], { type: 'application/pdf' });
    const link = document.createElement('a');
    link.href = URL.createObjectURL(blob);
    link.download = name.replace(/\.pdf$/i, '') + ' (edited).pdf';
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    say('');
  } catch (e) {
    say(/encrypt/i.test(e.message) ? 'This PDF is protected, so edits can’t be saved into it.' : t('Couldn’t save: ') + e.message);
  }
  $('#save').disabled = false;
}

// Lurt calls this when the download of the copy has finished.
window.lurtSaved = () => { savedVersion = savingVersion; changed(); say('Saved to your downloads'); setTimeout(() => say(''), 3000); };

// ---- toolbar and keys -------------------------------------------------------

function pickTool(t) {
  commitText();
  tool = t;
  document.body.className = 'tool-' + t;
  document.querySelectorAll('#tools button').forEach((b) => b.classList.toggle('on', b.dataset.tool === t));
  showColor();
}
function showColor() {
  document.querySelectorAll('#colors button').forEach((b) => b.classList.toggle('on', b.dataset.color === color[tool]));
}
$('#colors').innerHTML = COLORS.map((c) => `<button data-color="${c}" title="Color"><i style="background:${c}"></i></button>`).join('');
showColor();

$('#bar').addEventListener('pointerdown', (e) => { if (e.target.closest('button')) e.preventDefault(); });
$('#bar').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.tool) pickTool(b.dataset.tool);
  else if (b.dataset.color) {
    color[tool] = b.dataset.color;
    if (editing) { editing.color = b.dataset.color; editing.area.style.color = b.dataset.color; }
    showColor();
  } else if (b.dataset.size) {
    commitText();
    size = +b.dataset.size;
    document.querySelectorAll('#sizes button').forEach((x) => x.classList.toggle('on', x === b));
  }
});
$('#undo').onclick = () => step(done, undone, false);
$('#redo').onclick = () => step(undone, done, true);
$('#zoom-in').onclick = () => setZoom(zoom * 1.2);
$('#zoom-out').onclick = () => setZoom(zoom / 1.2);
$('#save').onclick = save;

addEventListener('keydown', (e) => {
  const k = e.key.toLowerCase();
  if (e.ctrlKey) {
    const run = {
      z: () => (e.shiftKey ? $('#redo') : $('#undo')).click(),
      y: () => $('#redo').click(),
      s: save,
      '=': () => setZoom(zoom * 1.2),
      '+': () => setZoom(zoom * 1.2),
      '-': () => setZoom(zoom / 1.2),
      0: () => setZoom(1),
    }[k];
    if (run) { e.preventDefault(); run(); }
  } else if (!editing) {
    const t = { p: 'pen', h: 'marker', t: 'text', e: 'eraser' }[k];
    if (t) pickTool(t);
  }
});
addEventListener('wheel', (e) => {
  if (!e.ctrlKey) return;
  e.preventDefault();
  setZoom(zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1));
}, { passive: false });
// Reloading would lose the marks.
addEventListener('beforeunload', (e) => { if (dirty) e.preventDefault(); });

$('#choose input').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  $('#choose').hidden = true;
  open(new Uint8Array(await f.arrayBuffer()), f.name);
});

// Lurt serves the PDF this tab was opened for at ./document, with its name.
try {
  const r = await fetch('./document');
  if (!r.ok) throw new Error();
  open(new Uint8Array(await r.arrayBuffer()), decodeURIComponent(r.headers.get('x-name') || '') || name);
} catch (_) {
  say('Couldn’t fetch this PDF. If the site needs you to sign in, download it first, then choose it here.');
  $('#choose').hidden = false;
}
