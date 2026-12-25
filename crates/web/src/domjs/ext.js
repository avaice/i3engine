// DOMRect / NodeFilter・TreeWalker・NodeIterator / Range / Selection / document の残り / コンストラクタ / validity
const gl = globalThis;
const tok = Symbol('tok');
const illegal = () => { throw new TypeError('Illegal constructor'); };
const dom = (m, n) => new DOMException(m, n);
function def(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true, enumerable: false }); }
function defG(name, v) { def(gl, name, v); }
function getters(proto, map) { for (const k of Object.keys(map)) Object.defineProperty(proto, k, { get: map[k], enumerable: true, configurable: true }); }
function tag(c, name) { Object.defineProperty(c.prototype, Symbol.toStringTag, { value: name, configurable: true }); }

// ---- DOMRect ----
const kR = Symbol('rect');
class DOMRectReadOnly {
  constructor(x = 0, y = 0, width = 0, height = 0) { this[kR] = [+x, +y, +width, +height]; }
  static fromRect(o) { o = o || {}; return new this(o.x, o.y, o.width, o.height); }
  get x() { return this[kR][0]; }
  get y() { return this[kR][1]; }
  get width() { return this[kR][2]; }
  get height() { return this[kR][3]; }
  get top() { const r = this[kR]; return Math.min(r[1], r[1] + r[3]); }
  get bottom() { const r = this[kR]; return Math.max(r[1], r[1] + r[3]); }
  get left() { const r = this[kR]; return Math.min(r[0], r[0] + r[2]); }
  get right() { const r = this[kR]; return Math.max(r[0], r[0] + r[2]); }
  toJSON() { return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, right: this.right, bottom: this.bottom, left: this.left }; }
}
class DOMRect extends DOMRectReadOnly {
  get x() { return this[kR][0]; } set x(v) { this[kR][0] = +v; }
  get y() { return this[kR][1]; } set y(v) { this[kR][1] = +v; }
  get width() { return this[kR][2]; } set width(v) { this[kR][2] = +v; }
  get height() { return this[kR][3]; } set height(v) { this[kR][3] = +v; }
}
tag(DOMRectReadOnly, 'DOMRectReadOnly');
tag(DOMRect, 'DOMRect');
defG('DOMRectReadOnly', DOMRectReadOnly);
defG('DOMRect', DOMRect);

// ---- DOMPoint / DOMQuad / GeometryUtils ----
if (typeof DOMPoint === 'undefined') {
  const kP = Symbol('point');
  class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { this[kP] = [+x, +y, +z, +w]; }
    static fromPoint(o) { o = o || {}; return new this(o.x, o.y, o.z, o.w); }
    get x() { return this[kP][0]; }
    get y() { return this[kP][1]; }
    get z() { return this[kP][2]; }
    get w() { return this[kP][3]; }
    toJSON() { return { x: this.x, y: this.y, z: this.z, w: this.w }; }
  }
  class DOMPoint extends DOMPointReadOnly {
    get x() { return this[kP][0]; } set x(v) { this[kP][0] = +v; }
    get y() { return this[kP][1]; } set y(v) { this[kP][1] = +v; }
    get z() { return this[kP][2]; } set z(v) { this[kP][2] = +v; }
    get w() { return this[kP][3]; } set w(v) { this[kP][3] = +v; }
  }
  tag(DOMPointReadOnly, 'DOMPointReadOnly');
  tag(DOMPoint, 'DOMPoint');
  defG('DOMPointReadOnly', DOMPointReadOnly);
  defG('DOMPoint', DOMPoint);
}
if (typeof DOMQuad === 'undefined') {
  const kQ = Symbol('quad');
  const pt = p => DOMPoint.fromPoint(p);
  class DOMQuad {
    constructor(p1, p2, p3, p4) { this[kQ] = [pt(p1), pt(p2), pt(p3), pt(p4)]; }
    static fromRect(o) {
      o = o || {};
      const x = +(o.x || 0), y = +(o.y || 0), w = +(o.width || 0), h = +(o.height || 0);
      return new DOMQuad({ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h });
    }
    static fromQuad(o) { o = o || {}; return new DOMQuad(o.p1, o.p2, o.p3, o.p4); }
    get p1() { return this[kQ][0]; }
    get p2() { return this[kQ][1]; }
    get p3() { return this[kQ][2]; }
    get p4() { return this[kQ][3]; }
    getBounds() {
      const q = this[kQ];
      const xs = q.map(p => p.x), ys = q.map(p => p.y);
      const l = Math.min(...xs), t = Math.min(...ys);
      return new DOMRect(l, t, Math.max(...xs) - l, Math.max(...ys) - t);
    }
    toJSON() { return { p1: this.p1, p2: this.p2, p3: this.p3, p4: this.p4 }; }
  }
  tag(DOMQuad, 'DOMQuad');
  defG('DOMQuad', DOMQuad);
}
{
  const num = v => { v = +v; return Number.isFinite(v) ? v : 0; };
  const boxName = (opts, key, def) => {
    const b = opts && opts[key] !== undefined ? String(opts[key]) : def;
    if (b !== 'margin' && b !== 'border' && b !== 'padding' && b !== 'content') throw new TypeError("The provided value '" + b + "' is not a valid enum value of type CSSBoxType.");
    return b;
  };
  const px = v => { const r = parseFloat(v); return Number.isFinite(r) ? r : 0; };
  // 要素の箱の四角形（ビューポートの座標）。行や段で分かれた箱は、分かれたものごと
  function boxQuads(el, box) {
    const rects = Array.from(el.getClientRects());
    if (rects.length === 0) return [];
    const cs = getComputedStyle(el);
    const g = n => px(cs.getPropertyValue(n));
    const last = rects.length - 1, mode = cs.writingMode, rtl = cs.direction === 'rtl';
    // 最初と最後の断片にだけある端。行で分かれた箱は行の向き、段で分かれた箱は行の進む向き
    const across = mode === 'horizontal-tb' ? ['top', 'bottom'] : mode === 'vertical-lr' || mode === 'sideways-lr' ? ['left', 'right'] : ['right', 'left'];
    const along = mode === 'horizontal-tb' ? ['left', 'right'] : mode === 'sideways-lr' ? ['bottom', 'top'] : ['top', 'bottom'];
    const [start, end] = cs.display !== 'inline' ? across : rtl ? along.reverse() : along;
    return rects.map((r, i) => {
      let l = r.left, t = r.top, rt = r.right, b = r.bottom;
      // 分かれた所の端には、枠も余白もない
      const side = (name, k) => (name !== start || i === 0) && (name !== end || i === last) ? k(name) : 0;
      const grow = k => { l -= side('left', k); t -= side('top', k); rt += side('right', k); b += side('bottom', k); };
      if (box === 'margin') grow(s => g('margin-' + s));
      else if (box !== 'border') {
        grow(s => -g('border-' + s + '-width'));
        if (box === 'content') grow(s => -g('padding-' + s));
      }
      return DOMQuad.fromRect({ x: l, y: t, width: rt - l, height: b - t });
    });
  }
  function nodeQuads(node, box) {
    if (node.nodeType === 1) return boxQuads(node, box);
    if (node.nodeType === 3) {
      const r = document.createRange();
      r.selectNodeContents(node);
      return Array.from(r.getClientRects(), x => DOMQuad.fromRect(x));
    }
    if (node.nodeType === 9) {
      const w = document.documentElement;
      return w ? nodeQuads(w, box) : [];
    }
    return [];
  }
  function getBoxQuads(opts) {
    opts = opts || {};
    const box = boxName(opts, 'box', 'border');
    const rel = opts.relativeTo;
    const qs = nodeQuads(this, box);
    if (rel === undefined || rel === null) return qs;
    if (!(rel instanceof Node)) throw new TypeError("Failed to execute 'getBoxQuads': parameter 1's 'relativeTo' is not a Node.");
    const o = nodeQuads(rel, 'border')[0];
    if (!o) return [];
    const dx = o.p1.x, dy = o.p1.y;
    return qs.map(q => new DOMQuad({ x: q.p1.x - dx, y: q.p1.y - dy }, { x: q.p2.x - dx, y: q.p2.y - dy }, { x: q.p3.x - dx, y: q.p3.y - dy }, { x: q.p4.x - dx, y: q.p4.y - dy }));
  }
  // from の箱の座標から this の箱の座標への移動量
  function offsetFrom(self, from, opts) {
    if (!(from instanceof Node)) throw new TypeError("Failed to execute 'convertPointFromNode': parameter 2 is not of type 'Node'.");
    opts = opts || {};
    const fb = boxName(opts, 'fromBox', 'border'), tb = boxName(opts, 'toBox', 'border');
    const a = nodeQuads(from, fb)[0], b = nodeQuads(self, tb)[0];
    if (!a || !b) throw new DOMException('The node has no layout box.', 'InvalidStateError');
    return [a.p1.x - b.p1.x, a.p1.y - b.p1.y];
  }
  function convertPointFromNode(point, from, opts) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'convertPointFromNode': 2 arguments required, but only " + arguments.length + ' present.');
    const [dx, dy] = offsetFrom(this, from, opts);
    return new DOMPoint(num(point && point.x) + dx, num(point && point.y) + dy, num(point && point.z), point && point.w !== undefined ? +point.w : 1);
  }
  function convertRectFromNode(rect, from, opts) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'convertRectFromNode': 2 arguments required, but only " + arguments.length + ' present.');
    const [dx, dy] = offsetFrom(this, from, opts);
    return new DOMRect(num(rect && rect.x) + dx, num(rect && rect.y) + dy, num(rect && rect.width), num(rect && rect.height));
  }
  function convertQuadFromNode(quad, from, opts) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'convertQuadFromNode': 2 arguments required, but only " + arguments.length + ' present.');
    const [dx, dy] = offsetFrom(this, from, opts);
    const m = p => ({ x: num(p && p.x) + dx, y: num(p && p.y) + dy });
    return new DOMQuad(m(quad && quad.p1), m(quad && quad.p2), m(quad && quad.p3), m(quad && quad.p4));
  }
  for (const P of [Element.prototype, Text.prototype, Document.prototype]) {
    def(P, 'getBoxQuads', getBoxQuads);
    def(P, 'convertQuadFromNode', convertQuadFromNode);
    def(P, 'convertRectFromNode', convertRectFromNode);
    def(P, 'convertPointFromNode', convertPointFromNode);
  }
}

// スクロールの操作は ScrollResult の Promise を返す（例外は拒否になる）
for (const [P, names] of [[Element.prototype, ['scroll', 'scrollTo', 'scrollBy', 'scrollIntoView']], [gl, ['scroll', 'scrollTo', 'scrollBy']]]) {
  for (const name of names) {
    const orig = P[name];
    if (typeof orig !== 'function') continue;
    const fn = { [name](...a) {
      try { orig.apply(this, a); } catch (e) { return Promise.reject(e); }
      return Promise.resolve({ interrupted: false });
    } }[name];
    Object.defineProperty(fn, 'length', { value: orig.length, configurable: true });
    Object.defineProperty(P, name, { value: fn, writable: true, configurable: true, enumerable: true });
  }
}

// HTMLElement.scrollParent: 包含ブロックの連鎖をたどって最初のスクロールコンテナ
{
  const flatParent = n => { const p = n.parentNode; return p && p.nodeType === 11 ? p.host || null : p && p.nodeType === 1 ? p : null; };
  const cs = e => getComputedStyle(e);
  const scrolls = v => v === 'hidden' || v === 'scroll' || v === 'auto';
  const isScroller = e => { const c = cs(e); return scrolls(c.overflowX) || scrolls(c.overflowY); };
  // transform などは fixed / absolute の包含ブロックを作る
  const makesFixedCb = e => { const c = cs(e); return (c.transform && c.transform !== 'none') || /paint|layout|strict|content/.test(c.contain || '') || (c.willChange || '').includes('transform'); };
  function cbOf(e) {
    const pos = cs(e).position;
    for (let a = flatParent(e); a; a = flatParent(a)) {
      const c = cs(a);
      if (pos === 'fixed') { if (makesFixedCb(a)) return a; continue; }
      if (pos === 'absolute') { if (c.position !== 'static' || makesFixedCb(a)) return a; continue; }
      if (c.display !== 'contents' && !c.display.startsWith('inline')) return a;
    }
    return null;
  }
  def(HTMLElement.prototype, 'scrollParent', function scrollParent() {
    const c = cs(this);
    if (c.display === 'none' || (this.getClientRects().length === 0 && c.display !== 'contents')) return null;
    const root = document.documentElement, se = document.scrollingElement;
    if (this === root || this === se) return null;
    let cur = this;
    for (;;) {
      const a = cbOf(cur);
      if (a === null) return cs(cur).position === 'fixed' ? null : se;
      if (a === root) return se;
      if (isScroller(a)) return a;
      cur = a;
    }
  });
}

