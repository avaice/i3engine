// XPath 1.0（DOM Level 3 XPath）: XPathEvaluator・XPathExpression・XPathResult・document.evaluate
// 式は閉包に組んで評価する。ノード集合は文書順で重複のない配列、数・文字列・真偽は JS の値。
const gl = globalThis;
const tok = Symbol('tok');
const illegal = () => { throw new TypeError('Illegal constructor'); };
const dom = (m, n) => new DOMException(m, n);
function def(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true, enumerable: false }); }
function defG(name, v) { def(gl, name, v); }
function tag(c, name) { Object.defineProperty(c.prototype, Symbol.toStringTag, { value: name, configurable: true }); }
const XHTML = 'http://www.w3.org/1999/xhtml';
const XMLNS = 'http://www.w3.org/2000/xmlns/';
const XML = 'http://www.w3.org/XML/1998/namespace';
const syntaxErr = m => dom('The string contains invalid XPath expression: ' + m, 'SyntaxError');

// ---- 値の変換 ----
const isNS = Array.isArray;
function sv(n) {
  switch (n.nodeType) {
    case 1: case 11: return n.textContent;
    case 9: return n.documentElement ? n.documentElement.textContent : '';
    case 2: return n.value;
    default: return n.nodeValue;
  }
}
function numStr(n) {
  if (n !== n) return 'NaN';
  if (n === Infinity) return 'Infinity';
  if (n === -Infinity) return '-Infinity';
  if (n === 0) return '0';
  let s = String(n);
  if (s.indexOf('e') < 0) return s;
  const neg = s[0] === '-';
  if (neg) s = s.slice(1);
  const ei = s.indexOf('e');
  const m = s.slice(0, ei), e = +s.slice(ei + 1);
  const dot = m.indexOf('.');
  const ip = dot < 0 ? m : m.slice(0, dot), fp = dot < 0 ? '' : m.slice(dot + 1);
  const digits = ip + fp, point = ip.length + e;
  let r;
  if (point <= 0) r = '0.' + '0'.repeat(-point) + digits;
  else if (point >= digits.length) r = digits + '0'.repeat(point - digits.length);
  else r = digits.slice(0, point) + '.' + digits.slice(point);
  return neg ? '-' + r : r;
}
function strNum(s) {
  s = s.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, '');
  return /^-?([0-9]+(\.[0-9]*)?|\.[0-9]+)$/.test(s) ? +s : NaN;
}
function toStr(v) {
  if (typeof v === 'string') return v;
  if (typeof v === 'number') return numStr(v);
  if (typeof v === 'boolean') return v ? 'true' : 'false';
  return v.length ? sv(v[0]) : '';
}
function toNum(v) {
  if (typeof v === 'number') return v;
  if (typeof v === 'boolean') return v ? 1 : 0;
  return strNum(toStr(v));
}
function toBool(v) {
  if (typeof v === 'boolean') return v;
  if (typeof v === 'number') return v !== 0 && v === v;
  if (typeof v === 'string') return v.length > 0;
  return v.length > 0;
}

// ---- ノード集合 ----
const ranks = new WeakMap();
let nextRank = 0;
const rank = r => { let k = ranks.get(r); if (k === undefined) { k = nextRank++; ranks.set(r, k); } return k; };
// 文書順（別の木どうしは木ごとに一貫した順）。Attr は持ち主の要素の直後
function before(a, b) {
  if (a === b) return 0;
  const aa = a.nodeType === 2, bb = b.nodeType === 2;
  const A = aa ? a.ownerElement : a, B = bb ? b.ownerElement : b;
  if ((aa && A === null) || (bb && B === null)) {
    const ra = aa && A === null ? a : rootOf(a), rb = bb && B === null ? b : rootOf(b);
    return rank(ra) < rank(rb) ? -1 : 1;
  }
  if (A === B) {
    if (aa && bb) { const at = A.attributes; for (let i = 0; i < at.length; i++) { if (at[i] === a) return -1; if (at[i] === b) return 1; } return 0; }
    return aa ? 1 : -1;
  }
  const r = A.compareDocumentPosition(B);
  if (r & 1) return rank(rootOf(A)) < rank(rootOf(B)) ? -1 : 1;
  return (r & 4) ? -1 : 1;
}
function sortUnique(arr) {
  if (arr.length <= 1) return arr;
  let sorted = true;
  for (let i = 1; i < arr.length; i++) if (arr[i - 1] === arr[i] || before(arr[i - 1], arr[i]) >= 0) { sorted = false; break; }
  if (sorted) return arr;
  const u = Array.from(new Set(arr));
  u.sort(before);
  return u;
}
const parentOf = n => n.nodeType === 2 ? n.ownerElement : n.parentNode;
const rootOf = n => { let p; while ((p = parentOf(n)) !== null) n = p; return n; };
const docOf = n => n.nodeType === 9 ? n : n.ownerDocument;

