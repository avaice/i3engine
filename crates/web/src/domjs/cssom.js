// CSSOM: StyleSheet・CSSStyleSheet・CSSRule の仲間・CSSRuleList・MediaList・StyleSheetList
// スタイルシートの文字列を規則の木にして持つ（描画に使うスタイルシートとは別の写し）。
// 宣言ブロックは、持ち主のいない要素の style 属性を使って CSSStyleDeclaration にする（値の正規化と一括指定の展開を任せる）
const gl = globalThis;
const tok = Symbol('tok');
const illegal = () => { throw new TypeError('Illegal constructor'); };
const domErr = (m, n) => new DOMException(m, n);
function def(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true, enumerable: false }); }
function defG(name, v) { def(gl, name, v); }
function tag(c, name) { Object.defineProperty(c.prototype, Symbol.toStringTag, { value: name, configurable: true }); }
function accessors(proto, map) {
  for (const k of Object.keys(map)) {
    const d = map[k];
    Object.defineProperty(proto, k, { get: d.get, set: d.set, enumerable: true, configurable: true });
  }
}
const kS = Symbol('s');

// ---- 字句 ----
const isWs = c => c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f';
function skipStr(s, i) {
  const q = s[i++];
  while (i < s.length) {
    const c = s[i];
    if (c === '\\') { i += 2; continue; }
    if (c === q) return i + 1;
    if (c === '\n') return i; // 閉じていない文字列は改行で切れる
    i++;
  }
  return i;
}
function skipComment(s, i) { const e = s.indexOf('*/', i + 2); return e < 0 ? s.length : e + 2; }
// depth 0 で最初に出てくる stops の文字の位置（括弧の中・文字列・コメントは飛ばす）
function skipTo(s, i, stops) {
  let depth = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === '\\') { i += 2; continue; }
    if (c === '"' || c === "'") { i = skipStr(s, i); continue; }
    if (c === '/' && s[i + 1] === '*') { i = skipComment(s, i); continue; }
    if (depth === 0 && stops.indexOf(c) >= 0) return i;
    if (c === '(' || c === '[' || c === '{') depth++;
    else if ((c === ')' || c === ']' || c === '}') && depth > 0) depth--;
    i++;
  }
  return i;
}
// s[i] === '{' に対応する '}' の位置（なければ s.length）
function matchBrace(s, i) {
  let depth = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === '\\') { i += 2; continue; }
    if (c === '"' || c === "'") { i = skipStr(s, i); continue; }
    if (c === '/' && s[i + 1] === '*') { i = skipComment(s, i); continue; }
    if (c === '{') depth++;
    else if (c === '}') { depth--; if (depth === 0) return i; }
    i++;
  }
  return s.length;
}
function stripComments(s) {
  if (s.indexOf('/*') < 0) return s;
  let o = '', i = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === '"' || c === "'") { const e = skipStr(s, i); o += s.slice(i, e); i = e; continue; }
    if (c === '\\') { o += s.slice(i, i + 2); i += 2; continue; }
    if (c === '/' && s[i + 1] === '*') { i = skipComment(s, i); o += ' '; continue; }
    o += c; i++;
  }
  return o;
}
const trim = s => s.replace(/^[ \t\n\r\f]+|[ \t\n\r\f]+$/g, '');
const collapse = s => trim(s).replace(/[ \t\n\r\f]+/g, ' ');

// ブロックの中身を、宣言（decl）・入れ子の規則（rule）・@ 規則（at）に分ける
function parseItems(s, inStyle, top) {
  const items = [];
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (isWs(c) || c === ';') { i++; continue; }
    if (c === '/' && s[i + 1] === '*') { i = skipComment(s, i); continue; }
    if (top && s.startsWith('<!--', i)) { i += 4; continue; }
    if (top && s.startsWith('-->', i)) { i += 3; continue; }
    if (c === '@') {
      const j = skipTo(s, i + 1, ';{');
      const head = s.slice(i + 1, j);
      if (s[j] === '{') { const e = matchBrace(s, j); items.push({ t: 'at', head, block: s.slice(j + 1, e) }); i = e + 1; }
      else { items.push({ t: 'at', head, block: null }); i = j + 1; }
      continue;
    }
    if (inStyle) {
      const j = skipTo(s, i, ';{');
      if (s[j] === '{') {
        const pre = s.slice(i, j);
        if (/^[ \t\n\r\f]*--[^:]*:/.test(pre)) {
          // カスタムプロパティの値が {} のもの
          const e = matchBrace(s, j);
          const k = skipTo(s, e + 1, ';');
          items.push({ t: 'decl', text: s.slice(i, k) });
          i = k + 1;
        } else {
          const e = matchBrace(s, j);
          items.push({ t: 'rule', prelude: pre, block: s.slice(j + 1, e) });
          i = e + 1;
        }
      } else { items.push({ t: 'decl', text: s.slice(i, j) }); i = j + 1; }
      continue;
    }
    const j = skipTo(s, i, '{');
    if (j >= s.length) { items.junk = true; break; }
    const e = matchBrace(s, j);
    items.push({ t: 'rule', prelude: s.slice(i, j), block: s.slice(j + 1, e) });
    i = e + 1;
  }
  return items;
}

// ---- 識別子・文字列 ----
function unescapeIdent(s) {
  return s.replace(/\\([0-9a-fA-F]{1,6})[ \t\n\r\f]?|\\([^\n])/g, (m, h, c) => {
    if (h !== undefined) { const n = parseInt(h, 16); return n === 0 || n > 0x10ffff || (n >= 0xd800 && n < 0xe000) ? '\ufffd' : String.fromCodePoint(n); }
    return c;
  });
}
const escIdent = s => CSS.escape(s);
function serString(s) {
  let o = '"';
  for (const ch of s) {
    const n = ch.codePointAt(0);
    if (n === 0) o += '\ufffd';
    else if (ch === '"' || ch === '\\') o += '\\' + ch;
    else if (n < 0x20 || n === 0x7f) o += '\\' + n.toString(16) + ' ';
    else o += ch;
  }
  return o + '"';
}
const IDENT_RE = '(?:[A-Za-z_\\u0080-\\uffff-]|\\\\[^\\n\\r\\f])(?:[\\w\\u0080-\\uffff-]|\\\\[^\\n\\r\\f])*';