const kL = Symbol('list');
class DOMRectList {
  constructor(t, list) { if (t !== tok) illegal(); def(this, kL, list); for (let i = 0; i < list.length; i++) Object.defineProperty(this, i, { value: list[i], enumerable: true }); }
  get length() { return this[kL].length; }
  item(i) { i = i >>> 0; return i < this[kL].length ? this[kL][i] : null; }
  [Symbol.iterator]() { return this[kL][Symbol.iterator](); }
}
tag(DOMRectList, 'DOMRectList');
defG('DOMRectList', DOMRectList);

// ---- 木をたどる ----
const ELEMENT = 1, TEXT = 3, PI = 7, COMMENT = 8, DOCUMENT = 9, DOCTYPE = 10, FRAGMENT = 11;
const isCharData = n => n.nodeType === TEXT || n.nodeType === COMMENT || n.nodeType === PI || n.nodeType === 4;
const nodeLength = n => n.nodeType === DOCTYPE || n.nodeType === 2 ? 0 : isCharData(n) ? n.data.length : n.childNodes.length;
function indexOf(n) { let i = 0; for (let c = n.previousSibling; c; c = c.previousSibling) i++; return i; }
function rootOf(n) { while (n.parentNode) n = n.parentNode; return n; }
function isInclusiveAncestor(a, b) { for (let n = b; n; n = n.parentNode) if (n === a) return true; return false; }
function ancestors(n) { const a = []; for (; n; n = n.parentNode) a.unshift(n); return a; }
// a が b より前なら負、後なら正（同じ木の中で）
function treeOrder(a, b) {
  if (a === b) return 0;
  const pa = ancestors(a), pb = ancestors(b);
  let i = 0;
  while (i < pa.length && i < pb.length && pa[i] === pb[i]) i++;
  if (i === pa.length) return -1; // a は b の祖先
  if (i === pb.length) return 1;
  return indexOf(pa[i]) < indexOf(pb[i]) ? -1 : 1;
}
// 境界点 (nA, oA) と (nB, oB) を比べる: -1 前 0 同じ 1 後
function cmpPoint(nA, oA, nB, oB) {
  if (nA === nB) return oA === oB ? 0 : oA < oB ? -1 : 1;
  if (treeOrder(nA, nB) > 0) return -cmpPoint(nB, oB, nA, oA);
  if (isInclusiveAncestor(nA, nB)) {
    let child = nB;
    while (child.parentNode !== nA) child = child.parentNode;
    if (indexOf(child) < oA) return 1;
  }
  return -1;
}

// ---- NodeFilter・TreeWalker・NodeIterator ----
const NodeFilter = {
  FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3,
  SHOW_ALL: 0xFFFFFFFF, SHOW_ELEMENT: 0x1, SHOW_ATTRIBUTE: 0x2, SHOW_TEXT: 0x4, SHOW_CDATA_SECTION: 0x8, SHOW_ENTITY_REFERENCE: 0x10,
  SHOW_ENTITY: 0x20, SHOW_PROCESSING_INSTRUCTION: 0x40, SHOW_COMMENT: 0x80, SHOW_DOCUMENT: 0x100, SHOW_DOCUMENT_TYPE: 0x200,
  SHOW_DOCUMENT_FRAGMENT: 0x400, SHOW_NOTATION: 0x800,
};
defG('NodeFilter', NodeFilter);
const ACCEPT = 1, REJECT = 2, SKIP = 3;
const kT = Symbol('traversal');
function runFilter(s, node) {
  if (s.active) throw dom('The filter is already running.', 'InvalidStateError');
  if (!((s.show >>> (node.nodeType - 1)) & 1)) return SKIP;
  const f = s.filter;
  if (f === null) return ACCEPT;
  s.active = true;
  try {
    let r;
    if (typeof f === 'function') r = f(node);
    else {
      const m = f.acceptNode;
      if (typeof m !== 'function') throw new TypeError("Failed to execute 'acceptNode' on 'NodeFilter': The provided callback is not callable.");
      r = m.call(f, node);
    }
    return Number(r) >>> 0 & 0xFFFF;
  } finally { s.active = false; }
}
function traversal(root, show, filter) {
  if (!root || typeof root.nodeType !== 'number') throw new TypeError("parameter 1 is not of type 'Node'.");
  return { root, show: show === undefined ? 0xFFFFFFFF : show >>> 0, filter: filter === undefined ? null : filter, active: false };
}

class TreeWalker {
  constructor(t, s) { if (t !== tok) illegal(); s.cur = s.root; def(this, kT, s); }
  get root() { return this[kT].root; }
  get whatToShow() { return this[kT].show; }
  get filter() { return this[kT].filter; }
  get currentNode() { return this[kT].cur; }
  set currentNode(n) { if (!n || typeof n.nodeType !== 'number') throw new TypeError("Failed to set the 'currentNode' property on 'TreeWalker': The provided value is not of type 'Node'."); this[kT].cur = n; }
  parentNode() {
    const s = this[kT];
    let node = s.cur;
    while (node !== null && node !== s.root) {
      node = node.parentNode;
      if (node !== null && runFilter(s, node) === ACCEPT) { s.cur = node; return node; }
    }
    return null;
  }
  firstChild() { return children(this[kT], true); }
  lastChild() { return children(this[kT], false); }
  nextSibling() { return siblings(this[kT], true); }
  previousSibling() { return siblings(this[kT], false); }
  previousNode() {
    const s = this[kT];
    let node = s.cur;
    while (node !== s.root) {
      let sib = node.previousSibling;
      while (sib !== null) {
        node = sib;
        let r = runFilter(s, node);
        while (r !== REJECT && node.lastChild !== null) { node = node.lastChild; r = runFilter(s, node); }
        if (r === ACCEPT) { s.cur = node; return node; }
        sib = node.previousSibling;
      }
      if (node === s.root || node.parentNode === null) return null;
      node = node.parentNode;
      if (runFilter(s, node) === ACCEPT) { s.cur = node; return node; }
    }
    return null;
  }
  nextNode() {
    const s = this[kT];
    let node = s.cur, r = ACCEPT;
    for (;;) {
      while (r !== REJECT && node.firstChild !== null) {
        node = node.firstChild;
        r = runFilter(s, node);
        if (r === ACCEPT) { s.cur = node; return node; }
      }
      let sib = null, temp = node;
      while (temp !== null) {
        if (temp === s.root) return null;
        sib = temp.nextSibling;
        if (sib !== null) { node = sib; break; }
        temp = temp.parentNode;
      }
      if (sib === null) return null;
      r = runFilter(s, node);
      if (r === ACCEPT) { s.cur = node; return node; }
    }
  }
}
function children(s, first) {
  let node = first ? s.cur.firstChild : s.cur.lastChild;
  while (node !== null) {
    const r = runFilter(s, node);
    if (r === ACCEPT) { s.cur = node; return node; }
    if (r === SKIP) {
      const c = first ? node.firstChild : node.lastChild;
      if (c !== null) { node = c; continue; }
    }
    for (;;) {
      const sib = first ? node.nextSibling : node.previousSibling;
      if (sib !== null) { node = sib; break; }
      const p = node.parentNode;
      if (p === null || p === s.root || p === s.cur) return null;
      node = p;
    }
  }
  return null;
}
function siblings(s, next) {
  let node = s.cur;
  if (node === s.root) return null;
  for (;;) {
    let sib = next ? node.nextSibling : node.previousSibling;
    while (sib !== null) {
      node = sib;
      const r = runFilter(s, node);
      if (r === ACCEPT) { s.cur = node; return node; }
      sib = next ? node.firstChild : node.lastChild;
      if (r === REJECT || sib === null) sib = next ? node.nextSibling : node.previousSibling;
    }
    node = node.parentNode;
    if (node === null || node === s.root) return null;
    if (runFilter(s, node) === ACCEPT) return null;
  }
}
tag(TreeWalker, 'TreeWalker');
defG('TreeWalker', TreeWalker);

function following(node, root) {
  if (node.firstChild) return node.firstChild;
  for (; node !== null; node = node.parentNode) {
    if (node === root) return null;
    if (node.nextSibling) return node.nextSibling;
  }
  return null;
}
function preceding(node, root) {
  if (node === root) return null;
  let p = node.previousSibling;
  if (p) { while (p.lastChild) p = p.lastChild; return p; }
  return node.parentNode;
}
const liveIters = new Set();
class NodeIterator {
  constructor(t, s) {
    if (t !== tok) illegal(); s.ref = s.root; s.before = true; def(this, kT, s);
    liveIters.add(new WeakRef(this));
    if (!hooked) { hooked = true; N.setRangeHook(rangeHook); }
  }
  get root() { return this[kT].root; }
  get whatToShow() { return this[kT].show; }
  get filter() { return this[kT].filter; }
  get referenceNode() { return this[kT].ref; }
  get pointerBeforeReferenceNode() { return this[kT].before; }
  nextNode() { return iterate(this[kT], true); }
  previousNode() { return iterate(this[kT], false); }
  detach() {}
}
function iterate(s, next) {
  let node = s.ref, before = s.before;
  for (;;) {
    if (next) {
      if (!before) { node = following(node, s.root); if (node === null) return null; } else before = false;
    } else {
      if (before) { node = preceding(node, s.root); if (node === null) return null; } else before = true;
    }
    if (runFilter(s, node) === ACCEPT) break;
  }
  s.ref = node; s.before = before;
  return node;
}
tag(NodeIterator, 'NodeIterator');
defG('NodeIterator', NodeIterator);

const D = Document.prototype;
def(D, 'createTreeWalker', function createTreeWalker(root, show, filter) { return new TreeWalker(tok, traversal(root, show, filter)); });
def(D, 'createNodeIterator', function createNodeIterator(root, show, filter) { return new NodeIterator(tok, traversal(root, show, filter)); });

// ---- 断片を作る ----
// innerHTML で入れたスクリプトは動かないので、作り直して動くものにする
function revive(root) {
  for (const s of Array.from(root.querySelectorAll('script'))) {
    const n = document.createElement('script');
    for (const a of Array.from(s.attributes)) n.setAttribute(a.name, a.value);
    n.text = s.text;
    s.replaceWith(n);
  }
}
function fragmentFrom(context, html) {
  let ctx = context;
  if (!ctx || ctx.nodeType !== ELEMENT || (ctx.localName === 'html' && ctx.namespaceURI === 'http://www.w3.org/1999/xhtml') || ctx.localName === 'template') ctx = document.createElement('body');
  else ctx = ctx.cloneNode(false);
  ctx.innerHTML = html;
  const f = document.createDocumentFragment();
  while (ctx.firstChild) f.appendChild(ctx.firstChild);
  return f;
}