// ---- 軸 ----
function descendants(n, out, test) {
  let c = n.firstChild;
  while (c !== null) {
    if (test(c)) out.push(c);
    if (c.firstChild !== null) { c = c.firstChild; continue; }
    while (c !== n && c.nextSibling === null) c = c.parentNode;
    if (c === n) break;
    c = c.nextSibling;
  }
}
function subtreeRev(s, out, test) {
  const t = [];
  if (test(s)) t.push(s);
  descendants(s, t, test);
  for (let i = t.length - 1; i >= 0; i--) out.push(t[i]);
}
function axisNodes(n, axis, test) {
  const out = [];
  const isAttr = n.nodeType === 2;
  switch (axis) {
    case 'child':
      for (let c = n.firstChild; c !== null; c = c.nextSibling) if (test(c)) out.push(c);
      break;
    case 'descendant': descendants(n, out, test); break;
    case 'descendant-or-self': if (test(n)) out.push(n); descendants(n, out, test); break;
    case 'self': if (test(n)) out.push(n); break;
    case 'parent': { const p = parentOf(n); if (p !== null && test(p)) out.push(p); break; }
    case 'ancestor': case 'ancestor-or-self': {
      let c = axis === 'ancestor' ? parentOf(n) : n;
      while (c !== null) { if (test(c)) out.push(c); c = parentOf(c); }
      break;
    }
    case 'following-sibling':
      if (!isAttr) for (let s = n.nextSibling; s !== null; s = s.nextSibling) if (test(s)) out.push(s);
      break;
    case 'preceding-sibling':
      if (!isAttr) for (let s = n.previousSibling; s !== null; s = s.previousSibling) if (test(s)) out.push(s);
      break;
    case 'following': {
      let cur = n;
      if (isAttr) { cur = n.ownerElement; if (cur === null) break; descendants(cur, out, test); }
      while (cur !== null) {
        for (let s = cur.nextSibling; s !== null; s = s.nextSibling) { if (test(s)) out.push(s); descendants(s, out, test); }
        cur = cur.parentNode;
      }
      break;
    }
    case 'preceding': {
      let cur = isAttr ? n.ownerElement : n;
      while (cur !== null) {
        for (let s = cur.previousSibling; s !== null; s = s.previousSibling) subtreeRev(s, out, test);
        cur = cur.parentNode;
      }
      break;
    }
    case 'attribute':
      if (n.nodeType === 1) {
        const at = n.attributes;
        for (let i = 0; i < at.length; i++) { const a = at[i]; if (a.namespaceURI !== XMLNS && test(a)) out.push(a); }
      }
      break;
    default: break; // namespace 軸は空
  }
  return out;
}
const REVERSE = { ancestor: 1, 'ancestor-or-self': 1, 'preceding-sibling': 1, preceding: 1 };

