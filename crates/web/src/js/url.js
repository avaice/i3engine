// URL / URLSearchParams
const kList = Symbol('list'), kURL = Symbol('url'), kHref = Symbol('href'), kParts = Symbol('parts'), kSP = Symbol('sp');

function parseQuery(s) {
  const out = [];
  if (s === '') return out;
  for (const part of s.split('&')) {
    if (part === '') continue;
    const i = part.indexOf('=');
    out.push(i < 0 ? [N.formDec(part), ''] : [N.formDec(part.slice(0, i)), N.formDec(part.slice(i + 1))]);
  }
  return out;
}
const sp_args = (name, n, got) => { if (got < n) throw new TypeError(`Failed to execute '${name}' on 'URLSearchParams': ${n} argument${n > 1 ? 's' : ''} required, but only ${got} present.`); };

class URLSearchParams {
  constructor(init = undefined) {
    this[kList] = [];
    this[kURL] = null;
    if (init === undefined) return;
    if (typeof init === 'object' && init !== null) {
      if (typeof init[Symbol.iterator] === 'function') {
        for (const pair of init) {
          if (typeof pair !== 'object' || pair === null || typeof pair[Symbol.iterator] !== 'function') throw new TypeError("Failed to construct 'URLSearchParams': The provided value cannot be converted to a sequence.");
          const p = [...pair];
          if (p.length !== 2) throw new TypeError("Failed to construct 'URLSearchParams': Each query pair must be an iterable [name, value] tuple");
          this[kList].push([String(p[0]), String(p[1])]);
        }
      } else {
        for (const k of Reflect.ownKeys(init)) {
          if (typeof k !== 'string') continue;
          const d = Object.getOwnPropertyDescriptor(init, k);
          if (d && d.enumerable) this[kList].push([k, String(init[k])]);
        }
      }
    } else {
      let s = String(init);
      if (s[0] === '?') s = s.slice(1);
      this[kList] = parseQuery(s);
    }
  }
  get size() { return this[kList].length; }
  append(name, value) { sp_args('append', 2, arguments.length); this[kList].push([String(name), String(value)]); this._u(); }
  delete(name, value) {
    sp_args('delete', 1, arguments.length);
    name = String(name);
    if (value !== undefined) { value = String(value); this[kList] = this[kList].filter((p) => !(p[0] === name && p[1] === value)); }
    else this[kList] = this[kList].filter((p) => p[0] !== name);
    this._u();
  }
  get(name) { sp_args('get', 1, arguments.length); name = String(name); for (const p of this[kList]) if (p[0] === name) return p[1]; return null; }
  getAll(name) { sp_args('getAll', 1, arguments.length); name = String(name); const r = []; for (const p of this[kList]) if (p[0] === name) r.push(p[1]); return r; }
  has(name, value) {
    sp_args('has', 1, arguments.length);
    name = String(name);
    if (value !== undefined) { value = String(value); return this[kList].some((p) => p[0] === name && p[1] === value); }
    return this[kList].some((p) => p[0] === name);
  }
  set(name, value) {
    sp_args('set', 2, arguments.length);
    name = String(name); value = String(value);
    const l = this[kList];
    let found = false;
    const r = [];
    for (const p of l) {
      if (p[0] === name) { if (!found) { found = true; p[1] = value; r.push(p); } }
      else r.push(p);
    }
    if (!found) r.push([name, value]);
    this[kList] = r;
    this._u();
  }
  sort() {
    // 名前の UTF-16 順の安定ソート
    this[kList] = this[kList].map((p, i) => [p, i]).sort((a, b) => (a[0][0] < b[0][0] ? -1 : a[0][0] > b[0][0] ? 1 : a[1] - b[1])).map((x) => x[0]);
    this._u();
  }
  forEach(cb, thisArg) {
    if (typeof cb !== 'function') throw new TypeError("Failed to execute 'forEach' on 'URLSearchParams': parameter 1 is not of type 'Function'.");
    for (let i = 0; i < this[kList].length; i++) { const p = this[kList][i]; cb.call(thisArg, p[1], p[0], this); }
  }
  *entries() { for (let i = 0; i < this[kList].length; i++) yield [this[kList][i][0], this[kList][i][1]]; }
  *keys() { for (let i = 0; i < this[kList].length; i++) yield this[kList][i][0]; }
  *values() { for (let i = 0; i < this[kList].length; i++) yield this[kList][i][1]; }
  toString() { return this[kList].map((p) => N.formEnc(p[0]) + '=' + N.formEnc(p[1])).join('&'); }
  _u() {
    const u = this[kURL];
    if (!u) return;
    const s = this.toString();
    u[kHref] = N.urlSet(u[kHref], 7, s);
    u[kParts] = null;
  }
}
Object.defineProperty(URLSearchParams.prototype, '_u', { enumerable: false });
URLSearchParams.prototype[Symbol.iterator] = URLSearchParams.prototype.entries;
Object.defineProperty(URLSearchParams.prototype, Symbol.toStringTag, { value: 'URLSearchParams', configurable: true });
Object.defineProperty(URLSearchParams.prototype, Symbol.iterator, { enumerable: false });