// ---- セレクタの正規化（CSSOM の serialize a selector） ----
// 戻り値: { text, plain } text は書き戻す形、plain は名前空間を除いた検証用。無効なら null
function readIdent(s, i) {
  const st = i;
  while (i < s.length) {
    const c = s[i];
    if (c === '\\') { if (i + 1 >= s.length || s[i + 1] === '\n') break; i += 2; if (/[0-9a-fA-F]/.test(s[i - 1])) { while (i < s.length && /[0-9a-fA-F]/.test(s[i]) && i - st < 7 + 0) i++; if (isWs(s[i])) i++; } continue; }
    if (/[\w\u0080-\uffff-]/.test(c)) { i++; continue; }
    break;
  }
  return i;
}
// 識別子（エスケープ込み）を読んで、元の綴り・デコードした値・次の位置
function ident(s, i) {
  let j = i;
  while (j < s.length) {
    const c = s[j];
    if (c === '\\') {
      if (j + 1 >= s.length || s[j + 1] === '\n') break;
      j++;
      if (/[0-9a-fA-F]/.test(s[j])) { let k = 0; while (k < 6 && j < s.length && /[0-9a-fA-F]/.test(s[j])) { j++; k++; } if (j < s.length && isWs(s[j])) j++; } else j++;
      continue;
    }
    if (/[\w\u0080-\uffff-]/.test(c)) { j++; continue; }
    break;
  }
  if (j === i) return null;
  // 数字で始まる・"-" だけ・"-" と数字は識別子ではない
  if (/^(?:[0-9]|-(?:[0-9]|$))/.test(s.slice(i, j))) return null;
  return { raw: s.slice(i, j), val: unescapeIdent(s.slice(i, j)), end: j };
}
const NTH_FUNCS = ['nth-child', 'nth-last-child', 'nth-of-type', 'nth-last-of-type', 'nth-col', 'nth-last-col'];
const SEL_LIST_FUNCS = ['is', 'where', 'not', 'matches', '-webkit-any', '-moz-any', 'has', 'host', 'host-context', 'slotted', 'cue', 'cue-region', 'current', 'past', 'future'];
function serNth(a) {
  a = collapse(a.toLowerCase());
  let of = '';
  const m = /^(.*?)\s+of\s+(.*)$/.exec(a);
  if (m) { a = m[1]; of = m[2]; }
  if (a === 'even') a = '2n'; else if (a === 'odd') a = '2n+1';
  else {
    const mm = /^([+-]?)(\d*)n\s*(?:([+-])\s*(\d+))?$/.exec(a);
    if (mm) {
      const sign = mm[1] === '-' ? '-' : '';
      let A = mm[2] === '' ? '' : String(parseInt(mm[2], 10));
      if (A === '1') A = '';
      let out = (A === '0' ? '0' : sign + A) + 'n';
      if (A === '0') out = '0n'; // 0n → 0n（b だけ残す）
      if (mm[3] && !(parseInt(mm[4], 10) === 0)) out += mm[3] + String(parseInt(mm[4], 10));
      a = out;
      if (A === '0') a = mm[3] ? (mm[3] === '-' ? '-' : '') + String(parseInt(mm[4], 10)) : '0';
    } else if (/^[+-]?\d+$/.test(a)) a = String(parseInt(a, 10));
    else return null;
  }
  return { a, of };
}
// 1 つの複合セレクタ列を正規化する。ns: { default, prefixes }。戻り値は { text, plain } か null
function serSelector(sel, ns, rel) {
  let i = 0, text = '', plain = '';
  const n = sel.length;
  let first = true, wantCompound = true, hadAny = false;
  const skipWs = () => { const st = i; while (i < n && (isWs(sel[i]) || (sel[i] === '/' && sel[i + 1] === '*' && (i = skipComment(sel, i) - 1, true)))) i++; return i > st; };
  while (true) {
    const ws = skipWs();
    if (i >= n) break;
    const c = sel[i];
    if (c === '>' || c === '+' || c === '~' || (c === '|' && sel[i + 1] === '|')) {
      if (wantCompound && !(rel && first)) return null;
      const comb = c === '|' ? '||' : c;
      i += comb.length;
      if (first) { text += comb + ' '; plain += comb + ' '; } else { text += ' ' + comb + ' '; plain += ' ' + comb + ' '; }
      wantCompound = true; first = false; hadAny = true;
      continue;
    }
    if (!wantCompound && ws) { text += ' '; plain += ' '; }
    else if (!wantCompound) return null;
    // 複合セレクタ
    let simple = 0, universalOnly = false, starNoNs = false;
    let ctext = '', cplain = '';
    // 型セレクタ（名前空間つき）
    {
      let j = i, prefix = null, name = null, star = false;
      const take = () => {
        if (sel[j] === '*') { j++; return { star: true }; }
        const id = ident(sel, j);
        if (!id) return null;
        j = id.end;
        return { id };
      };
      let a = null;
      if (sel[j] === '|' && sel[j + 1] !== '=') { prefix = ''; j++; a = take(); if (!a) return null; }
      else {
        a = take();
        if (a && sel[j] === '|' && sel[j + 1] !== '=' && sel[j + 1] !== '|') {
          prefix = a.star ? '*' : a.id.val; prefixRaw = a; j++;
          a = take(); if (!a) return null;
        }
      }
      if (a) {
        let pre = '';
        if (prefix === '') pre = '|';
        else if (prefix === '*') pre = ns.default !== null ? '*|' : '';
        else if (prefix !== null) {
          if (!ns.prefixes.has(prefix)) return null;
          // 既定の名前空間と同じ URI の接頭辞は、書かない
          pre = ns.default !== null && ns.prefixes.get(prefix) === ns.default ? '' : escIdent(prefix) + '|';
        }
        starNoNs = a.star && pre === '';
        const nm = a.star ? '*' : escIdent(a.id.val);
        ctext += pre + nm;
        cplain += nm;
        simple++;
        universalOnly = a.star;
        i = j;
      }
    }
    // 残りの単純セレクタ
    while (i < n) {
      const c2 = sel[i];
      if (isWs(c2) || c2 === '>' || c2 === '+' || c2 === '~' || c2 === ',' || (c2 === '/' && sel[i + 1] === '*')) break;
      if (c2 === '.' || c2 === '#') {
        const id = ident(sel, i + 1);
        if (!id) return null;
        if (c2 === '#' && /^[0-9]/.test(id.raw) && false) return null;
        ctext += c2 + escIdent(id.val); cplain += c2 + escIdent(id.val);
        i = id.end; simple++; universalOnly = false;
      } else if (c2 === '&') {
        ctext += '&'; cplain += ':scope'; i++; simple++; universalOnly = false;
      } else if (c2 === '[') {
        const e = skipTo(sel, i + 1, ']');
        if (e >= n) return null;
        const r = serAttr(sel.slice(i + 1, e), ns);
        if (!r) return null;
        ctext += r.text; cplain += r.plain; i = e + 1; simple++; universalOnly = false;
      } else if (c2 === ':') {
        const dbl = sel[i + 1] === ':';
        const id = ident(sel, i + (dbl ? 2 : 1));
        if (!id) return null;
        let name = id.val;
        const lname = name.toLowerCase();
        i = id.end;
        if (sel[i] === '(') {
          const e = skipTo(sel, i + 1, ')');
          if (e >= n) return null;
          const arg = sel.slice(i + 1, e);
          i = e + 1;
          const f = serFunc(lname, name, arg, ns, dbl);
          if (!f) return null;
          ctext += (dbl ? '::' : ':') + f.text; cplain += (dbl ? '::' : ':') + f.plain;
        } else {
          const legacy = !dbl && /^(before|after|first-line|first-letter)$/.test(lname);
          const out = escIdent(lname);
          ctext += (dbl || legacy ? '::' : ':') + out; cplain += (dbl || legacy ? '::' : ':') + out;
        }
        simple++; universalOnly = false;
      } else return null;
    }
    if (simple === 0) return null;
    // 名前空間のない * は、ほかの単純セレクタが続くなら書かない
    if (starNoNs && simple > 1 && ctext[0] === '*') { ctext = ctext.slice(1); cplain = cplain.slice(1); }
    text += ctext; plain += cplain;
    wantCompound = false; first = false; hadAny = true;
  }
  if (wantCompound && hadAny && !(rel && first)) return null;
  if (!hadAny) return null;
  if (wantCompound) return null;
  return { text, plain };
}
let prefixRaw = null;
function serAttr(body, ns) {
  const m = new RegExp('^[ \\t\\n\\r\\f]*(?:((?:' + IDENT_RE + ')|\\*)?\\|(?!=))?(' + IDENT_RE + ')[ \\t\\n\\r\\f]*(?:([~|^$*]?=)[ \\t\\n\\r\\f]*("(?:[^"\\\\\\n]|\\\\[\\s\\S])*"?|\'(?:[^\'\\\\\\n]|\\\\[\\s\\S])*\'?|[^\\s\\]]+)[ \\t\\n\\r\\f]*([iIsS])?[ \\t\\n\\r\\f]*)?$').exec(body);
  if (!m) return null;
  let pre = '';
  if (m[1] !== undefined || /^[ \t\n\r\f]*\|(?!=)/.test(body)) {
    const p = m[1] === undefined ? '' : m[1];
    if (p === '') pre = '';
    else if (p === '*') pre = '*|';
    else {
      const v = unescapeIdent(p);
      if (!ns.prefixes.has(v)) return null;
      pre = escIdent(v) + '|';
    }
  }
  const name = escIdent(unescapeIdent(m[2]));
  let t = '[' + pre + name, pl = '[' + name;
  if (m[3]) {
    let v = m[4];
    if (v[0] === '"' || v[0] === "'") {
      const q = v[0];
      v = v.slice(1);
      if (v.endsWith(q) && !/\\$/.test(v.slice(0, -1))) v = v.slice(0, -1);
      v = v.replace(/\\\n/g, '');
      v = unescapeIdent(v);
    } else {
      if (!new RegExp('^' + IDENT_RE + '$').test(v)) return null;
      v = unescapeIdent(v);
    }
    t += m[3] + serString(v); pl += m[3] + serString(v);
    if (m[5]) { t += ' ' + m[5].toLowerCase(); pl += ' ' + m[5].toLowerCase(); }
  }
  return { text: t + ']', plain: pl + ']' };
}
function serFunc(lname, name, arg, ns, dbl) {
  if (NTH_FUNCS.indexOf(lname) >= 0 && !dbl) {
    const r = serNth(arg);
    if (!r) return null;
    let t = r.a, p = r.a;
    if (r.of) {
      const l = serList(r.of, ns, false);
      if (!l) return null;
      t += ' of ' + l.text; p += ' of ' + l.plain;
    }
    return { text: lname + '(' + t + ')', plain: lname + '(' + p + ')' };
  }
  if (SEL_LIST_FUNCS.indexOf(lname) >= 0) {
    const l = serList(arg, ns, lname === 'has', lname === 'is' || lname === 'where' || lname === 'not' || lname === 'matches' || lname === '-webkit-any');
    if (!l) return null;
    return { text: lname + '(' + l.text + ')', plain: lname + '(' + l.plain + ')' };
  }
  if (lname === 'lang') {
    const parts = splitTop(arg, ',').map(trim);
    if (parts.some(x => x === '')) return null;
    const o = parts.map(x => (x[0] === '"' || x[0] === "'") ? serString(unescapeIdent(x.slice(1, x.length > 1 && x.endsWith(x[0]) ? -1 : undefined))) : (ident(x, 0) && ident(x, 0).end === x.length ? escIdent(unescapeIdent(x)) : null));
    if (o.some(x => x === null)) return null;
    return { text: 'lang(' + o.join(', ') + ')', plain: 'lang(' + o.join(', ') + ')' };
  }
  if (lname === 'part' || lname === 'highlight' || lname === 'state' || lname === 'dir' || lname === 'view-transition-group' || lname === 'view-transition-image-pair' || lname === 'view-transition-old' || lname === 'view-transition-new' || lname === 'heading') {
    const parts = collapse(arg).split(' ').filter(x => x);
    const o = parts.map(x => x === '*' ? '*' : (ident(x, 0) && ident(x, 0).end === x.length ? escIdent(unescapeIdent(x)) : null));
    if (!o.length || o.some(x => x === null)) return null;
    return { text: lname + '(' + o.join(' ') + ')', plain: lname + '(' + o.join(' ') + ')' };
  }
  const a = collapse(arg);
  return { text: name.toLowerCase() + '(' + a + ')', plain: name.toLowerCase() + '(' + a + ')' };
}
function splitTop(s, sep) {
  const out = [];
  let st = 0;
  while (true) {
    const j = skipTo(s, st, sep);
    out.push(s.slice(st, j));
    if (j >= s.length) break;
    st = j + 1;
  }
  return out;
}
function serList(text, ns, rel, forgiving) {
  const parts = splitTop(text, ',');
  const ts = [], ps = [];
  for (const p of parts) {
    const r = serSelector(p, ns, rel);
    if (!r) { if (forgiving && trim(p) === '') continue; return null; }
    ts.push(r.text); ps.push(r.plain);
  }
  if (!ts.length) return forgiving ? { text: '', plain: '' } : null;
  return { text: ts.join(', '), plain: ps.join(', ') };
}
let probe = null;
function selectorValid(plain) {
  try {
    if (!probe) probe = document.createDocumentFragment();
    probe.querySelector(plain);
    return true;
  } catch (e) { return false; }
}
function serSelectorText(text, ns, nested) {
  const l = serList(stripComments(text), ns, nested);
  if (!l) return null;
  if (!selectorValid(nested ? l.plain.replace(/(^|, )([>+~]|\|\|)/g, '$1:scope $2') : l.plain)) return null;
  return l.text;
}