// ---- 字句解析 ----
const isDigit = c => c >= '0' && c <= '9';
const isNameStart = c => (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c === '_' || c >= '\u0080';
const isNameChar = c => isNameStart(c) || isDigit(c) || c === '-' || c === '.';
function lex(s) {
  const out = [];
  let i = 0;
  const n = s.length;
  const ncname = () => { const st = i; while (i < n && isNameChar(s[i])) i++; return s.slice(st, i); };
  for (;;) {
    while (i < n && (s[i] === ' ' || s[i] === '\t' || s[i] === '\n' || s[i] === '\r')) i++;
    if (i >= n) break;
    const c = s[i];
    const prev = out[out.length - 1];
    const operand = prev !== undefined && !(prev.k === 'op' || (prev.k === 'p' && (prev.v === '@' || prev.v === '::' || prev.v === '(' || prev.v === '[' || prev.v === ',')));
    if (c === '"' || c === "'") {
      const e = s.indexOf(c, i + 1);
      if (e < 0) throw syntaxErr('unterminated literal');
      out.push({ k: 's', v: s.slice(i + 1, e) });
      i = e + 1;
      continue;
    }
    if (isDigit(c) || (c === '.' && isDigit(s[i + 1] || ''))) {
      const st = i;
      while (i < n && isDigit(s[i])) i++;
      if (s[i] === '.') { i++; while (i < n && isDigit(s[i])) i++; }
      out.push({ k: 'n', v: +s.slice(st, i) });
      continue;
    }
    const two = s.substr(i, 2);
    if (two === '//' || two === '!=' || two === '<=' || two === '>=') { out.push({ k: 'op', v: two }); i += 2; continue; }
    if (two === '::' || two === '..') { out.push({ k: 'p', v: two }); i += 2; continue; }
    if (c === '/' || c === '|' || c === '+' || c === '-' || c === '=' || c === '<' || c === '>') { out.push({ k: 'op', v: c }); i++; continue; }
    if (c === '(' || c === ')' || c === '[' || c === ']' || c === ',' || c === '@' || c === '.') { out.push({ k: 'p', v: c }); i++; continue; }
    if (c === '*') { out.push(operand ? { k: 'op', v: '*' } : { k: 'name', v: '*' }); i++; continue; }
    if (c === '$') {
      i++;
      if (!isNameStart(s[i] || '')) throw syntaxErr('bad variable');
      let name = ncname();
      if (s[i] === ':' && s[i + 1] !== ':' && isNameStart(s[i + 1] || '')) { i++; name += ':' + ncname(); }
      out.push({ k: 'v', v: name });
      continue;
    }
    if (isNameStart(c)) {
      const name = ncname();
      if (operand && (name === 'and' || name === 'or' || name === 'mod' || name === 'div')) { out.push({ k: 'op', v: name }); continue; }
      if (s[i] === ':' && s[i + 1] !== ':') {
        if (s[i + 1] === '*') { i += 2; out.push({ k: 'name', v: name + ':*' }); continue; }
        if (isNameStart(s[i + 1] || '')) { i++; out.push({ k: 'name', v: name + ':' + ncname() }); continue; }
      }
      out.push({ k: 'name', v: name });
      continue;
    }
    throw syntaxErr('unexpected character');
  }
  return out;
}

// ---- 比較 ----
function prim(op, x, y) {
  if (op === '=' || op === '!=') {
    let r;
    if (typeof x === 'boolean' || typeof y === 'boolean') r = toBool(x) === toBool(y);
    else if (typeof x === 'number' || typeof y === 'number') r = toNum(x) === toNum(y);
    else r = toStr(x) === toStr(y);
    return op === '=' ? r : !r;
  }
  const a = toNum(x), b = toNum(y);
  switch (op) {
    case '<': return a < b;
    case '<=': return a <= b;
    case '>': return a > b;
    default: return a >= b;
  }
}
function compare(op, a, b) {
  const A = isNS(a), B = isNS(b);
  if (A && B) {
    const bs = b.map(sv);
    for (const x of a) { const s = sv(x); for (const t of bs) if (prim(op, s, t)) return true; }
    return false;
  }
  if (A || B) {
    const set = A ? a : b, other = A ? b : a;
    if (typeof other === 'boolean') return A ? prim(op, toBool(set), other) : prim(op, other, toBool(set));
    for (const x of set) { const s = sv(x); if (A ? prim(op, s, other) : prim(op, other, s)) return true; }
    return false;
  }
  return prim(op, a, b);
}

// ---- 関数 ----
const WS = /[ \t\r\n]+/;
const cps = s => Array.from(s);
const FN = {
  last: [0, 0, 'num', c => c.s],
  position: [0, 0, 'num', c => c.p],
  count: [1, 1, 'num', (c, a) => nodesArg(a[0]).length],
  id: [1, 1, 'ns', (c, a) => {
    const v = a[0];
    let ids = [];
    if (isNS(v)) for (const x of v) ids = ids.concat(sv(x).split(WS));
    else ids = toStr(v).split(WS);
    const d = docOf(c.n), res = [];
    for (const id of ids) { if (id === '') continue; const e = d.getElementById(id); if (e) res.push(e); }
    return sortUnique(res);
  }],
  'local-name': [0, 1, 'str', (c, a) => { const n = firstNode(c, a); if (!n) return ''; return n.nodeType === 7 ? n.target : (n.nodeType === 1 || n.nodeType === 2) ? n.localName : ''; }],
  'namespace-uri': [0, 1, 'str', (c, a) => { const n = firstNode(c, a); return n && (n.nodeType === 1 || n.nodeType === 2) && n.namespaceURI !== null ? n.namespaceURI : ''; }],
  name: [0, 1, 'str', (c, a) => {
    const n = firstNode(c, a);
    if (!n) return '';
    if (n.nodeType === 7) return n.target;
    if (n.nodeType === 1 || n.nodeType === 2) return n.prefix ? n.prefix + ':' + n.localName : n.localName;
    return '';
  }],
  string: [0, 1, 'str', (c, a) => a.length ? toStr(a[0]) : sv(c.n)],
  concat: [2, Infinity, 'str', (c, a) => a.map(toStr).join('')],
  'starts-with': [2, 2, 'bool', (c, a) => toStr(a[0]).startsWith(toStr(a[1]))],
  contains: [2, 2, 'bool', (c, a) => toStr(a[0]).indexOf(toStr(a[1])) >= 0],
  'substring-before': [2, 2, 'str', (c, a) => { const s = toStr(a[0]), i = s.indexOf(toStr(a[1])); return i < 0 ? '' : s.slice(0, i); }],
  'substring-after': [2, 2, 'str', (c, a) => { const s = toStr(a[0]), t = toStr(a[1]), i = s.indexOf(t); return i < 0 ? '' : s.slice(i + t.length); }],
  substring: [2, 3, 'str', (c, a) => {
    const ch = cps(toStr(a[0]));
    const st = Math.round(toNum(a[1]));
    const end = a.length > 2 ? st + Math.round(toNum(a[2])) : Infinity;
    if (st !== st || end !== end) return '';
    let r = '';
    for (let i = 0; i < ch.length; i++) { const p = i + 1; if (p >= st && p < end) r += ch[i]; }
    return r;
  }],
  'string-length': [0, 1, 'num', (c, a) => cps(a.length ? toStr(a[0]) : sv(c.n)).length],
  'normalize-space': [0, 1, 'str', (c, a) => (a.length ? toStr(a[0]) : sv(c.n)).replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, '').replace(/[ \t\r\n]+/g, ' ')],
  translate: [3, 3, 'str', (c, a) => {
    const from = cps(toStr(a[1])), to = cps(toStr(a[2]));
    let r = '';
    for (const ch of cps(toStr(a[0]))) {
      const i = from.indexOf(ch);
      if (i < 0) r += ch; else if (i < to.length) r += to[i];
    }
    return r;
  }],
  boolean: [1, 1, 'bool', (c, a) => toBool(a[0])],
  not: [1, 1, 'bool', (c, a) => !toBool(a[0])],
  true: [0, 0, 'bool', () => true],
  false: [0, 0, 'bool', () => false],
  lang: [1, 1, 'bool', (c, a) => {
    const want = toStr(a[0]).toLowerCase();
    let n = c.n;
    while (n !== null) {
      if (n.nodeType === 1) {
        let v = n.getAttributeNS(XML, 'lang');
        if (v === null && n.namespaceURI === XHTML) v = n.getAttribute('lang');
        if (v !== null) { const l = v.toLowerCase(); return l === want || l.startsWith(want + '-'); }
      }
      n = parentOf(n);
    }
    return false;
  }],
  number: [0, 1, 'num', (c, a) => a.length ? toNum(a[0]) : strNum(sv(c.n))],
  sum: [1, 1, 'num', (c, a) => { let t = 0; for (const x of nodesArg(a[0])) t += strNum(sv(x)); return t; }],
  floor: [1, 1, 'num', (c, a) => Math.floor(toNum(a[0]))],
  ceiling: [1, 1, 'num', (c, a) => Math.ceil(toNum(a[0]))],
  round: [1, 1, 'num', (c, a) => Math.round(toNum(a[0]))],
};
function nodesArg(v) {
  if (!isNS(v)) throw dom('The result is not a node set', 'TypeError');
  return v;
}
function firstNode(c, a) {
  if (!a.length) return c.n;
  return nodesArg(a[0])[0] || null;
}