// ---- Range ----
const kG = Symbol('range');
const isText = n => n.nodeType === TEXT || n.nodeType === 4;
const needNode = (n, what, i) => { if (!(n instanceof Node)) throw new TypeError(`Failed to execute '${what}' on 'Range': parameter ${i} is not of type 'Node'.`); };
const need = (a, n, what) => { if (a.length < n) throw new TypeError(`Failed to execute '${what}' on 'Range': ${n} arguments required, but only ${a.length} present.`); };
// 境界のあるノードから Range を引けるようにして、変更のたびに全部を調べずに済ませる
const byNode = new WeakMap();
const allRanges = new Set();
const indexAdd = (n, st) => { let s = byNode.get(n); if (!s) byNode.set(n, s = new Set()); s.add(st); };
class RState {
  constructor(owner, n) { this.owner = new WeakRef(owner); this._sn = n; this._en = n; this.so = 0; this.eo = 0; indexAdd(n, this); }
  get sn() { return this._sn; }
  set sn(v) { const o = this._sn; if (o === v) return; this._sn = v; if (this._en !== o) byNode.get(o).delete(this); indexAdd(v, this); }
  get en() { return this._en; }
  set en(v) { const o = this._en; if (o === v) return; this._en = v; if (this._sn !== o) byNode.get(o).delete(this); indexAdd(v, this); }
}
let hooked = false;
function rangesAt(nodes) {
  const out = new Set();
  for (const n of nodes) {
    const set = n && byNode.get(n);
    if (!set) continue;
    for (const st of set) { if (st.owner.deref() === undefined) set.delete(st); else out.add(st); }
  }
  return out;
}
function rangeHook(kind, a, b, c, d) {
  if (kind === 5) {
    // 取り除く前: NodeIterator の基準を動かす
    for (const w of liveIters) {
      const it = w.deref();
      if (it === undefined) { liveIters.delete(w); continue; }
      const s = it[kT];
      if (a === s.root || !isInclusiveAncestor(a, s.ref)) continue;
      if (s.before) {
        let n = a;
        while (n && n !== s.root && !n.nextSibling) n = n.parentNode;
        const next = n && n !== s.root ? n.nextSibling : null;
        if (next) { s.ref = next; continue; }
        s.before = false;
      }
      const prev = a.previousSibling;
      if (prev === null) s.ref = a.parentNode;
      else { let l = prev; while (l.lastChild) l = l.lastChild; s.ref = l; }
    }
    return;
  }
  let cands;
  if (kind === 0) {
    cands = [];
    for (const w of allRanges) { const r = w.deref(); if (r === undefined) allRanges.delete(w); else cands.push(r[kG]); }
  } else if (kind === 3) cands = rangesAt([a, a.parentNode]);
  else if (kind === 4) cands = rangesAt([c, c.parentNode]);
  else cands = rangesAt([a]);
  for (const s of cands) {
    const sn = s.sn, so = s.so, en = s.en, eo = s.eo;
    if (kind === 0) {
      // 取り除いた: a=親 b=位置 c=ノード
      if (isInclusiveAncestor(c, s.sn)) { s.sn = a; s.so = b; } else if (s.sn === a && s.so > b) s.so--;
      if (isInclusiveAncestor(c, s.en)) { s.en = a; s.eo = b; } else if (s.en === a && s.eo > b) s.eo--;
    } else if (kind === 1) {
      if (s.sn === a && s.so > b) s.so += c;
      if (s.en === a && s.eo > b) s.eo += c;
    } else if (kind === 2) {
      if (s.sn === a) { if (s.so > b && s.so <= b + c) s.so = b; else if (s.so > b + c) s.so += d - c; }
      if (s.en === a) { if (s.eo > b && s.eo <= b + c) s.eo = b; else if (s.eo > b + c) s.eo += d - c; }
    } else if (kind === 3) {
      // splitText: a=元 b=offset c=新しい方
      const p = a.parentNode;
      if (s.sn === a && s.so > b) { s.sn = c; s.so -= b; } else if (p && s.sn === p && s.so === indexOf(a) + 1) s.so++;
      if (s.en === a && s.eo > b) { s.en = c; s.eo -= b; } else if (p && s.en === p && s.eo === indexOf(a) + 1) s.eo++;
    } else if (kind === 4) {
      // normalize: a=残す方 b=長さ c=併合される方
      const p = c.parentNode;
      if (s.sn === c) { s.sn = a; s.so += b; } else if (p && s.sn === p && s.so === indexOf(c)) { s.sn = a; s.so = b; }
      if (s.en === c) { s.en = a; s.eo += b; } else if (p && s.en === p && s.eo === indexOf(c)) { s.en = a; s.eo = b; }
    }
    if (s.sn !== sn || s.so !== so || s.en !== en || s.eo !== eo) { const r = s.owner.deref(); if (r) touch(r); }
  }
}
class AbstractRange {
  constructor() { illegal(); }
  get startContainer() { return this[kG].sn; }
  get startOffset() { return this[kG].so; }
  get endContainer() { return this[kG].en; }
  get endOffset() { return this[kG].eo; }
  get collapsed() { const r = this[kG]; return r.sn === r.en && r.so === r.eo; }
}
tag(AbstractRange, 'AbstractRange');
defG('AbstractRange', AbstractRange);
class StaticRange extends AbstractRange {
  constructor(init) {
    if (init === undefined || init === null || (typeof init !== 'object' && typeof init !== 'function')) throw new TypeError("Failed to construct 'StaticRange': The provided value is not of type 'StaticRangeInit'.");
    const sc = init.startContainer, so = init.startOffset, ec = init.endContainer, eo = init.endOffset;
    for (const [v, n] of [[sc, 'startContainer'], [ec, 'endContainer']]) if (!(v instanceof Node)) throw new TypeError(`Failed to construct 'StaticRange': required member ${n} is undefined.`);
    for (const [v, n] of [[so, 'startOffset'], [eo, 'endOffset']]) if (v === undefined) throw new TypeError(`Failed to construct 'StaticRange': required member ${n} is undefined.`);
    const a = so >>> 0, b = eo >>> 0;
    if (sc.nodeType === DOCTYPE || sc.nodeType === 2 || ec.nodeType === DOCTYPE || ec.nodeType === 2) throw dom("Failed to construct 'StaticRange': The node provided is of type 'DocumentType' or 'Attr'.", 'InvalidNodeTypeError');
    return Object.setPrototypeOf(sr(sc, a, ec, b), new.target.prototype);
  }
}
function sr(sn, so, en, eo) { const o = Object.create(StaticRange.prototype); def(o, kG, { sn, so, en, eo }); return o; }
tag(StaticRange, 'StaticRange');
defG('StaticRange', StaticRange);
const elementRect = Element.prototype.getBoundingClientRect; // ページが要素に置いた関数は使わない
class Range extends AbstractRange {
  constructor() {
    const o = Object.create(new.target.prototype);
    def(o, kG, new RState(o, document));
    allRanges.add(new WeakRef(o));
    if (!hooked) { hooked = true; N.setRangeHook(rangeHook); }
    return o;
  }
  get commonAncestorContainer() { const r = this[kG]; let c = r.sn; while (!isInclusiveAncestor(c, r.en)) c = c.parentNode; return c; }
  setStart(node, offset) { need(arguments, 2, 'setStart'); needNode(node, 'setStart', 1); setBoundary(this, node, offset >>> 0, true, 'setStart'); touch(this); }
  setEnd(node, offset) { need(arguments, 2, 'setEnd'); needNode(node, 'setEnd', 1); setBoundary(this, node, offset >>> 0, false, 'setEnd'); touch(this); }
  setStartBefore(node) { need(arguments, 1, 'setStartBefore'); needNode(node, 'setStartBefore', 1); const p = parentOf(node); setBoundary(this, p, indexOf(node), true); touch(this); }
  setStartAfter(node) { need(arguments, 1, 'setStartAfter'); needNode(node, 'setStartAfter', 1); const p = parentOf(node); setBoundary(this, p, indexOf(node) + 1, true); touch(this); }
  setEndBefore(node) { need(arguments, 1, 'setEndBefore'); needNode(node, 'setEndBefore', 1); const p = parentOf(node); setBoundary(this, p, indexOf(node), false); touch(this); }
  setEndAfter(node) { need(arguments, 1, 'setEndAfter'); needNode(node, 'setEndAfter', 1); const p = parentOf(node); setBoundary(this, p, indexOf(node) + 1, false); touch(this); }
  collapse(toStart = false) { const r = this[kG]; if (toStart) { r.en = r.sn; r.eo = r.so; } else { r.sn = r.en; r.so = r.eo; } touch(this); }
  selectNode(node) { need(arguments, 1, 'selectNode'); needNode(node, 'selectNode', 1); const p = parentOf(node), i = indexOf(node); const r = this[kG]; r.sn = p; r.so = i; r.en = p; r.eo = i + 1; touch(this); }
  selectNodeContents(node) {
    need(arguments, 1, 'selectNodeContents'); needNode(node, 'selectNodeContents', 1);
    if (node.nodeType === DOCTYPE) throw dom("Failed to execute 'selectNodeContents' on 'Range': The node provided is of type 'DocumentType'.", 'InvalidNodeTypeError');
    const r = this[kG]; r.sn = node; r.so = 0; r.en = node; r.eo = nodeLength(node);
    touch(this);
  }
  compareBoundaryPoints(how, src) {
    need(arguments, 2, 'compareBoundaryPoints');
    how = Number(how); how = isFinite(how) ? Math.trunc(how) & 0xFFFF : 0;
    if (!(src instanceof Range)) throw new TypeError("Failed to execute 'compareBoundaryPoints' on 'Range': parameter 2 is not of type 'Range'.");
    if (how > 3) throw dom("Failed to execute 'compareBoundaryPoints' on 'Range': The comparison method provided must be one of 'START_TO_START', 'START_TO_END', 'END_TO_END', or 'END_TO_START'.", 'NotSupportedError');
    const a = this[kG], b = src[kG];
    if (rootOf(a.sn) !== rootOf(b.sn)) throw dom("Failed to execute 'compareBoundaryPoints' on 'Range': The source range is in a different document than this range.", 'WrongDocumentError');
    switch (how) {
      case 0: return cmpPoint(a.sn, a.so, b.sn, b.so);
      case 1: return cmpPoint(a.en, a.eo, b.sn, b.so);
      case 2: return cmpPoint(a.en, a.eo, b.en, b.eo);
      default: return cmpPoint(a.sn, a.so, b.en, b.eo);
    }
  }
  comparePoint(node, offset) {
    need(arguments, 2, 'comparePoint'); needNode(node, 'comparePoint', 1);
    offset >>>= 0;
    const r = this[kG];
    if (rootOf(node) !== rootOf(r.sn)) throw dom("Failed to execute 'comparePoint' on 'Range': The node provided and the Range are not in the same tree.", 'WrongDocumentError');
    checkPoint(node, offset, 'comparePoint');
    if (cmpPoint(node, offset, r.sn, r.so) < 0) return -1;
    if (cmpPoint(node, offset, r.en, r.eo) > 0) return 1;
    return 0;
  }
  isPointInRange(node, offset) {
    need(arguments, 2, 'isPointInRange'); needNode(node, 'isPointInRange', 1);
    offset >>>= 0;
    const r = this[kG];
    if (rootOf(node) !== rootOf(r.sn)) return false;
    checkPoint(node, offset, 'isPointInRange');
    return cmpPoint(node, offset, r.sn, r.so) >= 0 && cmpPoint(node, offset, r.en, r.eo) <= 0;
  }
  intersectsNode(node) {
    need(arguments, 1, 'intersectsNode'); needNode(node, 'intersectsNode', 1);
    const r = this[kG];
    if (rootOf(node) !== rootOf(r.sn)) return false;
    const p = node.parentNode;
    if (p === null) return true;
    const i = indexOf(node);
    return cmpPoint(p, i, r.en, r.eo) < 0 && cmpPoint(p, i + 1, r.sn, r.so) > 0;
  }
  cloneRange() { const c = new Range(), a = this[kG], b = c[kG]; b.sn = a.sn; b.so = a.so; b.en = a.en; b.eo = a.eo; return c; }
  detach() {}
  toString() {
    const r = this[kG];
    if (r.sn === r.en && isText(r.sn)) return r.sn.data.substring(r.so, r.eo);
    let s = '';
    if (isText(r.sn)) s += r.sn.data.substring(r.so);
    const top = this.commonAncestorContainer;
    for (let n = top; n; n = following(n, top)) {
      if (isText(n) && n !== r.sn && n !== r.en && contained(this, n)) s += n.data;
    }
    if (isText(r.en)) s += r.en.data.substring(0, r.eo);
    return s;
  }
  cloneContents() { return extract(this, 1); }
  extractContents() { const f = extract(this, 0); touch(this); return f; }
  deleteContents() { extract(this, 2); touch(this); }
  insertNode(node) {
    need(arguments, 1, 'insertNode'); needNode(node, 'insertNode', 1);
    const r = this[kG];
    const sn = r.sn;
    if (sn.nodeType === PI || sn.nodeType === COMMENT || (isText(sn) && sn.parentNode === null) || sn === node) throw dom("Failed to execute 'insertNode' on 'Range': The node to be inserted is not allowed here.", 'HierarchyRequestError');
    let ref = isText(sn) ? sn : (sn.childNodes[r.so] || null);
    const parent = ref === null ? sn : ref.parentNode;
    N.checkInsert(parent, node, ref);
    if (isText(sn)) ref = sn.splitText(r.so);
    if (node === ref) ref = ref.nextSibling;
    if (node.parentNode) node.parentNode.removeChild(node);
    let off = ref === null ? nodeLength(parent) : indexOf(ref);
    off += node.nodeType === FRAGMENT ? node.childNodes.length : 1;
    parent.insertBefore(node, ref);
    if (this.collapsed) { r.en = parent; r.eo = off; touch(this); }
  }
  surroundContents(np) {
    need(arguments, 1, 'surroundContents'); needNode(np, 'surroundContents', 1);
    const r = this[kG];
    for (let n = r.sn; n; n = n.parentNode) if (!isText(n) && !isInclusiveAncestor(n, r.en)) throw dom("Failed to execute 'surroundContents' on 'Range': The Range has partially selected a non-Text node.", 'InvalidStateError');
    for (let n = r.en; n; n = n.parentNode) if (!isText(n) && !isInclusiveAncestor(n, r.sn)) throw dom("Failed to execute 'surroundContents' on 'Range': The Range has partially selected a non-Text node.", 'InvalidStateError');
    if (np.nodeType === DOCUMENT || np.nodeType === DOCTYPE || np.nodeType === FRAGMENT) throw dom("Failed to execute 'surroundContents' on 'Range': The node provided is of an invalid type.", 'InvalidNodeTypeError');
    const f = this.extractContents();
    while (np.firstChild) np.removeChild(np.firstChild);
    this.insertNode(np);
    np.appendChild(f);
    this.selectNode(np);
  }
  createContextualFragment(html) {
    const r = this[kG];
    const ctx = r.sn.nodeType === ELEMENT ? r.sn : r.sn.parentElement || null;
    const f = fragmentFrom(ctx, String(html));
    revive(f);
    return f;
  }
  getBoundingClientRect() {
    let n = this.commonAncestorContainer;
    if (n.nodeType !== ELEMENT) n = n.parentElement || document.documentElement;
    return n ? elementRect.call(n) : new DOMRect();
  }
  getClientRects() { return new DOMRectList(tok, [this.getBoundingClientRect()]); }
}
for (const [k, v] of [['START_TO_START', 0], ['START_TO_END', 1], ['END_TO_END', 2], ['END_TO_START', 3]]) {
  Object.defineProperty(Range, k, { value: v, enumerable: true });
  Object.defineProperty(Range.prototype, k, { value: v, enumerable: true });
}
tag(Range, 'Range');
defG('Range', Range);
def(D, 'createRange', function createRange() { const r = new Range(); r[kG].sn = r[kG].en = this; return r; });

