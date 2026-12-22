// FontFace と document.fonts（FontFaceSet）。フォントの実体はアプリが持つ（N.fontAdd / N.fontState）
const kFace = Symbol('face');
const faceDesc = {
  style: ['font-style', 'normal'], weight: ['font-weight', 'normal'], stretch: ['font-stretch', 'normal'], unicodeRange: ['unicode-range', 'U+0-10FFFF'],
  variant: ['font-variant', 'normal'], featureSettings: ['font-feature-settings', 'normal'], variationSettings: ['font-variation-settings', 'normal'],
  display: ['font-display', 'auto'], ascentOverride: ['ascent-override', 'normal'], descentOverride: ['descent-override', 'normal'], lineGapOverride: ['line-gap-override', 'normal'],
};
const num = '[+-]?(?:\\d+\\.?\\d*|\\.\\d+)';
const faceCheck = {
  style: new RegExp(`^(?:normal|italic|oblique(?:\\s+${num}deg(?:\\s+${num}deg)?)?)$`, 'i'),
  weight: new RegExp(`^(?:normal|bold|${num}(?:\\s+${num})?)$`, 'i'),
  stretch: new RegExp(`^(?:normal|(?:ultra|extra|semi)-(?:condensed|expanded)|condensed|expanded|${num}%(?:\\s+${num}%)?)$`, 'i'),
  unicodeRange: /^U\+[0-9a-f?]{1,6}(?:-[0-9a-f]{1,6})?(?:\s*,\s*U\+[0-9a-f?]{1,6}(?:-[0-9a-f]{1,6})?)*$/i,
  display: /^(?:auto|block|swap|fallback|optional)$/i,
  ascentOverride: /^(?:normal|\+?(?:\d+\.?\d*|\.\d+)%)$/i, descentOverride: /^(?:normal|\+?(?:\d+\.?\d*|\.\d+)%)$/i, lineGapOverride: /^(?:normal|\+?(?:\d+\.?\d*|\.\d+)%)$/i,
};
const faceOk = (k, v) => (faceCheck[k] ? faceCheck[k].test(v) : v.trim() !== '');
const fontMagic = (u8) => {
  if (u8.length < 4) return false;
  const m = String.fromCharCode(u8[0], u8[1], u8[2], u8[3]);
  return m === 'OTTO' || m === 'true' || m === 'wOFF' || m === 'wOF2' || m === 'ttcf' || (u8[0] === 0 && u8[1] === 1 && u8[2] === 0 && u8[3] === 0);
};
const unq = (s) => { s = s.trim(); const m = /^(["'])(.*)\1$/s.exec(s); return m ? m[2].replace(/\\(.)/g, '$1') : s; };
const lowFam = (s) => unq(s).toLowerCase();
const wideKeywords = /^(?:inherit|initial|unset|revert|revert-layer|default|serif|sans-serif|monospace|cursive|fantasy|system-ui|ui-serif|ui-sans-serif|ui-monospace|ui-rounded|math|emoji|fangsong)$/i;
const identRe = /^-?(?:[_a-zA-Z\u0080-\uFFFF])(?:[\w\u0080-\uFFFF-])*$/;
// family-name の書き方。識別子の並びならそのまま、そうでなければ引用符つき
const serializeFamily = (name) => {
  const words = name.split(' ');
  if (name !== '' && words.every((w) => identRe.test(w)) && !(words.length === 1 && wideKeywords.test(name))) return name;
  return '"' + name.replace(/["\\]/g, '\\$&').replace(/\n/g, '\\a ') + '"';
};
const fixQuotes = (v) => v.replace(/'([^']*)'/g, '"$1"');
let faceSeq = 0;
const added = new Set();      // document.fonts に足された FontFace（足した順）
const connectedFaces = new WeakMap(); // CSSFontFaceRule → FontFace
const fstate = { status: 'loaded', pending: 0, failed: 0, ready: null, resolve: null, polling: false };
fstate.ready = Promise.resolve();
const fontsSet = { v: null };

// src の記述（url() と local() の並び）。読めなければ null
function parseSrc(text) {
  const list = [];
  const re = /\s*(?:url\(\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([^)\s"']*))\s*\)(?:\s*format\(\s*[^)]*\))?(?:\s*tech\([^)]*\))?|local\(\s*(?:"([^"]*)"|'([^']*)'|([^)]*))\s*\))\s*(,|$)/gy;
  let m;
  while (re.lastIndex < text.length && (m = re.exec(text))) {
    if (m[4] !== undefined || m[5] !== undefined || m[6] !== undefined) list.push({ local: (m[4] ?? m[5] ?? m[6]).trim() });
    else list.push({ url: (m[1] ?? m[2] ?? m[3] ?? '').replace(/\\(.)/g, '$1') });
    if (m[7] === '') break;
  }
  return list.length && re.lastIndex >= text.length ? list : null;
}

class FontFace {
  constructor(family, source, descriptors = {}) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'FontFace': 2 arguments required, but only ${arguments.length} present.`);
    const s = this[kFace] = { id: ++faceSeq, family: String(family), desc: {}, status: 'unloaded', rule: null, bytes: null, src: null, loading: null, registered: false };
    for (const k of Object.keys(faceDesc)) s.desc[k] = faceDesc[k][1];
    let reason = null;
    if (descriptors !== null && typeof descriptors === 'object') {
      for (const k of Object.keys(faceDesc)) {
        if (descriptors[k] === undefined) continue;
        const v = String(descriptors[k]);
        if (faceOk(k, v)) s.desc[k] = k === 'featureSettings' || k === 'variationSettings' ? fixQuotes(v) : v; else reason = reason || `Failed to set '${k}' descriptor`;
      }
    }
    const p = new Promise((res, rej) => { s.settle = [res, rej]; });
    p.catch(() => {});
    s.loaded = p;
    if (typeof source === 'string') {
      s.src = parseSrc(source);
      if (!s.src) reason = reason || 'Invalid src';
    } else if (ArrayBuffer.isView(source) || source instanceof ArrayBuffer) {
      s.bytes = ArrayBuffer.isView(source) ? new Uint8Array(source.buffer.slice(source.byteOffset, source.byteOffset + source.byteLength)) : new Uint8Array(source.slice(0));
      s.status = 'loading';
      setTimeout(() => {
        if (fontMagic(s.bytes)) finish(this, true); else finish(this, false, 'The source provided is not a valid font', 'SyntaxError');
      }, 0);
    } else throw new TypeError("Failed to construct 'FontFace': The provided value is not a valid source.");
    if (reason) { s.status = 'error'; s.src = null; s.settle[1](dom(`Failed to construct 'FontFace': ${reason}.`, 'SyntaxError')); s.done = true; }
  }
  get status() {
    const s = this[kFace];
    if (s.rule && s.status !== 'error') {
      const f = N.fontState(lowFam(this.family), false);
      if (f === 2) return 'loaded';
      if (f === 3) return 'error';
    }
    return s.status;
  }
  get loaded() { return this[kFace].loaded; }
  get family() { const s = this[kFace]; return s.rule ? serializeFamily(unq(ruleValue(s.rule, 'font-family'))) : serializeFamily(s.family); }
  set family(v) { this[kFace].family = String(v); }
  load() {
    const s = this[kFace];
    if (s.rule) { loadConnected(this); return s.loaded; }
    if (s.status === 'unloaded' && s.src) {
      s.status = 'loading';
      begin();
      loadFromUrl(this);
    }
    return s.loaded;
  }
  toString() { return '[object FontFace]'; }
}
for (const k of Object.keys(faceDesc)) {
  Object.defineProperty(FontFace.prototype, k, {
    get() { const s = this[kFace]; return s.rule ? (fixQuotes(ruleValue(s.rule, faceDesc[k][0])) || faceDesc[k][1]) : s.desc[k]; },
    set(v) {
      v = String(v);
      if (!faceOk(k, v)) throw dom(`Failed to set the '${k}' property on 'FontFace': Failed to set '${v}' as a property value.`, 'SyntaxError');
      if (!this[kFace].rule) this[kFace].desc[k] = k === 'featureSettings' || k === 'variationSettings' ? fixQuotes(v) : v;
    },
    enumerable: true, configurable: true,
  });
}
Object.defineProperty(FontFace.prototype, Symbol.toStringTag, { value: 'FontFace', configurable: true });

function ruleValue(rule, name) { try { return rule.style.getPropertyValue(name).trim(); } catch { return ''; } }

function faceCss(face) {
  const s = face[kFace];
  let css = `@font-face{font-family:"${s.family.replace(/["\\]/g, '\\$&')}";`;
  for (const k of Object.keys(faceDesc)) if (k !== 'variant' && s.desc[k] !== faceDesc[k][1]) css += `${faceDesc[k][0]}:${s.desc[k]};`;
  return css + `src:url("fontface:${s.id}")}`;
}
function register(face) {
  const s = face[kFace];
  if (s.registered || !s.bytes || s.status !== 'loaded') return;
  s.registered = N.fontAdd(s.id, faceCss(face), s.bytes);
}
function finish(face, ok, why, name) {
  const s = face[kFace];
  if (s.done) return;
  s.done = true;
  s.status = ok ? 'loaded' : 'error';
  if (ok) s.settle[0](face); else s.settle[1](dom(why || 'A network error occurred.', name || 'NetworkError'));
  if (ok && added.has(face)) register(face);
  if (s.counted) end(!ok);
}

async function loadFromUrl(face) {
  const s = face[kFace];
  s.counted = true;
  for (const item of s.src) {
    if (item.local !== undefined) continue;
    try {
      const r = await fetch(item.url, { [kDest]: 'font' });
      if (!r.ok) continue;
      const u8 = new Uint8Array(await r.arrayBuffer());
      if (!fontMagic(u8)) continue;
      s.bytes = u8;
      finish(face, true);
      return;
    } catch {}
  }
  finish(face, false, 'A network error occurred.');
}
function loadConnected(face) {
  const s = face[kFace];
  if (s.done || s.polling) return;
  const fam = lowFam(face.family);
  const first = N.fontState(fam, true);
  if (first === 2) { s.status = 'loaded'; s.done = true; s.settle[0](face); return; }
  if (first === 3 || first === 0) { s.status = 'error'; s.done = true; s.settle[1](dom('A network error occurred.', 'NetworkError')); return; }
  s.status = 'loading';
  s.polling = true;
  s.counted = true;
  begin();
  const t0 = performance.now();
  const poll = () => {
    const st = N.fontState(fam, false);
    if (st === 2) { s.polling = false; s.status = 'loaded'; s.done = true; s.settle[0](face); end(false); }
    else if (st === 3 || st === 0 || performance.now() - t0 > 15000) { s.polling = false; s.status = 'error'; s.done = true; s.settle[1](dom('A network error occurred.', 'NetworkError')); end(true); }
    else setTimeout(poll, 20);
  };
  setTimeout(poll, 0);
}

class FontFaceSetLoadEvent extends Event {
  constructor(type, init = {}) { super(type, init); Object.defineProperty(this, 'fontfaces', { value: Object.freeze([...(init.fontfaces || [])]), enumerable: true }); }
}
Object.defineProperty(FontFaceSetLoadEvent.prototype, Symbol.toStringTag, { value: 'FontFaceSetLoadEvent', configurable: true });
defG('FontFaceSetLoadEvent', FontFaceSetLoadEvent);
// 読み込みの数。0 から増えたら loading、0 に戻ったら loadingdone
function begin() {
  if (fstate.pending++ > 0) return;
  fstate.failed = 0;
  fstate.status = 'loading';
  fstate.ready = new Promise((res) => { fstate.resolve = res; });
  fontsSet.v && fontsSet.v.dispatchEvent(new FontFaceSetLoadEvent('loading'));
}
function end(failed) {
  if (failed) fstate.failed++;
  if (--fstate.pending > 0) return;
  setTimeout(() => {
    if (fstate.pending > 0) return;
    fstate.status = 'loaded';
    const set = fontsSet.v;
    if (set) {
      set.dispatchEvent(new FontFaceSetLoadEvent('loadingdone'));
      if (fstate.failed) set.dispatchEvent(new FontFaceSetLoadEvent('loadingerror'));
    }
    fstate.resolve(set);
  }, 0);
}
// レイアウトが頼んだ読み込みがまだなら、loading にして終わるのを待つ
function watchImplicit() {
  if (fstate.pending > 0 || fstate.polling || N.fontState('', false) !== 1) return;
  fstate.polling = true;
  begin();
  const t0 = performance.now();
  const poll = () => {
    if (N.fontState('', false) !== 1 || performance.now() - t0 > 10000) { fstate.polling = false; end(false); } else setTimeout(poll, 20);
  };
  setTimeout(poll, 0);
}

function connectedList() {
  const out = [];
  let sheets;
  try { sheets = document.styleSheets; } catch { return out; }
  const walk = (rules) => {
    for (const r of rules) {
      if (typeof CSSFontFaceRule !== 'undefined' && r instanceof CSSFontFaceRule) {
        let f = connectedFaces.get(r);
        if (!f) {
          f = Object.create(FontFace.prototype);
          const st = f[kFace] = { id: ++faceSeq, family: '', desc: {}, status: 'unloaded', rule: r, bytes: null, src: [], loading: null, registered: false };
          st.loaded = new Promise((res, rej) => { st.settle = [res, rej]; });
          st.loaded.catch(() => {});
          connectedFaces.set(r, f);
        }
        out.push(f);
      } else if (r.cssRules) walk(r.cssRules);
    }
  };
  for (let i = 0; i < sheets.length; i++) { let rules; try { rules = sheets[i].cssRules; } catch { continue; } walk(rules); }
  return out;
}
const allFaces = () => [...connectedList(), ...added];

// font ショートハンドから (family 一覧, 太さ) を取り出す
function parseFont(font) {
  font = String(font).trim();
  const m = /^(?:(?:italic|oblique|normal|small-caps|bold|bolder|lighter|\d{3,4}|(?:ultra|extra|semi)?-?(?:condensed|expanded))\s+)*(?:[+-]?(?:\d+\.?\d*|\.\d+)(?:px|pt|em|rem|%|ex|ch|vw|vh|cm|mm|in|pc|q)|xx-small|x-small|small|medium|large|x-large|xx-large|smaller|larger)(?:\s*\/\s*\S+)?\s+(.+)$/i.exec(font);
  if (!m) throw dom(`Failed to execute 'check' on 'FontFaceSet': Could not resolve '${font}' as a font.`, 'SyntaxError');
  const fams = [];
  for (const part of m[1].split(',')) { if (!part.trim()) throw dom(`Could not resolve '${font}' as a font.`, 'SyntaxError'); fams.push(unq(part).toLowerCase()); }
  return fams;
}
function covers(face, text) {
  const r = String(face.unicodeRange);
  if (!text || r.toUpperCase() === 'U+0-10FFFF') return true;
  const ranges = [];
  for (const part of r.split(',')) {
    const m = /^\s*U\+([0-9a-f?]+)(?:-([0-9a-f]+))?\s*$/i.exec(part);
    if (!m) continue;
    if (m[1].includes('?')) ranges.push([parseInt(m[1].replace(/\?/g, '0'), 16), parseInt(m[1].replace(/\?/g, 'F'), 16)]);
    else ranges.push([parseInt(m[1], 16), parseInt(m[2] ?? m[1], 16)]);
  }
  for (const ch of text) { const c = ch.codePointAt(0); if (ranges.some(([a, b]) => c >= a && c <= b)) return true; }
  return false;
}
const matching = (font, text) => { const fams = parseFont(font); return allFaces().filter((f) => fams.includes(lowFam(f.family)) && covers(f, text)); };

class FontFaceSet extends EventTarget {
  constructor(t) { if (t !== tok) illegal(); super(); }
  get size() { return allFaces().length; }
  get status() { watchImplicit(); return fstate.status; }
  get ready() { watchImplicit(); return fstate.ready; }
  add(face) {
    if (!(face instanceof FontFace)) throw new TypeError("Failed to execute 'add' on 'FontFaceSet': parameter 1 is not of type 'FontFace'.");
    const s = face[kFace];
    if (s.rule || added.has(face)) return this;
    if (s.status === 'error') throw dom("Failed to execute 'add' on 'FontFaceSet': Cannot add a FontFace that failed to load.", 'InvalidModificationError');
    added.add(face);
    register(face);
    return this;
  }
  delete(face) {
    if (!added.has(face)) return false;
    added.delete(face);
    const s = face[kFace];
    if (s.registered) { N.fontRemove(s.id); s.registered = false; }
    return true;
  }
  has(face) { return added.has(face) || allFaces().includes(face); }
  clear() { for (const f of [...added]) this.delete(f); }
  forEach(cb, thisArg = undefined) {
    if (typeof cb !== 'function') throw new TypeError("Failed to execute 'forEach' on 'FontFaceSet': parameter 1 is not of type 'Function'.");
    for (const f of allFaces()) cb.call(thisArg, f, f, this);
  }
  entries() { return allFaces().map((f) => [f, f])[Symbol.iterator](); }
  keys() { return allFaces()[Symbol.iterator](); }
  values() { return allFaces()[Symbol.iterator](); }
  [Symbol.iterator]() { return allFaces()[Symbol.iterator](); }
  check(font, text = ' ') {
    const faces = matching(font, String(text));
    return faces.every((f) => f.status === 'loaded');
  }
  load(font, text = ' ') {
    let faces;
    try { faces = matching(font, String(text)); } catch (e) { return Promise.reject(e); }
    return Promise.all(faces.map((f) => f.load())).then(() => faces);
  }
}
onProps(FontFaceSet.prototype, ['loading', 'loadingdone', 'loadingerror']);
Object.defineProperty(FontFaceSet.prototype, Symbol.toStringTag, { value: 'FontFaceSet', configurable: true });
fontsSet.v = new FontFaceSet(tok);
fstate.ready = Promise.resolve(fontsSet.v);
defG('FontFace', FontFace);
defG('FontFaceSet', FontFaceSet);
Object.defineProperty(Document.prototype, 'fonts', { get() { return fontsSet.v; }, enumerable: true, configurable: true });