// ---- 構文解析 ----
const NODE_TYPES = { node: 1, text: 1, comment: 1, 'processing-instruction': 1 };
const AXES = { child: 1, descendant: 1, parent: 1, ancestor: 1, 'following-sibling': 1, 'preceding-sibling': 1, following: 1, preceding: 1, attribute: 1, namespace: 1, self: 1, 'descendant-or-self': 1, 'ancestor-or-self': 1 };
const mk = (t, f) => { f.t = t; return f; };

function compile(src, resolver) {
  const T = lex(src);
  let p = 0, posCalls = 0;
  const peek = () => T[p];
  const isOp = v => p < T.length && T[p].k === 'op' && T[p].v === v;
  const isP = v => p < T.length && T[p].k === 'p' && T[p].v === v;
  const eatP = v => { if (isP(v)) { p++; return true; } return false; };
  const expectP = v => { if (!eatP(v)) throw syntaxErr('expected ' + v); };
  const nsOf = prefix => {
    if (resolver === null) throw dom('The string contains a prefix with no resolver', 'NamespaceError');
    const r = typeof resolver === 'function' ? resolver(prefix) : resolver.lookupNamespaceURI(prefix);
    if (r === null || r === undefined || r === '') {
      if (prefix === 'xml') return XML;
      throw dom("The string contains an unresolvable prefix '" + prefix + "'", 'NamespaceError');
    }
    return String(r);
  };

  function binary(next, ops, make) {
    return () => {
      let l = next();
      while (p < T.length && T[p].k === 'op' && ops.indexOf(T[p].v) >= 0) {
        const op = T[p++].v;
        l = make(op, l, next());
      }
      return l;
    };
  }
  const parseUnary = () => {
    if (isOp('-')) { p++; const e = parseUnary(); return mk('num', c => -toNum(e(c))); }
    return parseUnion();
  };
  const parseMul = binary(parseUnary, ['*', 'div', 'mod'], (op, l, r) => mk('num', c => {
    const a = toNum(l(c)), b = toNum(r(c));
    return op === '*' ? a * b : op === 'div' ? a / b : a % b;
  }));
  const parseAdd = binary(parseMul, ['+', '-'], (op, l, r) => mk('num', c => op === '+' ? toNum(l(c)) + toNum(r(c)) : toNum(l(c)) - toNum(r(c))));
  const parseRel = binary(parseAdd, ['<', '<=', '>', '>='], (op, l, r) => mk('bool', c => compare(op, l(c), r(c))));
  const parseEq = binary(parseRel, ['=', '!='], (op, l, r) => mk('bool', c => compare(op, l(c), r(c))));
  const parseAnd = binary(parseEq, ['and'], (op, l, r) => mk('bool', c => toBool(l(c)) && toBool(r(c))));
  const parseOr = binary(parseAnd, ['or'], (op, l, r) => mk('bool', c => toBool(l(c)) || toBool(r(c))));

  function parseUnion() {
    let l = parsePath();
    while (isOp('|')) {
      p++;
      const a = l, b = parsePath();
      l = mk('ns', c => sortUnique(nodesArg(a(c)).concat(nodesArg(b(c)))));
    }
    return l;
  }

  // 述語: { f, indep }（indep: 位置に依らない）
  function parsePred() {
    expectP('[');
    const before = posCalls;
    const e = parseOr();
    expectP(']');
    return { f: e, indep: e.t !== 'num' && e.t !== 'any' && posCalls === before };
  }
  function applyPreds(list, preds) {
    for (const pr of preds) {
      const size = list.length, out = [];
      for (let i = 0; i < size; i++) {
        const v = pr.f({ n: list[i], p: i + 1, s: size });
        if (typeof v === 'number' ? v === i + 1 : toBool(v)) out.push(list[i]);
      }
      list = out;
    }
    return list;
  }

  function nameTest(axis, name) {
    const attr = axis === 'attribute';
    const type = attr ? 2 : 1;
    const ci = name.indexOf(':');
    if (name === '*') return n => n.nodeType === type;
    if (ci >= 0) {
      const ns = nsOf(name.slice(0, ci)), local = name.slice(ci + 1);
      if (local === '*') return n => n.nodeType === type && n.namespaceURI === ns;
      return n => n.nodeType === type && n.localName === local && n.namespaceURI === ns;
    }
    const lower = name.toLowerCase();
    return n => {
      if (n.nodeType !== type) return false;
      const ns = n.namespaceURI;
      if (ns === null) return n.localName === name;
      return !attr && ns === XHTML && n.ownerDocument.contentType === 'text/html' && n.localName === lower;
    };
  }
  function parseStep() {
    if (eatP('.')) return { axis: 'self', test: () => true, preds: [], plain: true };
    if (eatP('..')) return { axis: 'parent', test: () => true, preds: [], plain: true };
    let axis = 'child';
    if (eatP('@')) axis = 'attribute';
    else if (peek() && peek().k === 'name' && T[p + 1] && T[p + 1].k === 'p' && T[p + 1].v === '::') {
      axis = T[p].v;
      if (!AXES[axis]) throw syntaxErr('unknown axis');
      p += 2;
    }
    const t = peek();
    if (!t || t.k !== 'name') throw syntaxErr('expected node test');
    p++;
    let test, kind = 'name';
    if (T[p] && T[p].k === 'p' && T[p].v === '(' && NODE_TYPES[t.v]) {
      p++;
      let target = null;
      if (t.v === 'processing-instruction' && peek() && peek().k === 's') target = T[p++].v;
      expectP(')');
      kind = t.v;
      if (kind === 'node') test = () => true;
      else if (kind === 'text') test = n => n.nodeType === 3 || n.nodeType === 4;
      else if (kind === 'comment') test = n => n.nodeType === 8;
      else test = n => n.nodeType === 7 && (target === null || n.target === target);
    } else {
      test = nameTest(axis, t.v);
    }
    const preds = [];
    while (isP('[')) preds.push(parsePred());
    return { axis, test, preds, plain: kind === 'node' && axis === 'descendant-or-self' };
  }
  function parseSteps(steps) {
    for (;;) {
      if (isOp('/')) { p++; }
      else if (isOp('//')) { p++; steps.push({ axis: 'descendant-or-self', test: () => true, preds: [], plain: true, dslash: true }); }
      else return steps;
      steps.push(parseStep());
    }
  }
  // //x（descendant-or-self::node()/child::x）を descendant::x にまとめる
  function optimize(steps) {
    const out = [];
    for (let i = 0; i < steps.length; i++) {
      const s = steps[i], nx = steps[i + 1];
      if (s.dslash && nx && nx.axis === 'child' && nx.preds.every(q => q.indep)) { out.push({ axis: 'descendant', test: nx.test, preds: nx.preds }); i++; } else out.push(s);
    }
    return out;
  }
  function runSteps(input, steps) {
    for (const st of steps) {
      let out = [];
      const rev = REVERSE[st.axis] === 1;
      for (const n of input) {
        let l = axisNodes(n, st.axis, st.test);
        if (st.preds.length) l = applyPreds(l, st.preds);
        if (rev) l.reverse();
        out = out.length ? out.concat(l) : l;
      }
      if (input.length > 1) out = sortUnique(out);
      input = out;
      if (!input.length) break;
    }
    return input;
  }
  function pathOf(base, steps) {
    steps = optimize(steps);
    return mk('ns', c => runSteps(nodesArg(base(c)), steps));
  }

  function parsePrimary() {
    const t = T[p++];
    if (t.k === 'v') return mk('any', () => { throw dom('The string contains an unbound variable $' + t.v, 'NamespaceError'); });
    if (t.k === 's') return mk('str', () => t.v);
    if (t.k === 'n') return mk('num', () => t.v);
    if (t.k === 'p' && t.v === '(') { const e = parseOr(); expectP(')'); return e; }
    // 関数呼び出し
    const name = t.v;
    expectP('(');
    const args = [];
    if (!isP(')')) {
      args.push(parseOr());
      while (eatP(',')) args.push(parseOr());
    }
    expectP(')');
    const fd = FN[name];
    if (!fd || !Object.prototype.hasOwnProperty.call(FN, name)) throw syntaxErr('unknown function ' + name);
    if (args.length < fd[0] || args.length > fd[1]) throw syntaxErr('wrong number of arguments for ' + name);
    if (name === 'position' || name === 'last') posCalls++;
    const impl = fd[3];
    return mk(fd[2], c => impl(c, args.map(a => a(c))));
  }
  function startsStep() {
    const t = peek();
    return t && ((t.k === 'name') || (t.k === 'p' && (t.v === '@' || t.v === '.' || t.v === '..')));
  }
  function parsePath() {
    const t = peek();
    if (!t) throw syntaxErr('unexpected end');
    const isPrimary = t.k === 'v' || t.k === 's' || t.k === 'n' || (t.k === 'p' && t.v === '(') ||
      (t.k === 'name' && T[p + 1] && T[p + 1].k === 'p' && T[p + 1].v === '(' && !NODE_TYPES[t.v]);
    if (isPrimary) {
      let f = parsePrimary();
      const preds = [];
      while (isP('[')) preds.push(parsePred());
      if (preds.length) { const b = f; f = mk('ns', c => applyPreds(nodesArg(b(c)), preds)); }
      if (isOp('/') || isOp('//')) return pathOf(f, parseSteps([]));
      return f;
    }
    if (t.k === 'op' && (t.v === '/' || t.v === '//')) {
      p++;
      const steps = [];
      if (t.v === '//') steps.push({ axis: 'descendant-or-self', test: () => true, preds: [], plain: true, dslash: true });
      if (t.v === '//' || startsStep()) { steps.push(parseStep()); parseSteps(steps); }
      const op = optimize(steps);
      return mk('ns', c => runSteps([rootOf(c.n)], op));
    }
    const steps = [parseStep()];
    parseSteps(steps);
    const op = optimize(steps);
    return mk('ns', c => runSteps([c.n], op));
  }

  const e = parseOr();
  if (p < T.length) throw syntaxErr('unexpected token');
  return e;
}