function parentOf(node) {
  const p = node.parentNode;
  if (p === null) throw dom('The node provided has no parent.', 'InvalidNodeTypeError');
  return p;
}
function checkPoint(node, offset, what) {
  if (node.nodeType === DOCTYPE) throw dom(`Failed to execute '${what}' on 'Range': The node provided is of type 'DocumentType'.`, 'InvalidNodeTypeError');
  if (offset > nodeLength(node)) throw dom(`Failed to execute '${what}' on 'Range': The offset ${offset} is larger than the node's length (${nodeLength(node)}).`, 'IndexSizeError');
}
function setBoundary(range, node, offset, start, what) {
  checkPoint(node, offset, what || (start ? 'setStart' : 'setEnd'));
  const r = range[kG];
  if (start) {
    if (rootOf(r.en) !== rootOf(node) || cmpPoint(node, offset, r.en, r.eo) > 0) { r.en = node; r.eo = offset; }
    r.sn = node; r.so = offset;
  } else {
    if (rootOf(r.sn) !== rootOf(node) || cmpPoint(node, offset, r.sn, r.so) < 0) { r.sn = node; r.so = offset; }
    r.en = node; r.eo = offset;
  }
}
function contained(range, n) {
  const r = range[kG];
  return rootOf(n) === rootOf(r.sn) && cmpPoint(n, 0, r.sn, r.so) > 0 && cmpPoint(n, nodeLength(n), r.en, r.eo) < 0;
}
function partial(range, n) {
  const r = range[kG];
  return isInclusiveAncestor(n, r.sn) !== isInclusiveAncestor(n, r.en);
}
function subRange(sn, so, en, eo) { const s = new Range(); const g = s[kG]; g.sn = sn; g.so = so; g.en = en; g.eo = eo; return s; }
// 中身を写す(1)・取り出す(0)・消す(2)
function extract(range, mode) {
  const clone = mode === 1;
  const r = range[kG];
  const sc = r.sn;
  const frag = (sc.nodeType === DOCUMENT ? sc : sc.ownerDocument).createDocumentFragment();
  if (range.collapsed) return frag;
  const { sn, so, en, eo } = r;
  if (sn === en && isCharData(sn)) {
    if (mode !== 2) { const c = sn.cloneNode(false); c.data = sn.substringData(so, eo - so); frag.appendChild(c); }
    if (!clone) sn.replaceData(so, eo - so, '');
    return frag;
  }
  let common = sn;
  while (!isInclusiveAncestor(common, en)) common = common.parentNode;
  let firstPartial = null, lastPartial = null;
  const kids = Array.from(common.childNodes);
  if (!isInclusiveAncestor(sn, en)) firstPartial = kids.find(k => partial(range, k)) || null;
  if (!isInclusiveAncestor(en, sn)) { for (let i = kids.length - 1; i >= 0; i--) if (partial(range, kids[i])) { lastPartial = kids[i]; break; } }
  const inner = kids.filter(k => contained(range, k));
  if (mode !== 2 && inner.some(k => k.nodeType === DOCTYPE)) throw dom("Failed to execute 'extractContents' on 'Range': The Range contains a doctype node.", 'HierarchyRequestError');
  let newNode, newOffset;
  if (isInclusiveAncestor(sn, en)) { newNode = sn; newOffset = so; }
  else { let ref = sn; while (!isInclusiveAncestor(ref.parentNode, en)) ref = ref.parentNode; newNode = ref.parentNode; newOffset = indexOf(ref) + 1; }
  if (mode === 2) {
    // 取り除くのは「中に含まれ、親が含まれていない」ノード
    const rm = [];
    const walk = n => { for (const k of Array.from(n.childNodes)) { if (contained(range, k)) rm.push(k); else walk(k); } };
    walk(common);
    if (isCharData(sn)) sn.replaceData(so, nodeLength(sn) - so, '');
    for (const k of rm) k.parentNode.removeChild(k);
    if (isCharData(en)) en.replaceData(0, eo, '');
    r.sn = r.en = newNode; r.so = r.eo = newOffset;
    return frag;
  }
  if (firstPartial && isCharData(firstPartial)) {
    const c = sn.cloneNode(false);
    c.data = sn.substringData(so, nodeLength(sn) - so);
    frag.appendChild(c);
    if (!clone) sn.replaceData(so, nodeLength(sn) - so, '');
  } else if (firstPartial) {
    const c = firstPartial.cloneNode(false);
    frag.appendChild(c);
    c.appendChild(extract(subRange(sn, so, firstPartial, nodeLength(firstPartial)), mode));
  }
  for (const k of inner) frag.appendChild(clone ? k.cloneNode(true) : k);
  if (lastPartial && isCharData(lastPartial)) {
    const c = en.cloneNode(false);
    c.data = en.substringData(0, eo);
    frag.appendChild(c);
    if (!clone) en.replaceData(0, eo, '');
  } else if (lastPartial) {
    const c = lastPartial.cloneNode(false);
    frag.appendChild(c);
    c.appendChild(extract(subRange(lastPartial, 0, en, eo), mode));
  }
  if (!clone) { r.sn = r.en = newNode; r.so = r.eo = newOffset; }
  return frag;
}

// ---- ProcessingInstruction の疑似属性 ----
const nameRe = /^[:A-Z_a-zÀ-ÖØ-öø-˿Ͱ-ͽͿ-῿‌-‍⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}][-.0-9:A-Z_a-z·À-ÖØ-öø-ͽͿ-῿‌-‍‿-⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�\u{10000}-\u{EFFFF}]*$/u;
const charsRe = /^[\t\n\r -퟿-�\u{10000}-\u{10FFFF}]*$/u;
const isXmlChar = c => c === 9 || c === 10 || c === 13 || (c >= 0x20 && c <= 0xD7FF) || (c >= 0xE000 && c <= 0xFFFD) || (c >= 0x10000 && c <= 0x10FFFF);
// data を PseudoAtts として読む。規則に合わなければ空
function piAttrs(data) {
  const out = [];
  const ws = c => c === ' ' || c === '\t' || c === '\r' || c === '\n';
  let i = 0;
  const n = data.length;
  const skip = () => { const s = i; while (i < n && ws(data[i])) i++; return i > s; };
  skip();
  while (i < n) {
    let j = i;
    while (j < n && !ws(data[j]) && data[j] !== '=') j++;
    const name = data.slice(i, j);
    if (!nameRe.test(name)) return [];
    i = j; skip();
    if (data[i] !== '=') return [];
    i++; skip();
    const q = data[i];
    if (q !== '"' && q !== "'") return [];
    i++;
    let v = '';
    for (;;) {
      if (i >= n) return [];
      const c = data[i];
      if (c === q) { i++; break; }
      if (c === '<') return [];
      if (c === '&') {
        const e = data.indexOf(';', i);
        if (e < 0) return [];
        const ref = data.slice(i + 1, e);
        let r;
        if (/^#[0-9]+$/.test(ref) || /^#x[0-9a-fA-F]+$/.test(ref)) {
          const code = ref[1] === 'x' ? parseInt(ref.slice(2), 16) : parseInt(ref.slice(1), 10);
          if (!isXmlChar(code)) return [];
          r = String.fromCodePoint(code);
        } else r = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" }[ref];
        if (r === undefined) return [];
        v += r; i = e + 1;
        continue;
      }
      v += c; i++;
    }
    if (out.some(a => a[0] === name)) return [];
    out.push([name, v]);
    if (i < n && !skip()) return [];
  }
  return out;
}
function piSet(pi, list) {
  pi.data = list.map(([k, v]) => `${k}="${v.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')}"`).join(' ');
}
function piName(name, what) {
  name = String(name);
  if (!nameRe.test(name)) throw dom(`Failed to execute '${what}' on 'ProcessingInstruction': '${name}' is not a valid attribute name.`, 'InvalidCharacterError');
  return name;
}
{
  const P = ProcessingInstruction.prototype;
  const m = {
    hasAttributes() { return piAttrs(this.data).length > 0; },
    getAttributeNames() { return piAttrs(this.data).map(a => a[0]); },
    getAttribute(name) { name = String(name); const a = piAttrs(this.data).find(a => a[0] === name); return a ? a[1] : null; },
    hasAttribute(name) { name = String(name); return piAttrs(this.data).some(a => a[0] === name); },
    setAttribute(name, value) {
      name = piName(name, 'setAttribute'); value = String(value);
      if (!charsRe.test(value)) throw dom("Failed to execute 'setAttribute' on 'ProcessingInstruction': The value contains an invalid character.", 'InvalidCharacterError');
      const l = piAttrs(this.data);
      const a = l.find(a => a[0] === name);
      if (a) a[1] = value; else l.push([name, value]);
      piSet(this, l);
    },
    removeAttribute(name) {
      name = String(name);
      const l = piAttrs(this.data);
      const i = l.findIndex(a => a[0] === name);
      if (i < 0) return;
      l.splice(i, 1);
      piSet(this, l);
    },
    toggleAttribute(name, force) {
      name = piName(name, 'toggleAttribute');
      const l = piAttrs(this.data);
      const i = l.findIndex(a => a[0] === name);
      if (i >= 0) {
        if (force === undefined || !force) { l.splice(i, 1); piSet(this, l); return false; }
        return true;
      }
      if (force === undefined || force) { l.push([name, '']); piSet(this, l); return true; }
      return false;
    },
  };
  for (const k of Object.keys(m)) def(P, k, m[k]);
  Object.defineProperty(m.toggleAttribute, 'length', { value: 1 });
  Object.defineProperty(m.setAttribute, 'length', { value: 2 });
}