// ---- メディアクエリ ----
function serMediaQuery(q) {
  q = collapse(stripComments(q));
  if (q === '') return '';
  // 括弧の中の機能名（コロンの前）を小文字にして、コロンのあとに空白を入れる
  const feat = s0 => s0.replace(/\(\s*([A-Za-z_-][\w-]*)\s*(?::\s*([^()]*?))?\s*\)/g, (m, n, v) => '(' + n.toLowerCase() + (v !== undefined ? ': ' + v : '') + ')');
  const norm = s0 => feat(s0).replace(/\(\s*/g, '(').replace(/\s*\)/g, ')').replace(/\s*(>=|<=|=|>|<)\s*/g, ' $1 ');
  const lower = q.replace(/\([^()]*(?:\([^()]*\)[^()]*)*\)|[A-Za-z_-][\w-]*/g, m => m[0] === '(' ? m : m.toLowerCase());
  if (/^(?:(?:only|not) )?[a-z_-][\w-]*(?: and (?:not )?\(.*\))*$/.test(lower) || /^(?:not )?\(.*\)(?: (?:and|or) (?:not )?\(.*\))*$/.test(lower)) {
    let out = norm(lower);
    // 型が all だけで、機能が続くなら省く
    out = out.replace(/^all and (?=\()/, '');
    return out;
  }
  return 'not all';
}
function serMediaList(text) {
  const t = collapse(stripComments(text));
  if (t === '') return '';
  return splitTop(t, ',').map(p => serMediaQuery(p) || 'not all').join(', ');
}
function mediaParts(text) {
  const t = collapse(stripComments(text));
  if (t === '') return [];
  return splitTop(t, ',').map(p => serMediaQuery(p) || 'not all');
}

class MediaList {
  constructor(t, owner) {
    if (t !== tok) illegal();
    def(this, kS, owner);
    return new Proxy(this, mediaHandler);
  }
  get mediaText() { return this[kS].get(); }
  set mediaText(v) { this[kS].set(v === null ? '' : String(v)); }
  get length() { return mediaParts(this[kS].get()).length; }
  item(i) { i = i >>> 0; const p = mediaParts(this[kS].get()); return i < p.length ? p[i] : null; }
  appendMedium(m) {
    m = String(m);
    const q = serMediaQuery(m);
    if (!q) return;
    const p = mediaParts(this[kS].get());
    if (p.indexOf(q) >= 0) return;
    p.push(q);
    this[kS].set(p.join(', '));
  }
  deleteMedium(m) {
    m = String(m);
    const q = serMediaQuery(m);
    const p = mediaParts(this[kS].get());
    const i = p.indexOf(q);
    if (i < 0) throw domErr("Failed to execute 'deleteMedium' on 'MediaList': The medium provided ('" + m + "') is not in the list.", 'NotFoundError');
    p.splice(i, 1);
    this[kS].set(p.join(', '));
  }
  toString() { return this.mediaText; }
}
const mediaHandler = {
  get(t, k, r) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = t.item(+k); return v === null ? undefined : v; }
    return Reflect.get(t, k, t);
  },
  set(t, k, v) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return true;
    return Reflect.set(t, k, v, t);
  },
  has(t, k) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return +k < t.length; return Reflect.has(t, k); },
  ownKeys(t) { const r = []; for (let i = 0; i < t.length; i++) r.push(String(i)); return r.concat(Reflect.ownKeys(t)); },
  getOwnPropertyDescriptor(t, k) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = t.item(+k); return v === null ? undefined : { value: v, writable: false, enumerable: true, configurable: true }; }
    return Reflect.getOwnPropertyDescriptor(t, k);
  },
};
tag(MediaList, 'MediaList');
defG('MediaList', MediaList);
const newMedia = (get, set) => new MediaList(tok, { get, set });
function ownMedia(initial) { let v = initial || ''; return newMedia(() => v, x => { v = serMediaList(x); }); }

// ---- 宣言ブロック ----
let carrierDoc = null;
function carrier() {
  if (!carrierDoc) carrierDoc = document.implementation.createHTMLDocument('');
  return carrierDoc.createElement('div');
}
// 規則の style（持ち主のいない要素の style）。書き換えたらシートの持ち主に知らせる
const MUTATORS = ['setProperty', 'removeProperty'];
// @page の宣言ブロック（CSSPageDescriptors）。margin・page-orientation・size の持ち主
function CSSPageDescriptors() { illegal(); }
CSSPageDescriptors.prototype = Object.create(CSSStyleDeclaration.prototype, { constructor: { value: CSSPageDescriptors, writable: true, configurable: true } });
tag(CSSPageDescriptors, 'CSSPageDescriptors');
defG('CSSPageDescriptors', CSSPageDescriptors);
for (const dashed of ['margin', 'margin-top', 'margin-right', 'margin-bottom', 'margin-left', 'page-orientation', 'size']) {
  const camel = dashed.replace(/-([a-z])/g, (m, c) => c.toUpperCase());
  const d = {
    get() { return this.getPropertyValue(dashed); },
    set(v) { v = String(v); if (v === '') this.removeProperty(dashed); else this.setProperty(dashed, v); },
    enumerable: true, configurable: true,
  };
  Object.defineProperty(CSSPageDescriptors.prototype, camel, d);
  if (camel !== dashed) Object.defineProperty(CSSPageDescriptors.prototype, dashed, d);
}
function makeStyle(rule, text, page) {
  const el = carrier();
  if (text) el.setAttribute('style', text);
  const st = el.style;
  if (page) Object.setPrototypeOf(st, CSSPageDescriptors.prototype);
  Object.defineProperty(st, 'parentRule', { get() { return rule; }, enumerable: true, configurable: true });
  const notify = () => { const sh = rule[kS].sheet; if (sh) sh[kS].changed(); };
  return new Proxy(st, {
    get(t, k) {
      const v = Reflect.get(t, k, t);
      if (typeof v !== 'function' || typeof k !== 'string') return v;
      return MUTATORS.indexOf(k) >= 0 ? function (...a) { const r = v.apply(t, a); notify(); return r; } : function (...a) { return v.apply(t, a); };
    },
    set(t, k, v) { const ok = Reflect.set(t, k, v, t); notify(); return ok; },
    deleteProperty(t, k) { const ok = Reflect.delete ? Reflect.deleteProperty(t, k) : delete t[k]; notify(); return ok; },
  });
}
// 記述子（@font-face など）: 名前と値の並びをそのまま持つ簡単な宣言ブロック
class DescriptorDecl {
  constructor(rule, text) {
    def(this, kS, { rule, list: [] });
    if (text) this.cssText = text;
    return this;
  }
}
// 実際の CSSStyleDeclaration と同じ形の JS クラス
class RuleDecl {
  constructor(t, rule, text) {
    if (t !== tok) illegal();
    def(this, kS, { rule, list: [] });
    this.cssText = text || '';
    return new Proxy(this, mediaHandler);
  }
  get cssText() { return this[kS].list.map(d => d.n + ': ' + d.v + (d.i ? ' !important' : '') + ';').join(' '); }
  set cssText(v) {
    const l = [];
    for (const it of parseItems(stripComments(String(v)), true, false)) {
      if (it.t !== 'decl') continue;
      const m = /^[ \t\n\r\f]*([^:]+?)[ \t\n\r\f]*:([\s\S]*)$/.exec(it.text);
      if (!m) continue;
      let val = trim(m[2]), imp = false;
      const mi = /^([\s\S]*?)[ \t\n\r\f]*!\s*important$/i.exec(val);
      if (mi) { val = trim(mi[1]); imp = true; }
      if (val === '') continue;
      const nm = m[1].startsWith('--') ? m[1] : m[1].toLowerCase();
      const k = l.findIndex(d => d.n === nm);
      if (k >= 0) l.splice(k, 1);
      l.push({ n: nm, v: val, i: imp });
    }
    this[kS].list = l;
  }
  get length() { return this[kS].list.length; }
  get parentRule() { return this[kS].rule; }
  item(i) { const d = this[kS].list[i >>> 0]; return d ? d.n : ''; }
  getPropertyValue(n) { n = String(n); const d = this[kS].list.find(x => x.n === (n.startsWith('--') ? n : n.toLowerCase())); return d ? d.v : ''; }
  getPropertyPriority(n) { n = String(n); const d = this[kS].list.find(x => x.n === (n.startsWith('--') ? n : n.toLowerCase())); return d && d.i ? 'important' : ''; }
  setProperty(n, v, p = '') {
    n = String(n); n = n.startsWith('--') ? n : n.toLowerCase();
    v = v === null ? '' : String(v);
    if (v === '') { this.removeProperty(n); return; }
    const k = this[kS].list.findIndex(d => d.n === n);
    const e = { n, v: trim(v), i: String(p).toLowerCase() === 'important' };
    if (k >= 0) this[kS].list[k] = e; else this[kS].list.push(e);
  }
  removeProperty(n) { n = String(n); n = n.startsWith('--') ? n : n.toLowerCase(); const k = this[kS].list.findIndex(d => d.n === n); if (k < 0) return ''; return this[kS].list.splice(k, 1)[0].v; }
}
tag(RuleDecl, 'CSSStyleDeclaration');

// ---- CSSRule ----
const R = { STYLE: 1, CHARSET: 2, IMPORT: 3, MEDIA: 4, FONT_FACE: 5, PAGE: 6, KEYFRAMES: 7, KEYFRAME: 8, MARGIN: 9, NAMESPACE: 10, COUNTER_STYLE: 11, SUPPORTS: 12, FONT_FEATURE_VALUES: 14 };
class CSSRule {
  constructor() { illegal(); }
  get type() { return this[kS].type || 0; }
  get cssText() { return this[kS].serialize(); }
  set cssText(v) {}
  get parentRule() { return this[kS].parent; }
  get parentStyleSheet() { return this[kS].sheet; }
}
for (const [k, v] of [['STYLE_RULE', 1], ['CHARSET_RULE', 2], ['IMPORT_RULE', 3], ['MEDIA_RULE', 4], ['FONT_FACE_RULE', 5], ['PAGE_RULE', 6], ['KEYFRAMES_RULE', 7], ['KEYFRAME_RULE', 8], ['MARGIN_RULE', 9], ['NAMESPACE_RULE', 10], ['COUNTER_STYLE_RULE', 11], ['SUPPORTS_RULE', 12], ['FONT_FEATURE_VALUES_RULE', 14]]) {
  Object.defineProperty(CSSRule, k, { value: v, enumerable: true });
  Object.defineProperty(CSSRule.prototype, k, { value: v, enumerable: true });
}
tag(CSSRule, 'CSSRule');
defG('CSSRule', CSSRule);
for (const k of ['type', 'cssText', 'parentRule', 'parentStyleSheet']) {
  const d = Object.getOwnPropertyDescriptor(CSSRule.prototype, k);
  Object.defineProperty(CSSRule.prototype, k, { ...d, enumerable: true, configurable: true });
}