// ---- XPathResult ----
const kR = Symbol('xpathresult');
const ANY = 0, NUMBER = 1, STRING = 2, BOOLEAN = 3, UNORD_IT = 4, ORD_IT = 5, UNORD_SNAP = 6, ORD_SNAP = 7, ANY_NODE = 8, FIRST_NODE = 9;
const need = (r, ok, what) => { if (!ok) throw new TypeError('The result type is not ' + what); return r; };
class XPathResult {
  constructor() { illegal(); }
  get resultType() { return st(this).type; }
  get numberValue() { return need(st(this), st(this).type === NUMBER, 'a number').v; }
  get stringValue() { return need(st(this), st(this).type === STRING, 'a string').v; }
  get booleanValue() { return need(st(this), st(this).type === BOOLEAN, 'a boolean').v; }
  get singleNodeValue() { const s = need(st(this), st(this).type === ANY_NODE || st(this).type === FIRST_NODE, 'a single node'); return s.v.length ? s.v[0] : null; }
  get invalidIteratorState() {
    const s = st(this);
    if (s.type !== UNORD_IT && s.type !== ORD_IT) return false;
    return stale(s);
  }
  get snapshotLength() { const s = need(st(this), st(this).type === UNORD_SNAP || st(this).type === ORD_SNAP, 'a snapshot'); return s.v.length; }
  iterateNext() {
    const s = st(this);
    need(s, s.type === UNORD_IT || s.type === ORD_IT, 'an iterator');
    if (stale(s)) throw dom('The document has mutated since the result was returned.', 'InvalidStateError');
    if (s.i >= s.v.length) { if (s.obs) { s.obs.disconnect(); s.obs = null; } return null; }
    return s.v[s.i++];
  }
  snapshotItem(index) {
    const s = st(this);
    need(s, s.type === UNORD_SNAP || s.type === ORD_SNAP, 'a snapshot');
    index = Math.trunc(+index);
    if (index !== index) index = 0;
    return index >= 0 && index < s.v.length ? s.v[index] : null;
  }
}
function st(o) {
  const s = o !== null && typeof o === 'object' ? o[kR] : undefined;
  if (s === undefined) throw new TypeError('Illegal invocation');
  return s;
}
function stale(s) {
  if (s.stale) return true;
  if (s.obs && s.obs.takeRecords().length) { s.stale = true; s.obs.disconnect(); s.obs = null; return true; }
  return false;
}
tag(XPathResult, 'XPathResult');
const TYPES = { ANY_TYPE: 0, NUMBER_TYPE: 1, STRING_TYPE: 2, BOOLEAN_TYPE: 3, UNORDERED_NODE_ITERATOR_TYPE: 4, ORDERED_NODE_ITERATOR_TYPE: 5, UNORDERED_NODE_SNAPSHOT_TYPE: 6, ORDERED_NODE_SNAPSHOT_TYPE: 7, ANY_UNORDERED_NODE_TYPE: 8, FIRST_ORDERED_NODE_TYPE: 9 };
for (const k of Object.keys(TYPES)) {
  Object.defineProperty(XPathResult, k, { value: TYPES[k], enumerable: true });
  Object.defineProperty(XPathResult.prototype, k, { value: TYPES[k], enumerable: true });
}
for (const k of ['resultType', 'numberValue', 'stringValue', 'booleanValue', 'singleNodeValue', 'invalidIteratorState', 'snapshotLength']) Object.defineProperty(XPathResult.prototype, k, { enumerable: true });
for (const k of ['iterateNext', 'snapshotItem']) Object.defineProperty(XPathResult.prototype, k, { enumerable: true });