// ---- Selection ----
const kS = Symbol('selection');
// 選択が変わった。アプリに知らせ、selectionchange を（まだ出す予定がなければ）1 つ出す
let selQueued = false;
function selChanged() {
  N.selChanged();
  if (selQueued) return;
  selQueued = true;
  setTimeout(() => { selQueued = false; document.dispatchEvent(new Event('selectionchange')); }, 0);
}
// 選択の範囲を書き換えた
function touch(r) { if (theSelection[kS].range === r) selChanged(); }
class Selection {
  constructor(t) { if (t !== tok) illegal(); def(this, kS, { range: null, backward: false }); }
  get rangeCount() { return this[kS].range ? 1 : 0; }
  get anchorNode() { const s = this[kS]; return s.range ? (s.backward ? s.range.endContainer : s.range.startContainer) : null; }
  get anchorOffset() { const s = this[kS]; return s.range ? (s.backward ? s.range.endOffset : s.range.startOffset) : 0; }
  get focusNode() { const s = this[kS]; return s.range ? (s.backward ? s.range.startContainer : s.range.endContainer) : null; }
  get focusOffset() { const s = this[kS]; return s.range ? (s.backward ? s.range.startOffset : s.range.endOffset) : 0; }
  get isCollapsed() { const s = this[kS]; return !s.range || s.range.collapsed; }
  get type() { const s = this[kS]; return !s.range ? 'None' : s.range.collapsed ? 'Caret' : 'Range'; }
  get direction() { const s = this[kS]; return !s.range || s.range.collapsed ? 'none' : s.backward ? 'backward' : 'forward'; }
  getRangeAt(i) {
    const s = this[kS];
    if ((i >>> 0) !== 0 || !s.range) throw dom(`Failed to execute 'getRangeAt' on 'Selection': ${i >>> 0} is not a valid index.`, 'IndexSizeError');
    return s.range;
  }
  addRange(r) { const s = this[kS]; if (!s.range && rootOf(r.startContainer) === document) { s.range = r; s.backward = false; selChanged(); } }
  removeRange(r) { const s = this[kS]; if (s.range !== r) throw dom("Failed to execute 'removeRange' on 'Selection': The given range isn't in document.", 'NotFoundError'); s.range = null; selChanged(); }
  removeAllRanges() { if (this[kS].range) { this[kS].range = null; selChanged(); } }
  empty() { this.removeAllRanges(); }
  collapse(node, offset = 0) {
    if (node === null) { this.removeAllRanges(); return; }
    const r = new Range(); r.setStart(node, offset); this[kS].range = r; this[kS].backward = false; selChanged();
  }
  setPosition(node, offset = 0) { this.collapse(node, offset); }
  collapseToStart() { const s = this[kS]; if (!s.range) throw dom("Failed to execute 'collapseToStart' on 'Selection': there is no selection.", 'InvalidStateError'); this.collapse(s.range.startContainer, s.range.startOffset); }
  collapseToEnd() { const s = this[kS]; if (!s.range) throw dom("Failed to execute 'collapseToEnd' on 'Selection': there is no selection.", 'InvalidStateError'); this.collapse(s.range.endContainer, s.range.endOffset); }
  extend(node, offset = 0) {
    const s = this[kS];
    if (!s.range) throw dom("Failed to execute 'extend' on 'Selection': This Selection object doesn't have any Ranges.", 'InvalidStateError');
    this.setBaseAndExtent(this.anchorNode, this.anchorOffset, node, offset);
  }
  setBaseAndExtent(an, ao, fn, fo) {
    const r = new Range();
    const back = rootOf(an) === rootOf(fn) && cmpPoint(fn, fo >>> 0, an, ao >>> 0) < 0;
    if (back) { r.setStart(fn, fo); r.setEnd(an, ao); } else { r.setStart(an, ao); r.setEnd(fn, fo); }
    this[kS].range = r; this[kS].backward = back; selChanged();
  }
  selectAllChildren(node) { const r = new Range(); r.selectNodeContents(node); this[kS].range = r; this[kS].backward = false; selChanged(); }
  deleteFromDocument() { const s = this[kS]; if (s.range) s.range.deleteContents(); }
  containsNode(node, partly = false) {
    const s = this[kS];
    if (!s.range || rootOf(node) !== rootOf(s.range.startContainer)) return false;
    if (partly) return s.range.intersectsNode(node);
    const p = node.parentNode;
    if (!p) return false;
    const i = indexOf(node);
    return s.range.isPointInRange(p, i) && s.range.isPointInRange(p, i + 1);
  }
  modify() {}
  toString() { const s = this[kS]; return s.range ? s.range.toString() : ''; }
}
tag(Selection, 'Selection');
defG('Selection', Selection);
const theSelection = new Selection(tok);
def(D, 'getSelection', function getSelection() { return theSelection; });
defG('getSelection', function getSelection() { return theSelection; });

// ---- document の残り ----
getters(D, {
  hidden() { return false; },
  visibilityState() { return 'visible'; },
  webkitHidden() { return false; },
  webkitVisibilityState() { return 'visible'; },
  designMode() { return 'off'; },
  fullscreenElement() { return null; },
  fullscreenEnabled() { return false; },
  pictureInPictureElement() { return null; },
  pointerLockElement() { return null; },
});
Object.defineProperty(D, 'designMode', { get() { return 'off'; }, set(v) {}, enumerable: true, configurable: true });

for (const [k, v] of [['queryCommandState', false], ['queryCommandIndeterminate', false], ['queryCommandValue', '']]) {
  def(D, k, function () { return v; });
}

// document.write: 実行中のスクリプトの後ろ（なければ body の最後）に入れる。ひとまとまりの HTML として読む
let lastWritten = null;
let bodyWritten = null;
function write(...args) {
  const html = args.map(String).join('');
  const cur = document.currentScript;
  const parent = (cur && cur.parentNode) || document.body || document.documentElement;
  if (!parent) return;
  const f = fragmentFrom(parent.nodeType === ELEMENT ? parent : null, html);
  revive(f);
  // head の中では、head に入れない要素から後ろは body の先頭に入る
  if (parent === document.head && document.body) {
    let n = f.firstChild;
    while (n && (n.nodeType === ELEMENT ? /^(base|basefont|bgsound|link|meta|noframes|noscript|script|style|template|title)$/.test(n.localName) : n.nodeType !== TEXT || !n.data.trim())) n = n.nextSibling;
    if (n) {
      const rest = document.createDocumentFragment();
      while (n) { const next = n.nextSibling; rest.appendChild(n); n = next; }
      const end = rest.lastChild;
      const at = bodyWritten && bodyWritten.parentNode === document.body ? bodyWritten.nextSibling : document.body.firstChild;
      document.body.insertBefore(rest, at);
      bodyWritten = end;
    }
  }
  const last = f.lastChild;
  if (!last) return;
  let after = cur && cur.parentNode ? cur : null;
  if (lastWritten && lastWritten.script === cur && lastWritten.node.parentNode === parent) after = lastWritten.node;
  if (after) parent.insertBefore(f, after.nextSibling);
  else parent.appendChild(f);
  lastWritten = { script: cur, node: last };
}
def(D, 'write', function (...a) { write(...a); });
def(D, 'writeln', function (...a) { write(...a, '\n'); });
def(D, 'open', function () { return this; });
def(D, 'close', function () {});

// ---- DOMImplementation・DOMParser ----
const kDoc = Symbol('doc');
class DOMImplementation {
  constructor(t, d) { if (t !== tok) illegal(); def(this, kDoc, d); }
  createDocumentType(qualifiedName, publicId, systemId) {
    if (arguments.length < 3) throw new TypeError(`Failed to execute 'createDocumentType' on 'DOMImplementation': 3 arguments required, but only ${arguments.length} present.`);
    return N.createDoctype(this[kDoc], String(qualifiedName), String(publicId), String(systemId));
  }
  createDocument(namespace, qualifiedName, doctype = null) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'createDocument' on 'DOMImplementation': 2 arguments required, but only ${arguments.length} present.`);
    const ns = namespace === null || namespace === undefined ? null : String(namespace);
    const q = qualifiedName === null ? '' : String(qualifiedName);
    if (doctype !== null && !(doctype instanceof DocumentType)) throw new TypeError("Failed to execute 'createDocument' on 'DOMImplementation': parameter 3 is not of type 'DocumentType'.");
    const type = ns === 'http://www.w3.org/1999/xhtml' ? 'application/xhtml+xml' : ns === 'http://www.w3.org/2000/svg' ? 'image/svg+xml' : 'application/xml';
    const d = N.newDoc(true, type, false, false);
    const el = q === '' ? null : d.createElementNS(ns, q);
    if (doctype) d.appendChild(doctype);
    if (el) d.appendChild(el);
    return d;
  }
  createHTMLDocument(title) {
    const d = N.newDoc(false, 'text/html', false, false);
    d.appendChild(N.createDoctype(d, 'html', '', ''));
    const html = d.createElement('html');
    d.appendChild(html);
    html.appendChild(d.createElement('head'));
    if (title !== undefined) {
      const t = d.createElement('title');
      t.appendChild(d.createTextNode(String(title)));
      html.firstChild.appendChild(t);
    }
    html.appendChild(d.createElement('body'));
    return d;
  }
  hasFeature() { return true; }
}
tag(DOMImplementation, 'DOMImplementation');
Object.defineProperty(HTMLScriptElement, 'supports', {
  value: function supports(type) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'supports' on 'HTMLScriptElement': 1 argument required, but only 0 present.");
    type = String(type);
    return type === 'classic' || type === 'module' || type === 'importmap';
  },
  writable: true, enumerable: true, configurable: true,
});
defG('DOMImplementation', DOMImplementation);
const impls = new WeakMap();
Object.defineProperty(D, 'implementation', {
  get() { let i = impls.get(this); if (!i) { N.isDoc(this); i = new DOMImplementation(tok, this); impls.set(this, i); } return i; },
  enumerable: true, configurable: true,
});
if (typeof gl.DOMParser !== 'function') {
  const types = ['text/html', 'text/xml', 'application/xml', 'application/xhtml+xml', 'image/svg+xml'];
  class DOMParser {
    parseFromString(string, type) {
      if (arguments.length < 2) throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': 2 arguments required, but only ${arguments.length} present.`);
      string = String(string);
      type = String(type);
      if (!types.includes(type)) throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': The provided value '${type}' is not a valid enum value of type DOMParserSupportedType.`);
      if (type === 'text/html') {
        const d = N.newDoc(false, type, true, false);
        N.parseHtml(d, string, false);
        return d;
      }
      const d = N.newDoc(true, type, true, false);
      if (!N.parseXml(d, string)) {
        while (d.firstChild) d.removeChild(d.firstChild);
        const e = d.createElementNS('http://www.mozilla.org/newlayout/xml/parsererror.xml', 'parsererror');
        d.appendChild(e);
      }
      return d;
    }
  }
  tag(DOMParser, 'DOMParser');
  defG('DOMParser', DOMParser);
}