const ruleClasses = {};
function defRule(name, base, init) {
  const C = { [name]: class extends base { constructor(t, st) { super(); } } }[name];
  return C;
}
// 規則のクラスは、new を禁止するため基底のコンストラクタを差し替えて作る
function makeClass(name, base, extra) {
  const C = function () { illegal(); };
  Object.defineProperty(C, 'name', { value: name, configurable: true });
  C.prototype = Object.create(base.prototype, { constructor: { value: C, writable: true, configurable: true } });
  Object.setPrototypeOf(C, base);
  tag(C, name);
  defG(name, C);
  if (extra) extra(C.prototype, C);
  return C;
}
const CSSGroupingRule = makeClass('CSSGroupingRule', CSSRule, (p) => {
  accessors(p, {
    cssRules: { get() { return this[kS].rules.list(); } },
  });
  def(p, 'insertRule', function insertRule(rule, index = 0) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'insertRule' on 'CSSGroupingRule': 1 argument required, but only 0 present.");
    return this[kS].rules.insert(String(rule), index >>> 0);
  });
  def(p, 'deleteRule', function deleteRule(index) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'deleteRule' on 'CSSGroupingRule': 1 argument required, but only 0 present.");
    this[kS].rules.remove(index >>> 0);
  });
});
const CSSConditionRule = makeClass('CSSConditionRule', CSSGroupingRule, (p) => {
  accessors(p, { conditionText: { get() { return this[kS].condition; } } });
});
const CSSStyleRule = makeClass('CSSStyleRule', CSSGroupingRule, (p) => {
  accessors(p, {
    selectorText: {
      get() { return this[kS].selector; },
      set(v) {
        const s = this[kS];
        const r = serSelectorText(String(v), s.sheet ? s.sheet[kS].ns : { default: null, prefixes: new Map() }, !!(s.parent && styleish(s.parent)));
        if (r !== null) { s.selector = r; s.sheet && s.sheet[kS].changed(); }
      },
    },
    style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls)); }, set(v) { this.style.cssText = v; } },
  });
});
const CSSImportRule = makeClass('CSSImportRule', CSSRule, (p) => {
  accessors(p, {
    href: { get() { return this[kS].href; } },
    media: { get() { return this[kS].media; }, set(v) { this[kS].media.mediaText = v; } },
    styleSheet: { get() { return this[kS].child(); } },
    layerName: { get() { return this[kS].layer; } },
    supportsText: { get() { return this[kS].supports; } },
  });
});
const CSSMediaRule = makeClass('CSSMediaRule', CSSConditionRule, (p) => {
  accessors(p, { media: { get() { return this[kS].media; }, set(v) { this[kS].media.mediaText = v; } } });
});
const CSSSupportsRule = makeClass('CSSSupportsRule', CSSConditionRule);
const CSSContainerRule = makeClass('CSSContainerRule', CSSConditionRule, (p) => {
  accessors(p, { containerName: { get() { return this[kS].containerName; } }, containerQuery: { get() { return this[kS].containerQuery; } } });
});
const CSSLayerBlockRule = makeClass('CSSLayerBlockRule', CSSGroupingRule, (p) => { accessors(p, { name: { get() { return this[kS].name; } } }); });
const CSSLayerStatementRule = makeClass('CSSLayerStatementRule', CSSRule, (p) => { accessors(p, { nameList: { get() { return this[kS].names.slice(); } } }); });
const CSSScopeRule = makeClass('CSSScopeRule', CSSGroupingRule, (p) => {
  accessors(p, { start: { get() { return this[kS].start; } }, end: { get() { return this[kS].end; } } });
});
const CSSStartingStyleRule = makeClass('CSSStartingStyleRule', CSSGroupingRule);
const CSSNestedDeclarations = makeClass('CSSNestedDeclarations', CSSRule, (p) => {
  accessors(p, { style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls)); }, set(v) { this.style.cssText = v; } } });
});
const CSSNamespaceRule = makeClass('CSSNamespaceRule', CSSRule, (p) => {
  accessors(p, { namespaceURI: { get() { return this[kS].uri; } }, prefix: { get() { return this[kS].prefix; } } });
});
const CSSFontFaceRule = makeClass('CSSFontFaceRule', CSSRule, (p) => {
  accessors(p, { style: { get() { const s = this[kS]; return s.style || (s.style = new RuleDecl(tok, this, s.decls)); } } });
});
const CSSPageRule = makeClass('CSSPageRule', CSSGroupingRule, (p) => {
  accessors(p, {
    selectorText: { get() { return this[kS].selector; }, set(v) { v = collapse(stripComments(String(v))); if (v === '' || /^(?:(?:[^\s:,{}]*)(?::(?:first|left|right|blank))*)$/i.test(v)) this[kS].selector = v.replace(/:(first|left|right|blank)/gi, (m) => m.toLowerCase()); } },
    style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls, true)); }, set(v) { this.style.cssText = v; } },
  });
});
const CSSMarginRule = makeClass('CSSMarginRule', CSSRule, (p) => {
  accessors(p, { name: { get() { return this[kS].name; } }, style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls)); }, set(v) { this.style.cssText = v; } } });
});
const CSSKeyframesRule = makeClass('CSSKeyframesRule', CSSRule, (p) => {
  accessors(p, {
    name: { get() { return this[kS].name; }, set(v) { this[kS].name = String(v); } },
    cssRules: { get() { return this[kS].rules.list(); } },
    length: { get() { return this[kS].rules.items.length; } },
  });
  def(p, 'appendRule', function appendRule(rule) {
    const s = this[kS];
    const r = parseKeyframe(String(rule), this, s.sheet);
    if (r) { s.rules.items.push(r); s.rules.sync(); }
  });
  def(p, 'deleteRule', function deleteRule(key) {
    const s = this[kS];
    const k = normKeyText(String(key));
    for (let i = s.rules.items.length - 1; i >= 0; i--) if (s.rules.items[i][kS].key === k) { const r = s.rules.items.splice(i, 1)[0]; r[kS].sheet = null; r[kS].parent = null; s.rules.sync(); return; }
  });
  def(p, 'findRule', function findRule(key) {
    const s = this[kS];
    const k = normKeyText(String(key));
    for (let i = s.rules.items.length - 1; i >= 0; i--) if (s.rules.items[i][kS].key === k) return s.rules.items[i];
    return null;
  });
  Object.defineProperty(p, Symbol.iterator, { value: function () { return this[kS].rules.items[Symbol.iterator](); }, writable: true, configurable: true });
});
const CSSKeyframeRule = makeClass('CSSKeyframeRule', CSSRule, (p) => {
  accessors(p, {
    keyText: { get() { return this[kS].key; }, set(v) { const k = normKeyText(String(v)); if (k === null) throw domErr("Failed to set the 'keyText' property on 'CSSKeyframeRule': The key '" + v + "' is invalid.", 'SyntaxError'); this[kS].key = k; } },
    style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls)); }, set(v) { this.style.cssText = v; } },
  });
});
const CSSCounterStyleRule = makeClass('CSSCounterStyleRule', CSSRule, (p) => {
  accessors(p, { name: { get() { return this[kS].name; }, set(v) { v = trim(String(v)); if (v && /^[^\s]+$/.test(v) && !/^(none|decimal|disc|circle|square|disclosure-open|disclosure-closed)$/i.test(v)) this[kS].name = v; } } });
  for (const d of ['system', 'symbols', 'additiveSymbols', 'negative', 'prefix', 'suffix', 'range', 'pad', 'speakAs', 'fallback']) {
    const prop = d.replace(/[A-Z]/g, c => '-' + c.toLowerCase());
    Object.defineProperty(p, d, { get() { return this[kS].desc[prop] || ''; }, set(v) { v = trim(String(v)); if (v === '') delete this[kS].desc[prop]; else this[kS].desc[prop] = v; }, enumerable: true, configurable: true });
  }
});
const CSSFontFeatureValuesRule = makeClass('CSSFontFeatureValuesRule', CSSRule, (p) => {
  accessors(p, { fontFamily: { get() { return this[kS].family; }, set(v) { this[kS].family = String(v); } } });
});
const CSSPropertyRule = makeClass('CSSPropertyRule', CSSRule, (p) => {
  accessors(p, {
    name: { get() { return this[kS].name; } },
    syntax: { get() { return this[kS].syntax; } },
    inherits: { get() { return this[kS].inherits; } },
    initialValue: { get() { return this[kS].initial; } },
  });
});
const CSSPositionTryRule = makeClass('CSSPositionTryRule', CSSRule, (p) => {
  accessors(p, { name: { get() { return this[kS].name; } }, style: { get() { const s = this[kS]; return s.style || (s.style = makeStyle(this, s.decls)); }, set(v) { this.style.cssText = v; } } });
});
const CSSFontPaletteValuesRule = makeClass('CSSFontPaletteValuesRule', CSSRule, (p) => {
  accessors(p, { name: { get() { return this[kS].name; } } });
});
const CSSViewTransitionRule = makeClass('CSSViewTransitionRule', CSSRule);

function newRule(C, state) {
  const o = Object.create(C.prototype);
  def(o, kS, state);
  return o;
}