function makeResult(value, type, ctx) {
  const s = { type, v: value, i: 0, obs: null, stale: false };
  if (type === ANY) {
    s.type = isNS(value) ? UNORD_IT : typeof value === 'number' ? NUMBER : typeof value === 'string' ? STRING : BOOLEAN;
    type = s.type;
  }
  if (type === NUMBER) s.v = toNum(value);
  else if (type === STRING) s.v = toStr(value);
  else if (type === BOOLEAN) s.v = toBool(value);
  else if (!isNS(value)) throw new TypeError('The result is not a node set, and therefore cannot be converted to the desired type.');
  if (type === UNORD_IT || type === ORD_IT) {
    const d = docOf(ctx);
    if (d && typeof MutationObserver === 'function') {
      s.obs = new MutationObserver(() => {});
      s.obs.observe(d, { subtree: true, childList: true, attributes: true, characterData: true });
    }
  }
  const r = Object.create(XPathResult.prototype);
  Object.defineProperty(r, kR, { value: s });
  return r;
}

// ---- XPathExpression・XPathEvaluator ----
const kE = Symbol('xpathexpr');
const isNode = v => typeof v === 'object' && v !== null && typeof v.nodeType === 'number' && typeof v.compareDocumentPosition === 'function';
function evaluateWith(fn, contextNode, type, result) {
  if (!isNode(contextNode)) throw new TypeError("Failed to execute 'evaluate': parameter 1 is not of type 'Node'.");
  if (result !== undefined && result !== null && !(typeof result === 'object' && result[kR] !== undefined)) throw new TypeError("Failed to execute 'evaluate': parameter 3 is not of type 'XPathResult'.");
  type = type === undefined ? 0 : type & 0xFFFF;
  if (type > 9) throw dom('The type provided (' + type + ') is not supported.', 'NotSupportedError');
  const nt = contextNode.nodeType;
  if (nt === 10) throw dom('The node provided is of an unsupported type.', 'NotSupportedError');
  const v = fn({ n: contextNode, p: 1, s: 1 });
  return makeResult(v, type, contextNode);
}
function getResolver(r, what) {
  if (r === null || r === undefined) return null;
  if (typeof r === 'function' || (typeof r === 'object' && r !== null)) return r;
  throw new TypeError("Failed to execute '" + what + "': parameter is not of type 'XPathNSResolver'.");
}
function createExpr(src, resolver) {
  const fn = compile(src, getResolver(resolver, 'createExpression'));
  const e = Object.create(XPathExpression.prototype);
  Object.defineProperty(e, kE, { value: fn });
  return e;
}
class XPathExpression {
  constructor() { illegal(); }
  evaluate(contextNode, type, result) {
    const fn = this !== null && typeof this === 'object' ? this[kE] : undefined;
    if (fn === undefined) throw new TypeError('Illegal invocation');
    if (arguments.length < 1) throw new TypeError("Failed to execute 'evaluate' on 'XPathExpression': 1 argument required, but only 0 present.");
    return evaluateWith(fn, contextNode, type, result);
  }
}
tag(XPathExpression, 'XPathExpression');
Object.defineProperty(XPathExpression.prototype, 'evaluate', { enumerable: true });