def(Document, 'parseHTMLUnsafe', function parseHTMLUnsafe(html) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'parseHTMLUnsafe' on 'Document': 1 argument required, but only 0 present.");
  const d = N.newDoc(false, 'text/html', true, false);
  N.parseHtml(d, String(html), true);
  return d;
});


// ---- XML のシリアライズ（DOM Parsing） ----
const HTMLNS = 'http://www.w3.org/1999/xhtml', XMLNS_NS = 'http://www.w3.org/2000/xmlns/', XML_NS = 'http://www.w3.org/XML/1998/namespace';
const badChar = { test(t) { for (const c of t) { const x = c.codePointAt(0); if (!(x === 9 || x === 10 || x === 13 || (x >= 0x20 && x <= 0xD7FF) || (x >= 0xE000 && x <= 0xFFFD) || (x >= 0x10000 && x <= 0x10FFFF))) return true; } return false; } };
const xmlName = /^[A-Za-z_À-˿Ͱ-ͽͿ-῿‌-‍⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�][A-Za-z0-9_.\-·À-˿̀-ͯͰ-ͽͿ-῿‌-‍‿-⁀⁰-↏Ⰰ-⿯、-퟿豈-﷏ﷰ-�]*$/;
const pubidChar = /^[ \u000D\u000A a-zA-Z0-9\-'()+,.\/:=?;!*#@$_%]*$/;
const nk = ns => ns === null ? '\0' : ns;
const mapCopy = m => { const c = new Map(); for (const [k, v] of m) c.set(k, v.slice()); return c; };
const mapFound = (m, ns, p) => { const c = m.get(nk(ns)); return !!c && c.includes(p); };
const mapAdd = (m, ns, p) => { const c = m.get(nk(ns)); if (c) c.push(p); else m.set(nk(ns), [p]); };
function preferred(m, ns, pref) {
  const c = m.get(nk(ns));
  if (!c) return null;
  if (pref !== null && c.includes(pref)) return pref;
  return c[c.length - 1];
}
function genPrefix(m, ns, idx) { const p = 'ns' + idx.v++; mapAdd(m, ns, p); return p; }
function attrValue(v, rwf) {
  if (rwf && badChar.test(v)) throw new Error('bad char');
  return v.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/\t/g, '&#9;').replace(/\n/g, '&#xA;').replace(/\r/g, '&#xD;');
}
function xmlAttrs(el, map, idx, local, ignoreDef, rwf) {
  let out = '';
  const seen = new Set();
  for (const a of Array.from(el.attributes)) {
    const an = a.namespaceURI === '' ? null : a.namespaceURI;
    const key = (an === null ? '\0' : an) + '|' + a.localName;
    if (rwf && seen.has(key)) throw new Error('dup attr');
    seen.add(key);
    let cand = null;
    if (an !== null) {
      const prefix = a.prefix;
      cand = preferred(map, an, prefix);
      if (an === XMLNS_NS) {
        if (a.value === XML_NS || (prefix === null && ignoreDef) || (prefix !== null && (!local.has(a.localName) || local.get(a.localName) !== a.value) && mapFound(map, a.value, a.localName))) continue;
        if (rwf && a.value === XMLNS_NS) throw new Error('xmlns value');
        if (rwf && a.value === '') throw new Error('empty xmlns');
        if (prefix === 'xmlns') cand = 'xmlns';
      } else if (cand === null) {
        if (prefix !== null && !local.has(prefix)) cand = prefix;
        else cand = genPrefix(map, an, idx);
        mapAdd(map, an, cand);
        local.set(cand, an);
        out += ' xmlns:' + cand + '="' + attrValue(an, rwf) + '"';
      }
    }
    out += ' ';
    if (cand !== null) out += cand + ':';
    if (rwf && (a.localName.includes(':') || !xmlName.test(a.localName) || (a.localName === 'xmlns' && an === null))) throw new Error('bad attr name');
    out += a.localName + '="' + attrValue(a.value, rwf) + '"';
  }
  return out;
}
const voidHtml = new Set(['area', 'base', 'basefont', 'bgsound', 'br', 'col', 'embed', 'frame', 'hr', 'img', 'input', 'keygen', 'link', 'menuitem', 'meta', 'param', 'source', 'track', 'wbr']);
function xmlElement(el, ns0, pmap, idx, rwf) {
  const ln = el.localName;
  if (rwf && (ln.includes(':') || !xmlName.test(ln))) throw new Error('bad name');
  let markup = '<', qn = '', skip = false, ignoreDef = false;
  const map = mapCopy(pmap);
  const local = new Map();
  let localDefault = null;
  for (const a of Array.from(el.attributes)) {
    if (a.namespaceURI !== XMLNS_NS) continue;
    if (a.prefix === null) { localDefault = a.value; continue; }
    const pd = a.localName;
    let nd = a.value;
    if (nd === XML_NS) continue;
    if (nd === '') nd = null;
    if (mapFound(map, nd, pd)) continue;
    mapAdd(map, nd, pd);
    local.set(pd, nd === null ? '' : nd);
  }
  let inherited = ns0;
  const ns = el.namespaceURI === '' ? null : el.namespaceURI;
  if (inherited === ns) {
    if (localDefault !== null) ignoreDef = true;
    qn = ns === XML_NS ? 'xml:' + ln : ln;
    markup += qn;
  } else {
    let prefix = el.prefix;
    let cand = preferred(map, ns, prefix);
    if (prefix === 'xmlns') {
      if (rwf) throw new Error('xmlns prefix');
      cand = prefix;
    }
    if (cand !== null) {
      qn = cand + ':' + ln;
      if (localDefault !== null && localDefault !== XML_NS) inherited = localDefault === '' ? null : localDefault;
      markup += qn;
    } else if (prefix !== null) {
      if (local.has(prefix)) prefix = genPrefix(map, ns, idx); else mapAdd(map, ns, prefix);
      qn = prefix + ':' + ln;
      markup += qn + ' xmlns:' + prefix + '="' + attrValue(ns === null ? '' : ns, rwf) + '"';
      if (localDefault !== null) inherited = localDefault === '' ? null : localDefault;
    } else if (localDefault === null || localDefault !== ns) {
      ignoreDef = true;
      qn = ln;
      inherited = ns;
      markup += qn + ' xmlns="' + attrValue(ns === null ? '' : ns, rwf) + '"';
    } else {
      qn = ln;
      inherited = ns;
      markup += qn;
    }
  }
  markup += xmlAttrs(el, map, idx, local, ignoreDef, rwf);
  const empty = ns === HTMLNS && ln === 'template' ? false : !el.firstChild;
  if (ns === HTMLNS && empty && voidHtml.has(ln)) { markup += ' /'; skip = true; }
  else if (ns !== HTMLNS && empty) { markup += '/'; skip = true; }
  markup += '>';
  if (skip) return markup;
  if (ns === HTMLNS && ln === 'template') markup += xmlKids(el.content, inherited, map, idx, rwf);
  else markup += xmlKids(el, inherited, map, idx, rwf);
  return markup + '</' + qn + '>';
}
function xmlKids(n, ns, map, idx, rwf) {
  let s = '';
  for (let c = n.firstChild; c; c = c.nextSibling) s += xmlNode(c, ns, map, idx, rwf);
  return s;
}
function xmlNode(n, ns, map, idx, rwf) {
  switch (n.nodeType) {
    case 1: return xmlElement(n, ns, map, idx, rwf);
    case 9:
      if (rwf && !n.documentElement) throw new Error('no root');
      return xmlKids(n, ns, map, idx, rwf);
    case 8:
      if (rwf && (badChar.test(n.data) || n.data.includes('--') || n.data.endsWith('-'))) throw new Error('bad comment');
      return '<!--' + n.data + '-->';
    case 4: return '<![CDATA[' + n.data + ']]>';
    case 3:
      if (rwf && badChar.test(n.data)) throw new Error('bad text');
      return n.data.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    case 11: return xmlKids(n, ns, map, idx, rwf);
    case 10: {
      if (rwf && !pubidChar.test(n.publicId)) throw new Error('bad pubid');
      if (rwf && (badChar.test(n.systemId) || (n.systemId.includes('"') && n.systemId.includes("'")))) throw new Error('bad sysid');
      const q = id => (id.includes('"') ? "'" : '"') + id + (id.includes('"') ? "'" : '"');
      let m = '<!DOCTYPE ' + n.name;
      if (n.publicId !== '') m += ' PUBLIC ' + q(n.publicId);
      if (n.systemId !== '' && n.publicId === '') m += ' SYSTEM';
      if (n.systemId !== '') m += ' ' + q(n.systemId);
      return m + '>';
    }
    case 7:
      if (rwf && (n.target.includes(':') || n.target.toLowerCase() === 'xml')) throw new Error('bad pi target');
      if (rwf && (badChar.test(n.data) || n.data.includes('?>'))) throw new Error('bad pi');
      return '<?' + n.target + ' ' + n.data + '?>';
    case 2: return '';
    default: throw new TypeError('Only Nodes and Attrs can be serialized by this algorithm.');
  }
}
function xmlSerialize(node, rwf) {
  const map = new Map([[XML_NS, ['xml']]]);
  try { return xmlNode(node, null, map, { v: 1 }, rwf); }
  catch (e) { if (e instanceof TypeError) throw e; throw dom('The node could not be serialized as XML.', 'InvalidStateError'); }
}
class XMLSerializer {
  serializeToString(root) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'serializeToString' on 'XMLSerializer': 1 argument required, but only 0 present.");
    if (!(root instanceof Node)) throw new TypeError("Failed to execute 'serializeToString' on 'XMLSerializer': parameter 1 is not of type 'Node'.");
    return xmlSerialize(root, false);
  }
}
tag(XMLSerializer, 'XMLSerializer');
defG('XMLSerializer', XMLSerializer);
const isXmlDoc = d => d && d.contentType !== 'text/html';
for (const [P, name] of [[Element.prototype, 'innerHTML'], [Element.prototype, 'outerHTML'], [ShadowRoot.prototype, 'innerHTML']]) {
  const d = Object.getOwnPropertyDescriptor(P, name);
  if (!d || !d.get) continue;
  const g = d.get;
  Object.defineProperty(P, name, { ...d, get: { [name]() {
    if (!isXmlDoc(this.ownerDocument)) return g.call(this);
    if (name === 'outerHTML') return xmlSerialize(this, true);
    const n = this instanceof HTMLTemplateElement ? this.content : this;
    let r = '';
    for (let c = n.firstChild; c; c = c.nextSibling) r += xmlSerialize(c, true);
    return r;
  } }[name] });
}