// ---- 規則の並び ----
class CSSRuleList {
  constructor(t) { if (t !== tok) illegal(); }
  get length() { return this[kS].items.length; }
  item(i) { i = i >>> 0; return this[kS].items[i] || null; }
  [Symbol.iterator]() { return this[kS].items[Symbol.iterator](); }
}
tag(CSSRuleList, 'CSSRuleList');
defG('CSSRuleList', CSSRuleList);
Object.defineProperty(CSSRuleList.prototype, 'length', { ...Object.getOwnPropertyDescriptor(CSSRuleList.prototype, 'length'), enumerable: true });
Object.defineProperty(CSSRuleList.prototype, 'item', { enumerable: true });
const listHandler = {
  get(t, k, r) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return t[kS].items[+k];
    return Reflect.get(t, k, t);
  },
  set(t, k, v) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return true; return Reflect.set(t, k, v, t); },
  has(t, k) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return +k < t[kS].items.length; return Reflect.has(t, k); },
  ownKeys(t) { const r = []; for (let i = 0; i < t[kS].items.length; i++) r.push(String(i)); return r.concat(Reflect.ownKeys(t)); },
  getOwnPropertyDescriptor(t, k) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = t[kS].items[+k]; return v === undefined ? undefined : { value: v, writable: false, enumerable: true, configurable: true }; }
    return Reflect.getOwnPropertyDescriptor(t, k);
  },
};
// 規則を持つもの（シート・グルーピング規則）の規則の並び
class Rules {
  constructor(owner, sheet) { this.owner = owner; this.sheet = sheet; this.items = []; this.proxy = null; }
  list() {
    if (!this.proxy) { const l = new CSSRuleList(tok); def(l, kS, this); this.proxy = new Proxy(l, listHandler); }
    return this.proxy;
  }
  sync() { this.sheet && this.sheet[kS].changed(); }
  parse(text, parentRule, nested) {
    this.items = [];
    const ctx = { sheet: this.sheet, parent: parentRule, top: !parentRule, nested, state: { imports: true, ns: true } };
    for (const it of parseItems(text, false, !parentRule)) {
      const r = buildItem(it, ctx);
      if (r) {
        this.items.push(r);
        if (r[kS].type === 10 && this.sheet) { const ns = this.sheet[kS].ns, q = r[kS]; if (q.prefix) ns.prefixes.set(q.prefix, q.uri); else ns.default = q.uri; }
      }
    }
  }
  // 入れ子のスタイル規則の中身（宣言と規則が混ざる）
  parseStyleBlock(text, parentRule, sheet) {
    this.items = [];
    let decls = [], head = true, cur = [];
    const ctx = { sheet, parent: parentRule, top: false, nested: true, state: { imports: false, ns: false } };
    const flush = () => {
      if (cur.length) { this.items.push(nestedDecls(cur.join(';'), parentRule, sheet)); cur = []; }
    };
    for (const it of parseItems(text, true, false)) {
      if (it.t === 'decl') { if (head) decls.push(it.text); else cur.push(it.text); continue; }
      head = false; flush();
      const r = buildItem(it, ctx);
      if (r) this.items.push(r);
    }
    flush();
    return decls.join(';');
  }
  insert(text, index) {
    if (index > this.items.length) throw domErr("Failed to execute 'insertRule' on 'CSSStyleSheet': The index provided (" + index + ") is larger than the maximum index (" + this.items.length + ').', 'IndexSizeError');
    const owner = this.owner;
    const sheetState = this.sheet ? this.sheet[kS] : null;
    const parentRule = owner && owner !== this.sheet ? owner : null;
    const nestedInStyle = !!parentRule && styleish(parentRule);
    text = stripLeading(text);
    const bad = () => domErr("Failed to parse the rule '" + text + "'.", 'SyntaxError');
    const its = parseItems(text, false, !parentRule);
    if (its.length !== 1 || its.junk || its[0].t === 'decl') throw bad();
    let it = its[0];
    if (nestedInStyle && it.t === 'at') { /* そのまま */ }
    const atName = it.t === 'at' ? (/^[\w-]+/.exec(it.head) || [''])[0].toLowerCase() : '';
    if (parentRule && (atName === 'import' || atName === 'namespace')) {
      if (!/^(?:charset)$/.test(atName)) throw domErr('Failed to insert the rule: @' + atName + ' rules cannot be inserted into a grouping rule.', 'HierarchyRequestError');
    }
    const ctx = { sheet: this.sheet, parent: parentRule, top: !parentRule, nested: nestedInStyle, state: { imports: true, ns: true }, constructed: sheetState && sheetState.constructed };
    if (atName === 'import' && ctx.constructed) throw bad();
    const r = buildItem(it, ctx);
    if (!r) throw bad();
    if (!parentRule) {
      const t = r[kS].type;
      const isLayerStmt = r instanceof CSSLayerStatementRule;
      const before = this.items.slice(0, index), after = this.items.slice(index);
      if (t === 10 && this.items.some(x => x[kS].type !== 3 && x[kS].type !== 10 && x[kS].type !== 2)) throw domErr('Failed to insert the rule: @namespace rules cannot be inserted while other rules exist.', 'InvalidStateError');
      if (t === 3 && before.some(x => x[kS].type !== 3 && x[kS].type !== 2 && !(x instanceof CSSLayerStatementRule))) throw domErr("Failed to insert the rule: '@import' rules cannot be inserted after other rules.", 'HierarchyRequestError');
      if (t !== 3 && t !== 2 && !isLayerStmt && after.some(x => x[kS].type === 3)) throw domErr('Failed to insert the rule: rules cannot be inserted before an @import rule.', 'HierarchyRequestError');
      if (t !== 3 && t !== 10 && t !== 2 && !isLayerStmt && after.some(x => x[kS].type === 10)) throw domErr('Failed to insert the rule: rules cannot be inserted before a @namespace rule.', 'HierarchyRequestError');
    }
    this.items.splice(index, 0, r);
    if (r[kS].type === 10 && sheetState) sheetState.rebuildNs();
    this.sync();
    return index;
  }
  remove(index) {
    if (index >= this.items.length) throw domErr("Failed to execute 'deleteRule' on 'CSSStyleSheet': The index provided (" + index + ') is larger than the maximum index (' + (this.items.length - 1) + ').', 'IndexSizeError');
    const r = this.items[index];
    if (r[kS].type === 10 && this.sheet && this.items.some(x => x !== r && x[kS].type !== 2 && x[kS].type !== 3 && x[kS].type !== 10 && !(x instanceof CSSLayerStatementRule))) {
      throw domErr('Failed to delete the rule: @namespace rules cannot be deleted while other rules exist.', 'InvalidStateError');
    }
    this.items.splice(index, 1);
    r[kS].sheet = null; r[kS].parent = null;
    if (r[kS].type === 10 && this.sheet) this.sheet[kS].rebuildNs();
    this.sync();
  }
}
const stripLeading = s => s.replace(/^(?:[ \t\n\r\f]|\/\*[\s\S]*?\*\/)+/, '');
const styleish = r => r instanceof CSSStyleRule || r instanceof CSSNestedDeclarations;