const mixin = {
  createExpression(expression, resolver) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'createExpression': 1 argument required, but only 0 present.");
    return createExpr(String(expression), resolver);
  },
  createNSResolver(nodeResolver) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'createNSResolver': 1 argument required, but only 0 present.");
    if (!isNode(nodeResolver)) throw new TypeError("Failed to execute 'createNSResolver': parameter 1 is not of type 'Node'.");
    return nodeResolver;
  },
  evaluate(expression, contextNode, resolver, type, result) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'evaluate': 2 arguments required, but only " + arguments.length + ' present.');
    const fn = compile(String(expression), getResolver(resolver, 'evaluate'));
    return evaluateWith(fn, contextNode, type, result);
  },
};
class XPathEvaluator {
  constructor() {}
}
tag(XPathEvaluator, 'XPathEvaluator');
const lengths = { createExpression: 1, createNSResolver: 1, evaluate: 2 };
for (const k of Object.keys(mixin)) {
  const make = () => {
    const f = { [k](...a) { return mixin[k].apply(this, a); } }[k];
    Object.defineProperty(f, 'length', { value: lengths[k], configurable: true });
    return f;
  };
  Object.defineProperty(XPathEvaluator.prototype, k, { value: make(), writable: true, configurable: true, enumerable: true });
  Object.defineProperty(gl.Document.prototype, k, { value: make(), writable: true, configurable: true, enumerable: true });
}
defG('XPathResult', XPathResult);
defG('XPathExpression', XPathExpression);
defG('XPathEvaluator', XPathEvaluator);