// ---- HTML の部分更新（appendHTML・beforeHTML・setHTML など） ----
const SVGNS = 'http://www.w3.org/2000/svg';
const isScriptEl = n => n.nodeType === 1 && n.localName === 'script' && (n.namespaceURI === HTMLNS || n.namespaceURI === SVGNS);
const isHtmlEl = n => n.nodeType === 1 && n.localName === 'html' && n.namespaceURI === HTMLNS;
const isTemplateEl = n => n.nodeType === 1 && n.localName === 'template' && n.namespaceURI === HTMLNS;
function partialFrag(context, html, options) {
  if (options !== undefined && options !== null && typeof options !== 'object' && typeof options !== 'function') throw new TypeError('The provided value is not of type SetHTMLUnsafeOptions.');
  const frag = N.parseFragment(context, String(html));
  if (options && options.runScripts) revive(frag);
  return frag;
}
function directMethod(name, safe, apply) {
  const o = { [name](html, options) {
    if (arguments.length < 1) throw new TypeError(`Failed to execute '${name}' on 'Element': 1 argument required, but only 0 present.`);
    if (name !== 'setHTML' && name !== 'setHTMLUnsafe' && isHtmlEl(this)) throw dom(`Failed to execute '${name}' on 'Element': The element is an html element.`, 'HierarchyRequestError');
    if (this.nodeType === 1 && isScriptEl(this)) { String(html); return; }
    const host = this instanceof ShadowRoot ? this.host : this;
    const target = isTemplateEl(this) ? this.content : this;
    const frag = partialFrag(host, html, options);
    apply(target, frag);
    N.assignDeclarative(target);
  } };
  return o[name];
}
function posMethod(name, safe, apply) {
  const o = { [name](html, options) {
    if (arguments.length < 1) throw new TypeError(`Failed to execute '${name}': 1 argument required, but only 0 present.`);
    const parent = this.parentNode;
    if (parent === null) return;
    if (parent.nodeType === 9 || (parent.nodeType === 11 && !(parent instanceof ShadowRoot) && !N.isTemplateContent(parent)) || isHtmlEl(parent) || isTemplateEl(parent)) throw dom(`Failed to execute '${name}': The parent is not valid for this operation.`, 'HierarchyRequestError');
    if (isScriptEl(parent)) { String(html); return; }
    const ctx = parent instanceof ShadowRoot ? parent.host : parent;
    const frag = partialFrag(ctx, html, options);
    apply(this, frag);
    N.assignDeclarative(parent);
  } };
  return o[name];
}
{
  const defM = (P, f) => Object.defineProperty(P, f.name, { value: f, writable: true, configurable: true, enumerable: true });
  for (const safe of [false]) {
    const sfx = 'Unsafe';
    for (const P of [Element.prototype, ShadowRoot.prototype]) {
      defM(P, directMethod('appendHTML' + sfx, safe, (t, f) => t.append(f)));
      defM(P, directMethod('prependHTML' + sfx, safe, (t, f) => t.prepend(f)));
      defM(P, directMethod('setHTML' + sfx, safe, (t, f) => t.replaceChildren(f)));
    }
    for (const P of [Element.prototype, CharacterData.prototype]) {
      defM(P, posMethod('beforeHTML' + sfx, safe, (t, f) => t.before(f)));
      defM(P, posMethod('afterHTML' + sfx, safe, (t, f) => t.after(f)));
      defM(P, posMethod('replaceWithHTML' + sfx, safe, (t, f) => t.replaceWith(f)));
    }
  }
}

// ---- コンストラクタ ----
function factory(name, make, base) {
  const f = { [name]: function (...a) { if (new.target === undefined) throw new TypeError(`Failed to construct '${name}': Please use the 'new' operator, this DOM object constructor cannot be called as a function.`); return make(...a); } }[name];
  f.prototype = base.prototype;
  Object.defineProperty(f, 'prototype', { writable: false });
  defG(name, f);
  return f;
}
// 既にあるインターフェイスのコンストラクタを差し替える（prototype は同じ）
function replace(name, make) {
  const old = gl[name];
  const f = factory(name, make, old);
  Object.setPrototypeOf(f, Object.getPrototypeOf(old));
  def(old.prototype, 'constructor', f);
}
replace('Text', (d) => document.createTextNode(d === undefined ? '' : String(d)));
replace('Document', () => N.newDoc(true, 'application/xml', false, true));
replace('Comment', (d) => document.createComment(d === undefined ? '' : String(d)));
replace('DocumentFragment', () => document.createDocumentFragment());
factory('Image', (w, h) => {
  const e = document.createElement('img');
  if (w !== undefined) e.width = w;
  if (h !== undefined) e.height = h;
  return e;
}, HTMLImageElement);
factory('Option', (text, value, defaultSelected, selected) => {
  const e = document.createElement('option');
  if (text !== undefined && String(text) !== '') e.appendChild(document.createTextNode(String(text)));
  if (value !== undefined) e.setAttribute('value', String(value));
  if (defaultSelected) e.setAttribute('selected', '');
  e.selected = !!selected;
  return e;
}, HTMLOptionElement);
factory('Audio', (src) => {
  const e = document.createElement('audio');
  e.setAttribute('preload', 'auto');
  if (src !== undefined) e.setAttribute('src', String(src));
  return e;
}, HTMLAudioElement);

// ---- 名前空間の探索（DOM Standard の locate a namespace / locate a namespace prefix） ----
function locateNs(n, prefix) {
  switch (n.nodeType) {
    case ELEMENT: {
      if (n.namespaceURI !== null && n.prefix === prefix) return n.namespaceURI;
      for (const a of Array.from(n.attributes)) {
        if (a.namespaceURI === XMLNS_NS && ((a.prefix === 'xmlns' && a.localName === prefix) || (a.prefix === null && a.localName === 'xmlns' && prefix === null))) return a.value === '' ? null : a.value;
      }
      const p = n.parentElement;
      return p ? locateNs(p, prefix) : null;
    }
    case DOCUMENT: return n.documentElement ? locateNs(n.documentElement, prefix) : null;
    case DOCTYPE: case FRAGMENT: return null;
    case 2: return n.ownerElement ? locateNs(n.ownerElement, prefix) : null;
    default: { const p = n.parentElement; return p ? locateNs(p, prefix) : null; }
  }
}
function locatePrefix(el, ns) {
  if (el.namespaceURI === ns && el.prefix !== null) return el.prefix;
  for (const a of Array.from(el.attributes)) if (a.prefix === 'xmlns' && a.value === ns) return a.localName;
  const p = el.parentElement;
  return p ? locatePrefix(p, ns) : null;
}
const nsArg = v => (v === null || v === undefined || v === '') ? null : String(v);
def(Node.prototype, 'lookupNamespaceURI', function lookupNamespaceURI(prefix) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'lookupNamespaceURI' on 'Node': 1 argument required, but only 0 present.");
  return locateNs(this, nsArg(prefix));
});
def(Node.prototype, 'lookupPrefix', function lookupPrefix(ns) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'lookupPrefix' on 'Node': 1 argument required, but only 0 present.");
  ns = nsArg(ns);
  if (ns === null) return null;
  switch (this.nodeType) {
    case ELEMENT: return locatePrefix(this, ns);
    case DOCUMENT: return this.documentElement ? locatePrefix(this.documentElement, ns) : null;
    case DOCTYPE: case FRAGMENT: return null;
    case 2: return this.ownerElement ? locatePrefix(this.ownerElement, ns) : null;
    default: { const p = this.parentElement; return p ? locatePrefix(p, ns) : null; }
  }
});
def(Node.prototype, 'isDefaultNamespace', function isDefaultNamespace(ns) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'isDefaultNamespace' on 'Node': 1 argument required, but only 0 present.");
  return nsArg(ns) === locateNs(this, null);
});

// ---- 表（HTMLTableElement・HTMLTableSectionElement・HTMLTableRowElement・HTMLTableCellElement） ----
const HTML_NS = 'http://www.w3.org/1999/xhtml';
const isH = (n, name) => n !== null && n.nodeType === ELEMENT && n.namespaceURI === HTML_NS && n.localName === name;
const brand = (o, ...n) => { if (!n.some(x => isH(o, x))) throw new TypeError('Illegal invocation'); return o; };
const mk = (o, name) => o.ownerDocument.createElementNS(HTML_NS, name);
const childH = (p, name) => { for (let c = p.firstElementChild; c; c = c.nextElementSibling) if (isH(c, name)) return c; return null; };
const lastChildH = (p, name) => { for (let c = p.lastElementChild; c; c = c.previousElementSibling) if (isH(c, name)) return c; return null; };
const long = v => v | 0;
const idx = v => v === undefined ? -1 : long(v);
const indexSize = () => dom('The index provided is outside the valid range.', 'IndexSizeError');
const reqArg = (n, a, c, m) => { if (n < a) throw new TypeError("Failed to execute '" + m + "' on '" + c + "': " + a + ' argument required, but only ' + n + ' present.'); };
// 表の最初の caption・colgroup でない子の前（なければ最後）
const afterCaptionsRef = t => { for (let c = t.firstElementChild; c; c = c.nextElementSibling) if (!isH(c, 'caption') && !isH(c, 'colgroup')) return c; return null; };
function accessorsOf(proto, name, get, set) {
  Object.defineProperty(proto, name, { get, set, enumerable: true, configurable: true });
}
const Table = HTMLTableElement.prototype;
accessorsOf(Table, 'rows', function() { return N.tableList(brand(this, 'table'), 0); });
accessorsOf(Table, 'tBodies', function() { return N.tableList(brand(this, 'table'), 1); });
accessorsOf(Table, 'caption', function() { return childH(brand(this, 'table'), 'caption'); }, function(v) {
  brand(this, 'table');
  if (v === undefined) v = null;
  if (v !== null && !(v instanceof HTMLTableCaptionElement)) throw new TypeError("Failed to set the 'caption' property on 'HTMLTableElement': The provided value is not of type 'HTMLTableCaptionElement'.");
  this.deleteCaption();
  if (v !== null) this.insertBefore(v, this.firstChild);
});
function sectionAccessor(prop, name, create, del, place) {
  accessorsOf(Table, prop, function() { return childH(brand(this, 'table'), name); }, function(v) {
    brand(this, 'table');
    if (v === undefined) v = null;
    if (v !== null && !(v instanceof HTMLTableSectionElement)) throw new TypeError("Failed to set the '" + prop + "' property on 'HTMLTableElement': The provided value is not of type 'HTMLTableSectionElement'.");
    if (v !== null && !isH(v, name)) throw dom("Failed to set the '" + prop + "' property on 'HTMLTableElement': Not a " + name + ' element.', 'HierarchyRequestError');
    this[del]();
    if (v !== null) this.insertBefore(v, place(this));
  });
  def(Table, create, function() {
    brand(this, 'table');
    let e = childH(this, name);
    if (e === null) { e = mk(this, name); this.insertBefore(e, place(this)); }
    return e;
  });
  def(Table, del, function() { const e = childH(brand(this, 'table'), name); if (e !== null) e.remove(); });
}
sectionAccessor('tHead', 'thead', 'createTHead', 'deleteTHead', afterCaptionsRef);
sectionAccessor('tFoot', 'tfoot', 'createTFoot', 'deleteTFoot', () => null);
def(Table, 'createCaption', function createCaption() {
  brand(this, 'table');
  let e = childH(this, 'caption');
  if (e === null) { e = mk(this, 'caption'); this.insertBefore(e, this.firstChild); }
  return e;
});
def(Table, 'deleteCaption', function deleteCaption() { const e = childH(brand(this, 'table'), 'caption'); if (e !== null) e.remove(); });
def(Table, 'createTBody', function createTBody() {
  brand(this, 'table');
  const e = mk(this, 'tbody');
  const last = lastChildH(this, 'tbody');
  this.insertBefore(e, last === null ? null : last.nextSibling);
  return e;
});
def(Table, 'insertRow', function insertRow() {
  brand(this, 'table');
  const index = idx(arguments[0]);
  const rows = this.rows;
  if (index < -1 || index > rows.length) throw indexSize();
  const tr = mk(this, 'tr');
  if (index === -1 || index === rows.length) {
    if (rows.length === 0) {
      let b = lastChildH(this, 'tbody');
      if (b === null) { b = mk(this, 'tbody'); this.appendChild(b); }
      b.appendChild(tr);
    } else {
      rows[rows.length - 1].parentNode.appendChild(tr);
    }
  } else {
    const r = rows[index];
    r.parentNode.insertBefore(tr, r);
  }
  return tr;
});
def(Table, 'deleteRow', function deleteRow(index) {
  brand(this, 'table');
  reqArg(arguments.length, 1, 'HTMLTableElement', 'deleteRow');
  index = long(index);
  const rows = this.rows;
  if (index < -1 || index >= rows.length) throw indexSize();
  if (index === -1) { if (rows.length > 0) rows[rows.length - 1].remove(); } else rows[index].remove();
});

const Section = HTMLTableSectionElement.prototype;
const secBrand = o => brand(o, 'thead', 'tbody', 'tfoot');
accessorsOf(Section, 'rows', function() { return N.tableList(secBrand(this), 2); });
def(Section, 'insertRow', function insertRow() {
  secBrand(this);
  const index = idx(arguments[0]);
  const rows = this.rows;
  if (index < -1 || index > rows.length) throw indexSize();
  const tr = mk(this, 'tr');
  this.insertBefore(tr, index === -1 || index === rows.length ? null : rows[index]);
  return tr;
});
def(Section, 'deleteRow', function deleteRow(index) {
  secBrand(this);
  reqArg(arguments.length, 1, 'HTMLTableSectionElement', 'deleteRow');
  index = long(index);
  const rows = this.rows;
  if (index < -1 || index >= rows.length) throw indexSize();
  if (index === -1) { if (rows.length > 0) rows[rows.length - 1].remove(); } else rows[index].remove();
});