// ---- 規則を作る ----
function nestedDecls(text, parent, sheet) {
  return newRule(CSSNestedDeclarations, { type: 0, parent, sheet, decls: text, style: null, serialize() { return this.style ? this.style.cssText : makeStyle(null, this.decls).cssText; } });
}
function normKeyText(k) {
  const parts = splitTop(stripComments(k), ',').map(p => collapse(p).toLowerCase());
  const out = [];
  for (let p of parts) {
    if (p === 'from') p = '0%'; else if (p === 'to') p = '100%';
    if (!/^(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?%$/.test(p)) return null;
    const v = parseFloat(p);
    if (v < 0 || v > 100) return null;
    out.push(String(v) + '%');
  }
  return out.length ? out.join(', ') : null;
}
function parseKeyframe(text, parent, sheet) {
  const items = parseItems(text, false, false);
  if (items.length !== 1 || items.junk || items[0].t !== 'rule') return null;
  return buildKeyframe(items[0], parent, sheet);
}
function buildKeyframe(it, parent, sheet) {
  const key = normKeyText(it.prelude);
  if (key === null) return null;
  const decls = it.block;
  const st = { type: 8, parent, sheet, key, decls, style: null, serialize() { const s = this.style || (this.style = makeStyle(r, this.decls)); const c = s.cssText; return this.key + ' {' + (c ? ' ' + c : '') + ' }'; } };
  const r = newRule(CSSKeyframeRule, st);
  return r;
}
function buildItem(it, ctx) {
  const { sheet, parent } = ctx;
  if (it.t === 'rule') {
    // スタイル規則
    const ns = sheet ? sheet[kS].ns : { default: null, prefixes: new Map() };
    const nestedCtx = !!parent && styleish(parent);
    const sel = serSelectorText(it.prelude, ns, ctx.nested || nestedCtx);
    if (sel === null) return null;
    ctx.state && (ctx.state.imports = false, ctx.state.ns = false);
    const st = { type: 1, parent, sheet, selector: sel, decls: '', style: null, rules: null, serialize() { return serStyleRule(r); }, get condition() { return ''; } };
    const r = newRule(CSSStyleRule, st);
    st.rules = new Rules(r, sheet);
    st.decls = st.rules.parseStyleBlock(it.block, r, sheet);
    return r;
  }
  // @ 規則
  const head = it.head;
  const m = /^((?:-?[A-Za-z_\u0080-\uffff][\w\u0080-\uffff-]*|(?:\\[^\n])+)(?:[\w\u0080-\uffff-]|\\[^\n])*)([\s\S]*)$/.exec(head);
  if (!m) return null;
  const name = m[1].toLowerCase();
  const prelude = collapse(stripComments(m[2]));
  const hasBlock = it.block !== null;
  const nested = !!parent && styleish(parent);
  const topLevel = !parent;
  const state = ctx.state || {};
  switch (name) {
    case 'charset': return null;
    case 'import': {
      if (!topLevel || hasBlock) return null;
      if (!state.imports || ctx.constructed) return null;
      const r = parseImport(prelude, ctx);
      return r;
    }
    case 'namespace': {
      if (!topLevel || hasBlock || !state.ns) return null;
      const mm = new RegExp('^(?:(' + IDENT_RE + ')[ \\t\\n\\r\\f]*)?(?:url\\([ \\t\\n\\r\\f]*(?:"((?:[^"\\\\]|\\\\[\\s\\S])*)"|\'((?:[^\'\\\\]|\\\\[\\s\\S])*)\'|([^)"\'\\s]*))[ \\t\\n\\r\\f]*\\)|"((?:[^"\\\\]|\\\\[\\s\\S])*)"|\'((?:[^\'\\\\]|\\\\[\\s\\S])*)\')$').exec(prelude);
      if (!mm) return null;
      const uri = unescapeIdent(mm[2] !== undefined ? mm[2] : mm[3] !== undefined ? mm[3] : mm[4] !== undefined ? mm[4] : mm[5] !== undefined ? mm[5] : mm[6]);
      const prefix = mm[1] ? unescapeIdent(mm[1]) : '';
      state.imports = false;
      const st = { type: 10, parent, sheet, uri, prefix, serialize() { return '@namespace ' + (this.prefix ? escIdent(this.prefix) + ' ' : '') + 'url("' + this.uri.replace(/["\\]/g, '\\$&') + '");'; } };
      const r = newRule(CSSNamespaceRule, st);
      return r;
    }
    case 'media': {
      if (!hasBlock) return null;
      state.imports = false; state.ns = false;
      const media = ownMedia(serMediaList(prelude));
      const st = { type: 4, parent, sheet, media, rules: null, get condition() { return media.mediaText; }, serialize() { return serGroup(r, '@media ' + this.condition); } };
      const r = newRule(CSSMediaRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'supports': {
      if (!hasBlock || !prelude) return null;
      state.imports = false; state.ns = false;
      const cond = serSupports(prelude);
      if (cond === null) return null;
      const st = { type: 12, parent, sheet, condition: cond, rules: null, serialize() { return serGroup(r, '@supports ' + this.condition); } };
      const r = newRule(CSSSupportsRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'container': {
      if (!hasBlock || !prelude) return null;
      state.imports = false; state.ns = false;
      const mm = new RegExp('^(?:(' + IDENT_RE + ')[ \\t]+)?(\\(.*|style\\(.*|scroll-state\\(.*|not .*)$', 'i').exec(prelude);
      if (!mm) return null;
      const cname = mm[1] && !/^(and|or|not|style)$/i.test(mm[1]) ? unescapeIdent(mm[1]) : '';
      const query = cname ? mm[2] : prelude;
      const qn = query.replace(/\(\s*/g, '(').replace(/\s*\)/g, ')').replace(/\s*:\s*/g, ': ').replace(/\s*(>=|<=|=|>|<)\s*/g, ' $1 ');
      const st = { type: 0, parent, sheet, containerName: cname, containerQuery: qn, rules: null, get condition() { return (cname ? escIdent(cname) + ' ' : '') + qn; }, serialize() { return serGroup(r, '@container ' + this.condition); } };
      const r = newRule(CSSContainerRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'layer': {
      state.imports = false;
      if (!hasBlock) {
        if (!prelude) return null;
        const names = splitTop(prelude, ',').map(x => trim(x));
        const ok = names.every(x => new RegExp('^' + IDENT_RE + '(?:\\.' + IDENT_RE + ')*$').test(x));
        if (!ok || nested && false) return null;
        const nl = names.map(x => x.split('.').map(unescapeIdent).map(escIdent).join('.'));
        const st = { type: 0, parent, sheet, names: nl, serialize() { return '@layer ' + this.names.join(', ') + ';'; } };
        return newRule(CSSLayerStatementRule, st);
      }
      if (prelude && !new RegExp('^' + IDENT_RE + '(?:\\.' + IDENT_RE + ')*$').test(prelude)) return null;
      const nm = prelude ? prelude.split('.').map(unescapeIdent).map(escIdent).join('.') : '';
      const st = { type: 0, parent, sheet, name: nm, rules: null, serialize() { return serGroup(r, '@layer' + (this.name ? ' ' + this.name : '')); } };
      const r = newRule(CSSLayerBlockRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'scope': {
      if (!hasBlock) return null;
      state.imports = false; state.ns = false;
      let start = null, end = null;
      const mm = /^(?:\(([\s\S]*?)\))?(?:\s*to\s*\(([\s\S]*)\))?$/.exec(prelude);
      if (!mm) return null;
      const ns = sheet ? sheet[kS].ns : { default: null, prefixes: new Map() };
      if (mm[1] !== undefined) { start = serSelectorText(mm[1], ns, false); if (start === null) return null; }
      if (mm[2] !== undefined) { end = serSelectorText(mm[2], ns, false); if (end === null) return null; }
      const st = { type: 0, parent, sheet, start, end, rules: null, serialize() { return serGroup(r, '@scope' + (this.start !== null ? ' (' + this.start + ')' : '') + (this.end !== null ? ' to (' + this.end + ')' : '')); } };
      const r = newRule(CSSScopeRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'starting-style': {
      if (!hasBlock || prelude) return null;
      state.imports = false; state.ns = false;
      const st = { type: 0, parent, sheet, rules: null, serialize() { return serGroup(r, '@starting-style'); } };
      const r = newRule(CSSStartingStyleRule, st);
      fillGroup(r, st, it.block, nested);
      return r;
    }
    case 'font-face': {
      if (!hasBlock || prelude || !topLevel && !(parent && !styleish(parent))) { if (!hasBlock || prelude) return null; }
      state.imports = false; state.ns = false;
      const st = { type: 5, parent, sheet, decls: it.block, style: null, serialize() { const s = this.style || (this.style = new RuleDecl(tok, r, this.decls)); const c = s.cssText; return '@font-face {' + (c ? ' ' + c : '') + ' }'; } };
      const r = newRule(CSSFontFaceRule, st);
      return r;
    }
    case 'page': {
      if (!hasBlock || !topLevel) return null;
      state.imports = false; state.ns = false;
      let sel = prelude;
      if (sel !== '' && !/^(?:(?:[A-Za-z_-][\w-]*)?(?::(?:first|left|right|blank))*)(?:\s*,\s*(?:(?:[A-Za-z_-][\w-]*)?(?::(?:first|left|right|blank))*))*$/i.test(sel)) return null;
      sel = sel.replace(/\s*,\s*/g, ', ').replace(/:(first|left|right|blank)/gi, (m0) => m0.toLowerCase());
      const st = { type: 6, parent, sheet, selector: sel, decls: '', style: null, rules: null, serialize() { return serPage(r); } };
      const r = newRule(CSSPageRule, st);
      st.rules = new Rules(r, sheet);
      const items = parseItems(it.block, true, false);
      const decls = [];
      st.rules.items = [];
      for (const x of items) {
        if (x.t === 'decl') decls.push(x.text);
        else if (x.t === 'at' && x.block !== null && /^[\w-]+$/.test(trim(x.head.split(/[\s{]/)[0])) && /^(?:top|bottom|left|right)-(?:left|right|center|left-corner|right-corner|middle|bottom)?[\w-]*$/.test(x.head.trim().split(/\s/)[0])) {
          const nm = x.head.trim().split(/\s/)[0];
          const mst = { type: 9, parent: r, sheet, name: nm.toLowerCase(), decls: x.block, style: null, serialize() { const s = this.style || (this.style = makeStyle(mr, this.decls)); const c = s.cssText; return '@' + this.name + ' {' + (c ? ' ' + c : '') + ' }'; } };
          const mr = newRule(CSSMarginRule, mst);
          st.rules.items.push(mr);
        }
      }
      st.decls = decls.join(';');
      return r;
    }
    case 'keyframes': case '-webkit-keyframes': {
      if (!hasBlock || !prelude || !topLevel) return null;
      state.imports = false; state.ns = false;
      let nm = prelude;
      if (nm[0] === '"' || nm[0] === "'") { if (!/^(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')$/.test(nm)) return null; nm = unescapeIdent(nm.slice(1, -1)); }
      else { if (!new RegExp('^' + IDENT_RE + '$').test(nm) || /^(none|initial|inherit|unset|default)$/i.test(nm)) return null; nm = unescapeIdent(nm); }
      const st = { type: 7, parent, sheet, name: nm, rules: null, serialize() { return '@keyframes ' + serKeyName(this.name) + ' {\n' + this.rules.items.map(x => '  ' + x.cssText + '\n').join('') + '}'; } };
      const r = new Proxy(newRule(CSSKeyframesRule, st), keyframesHandler);
      st.rules = new Rules(r, sheet);
      for (const x of parseItems(it.block, false, false)) {
        if (x.t !== 'rule') continue;
        const k = buildKeyframe(x, r, sheet);
        if (k) st.rules.items.push(k);
      }
      return r;
    }
    case 'counter-style': {
      if (!hasBlock || !prelude || !topLevel) return null;
      if (!new RegExp('^' + IDENT_RE + '$').test(prelude) || /^(none|decimal|disc|circle|square|disclosure-open|disclosure-closed|initial|inherit|unset|default)$/i.test(prelude)) return null;
      state.imports = false; state.ns = false;
      const st = { type: 11, parent, sheet, name: unescapeIdent(prelude), desc: {}, serialize() { const d = Object.keys(this.desc).map(k => k + ': ' + this.desc[k] + ';').join(' '); return '@counter-style ' + escIdent(this.name) + ' {' + (d ? ' ' + d : '') + ' }'; } };
      for (const x of parseItems(it.block, true, false)) {
        if (x.t !== 'decl') continue;
        const mm = /^[ \t\n\r\f]*([\w-]+)[ \t\n\r\f]*:([\s\S]*)$/.exec(x.text);
        if (mm) st.desc[mm[1].toLowerCase()] = trim(mm[2]);
      }
      return newRule(CSSCounterStyleRule, st);
    }
    case 'font-feature-values': {
      if (!hasBlock || !prelude || !topLevel) return null;
      state.imports = false; state.ns = false;
      const fam = splitTop(prelude, ',').map(x => trim(x)).map(x => (x[0] === '"' || x[0] === "'") ? serString(unescapeIdent(x.slice(1, -1))) : x.split(/\s+/).map(unescapeIdent).map(escIdent).join(' ')).join(', ');
      const st = { type: 14, parent, sheet, family: fam, serialize() { return '@font-feature-values ' + this.family + ' {\n}'; } };
      return newRule(CSSFontFeatureValuesRule, st);
    }
    case 'property': {
      if (!hasBlock || !prelude.startsWith('--') || !topLevel) return null;
      state.imports = false; state.ns = false;
      const dec = {};
      for (const x of parseItems(it.block, true, false)) {
        if (x.t !== 'decl') continue;
        const mm = /^[ \t\n\r\f]*([\w-]+)[ \t\n\r\f]*:([\s\S]*)$/.exec(x.text);
        if (mm) dec[mm[1].toLowerCase()] = trim(mm[2]);
      }
      if (dec.syntax === undefined || dec.inherits === undefined) return null;
      const syn = dec.syntax.replace(/^["']|["']$/g, '');
      if (!/^(inherits|true|false)$/.test(dec.inherits.toLowerCase()) && !/^(true|false)$/.test(dec.inherits.toLowerCase())) return null;
      if (syn !== '*' && dec['initial-value'] === undefined) return null;
      const st = { type: 0, parent, sheet, name: prelude, syntax: '"' + syn + '"', inherits: dec.inherits.toLowerCase() === 'true', initial: dec['initial-value'] === undefined ? null : dec['initial-value'], serialize() { return '@property ' + this.name + ' { syntax: ' + this.syntax + '; inherits: ' + (this.inherits ? 'true' : 'false') + (this.initial !== null ? '; initial-value: ' + this.initial : '') + '; }'; } };
      return newRule(CSSPropertyRule, st);
    }
    default: return null;
  }
}
const keyframesHandler = {
  get(t, k) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return t[kS].rules.items[+k]; return Reflect.get(t, k, t); },
  set(t, k, v) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return true; return Reflect.set(t, k, v, t); },
  has(t, k) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return +k < t[kS].rules.items.length; return Reflect.has(t, k); },
  ownKeys(t) { const r = []; for (let i = 0; i < t[kS].rules.items.length; i++) r.push(String(i)); return r.concat(Reflect.ownKeys(t)); },
  getOwnPropertyDescriptor(t, k) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = t[kS].rules.items[+k]; return v === undefined ? undefined : { value: v, writable: false, enumerable: true, configurable: true }; }
    return Reflect.getOwnPropertyDescriptor(t, k);
  },
};
const serKeyName = n => new RegExp('^' + IDENT_RE + '$').test(escIdent(n)) && !/^(none|initial|inherit|unset|default)$/i.test(n) ? escIdent(n) : serString(n);
function fillGroup(r, st, block, nested) {
  st.rules = new Rules(r, st.sheet);
  if (nested) {
    // 入れ子の @media などの中は、宣言と規則が混ざる
    const decls = st.rules.parseStyleBlock(block, r, st.sheet);
    if (decls) st.rules.items.unshift(nestedDecls(decls, r, st.sheet));
  } else {
    st.rules.parse(block, r, false);
  }
}
function serGroup(r, head) {
  const items = r[kS].rules.items;
  if (!items.length) return head + ' {\n}';
  return head + ' {\n' + items.map(x => '  ' + x.cssText + '\n').join('') + '}';
}
function serStyleRule(r) {
  const s = r[kS];
  const st = r.style;
  const decl = st.cssText;
  const items = s.rules.items;
  if (!items.length) return s.selector + ' {' + (decl ? ' ' + decl : '') + ' }';
  let o = s.selector + ' {';
  if (decl) o += ' ' + decl;
  o += '\n';
  for (const x of items) o += '  ' + x.cssText + '\n';
  return o + '}';
}
function serPage(r) {
  const s = r[kS];
  const decl = r.style.cssText;
  let o = '@page ' + (s.selector ? s.selector + ' ' : '') + '{';
  if (decl) o += ' ' + decl;
  if (s.rules.items.length) { o += '\n'; for (const x of s.rules.items) o += '  ' + x.cssText + '\n'; o += '}'; } else o += ' }';
  return o;
}
function serSupports(c) {
  c = collapse(c);
  // 条件を整える: (a:b) → (a: b)
  const norm = s => s.replace(/\(\s*/g, '(').replace(/\s*\)/g, ')');
  if (!/^(?:not\s*)?\(/i.test(c) && !/^(?:selector|font-tech|font-format)\(/i.test(c)) return null;
  if (typeof CSS !== 'undefined' && !/^(?:not\s*)?\(\s*\(/.test(c)) { /* 括弧の中の宣言 */ }
  let t = norm(c).replace(/\(\s*([\w-]+)\s*:\s*/g, '($1: ');
  t = t.replace(/^not\s*\(/i, 'not (').replace(/\s+(and|or)\s+/gi, (m0, w) => ' ' + w.toLowerCase() + ' ');
  return t;
}
function parseImport(prelude, ctx) {
  const { sheet, parent } = ctx;
  const m = /^(?:url\(\s*(?:"((?:[^"\\]|\\[\s\S])*)"|'((?:[^'\\]|\\[\s\S])*)'|([^)"'\s]*))\s*\)|"((?:[^"\\]|\\[\s\S])*)"|'((?:[^'\\]|\\[\s\S])*)')([\s\S]*)$/.exec(prelude);
  if (!m) return null;
  const href = unescapeIdent(m[1] !== undefined ? m[1] : m[2] !== undefined ? m[2] : m[3] !== undefined ? m[3] : m[4] !== undefined ? m[4] : m[5]);
  let rest = trim(m[6]);
  let layer = null, supports = null;
  let mm;
  if ((mm = /^layer(?![\w(-])/i.exec(rest))) { layer = ''; rest = trim(rest.slice(mm[0].length)); }
  else if ((mm = /^layer\(\s*([^)]*?)\s*\)/i.exec(rest))) { layer = mm[1].split('.').map(unescapeIdent).map(escIdent).join('.'); rest = trim(rest.slice(mm[0].length)); }
  if (/^supports\(/i.test(rest)) {
    const e = skipTo(rest, 9, ')');
    supports = trim(rest.slice(9, e));
    supports = /^[\w-]+\s*:/.test(supports) ? supports.replace(/\s*:\s*/, ': ') : (serSupports(supports) || supports);
    rest = trim(rest.slice(e + 1));
  }
  const media = ownMedia(serMediaList(rest));
  const st = {
    type: 3, parent, sheet, href, media, layer, supports, sub: undefined,
    child() {
      if (this.sub === undefined) {
        const base = sheet && sheet[kS].baseUrl();
        let abs = href;
        try { abs = new URL(href, base || undefined).href; } catch (e) {}
        const cs = newSheet();
        cs[kS].init({ ownerRule: r, parentSheet: sheet, href: abs, media: this.media, text: '' });
        this.sub = cs;
      }
      return this.sub;
    },
    get layerName() { return this.layer; },
    serialize() {
      let o = '@import url("' + this.href.replace(/["\\]/g, '\\$&') + '")';
      if (this.layer !== null) o += this.layer === '' ? ' layer' : ' layer(' + this.layer + ')';
      if (this.supports !== null) o += ' supports(' + this.supports + ')';
      const mt = this.media.mediaText;
      if (mt) o += ' ' + mt;
      return o + ';';
    },
  };
  const r = newRule(CSSImportRule, st);
  return r;
}

function detach(items) {
  for (const r of items) { const s = r[kS]; s.sheet = null; s.parent = null; if (s.rules) detach(s.rules.items); }
}
// ---- スタイルシート ----
const tok2 = Symbol('sheet');
class StyleSheet {
  constructor(t) { if (t !== tok2) illegal(); }
  get type() { return 'text/css'; }
  get href() { return this[kS].href; }
  get ownerNode() { return this[kS].ownerNode; }
  get parentStyleSheet() { return this[kS].parentSheet; }
  get title() { return this[kS].title(); }
  get media() { return this[kS].media; }
  set media(v) { this[kS].media.mediaText = v; }
  get disabled() { return this[kS].disabled; }
  set disabled(v) { const s = this[kS]; if (s.disabled !== !!v) { s.disabled = !!v; s.push(); } }
}
tag(StyleSheet, 'StyleSheet');
defG('StyleSheet', StyleSheet);
for (const k of ['type', 'href', 'ownerNode', 'parentStyleSheet', 'title', 'media', 'disabled']) {
  const d = Object.getOwnPropertyDescriptor(StyleSheet.prototype, k);
  Object.defineProperty(StyleSheet.prototype, k, { ...d, enumerable: true, configurable: true });
}
class SheetState {
  constructor(sheet) {
    this.sheet = sheet;
    this.ownerNode = null; this.ownerRule = null; this.parentSheet = null; this.href = null;
    this.constructed = false; this.disabled = false; this.media = null; this.base = null;
    this.nsMap = { default: null, prefixes: new Map() };
    this.ruleList = new Rules(sheet, sheet);
    this.pending = null; // まだ解析していない文。規則か名前空間を読まれたときに解析する
    this.onchange = null; this.text = null; this.origin = true;
    this.id = 0; this.raw = ''; // adoptedStyleSheets に入れたときの番号と、渡された文（規則を変えたら null）
  }
  init(o) {
    Object.assign(this, { ownerRule: o.ownerRule || null, parentSheet: o.parentSheet || null, href: o.href === undefined ? null : o.href });
    this.media = o.media || ownMedia('');
    if (o.text !== undefined && o.text !== null) this.load(o.text);
  }
  title() { const n = this.ownerNode; if (n) { const t = n.getAttribute('title'); return t === null || t === '' ? null : t; } return null; }
  baseUrl() { return this.base || (this.ownerNode && this.ownerNode.baseURI) || document.baseURI; }
  get rules() { this.build(); return this.ruleList; }
  get ns() { this.build(); return this.nsMap; }
  load(text) {
    detach(this.ruleList.items);
    this.ruleList.items = [];
    this.pending = this.raw = text;
    if (this.ruleList.proxy) this.build(); // cssRules を渡してある
    if (this.constructed) this.sync();
  }
  build() {
    if (this.pending === null) return;
    const text = this.pending;
    this.pending = null;
    this.nsMap = { default: null, prefixes: new Map() };
    this.ruleList.parse(text, null, false);
    this.rebuildNs();
  }
  rebuildNs() {
    this.nsMap = { default: null, prefixes: new Map() };
    for (const r of this.rules.items) if (r[kS].type === 10) { if (r[kS].prefix) this.ns.prefixes.set(r[kS].prefix, r[kS].uri); else this.ns.default = r[kS].uri; }
  }
  changed() {
    this.raw = null;
    this.push();
  }
  push() {
    if (this.ownerNode) N.setSheetText(this.ownerNode, this.disabled ? '' : this.raw !== null ? undefined : this.rules.items.map(r => r.cssText).join('\n'));
    else if (this.constructed) this.sync();
  }
  // 描画側へ中身を伝える（どこかの adoptedStyleSheets に入ってから）
  sync() {
    if (!this.id) return;
    let t = this.disabled ? '' : this.raw !== null ? this.raw : this.rules.items.map(r => r.cssText).join('\n');
    if (t && this.media && this.media.mediaText) t = '@media ' + this.media.mediaText + ' {\n' + t + '\n}';
    N.setAdoptedText(this.id, t);
  }
}
let creating = false;
function newSheet() { creating = true; try { return new CSSStyleSheet(); } finally { creating = false; } }
function checkRead(s) {
  if (s.origin === false) throw domErr("Failed to read the 'cssRules' property from 'CSSStyleSheet': Cannot access rules", 'SecurityError');
}
class CSSStyleSheet extends StyleSheet {
  constructor(options) {
    const internal = creating;
    creating = false;
    if (!internal && options !== undefined && options !== null && typeof options !== 'object' && typeof options !== 'function') throw new TypeError("Failed to construct 'CSSStyleSheet': The provided value is not of type 'CSSStyleSheetInit'.");
    super(tok2);
    const st = new SheetState(this);
    def(this, kS, st);
    if (!internal) {
      const o = options || {};
      st.constructed = true;
      if (o.baseURL !== undefined) {
        try { st.base = new URL(String(o.baseURL), document.baseURI).href; } catch (e) { throw domErr("Failed to construct 'CSSStyleSheet': Failed to parse the URL '" + o.baseURL + "'.", 'NotAllowedError'); }
      } else st.base = document.baseURI;
      const m = o.media;
      st.media = m === undefined ? ownMedia('') : m instanceof MediaList ? ownMedia(m.mediaText) : ownMedia(serMediaList(String(m)));
      st.disabled = !!o.disabled;
    }
  }
  get ownerRule() { return this[kS].ownerRule; }
  get cssRules() { checkRead(this[kS]); return this[kS].rules.list(); }
  get rules() { return this.cssRules; }
  insertRule(rule, index = 0) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'insertRule' on 'CSSStyleSheet': 1 argument required, but only 0 present.");
    checkRead(this[kS]);
    return this[kS].rules.insert(String(rule), index >>> 0);
  }
  deleteRule(index) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'deleteRule' on 'CSSStyleSheet': 1 argument required, but only 0 present.");
    checkRead(this[kS]);
    this[kS].rules.remove(index >>> 0);
  }
  addRule(selector = 'undefined', style = 'undefined', index) {
    const s = this[kS];
    if (index === undefined) index = s.rules.items.length;
    this.insertRule(String(selector) + ' { ' + String(style) + ' }', index);
    return -1;
  }
  removeRule(index = 0) { this.deleteRule(index); }
  replaceSync(text) {
    const s = this[kS];
    if (!s.constructed) throw domErr("Failed to execute 'replaceSync' on 'CSSStyleSheet': Can't call replaceSync() on a non-constructed CSSStyleSheet.", 'NotAllowedError');
    if (s.replacing) throw domErr("Failed to execute 'replaceSync' on 'CSSStyleSheet': Can't call replaceSync() on a CSSStyleSheet that is currently being replaced.", 'NotAllowedError');
    s.load(String(text));
  }
  replace(text) {
    const s = this[kS];
    if (!s.constructed) return Promise.reject(domErr("Failed to execute 'replace' on 'CSSStyleSheet': Can't call replace() on a non-constructed CSSStyleSheet.", 'NotAllowedError'));
    text = String(text);
    s.replacing = true;
    return new Promise((res) => {
      queueMicrotask(() => { s.replacing = false; s.load(text); res(this); });
    });
  }
}
for (const k of ['ownerRule', 'cssRules', 'rules', 'insertRule', 'deleteRule', 'addRule', 'removeRule', 'replace', 'replaceSync']) {
  const d = Object.getOwnPropertyDescriptor(CSSStyleSheet.prototype, k);
  Object.defineProperty(CSSStyleSheet.prototype, k, { ...d, enumerable: true, configurable: true });
}
tag(CSSStyleSheet, 'CSSStyleSheet');
defG('CSSStyleSheet', CSSStyleSheet);

// ---- adoptedStyleSheets（Web IDL の ObservableArray） ----
const adopted = new WeakMap(); // 文書・shadow root → { list, proxy, sync }
let adoptedId = 0;
function checkAdopt(v) {
  if (!(v instanceof CSSStyleSheet)) throw new TypeError("Failed to set an indexed property on 'ObservableArray': The provided value is not of type 'CSSStyleSheet'.");
  if (!v[kS].constructed) throw domErr("Failed to set the 'adoptedStyleSheets' property: Can't adopt non-constructed stylesheets.", 'NotAllowedError');
  return v;
}
function adoptedOf(root) {
  let a = adopted.get(root);
  if (a) return a;
  const list = [];
  const sync = () => N.setAdopted(root, list.map((sheet) => {
    const s = sheet[kS];
    if (!s.id) { s.id = ++adoptedId; s.sync(); }
    return s.id;
  }));
  const index = (k) => typeof k === 'string' && String(k >>> 0) === k;
  const put = (t, k, v) => {
    if (k === 'length') { if (v >>> 0 !== +v) throw new RangeError('Invalid array length'); if (v > t.length) return false; t.length = v; } else {
      checkAdopt(v);
      if (+k > t.length) return false;
      t[k] = v;
    }
    sync();
    return true;
  };
  const proxy = new Proxy(list, {
    set(t, k, v) { if (k === 'length' || index(k)) return put(t, k, v); t[k] = v; return true; },
    defineProperty(t, k, d) {
      if (k !== 'length' && !index(k)) return Reflect.defineProperty(t, k, d);
      if ('get' in d || 'set' in d) return false;
      return 'value' in d ? put(t, k, d.value) : true;
    },
    deleteProperty(t, k) {
      if (!index(k)) return Reflect.deleteProperty(t, k);
      if (+k >= t.length) return true;
      return +k === t.length - 1 && put(t, 'length', +k);
    },
  });
  a = { list, proxy, sync };
  adopted.set(root, a);
  return a;
}
for (const P of [ShadowRoot.prototype, Document.prototype]) {
  Object.defineProperty(P, 'adoptedStyleSheets', {
    get() { return adoptedOf(this).proxy; },
    set(v) {
      if (v === null || typeof v !== 'object' && typeof v !== 'function' || typeof v[Symbol.iterator] !== 'function') throw new TypeError("Failed to set the 'adoptedStyleSheets' property: The provided value cannot be converted to a sequence.");
      const sheets = Array.from(v, checkAdopt), a = adoptedOf(this);
      a.list.length = 0;
      a.list.push(...sheets);
      a.sync();
    },
    enumerable: true, configurable: true,
  });
}

// ---- 持ち主の要素からシートへ ----
const owned = new WeakMap(); // 要素 → { sheet, text, media }
function styleText(el) {
  let t = '';
  for (let c = el.firstChild; c; c = c.nextSibling) if (c.nodeType === 3) t += c.data;
  return t;
}
const HTML_NS = 'http://www.w3.org/1999/xhtml', SVG_NS = 'http://www.w3.org/2000/svg';
function isStyleEl(el) { return el.localName === 'style' && (el.namespaceURI === HTML_NS || el.namespaceURI === SVG_NS); }
function sheetOf(el) {
  if (!el || !isStyleEl(el) || !el.isConnected) return null;
  const type = el.getAttribute('type');
  if (type !== null && type !== '' && type.trim().toLowerCase() !== 'text/css') return null;
  const text = styleText(el);
  let e = owned.get(el);
  if (!e || e.text !== text) {
    const cs = newSheet();
    const st = cs[kS];
    st.ownerNode = el;
    st.init({ media: newMedia(() => el.getAttribute('media') || '', v => el.setAttribute('media', v)), text });
    if (e) st.disabled = e.sheet[kS].disabled;
    e = { sheet: cs, text };
    owned.set(el, e);
  }
  return e.sheet;
}
// <link rel=stylesheet> のシート（js/link.js が取得して渡す）
const linkOwned = new WeakMap();
function linkSheetOf(el) { return el.isConnected ? linkOwned.get(el) || null : null; }
N.setLinkSheets((el, text, href, opaque) => {
  const cs = newSheet();
  const st = cs[kS];
  st.ownerNode = el;
  st.init({ media: newMedia(() => el.getAttribute('media') || '', v => el.setAttribute('media', v)), href, text });
  st.origin = !opaque;
  linkOwned.set(el, cs);
}, el => { linkOwned.delete(el); });
function sheetsIn(root) {
  const out = [];
  const els = root.querySelectorAll('style, link');
  for (const el of els) { const s = el.localName === 'link' ? linkSheetOf(el) : sheetOf(el); if (s) out.push(s); }
  return out;
}
const sheetDesc = { get() { return sheetOf(this); }, enumerable: true, configurable: true };
Object.defineProperty(HTMLStyleElement.prototype, 'sheet', sheetDesc);
Object.defineProperty(HTMLLinkElement.prototype, 'sheet', { get() { return linkSheetOf(this); }, enumerable: true, configurable: true });
Object.defineProperty(HTMLStyleElement.prototype, 'disabled', { get() { const s = sheetOf(this); return s ? s[kS].disabled : !!this.__disabled; }, set(v) { const s = sheetOf(this); if (s) s[kS].disabled = !!v; else this.__disabled = !!v; }, enumerable: true, configurable: true });

class StyleSheetList {
  constructor(t, root) {
    if (t !== tok) illegal();
    def(this, kS, root);
    return new Proxy(this, sheetListHandler);
  }
  get length() { return sheetsIn(this[kS]).length; }
  item(i) { i = i >>> 0; return sheetsIn(this[kS])[i] || null; }
  [Symbol.iterator]() { return sheetsIn(this[kS])[Symbol.iterator](); }
}
const sheetListHandler = {
  get(t, k, r) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = sheetsIn(t[kS])[+k]; return v; }
    return Reflect.get(t, k, t);
  },
  set(t, k, v) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return true; return Reflect.set(t, k, v, t); },
  has(t, k) { if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) return +k < sheetsIn(t[kS]).length; return Reflect.has(t, k); },
  ownKeys(t) { const r = []; const n = sheetsIn(t[kS]).length; for (let i = 0; i < n; i++) r.push(String(i)); return r.concat(Reflect.ownKeys(t)); },
  getOwnPropertyDescriptor(t, k) {
    if (typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k)) { const v = sheetsIn(t[kS])[+k]; return v === undefined ? undefined : { value: v, writable: false, enumerable: true, configurable: true }; }
    return Reflect.getOwnPropertyDescriptor(t, k);
  },
};
tag(StyleSheetList, 'StyleSheetList');
defG('StyleSheetList', StyleSheetList);
for (const k of ['length', 'item']) {
  const d = Object.getOwnPropertyDescriptor(StyleSheetList.prototype, k);
  Object.defineProperty(StyleSheetList.prototype, k, { ...d, enumerable: true, configurable: true });
}
const listCache = new WeakMap();
function listFor(root) {
  let l = listCache.get(root);
  if (!l) { l = new StyleSheetList(tok, root); listCache.set(root, l); }
  return l;
}
Object.defineProperty(Document.prototype, 'styleSheets', { get() { return listFor(this); }, enumerable: true, configurable: true });
if (typeof ShadowRoot !== 'undefined') Object.defineProperty(ShadowRoot.prototype, 'styleSheets', { get() { return listFor(this); }, enumerable: true, configurable: true });

// matchMedia が media を正規化するのに使う（js/env.js から引く）
Object.defineProperty(gl, Symbol.for('kingy.serMedia'), { value: serMediaList, configurable: true });

// CSS module script（import ... with { type: "css" }）: baseURL を持つ構築可能な CSSStyleSheet
const ownSheet = CSSStyleSheet;
const ownReplaceSync = CSSStyleSheet.prototype.replaceSync;
const ownCall = Function.prototype.call;
return { makeModuleSheet(url, text) { const s = new ownSheet({ baseURL: url }); ownCall.call(ownReplaceSync, s, text); return s; } };