// blob: URL → 登録したもの（Blob のほか MediaSource など何でも）
const blobURLs = new Map();
N.setObjectURLLookup((u) => blobURLs.get(String(u)));
const PART = { protocol: 0, username: 1, password: 2, host: 3, hostname: 4, port: 5, pathname: 6, search: 7, hash: 8 };
class URL {
  constructor(url, base = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'URL': 1 argument required, but only 0 present.");
    let b;
    if (base !== undefined) {
      b = N.urlParse(String(base));
      if (b === undefined) throw new TypeError("Failed to construct 'URL': Invalid base URL");
    }
    const h = N.urlParse(String(url), b);
    if (h === undefined) throw new TypeError("Failed to construct 'URL': Invalid URL");
    this[kHref] = h; this[kParts] = null; this[kSP] = null;
  }
  static canParse(url, base = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'canParse' on 'URL': 1 argument required, but only 0 present.");
    let b;
    if (base !== undefined) { b = N.urlParse(String(base)); if (b === undefined) return false; }
    return N.urlParse(String(url), b) !== undefined;
  }
  static parse(url, base = undefined) { try { return new URL(url, base); } catch (e) { return null; } }
  static createObjectURL(obj) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'createObjectURL' on 'URL': 1 argument required, but only 0 present.");
    if (typeof obj !== 'object' || obj === null) throw new TypeError("Failed to execute 'createObjectURL' on 'URL': Overload resolution failed.");
    const b = new Uint8Array(16); N.random(b);
    const id = [...b].map((x) => (x + 256).toString(16).slice(1)).join('');
    let o = N.urlParts(N.getUrl());
    const url = 'blob:' + (o && o[9] !== 'null' ? o[9] : 'null') + '/' + id.slice(0, 8) + '-' + id.slice(8, 12) + '-' + id.slice(12, 16) + '-' + id.slice(16, 20) + '-' + id.slice(20);
    blobURLs.set(url, obj);
    return url;
  }
  static revokeObjectURL(url) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'revokeObjectURL' on 'URL': 1 argument required, but only 0 present.");
    blobURLs.delete(String(url));
  }
  _p() { return this[kParts] || (this[kParts] = N.urlParts(this[kHref])); }
  get href() { return this[kHref]; }
  set href(v) {
    const h = N.urlParse(String(v));
    if (h === undefined) throw new TypeError("Failed to set the 'href' property on 'URL': Invalid URL");
    this[kHref] = h; this[kParts] = null;
    if (this[kSP]) this[kSP][kList] = parseQuery(this._p()[7].slice(1));
  }
  get origin() { return this._p()[9]; }
  get searchParams() {
    if (!this[kSP]) { const s = new URLSearchParams(); s[kList] = parseQuery(this._p()[7].slice(1)); s[kURL] = this; this[kSP] = s; }
    return this[kSP];
  }
  toString() { return this[kHref]; }
  toJSON() { return this[kHref]; }
}
Object.defineProperty(URL.prototype, '_p', { enumerable: false });
for (const name in PART) {
  const i = PART[name];
  Object.defineProperty(URL.prototype, name, {
    enumerable: true, configurable: true,
    get() { return this._p()[i]; },
    set(v) {
      this[kHref] = N.urlSet(this[kHref], i, String(v));
      this[kParts] = null;
      if (i === 7 && this[kSP]) this[kSP][kList] = parseQuery(this._p()[7].slice(1));
    },
  });
}
Object.defineProperty(URL.prototype, Symbol.toStringTag, { value: 'URL', configurable: true });
defG('URL', URL);
defG('URLSearchParams', URLSearchParams);