const Row = HTMLTableRowElement.prototype;
const trBrand = o => brand(o, 'tr');
const tableOf = tr => { for (let p = tr.parentNode; p; p = p.parentNode) if (isH(p, 'table')) return p; return null; };
accessorsOf(Row, 'cells', function() { return N.tableList(trBrand(this), 3); });
accessorsOf(Row, 'rowIndex', function() {
  trBrand(this);
  const t = tableOf(this);
  return t === null ? -1 : Array.prototype.indexOf.call(t.rows, this);
});
accessorsOf(Row, 'sectionRowIndex', function() {
  trBrand(this);
  const p = this.parentNode;
  if (!isH(p, 'table') && !isH(p, 'thead') && !isH(p, 'tbody') && !isH(p, 'tfoot')) return -1;
  return Array.prototype.indexOf.call(p.rows, this);
});
def(Row, 'insertCell', function insertCell() {
  trBrand(this);
  const index = idx(arguments[0]);
  const cells = this.cells;
  if (index < -1 || index > cells.length) throw indexSize();
  const td = mk(this, 'td');
  this.insertBefore(td, index === -1 || index === cells.length ? null : cells[index]);
  return td;
});
def(Row, 'deleteCell', function deleteCell(index) {
  trBrand(this);
  reqArg(arguments.length, 1, 'HTMLTableRowElement', 'deleteCell');
  index = long(index);
  const cells = this.cells;
  if (index < -1 || index >= cells.length) throw indexSize();
  if (index === -1) { if (cells.length > 0) cells[cells.length - 1].remove(); } else cells[index].remove();
});
accessorsOf(HTMLTableCellElement.prototype, 'cellIndex', function() {
  brand(this, 'td', 'th');
  const p = this.parentNode;
  return isH(p, 'tr') ? Array.prototype.indexOf.call(p.cells, this) : -1;
});

// ---- ToggleEvent・dialog ----
const kTE = Symbol('toggleEvent');
class ToggleEvent extends Event {
  constructor(type, init = {}) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'ToggleEvent': 1 argument required, but only 0 present.");
    if (init !== undefined && init !== null && typeof init !== 'object' && typeof init !== 'function') throw new TypeError("Failed to construct 'ToggleEvent': The provided value is not of type 'ToggleEventInit'.");
    super(type, init);
    init = init || {};
    const source = init.source === undefined ? null : init.source;
    if (source !== null && !(source instanceof Element)) throw new TypeError("Failed to construct 'ToggleEvent': Failed to read the 'source' property from 'ToggleEventInit': The provided value is not of type 'Element'.");
    def(this, kTE, { oldState: init.oldState === undefined ? '' : String(init.oldState), newState: init.newState === undefined ? '' : String(init.newState), source });
  }
  get oldState() { return this[kTE].oldState; }
  get newState() { return this[kTE].newState; }
  get source() { return this[kTE].source; }
}
for (const k of ['oldState', 'newState', 'source']) Object.defineProperty(ToggleEvent.prototype, k, { enumerable: true });
tag(ToggleEvent, 'ToggleEvent');
defG('ToggleEvent', ToggleEvent);

const Dialog = HTMLDialogElement.prototype;
const dlg = new WeakMap();
const dState = d => {
  if (!isH(d, 'dialog')) throw new TypeError('Illegal invocation');
  let s = dlg.get(d);
  if (!s) dlg.set(d, s = { modal: false, returnValue: '', closeValue: null });
  return s;
};
const fireToggle = (d, type, cancelable, oldState, newState, source = null) => {
  const e = N.event(ToggleEvent.prototype, type, false, cancelable);
  def(e, kTE, { oldState, newState, source });
  return N.fire(d, e);
};
let hideForDialog;
// toggle イベントのタスク。出る前にまた変わったら 1 つにまとめ、oldState は最初の変化の前のもの
const dialogTasks = new WeakMap(), popoverTasks = new WeakMap();
const queueToggle = (d, oldState, newState, source = null, tasks = dialogTasks) => {
  const t = tasks.get(d);
  if (t) { oldState = t.oldState; clearTimeout(t.id); }
  tasks.set(d, { oldState, id: setTimeout(() => { tasks.delete(d); fireToggle(d, 'toggle', false, oldState, newState, source); }, 0) });
};
accessorsOf(Dialog, 'returnValue', function() { return dState(this).returnValue; }, function(v) { dState(this).returnValue = String(v); });
def(Dialog, 'show', function show() {
  const st = dState(this);
  if (this.hasAttribute('open')) {
    if (!st.modal) return;
    throw dom("Failed to execute 'show' on 'HTMLDialogElement': The dialog is already open as a modal dialog, and therefore cannot be opened as a non-modal dialog.", 'InvalidStateError');
  }
  if (!fireToggle(this, 'beforetoggle', true, 'closed', 'open')) return;
  if (this.hasAttribute('open')) return;
  this.setAttribute('open', '');
  st.modal = false;
  hideForDialog(this);
  N.dialogOpened(this, false);
  queueToggle(this, 'closed', 'open');
});
def(Dialog, 'showModal', function showModal() { openModal.call(this, null); });
function openModal(source) {
  const st = dState(this);
  if (this.hasAttribute('open')) {
    if (st.modal) return;
    throw dom("Failed to execute 'showModal' on 'HTMLDialogElement': The element already has an 'open' attribute, and therefore cannot be opened modally.", 'InvalidStateError');
  }
  if (!this.isConnected) throw dom("Failed to execute 'showModal' on 'HTMLDialogElement': The element is not in a Document.", 'InvalidStateError');
  if (this.matches(':popover-open')) throw dom("Failed to execute 'showModal' on 'HTMLDialogElement': The dialog is already open as a popover.", 'InvalidStateError');
  if (!fireToggle(this, 'beforetoggle', true, 'closed', 'open', source)) return;
  if (this.hasAttribute('open') || !this.isConnected || this.matches(':popover-open')) return;
  this.setAttribute('open', '');
  st.modal = true;
  hideForDialog(this);
  N.dialogOpened(this, true);
  queueToggle(this, 'closed', 'open', source);
}
// 閉じる手順（close the dialog）
function closeDialog(d, result, source = null) {
  const st = dState(d);
  if (!d.hasAttribute('open')) return;
  fireToggle(d, 'beforetoggle', false, 'open', 'closed', source);
  if (!d.hasAttribute('open')) return;
  queueToggle(d, 'open', 'closed', source);
  d.removeAttribute('open');
  st.modal = false;
  N.dialogClosed(d);
  if (result !== null) st.returnValue = result;
  st.closeValue = null;
  setTimeout(() => N.fire(d, N.event('Event', 'close', false, false)), 0);
}
def(Dialog, 'close', function close() {
  dState(this);
  closeDialog(this, arguments[0] === undefined ? null : String(arguments[0]));
});
def(Dialog, 'requestClose', function requestClose() { askClose.call(this, arguments[0], null); });
function askClose(value, source) {
  const st = dState(this);
  if (!this.hasAttribute('open')) return;
  st.closeValue = value === undefined ? null : String(value);
  // close watcher の request close（ユーザー操作の有無を見ない）
  if (!this.dispatchEvent(new Event('cancel', { cancelable: true }))) { st.closeValue = null; return; }
  if (this.hasAttribute('open')) closeDialog(this, st.closeValue, source);
}
// 利用者の閉じる操作（Escape）。cancel は trusted で、closedby=none の dialog は閉じない
const dialogCloseRequest = d => {
  const st = dState(d);
  if (!d.hasAttribute('open')) return;
  const by = (d.getAttribute('closedby') || '').toLowerCase();
  if (by === 'none') return;
  st.closeValue = null;
  if (!N.fire(d, N.event('Event', 'cancel', false, true))) return;
  if (d.hasAttribute('open')) closeDialog(d, null);
};

// ポインタキャプチャ（要素への割り当てだけ。ポインタ id は 1 の mouse のみ）
const kCap = Symbol('capture');
def(Element.prototype, 'setPointerCapture', function setPointerCapture(id) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'setPointerCapture' on 'Element': 1 argument required, but only 0 present.");
  id = Number(id);
  if (id !== 1) throw dom("Failed to execute 'setPointerCapture' on 'Element': No active pointer with the given id is found.", 'NotFoundError');
  if (!this.isConnected) throw dom("Failed to execute 'setPointerCapture' on 'Element': The element is not connected.", 'InvalidStateError');
  def(Element.prototype, kCap, this);
  N.pointerCapture(true);
});
def(Element.prototype, 'releasePointerCapture', function releasePointerCapture(id) {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'releasePointerCapture' on 'Element': 1 argument required, but only 0 present.");
  id = Number(id);
  if (id !== 1) throw dom("Failed to execute 'releasePointerCapture' on 'Element': No active pointer with the given id is found.", 'NotFoundError');
  if (Element.prototype[kCap] === this) { def(Element.prototype, kCap, null); N.pointerCapture(false); }
});
def(Element.prototype, 'hasPointerCapture', function hasPointerCapture(id) { return Number(id) === 1 && Element.prototype[kCap] === this; });

// details の open が変わった（Rust から）。toggle イベントは 1 つのタスクにまとめ、oldState は最初の変化の前のもの
const detailsPending = new WeakMap();
const detailsToggled = (d, wasOpen) => {
  if (detailsPending.has(d)) return;
  detailsPending.set(d, wasOpen ? 'open' : 'closed');
  setTimeout(() => {
    const oldState = detailsPending.get(d);
    detailsPending.delete(d);
    fireToggle(d, 'toggle', false, oldState, d.hasAttribute('open') ? 'open' : 'closed');
  }, 0);
};

// ---- output（value mode flag と default value override。children changed steps は、default のあいだ textContent を直接読むことで済ます） ----
const Output = HTMLOutputElement.prototype;
const outState = new WeakMap();
const outBrand = o => { if (!isH(o, 'output')) throw new TypeError('Illegal invocation'); return o; };
getters(Output, { type() { outBrand(this); return 'output'; } });
accessorsOf(Output, 'defaultValue', function() {
  const st = outState.get(outBrand(this));
  return st && st.valueMode ? st.override : this.textContent;
}, function(v) {
  outBrand(this);
  v = String(v);
  const st = outState.get(this);
  if (st && st.valueMode) st.override = v; else this.textContent = v;
});
accessorsOf(Output, 'value', function() { return outBrand(this).textContent; }, function(v) {
  outBrand(this);
  v = String(v);
  let st = outState.get(this);
  if (!st) outState.set(this, st = { valueMode: false, override: '' });
  if (!st.valueMode) { st.override = this.textContent; st.valueMode = true; }
  this.textContent = v;
});
const outputReset = o => {
  const st = outState.get(o);
  if (st && st.valueMode) { st.valueMode = false; o.textContent = st.override; }
};

// アプリが読む・書く選択。範囲は [start, startOffset, end, endOffset, backward]（なければ null）
const selGet = () => {
  const s = theSelection[kS];
  if (!s.range) return null;
  const r = s.range[kG];
  return [r.sn, r.so, r.en, r.eo, s.backward];
};
const selSet = (an, ao, fn, fo) => {
  if (an === null) theSelection.removeAllRanges();
  else theSelection.setBaseAndExtent(an, ao, fn, fo);
};

// HTMLTitleElement.text（子の Text ノードをつないだもの）
Object.defineProperty(gl.HTMLTitleElement.prototype, 'text', {
  get() { let r = ''; for (let c = this.firstChild; c; c = c.nextSibling) if (c.nodeType === TEXT) r += c.data; return r; },
  set(v) { this.textContent = String(v); },
  enumerable: true, configurable: true,
});
