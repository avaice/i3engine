// location / history / navigator / screen / window の大きさ / matchMedia / crypto / structuredClone / document.cookie

// ---- document ----
{
  const dp = typeof Document === 'function' ? Document.prototype : null;
  if (dp) {
    const acc = (name, get, set) => { if (!Object.getOwnPropertyDescriptor(dp, name)) Object.defineProperty(dp, name, { get, set, enumerable: true, configurable: true }); };
    acc('cookie', () => N.cookieGet(), (v) => N.cookieSet(String(v)));
    acc('URL', () => N.getUrl());
    acc('documentURI', () => N.getUrl());
    acc('domain', () => { const p = curParts(); return p ? p[4] : ''; });
    acc('referrer', () => frameReferrer);
  }
}

// ---- location ----
const curURL = () => N.getUrl();
// 今の URL の部分。location の値は続けて読まれるので、URL が変わるまで覚える
let partsURL, partsNow;
function curParts() {
  const h = curURL();
  if (h !== partsURL) { partsNow = N.urlParts(h); partsURL = h; }
  return partsNow;
}
// by は N.caller() の値。呼んだ側の文書の URL を基準にする
function absURL(v, who, prop, by) {
  const h = N.urlParse(String(v), N.urlParse(by === undefined ? curURL() : N.callerURL(by)));
  if (h === undefined) throw dom((prop ? `Failed to set the '${prop}' property on '${who}'` : `Failed to execute '${who}' on 'Location'`) + `: '${v}' is not a valid URL.`, 'SyntaxError');
  return h;
}
const noFrag = (u) => u.replace(/#.*/s, '');
// この文書の履歴。entries は { url, state, manual }（manual は scrollRestoration が manual か）、
// before と after は、その前後にある別の文書の項目の数
const histState = { entries: null, idx: 0, before: 0, after: 0 };
function histInit() { if (!histState.entries) histState.entries = [{ url: curURL(), state: null, manual: false }]; return histState; }
const HIST_PUSH = 0, HIST_REPLACE = 1, HIST_TRAVERSE = 2, HIST_RESTORATION = 3;
function histTell(kind, delta = 0) {
  const e = histState.entries[histState.idx];
  N.histUpdate(e.url, kind, e.state === null || kind > HIST_REPLACE ? '' : packValue(e.state), delta, e.manual);
}
// 項目を足すか、今の項目と置き換える
function histCommit(url, state, replace) {
  const hs = histInit();
  N.setUrl(url);
  const e = { url, state, manual: hs.entries[hs.idx].manual };
  if (replace) hs.entries[hs.idx] = e;
  else { hs.entries.splice(++hs.idx, Infinity, e); hs.after = 0; }
  histTell(replace ? HIST_REPLACE : HIST_PUSH);
}
// アプリが、前からある項目を渡す: rows は [URL, 状態, manual]
N.histSet = (before, idx, after, ...rows) => {
  const entries = [];
  for (let i = 0; i < rows.length; i += 3) entries.push({ url: rows[i], state: rows[i + 1] === '' ? null : unpackValue(rows[i + 1])[0], manual: rows[i + 2] });
  entries[idx].url = curURL();
  Object.assign(histState, { entries, idx, before, after });
};
// 履歴を delta だけたどる。行き先が別の文書なら false
N.histStep = (delta) => {
  const hs = histInit(), e = hs.entries[hs.idx + delta];
  if (!e) return false;
  const old = curURL();
  N.setUrl(e.url);
  hs.idx += delta;
  histTell(HIST_TRAVERSE, delta);
  N.fragment(false);
  window.dispatchEvent(new PopStateEvent('popstate', { state: e.state }));
  if (old !== e.url && noFrag(old) === noFrag(e.url)) setTimeout(() => window.dispatchEvent(new HashChangeEvent('hashchange', { oldURL: old, newURL: e.url })), 0);
  return true;
};
// link はリンクから。location での移動は、読み終わる前で利用者の操作もなければ、今の項目と置き換える
function navigateTo(h, replace, link = false, by = undefined) {
  if (h.startsWith('javascript:')) return;
  const cur = curURL();
  if (h === cur || !link && !N.loaded() && !(N.userActivation() & 2)) replace = true;
  if (h.indexOf('#') >= 0 && noFrag(h) === noFrag(cur)) {
    // 同じ文書の中の移動（同じ URL なら履歴を増やさない）
    histCommit(h, null, replace);
    window.dispatchEvent(new PopStateEvent('popstate', { state: null }));
    N.fragment(true);
    if (h !== cur) setTimeout(() => window.dispatchEvent(new HashChangeEvent('hashchange', { oldURL: cur, newURL: h })), 0);
    return;
  }
  if (by === undefined || !N.navFrom(by, h)) N.navigate(h, !!replace);
}
N.followLink = (h) => navigateTo(h, false, true);
N.refresh = (h) => navigateTo(h, true);
class Location {
  constructor(t) { if (t !== tok) illegal(); }
  assign(url) { const by = N.caller(); navigateTo(absURL(url, 'assign', undefined, by), false, false, by); }
  replace(url) { const by = N.caller(); navigateTo(absURL(url, 'replace', undefined, by), true, false, by); }
  reload() { N.reload(); }
  toString() { return curURL(); }
  get ancestorOrigins() { return [...frameOrigins]; }
}
for (const [name, i] of [['href', -1], ['origin', 9], ['protocol', 0], ['host', 3], ['hostname', 4], ['port', 5], ['pathname', 6], ['search', 7], ['hash', 8]]) {
  Object.defineProperty(Location.prototype, name, {
    enumerable: true, configurable: true,
    get() { if (i < 0) return curURL(); const p = curParts(); return p ? p[i] : ''; },
    set(v) {
      if (i === 9) return;
      const by = N.caller();
      const cur = curURL();
      if (i === 8) {
        // Location の hash は空でも「#」を残し、同じなら何もしない
        v = String(v).replace(/^#/, '');
        const nu = v === '' ? noFrag(cur) + '#' : N.urlSet(cur, 8, v);
        if (nu !== cur) navigateTo(nu, false);
        return;
      }
      navigateTo(i < 0 ? absURL(v, 'Location', 'href', by) : N.urlSet(cur, i, String(v)), false, false, by);
    },
  });
}
Object.defineProperty(Location.prototype, Symbol.toStringTag, { value: 'Location', configurable: true });
defG('Location', Location);
{
  const loc = new Location(tok);
  Object.defineProperty(gl, 'location', {
    get() { return loc; },
    set(v) { const by = N.caller(); navigateTo(absURL(v, 'Window', 'location', by), false, false, by); },
    enumerable: true, configurable: true,
  });
  Object.defineProperty(document, 'location', { get() { return loc; }, set(v) { const by = N.caller(); navigateTo(absURL(v, 'Document', 'location', by), false, false, by); }, enumerable: true, configurable: true });
}

// ---- history ----
function sameOriginURL(h) { const a = N.urlParts(h), b = curParts(); return !!a && !!b && a[9] === b[9] && (a[9] !== 'null' || noFrag(h) === noFrag(curURL())); }
function histChange(fn, state, url) {
  const st = cloneT(state, undefined, `${fn}' on 'History`);
  let h = curURL();
  if (url !== undefined && url !== null) {
    const n = N.urlParse(String(url), N.urlParse(h));
    if (n === undefined || !sameOriginURL(n)) {
      const o = N.urlParts(h);
      throw dom(`Failed to execute '${fn}' on 'History': A history state object with URL '${n === undefined ? url : n}' cannot be created in a document with origin '${o ? o[9] : 'null'}' and URL '${h}'.`, 'SecurityError');
    }
    h = n;
  }
  return [st, h];
}
class History {
  constructor(t) { if (t !== tok) illegal(); }
  get length() { const hs = histInit(); return hs.before + hs.entries.length + hs.after; }
  get state() { const hs = histInit(); return hs.entries[hs.idx].state; }
  get scrollRestoration() { const hs = histInit(); return hs.entries[hs.idx].manual ? 'manual' : 'auto'; }
  set scrollRestoration(v) {
    v = String(v);
    if (v !== 'auto' && v !== 'manual') return;
    const hs = histInit();
    hs.entries[hs.idx].manual = v === 'manual';
    histTell(HIST_RESTORATION);
  }
  pushState(state, title = '', url = undefined) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'pushState' on 'History': 2 arguments required, but only ${arguments.length} present.`);
    const [st, h] = histChange('pushState', state, url);
    histCommit(h, st, false);
  }
  replaceState(state, title = '', url = undefined) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'replaceState' on 'History': 2 arguments required, but only ${arguments.length} present.`);
    const [st, h] = histChange('replaceState', state, url);
    histCommit(h, st, true);
  }
  go(delta = 0) {
    delta = Math.trunc(Number(delta)) || 0;
    if (delta === 0) { N.reload(); return; }
    const hs = histInit(), to = hs.idx + delta;
    if (!hs.entries[to] && to >= -hs.before && to < hs.entries.length + hs.after) N.leave(); // 別の文書へ
    setTimeout(() => { if (!N.histStep(delta)) N.histGo(delta); }, 0);
  }
  back() { this.go(-1); }
  forward() { this.go(1); }
}
Object.defineProperty(History.prototype, Symbol.toStringTag, { value: 'History', configurable: true });
defG('History', History);
{ const h = new History(tok); Object.defineProperty(gl, 'history', { get() { return h; }, enumerable: true, configurable: true }); }

// ---- navigator ----
class Navigator {
  constructor(t) { if (t !== tok) illegal(); }
  sendBeacon(url, data = undefined) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': 1 argument required, but only 0 present.");
    const u = N.urlParse(String(url), N.urlParse(curURL()));
    if (u === undefined || !/^https?:/.test(u)) throw new TypeError(`Failed to execute 'sendBeacon' on 'Navigator': The URL '${url}' is invalid.`);
    let bytes, hdrs = [];
    if (data !== undefined && data !== null) {
      const e = extractBody(data);
      if (e.stream) throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': ReadableStream is not supported");
      bytes = e.u8;
      if (e.type) hdrs = ['content-type', e.type];
    }
    if (bytes && bytes.length > 65536) return false;
    N.netFetch(nextId++, 'POST', u, hdrs, bytes, 2, 0, false, hdrs.length && !N.simpleHeader(hdrs[0], hdrs[1]) ? 'cors' : 'no-cors');
    return true;
  }
  javaEnabled() { return false; }
  getGamepads() { return []; }
  vibrate() { return false; }
}
const SAFE_SCHEMES = ['bitcoin', 'ftp', 'ftps', 'geo', 'im', 'irc', 'ircs', 'magnet', 'mailto', 'matrix', 'mms', 'news', 'nntp', 'openpgp4fpr', 'sftp', 'sip', 'sms', 'smsto', 'ssh', 'tel', 'urn', 'webcal', 'wtai', 'xmpp'];
function protocolHandlerArgs(name, args, scheme, url) {
  if (args.length < 2) throw new TypeError(`Failed to execute '${name}' on 'Navigator': 2 arguments required, but only ${args.length} present.`);
  scheme = String(scheme); url = String(url);
  const low = scheme.replace(/[A-Z]/g, (c) => c.toLowerCase());
  if (!SAFE_SCHEMES.includes(low) && !/^web\+[a-z]+$/.test(low)) throw dom(`The scheme '${scheme}' is not allowed.`, 'SecurityError');
  if (!url.includes('%s')) throw dom("The url argument must contain '%s'.", 'SyntaxError');
  const cur = curURL();
  const u = N.urlParse(url, N.urlParse(cur));
  if (u === undefined) throw dom('The url is invalid.', 'SyntaxError');
  if (!/^https?:/.test(u) || new URL(u).origin !== new URL(cur).origin) throw dom('The url must be same origin.', 'SecurityError');
}
// [SecureContext]: 文書の URL が決まったときに、安全な文脈なら足す
N.urlChanged = () => {
  if (!gl.isSecureContext || 'registerProtocolHandler' in Navigator.prototype) return;
  defG('SubtleCrypto', SubtleCrypto);
  Object.defineProperty(Crypto.prototype, 'subtle', { get() { return subtle; }, enumerable: true, configurable: true });
  const def = (name, f) => Object.defineProperty(Navigator.prototype, name, { value: f, writable: true, enumerable: true, configurable: true });
  def('registerProtocolHandler', { registerProtocolHandler(scheme, url) { protocolHandlerArgs('registerProtocolHandler', arguments, scheme, url); } }.registerProtocolHandler);
  def('unregisterProtocolHandler', { unregisterProtocolHandler(scheme, url) { protocolHandlerArgs('unregisterProtocolHandler', arguments, scheme, url); } }.unregisterProtocolHandler);
};
const navEnv = () => N.env();
const navProps = {
  userAgent: () => N.ua(),
  appVersion: () => N.ua().replace(/^Mozilla\//, ''),
  appName: () => 'Netscape', appCodeName: () => 'Mozilla', product: () => 'Gecko', productSub: () => '20030107',
  vendor: () => 'Google Inc.', vendorSub: () => '',
  platform: () => 'Linux x86_64',
  language: () => navEnv()[11],
  languages: () => { const l = navEnv()[11]; return l.startsWith('en') ? [l, 'en'].filter((x, i, a) => a.indexOf(x) === i) : [l, 'en-US', 'en']; },
  onLine: () => true, cookieEnabled: () => N.mayStore(), hardwareConcurrency: () => 2, deviceMemory: () => 2, maxTouchPoints: () => 0,
  webdriver: () => false, doNotTrack: () => null, pdfViewerEnabled: () => false,
  plugins: () => plugins, mimeTypes: () => mimeTypes,
  userAgentData: () => uaData,
};
// pdfViewerEnabled が false なので空
class PluginArray {
  constructor(t) { if (t !== tok) illegal(); }
  get length() { return 0; }
  item() { return null; }
  namedItem() { return null; }
  refresh() {}
  [Symbol.iterator]() { return [][Symbol.iterator](); }
}
class MimeTypeArray {
  constructor(t) { if (t !== tok) illegal(); }
  get length() { return 0; }
  item() { return null; }
  namedItem() { return null; }
  [Symbol.iterator]() { return [][Symbol.iterator](); }
}
for (const C of [PluginArray, MimeTypeArray]) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
defG('PluginArray', PluginArray); defG('MimeTypeArray', MimeTypeArray);
const plugins = new PluginArray(tok), mimeTypes = new MimeTypeArray(tok);
const uaData = {
  brands: [{ brand: 'Chromium', version: '131' }, { brand: 'Google Chrome', version: '131' }, { brand: 'Not_A Brand', version: '24' }],
  mobile: false, platform: 'Linux',
  getHighEntropyValues(hints) { return Promise.resolve({ brands: this.brands, mobile: false, platform: 'Linux', platformVersion: '6.0.0', architecture: 'x86', bitness: '64', model: '', uaFullVersion: '131.0.0.0', fullVersionList: this.brands.map((b) => ({ brand: b.brand, version: b.version + '.0.0.0' })) }); },
  toJSON() { return { brands: this.brands, mobile: false, platform: 'Linux' }; },
};
class UserActivation {
  constructor(t) { if (t !== tok) illegal(); }
  get hasBeenActive() { return (N.userActivation() & 1) === 1; }
  get isActive() { return (N.userActivation() & 2) === 2; }
}
Object.defineProperty(UserActivation.prototype, Symbol.toStringTag, { value: 'UserActivation', configurable: true });
defG('UserActivation', UserActivation);
const userActivation = new UserActivation(tok);
navProps.userActivation = () => userActivation;
for (const k in navProps) Object.defineProperty(Navigator.prototype, k, { get: navProps[k], enumerable: true, configurable: true });
Object.defineProperty(Navigator.prototype, Symbol.toStringTag, { value: 'Navigator', configurable: true });
defG('Navigator', Navigator);
{
  const n = new Navigator(tok);
  Object.defineProperty(gl, 'navigator', { get() { return n; }, enumerable: true, configurable: true });
  Object.defineProperty(gl, 'clientInformation', { get() { return n; }, set(v) { Object.defineProperty(gl, 'clientInformation', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true });
}

// ---- screen・ウィンドウの大きさ ----
class Screen { constructor(t) { if (t !== tok) illegal(); } }
const orient = { type: 'landscape-primary', angle: 0, onchange: null, addEventListener() {}, removeEventListener() {}, dispatchEvent() { return true; }, lock() { return Promise.reject(dom('not supported', 'NotSupportedError')); }, unlock() {} };
const screenProps = {
  width: () => navEnv()[4], height: () => navEnv()[5], availWidth: () => navEnv()[4], availHeight: () => navEnv()[5],
  availLeft: () => 0, availTop: () => 0, colorDepth: () => 24, pixelDepth: () => 24, orientation: () => orient, isExtended: () => false,
};
for (const k in screenProps) Object.defineProperty(Screen.prototype, k, { get: screenProps[k], enumerable: true, configurable: true });
Object.defineProperty(Screen.prototype, Symbol.toStringTag, { value: 'Screen', configurable: true });
defG('Screen', Screen);
{ const s = new Screen(tok); Object.defineProperty(gl, 'screen', { get() { return s; }, enumerable: true, configurable: true }); }
for (const [name, get] of [
  ['innerWidth', () => navEnv()[0]], ['innerHeight', () => navEnv()[1]], ['outerWidth', () => navEnv()[2]], ['outerHeight', () => navEnv()[3]],
  ['devicePixelRatio', () => navEnv()[6]], ['scrollX', () => navEnv()[7]], ['scrollY', () => navEnv()[8]], ['pageXOffset', () => navEnv()[7]], ['pageYOffset', () => navEnv()[8]],
  ['screenX', () => 0], ['screenY', () => 0], ['screenLeft', () => 0], ['screenTop', () => 0],
]) {
  Object.defineProperty(gl, name, { get, set(v) { Object.defineProperty(gl, name, { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true });
}

// resizeTo / resizeBy（引数は WebIDL の long）
defG('resizeTo', function resizeTo(width, height) {
  if (arguments.length < 2) throw new TypeError(`Failed to execute 'resizeTo' on 'Window': 2 arguments required, but only ${arguments.length} present.`);
  N.resizeWindow(width | 0, height | 0);
});
defG('resizeBy', function resizeBy(x, y) {
  if (arguments.length < 2) throw new TypeError(`Failed to execute 'resizeBy' on 'Window': 2 arguments required, but only ${arguments.length} present.`);
  const e = navEnv();
  N.resizeWindow(e[2] + (x | 0), e[3] + (y | 0));
});

// ---- matchMedia ----
function evalFeature(name, val, e) {
  const num = (s) => {
    const m = /^(-?[\d.]+)(px|em|rem|dppx|dpi|x)?$/.exec(s.trim());
    if (!m) return NaN;
    const n = parseFloat(m[1]);
    return m[2] === 'em' || m[2] === 'rem' ? n * 16 : m[2] === 'dpi' ? n / 96 : n;
  };
  const w = e[0], h = e[1], dpr = e[6];
  const cmp = (cur, v) => { const x = num(v); return x === x && cur === x; };
  switch (name) {
    case 'width': return val === undefined ? true : cmp(w, val);
    case 'min-width': return w >= num(val);
    case 'max-width': return w <= num(val);
    case 'height': return val === undefined ? true : cmp(h, val);
    case 'min-height': return h >= num(val);
    case 'max-height': return h <= num(val);
    case 'device-width': return val === undefined ? true : cmp(e[4], val);
    case 'min-device-width': return e[4] >= num(val);
    case 'max-device-width': return e[4] <= num(val);
    case 'device-height': return val === undefined ? true : cmp(e[5], val);
    case 'min-device-height': return e[5] >= num(val);
    case 'max-device-height': return e[5] <= num(val);
    case 'orientation': return val === undefined ? true : (w >= h ? 'landscape' : 'portrait') === val;
    case 'aspect-ratio': { const m = /^(\d+)\s*\/\s*(\d+)$/.exec(val || ''); return m ? Math.abs(w / h - m[1] / m[2]) < 0.01 : true; }
    case 'min-aspect-ratio': { const m = /^(\d+)\s*\/\s*(\d+)$/.exec(val || ''); return m ? w / h >= m[1] / m[2] : false; }
    case 'max-aspect-ratio': { const m = /^(\d+)\s*\/\s*(\d+)$/.exec(val || ''); return m ? w / h <= m[1] / m[2] : false; }
    case 'prefers-color-scheme': return val === undefined ? true : val === (e[9] ? 'dark' : 'light');
    case 'prefers-reduced-motion': return val === undefined ? e[10] === 1 : val === (e[10] ? 'reduce' : 'no-preference');
    case 'prefers-reduced-transparency': return val === 'no-preference';
    case 'prefers-contrast': return val === undefined ? false : val === 'no-preference';
    case 'forced-colors': return val === undefined ? false : val === 'none';
    case 'hover': case 'any-hover': return val === undefined ? true : val === 'hover';
    case 'pointer': case 'any-pointer': return val === undefined ? true : val === 'fine';
    case 'resolution': return val === undefined ? true : cmp(dpr, val);
    case 'min-resolution': return dpr >= num(val);
    case 'max-resolution': return dpr <= num(val);
    case '-webkit-device-pixel-ratio': return val === undefined ? true : cmp(dpr, val);
    case '-webkit-min-device-pixel-ratio': return dpr >= num(val);
    case '-webkit-max-device-pixel-ratio': return dpr <= num(val);
    case 'color': return val === undefined ? true : parseInt(val, 10) <= 8;
    case 'min-color': return 8 >= parseInt(val, 10);
    case 'monochrome': return val === undefined ? false : parseInt(val, 10) === 0;
    case 'display-mode': return val === 'browser';
    case 'scripting': return val === undefined ? e[12] : val === (e[12] ? 'enabled' : 'none');
    case 'update': return val === 'fast';
    case 'color-gamut': return val === 'srgb';
    case 'dynamic-range': return val === 'standard';
    case 'grid': return val === '0';
    default: return false;
  }
}
function evalMedia(q, e) {
  q = q.trim().toLowerCase();
  if (q === '') return true;
  for (const one of q.split(',')) {
    let s = one.trim(), neg = false;
    if (s.startsWith('not ')) { neg = true; s = s.slice(4).trim(); }
    else if (s.startsWith('only ')) s = s.slice(5).trim();
    let ok = true;
    const parts = s.split(/\s+and\s+/);
    for (let p of parts) {
      p = p.trim();
      if (p === '') continue;
      if (p[0] === '(') {
        const m = /^\(\s*([^:)]+?)\s*(?::\s*([^)]*?))?\s*\)$/.exec(p);
        if (!m) { ok = false; break; }
        if (!evalFeature(m[1], m[2], e)) { ok = false; break; }
      } else if (p === 'all' || p === 'screen') { /* 合う */ }
      else { ok = false; break; }
    }
    if (ok !== neg) return true;
  }
  return false;
}
const kMQ = Symbol('mq');
class MediaQueryList extends EventTarget {
  constructor(t, q) { if (t !== tok) illegal(); super(); this[kMQ] = q; }
  get media() { const f = gl[Symbol.for('kingy.serMedia')]; return f ? f(this[kMQ]) : this[kMQ]; }
  get matches() { return evalMedia(this[kMQ], N.env()); }
  addListener(cb) { if (cb) this.addEventListener('change', cb); }
  removeListener(cb) { if (cb) this.removeEventListener('change', cb); }
}
onProps(MediaQueryList.prototype, ['change']);
class MediaQueryListEvent extends Event {
  #media; #matches;
  constructor(type, init = {}) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'MediaQueryListEvent': 1 argument required, but only 0 present.");
    super(type, init);
    this.#media = init && init.media !== undefined ? String(init.media) : '';
    this.#matches = !!(init && init.matches);
  }
  get media() { return this.#media; }
  get matches() { return this.#matches; }
}
Object.defineProperty(MediaQueryListEvent.prototype, Symbol.toStringTag, { value: 'MediaQueryListEvent', configurable: true });
defG('MediaQueryListEvent', MediaQueryListEvent);
Object.defineProperty(MediaQueryList.prototype, Symbol.toStringTag, { value: 'MediaQueryList', configurable: true });
defG('MediaQueryList', MediaQueryList);
defG('matchMedia', function matchMedia(q) {
  if (arguments.length === 0) throw new TypeError("Failed to execute 'matchMedia' on 'Window': 1 argument required, but only 0 present.");
  return new MediaQueryList(tok, String(q));
});

// ---- crypto ----
// generate a random UUID（blob: の URL にも使う）
function newUUID() {
  const b = new Uint8Array(16);
  N.random(b);
  b[6] = (b[6] & 0x0f) | 0x40; b[8] = (b[8] & 0x3f) | 0x80;
  const h = [...b].map((x) => (x + 256).toString(16).slice(1));
  return h.slice(0, 4).join('') + '-' + h.slice(4, 6).join('') + '-' + h.slice(6, 8).join('') + '-' + h.slice(8, 10).join('') + '-' + h.slice(10).join('');
}
class Crypto {
  constructor(t) { if (t !== tok) illegal(); }
  getRandomValues(a) {
    if (!ArrayBuffer.isView(a) || a instanceof DataView || a instanceof Float32Array || a instanceof Float64Array) throw dom("Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is of type '" + toTag(a) + "', which is not an integer array type.", 'TypeMismatchError');
    if (a.byteLength > 65536) throw dom(`Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length (${a.byteLength}) exceeds the number of bytes of entropy available via this API (65536).`, 'QuotaExceededError');
    N.random(a);
    return a;
  }
  randomUUID() { return newUUID(); }
}
Object.defineProperty(Crypto.prototype, Symbol.toStringTag, { value: 'Crypto', configurable: true });
defG('Crypto', Crypto);
{ const c = new Crypto(tok); Object.defineProperty(gl, 'crypto', { get() { return c; }, enumerable: true, configurable: true }); }

const DIGESTS = { 'SHA-1': 1, 'SHA-256': 256, 'SHA-384': 384, 'SHA-512': 512 };
class SubtleCrypto {
  constructor(t) { if (t !== tok) illegal(); }
  async digest(algorithm, data) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'digest' on 'SubtleCrypto': 2 arguments required, but only ${arguments.length} present.`);
    if (!isBuf(data)) throw new TypeError("Failed to execute 'digest' on 'SubtleCrypto': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'");
    const object = algorithm !== null && typeof algorithm === 'object';
    if (object && algorithm.name === undefined) throw new TypeError("Failed to execute 'digest' on 'SubtleCrypto': Algorithm: name: Missing or not a string");
    const name = String(object ? algorithm.name : algorithm).toUpperCase();
    if (!Object.hasOwn(DIGESTS, name)) throw dom("Failed to execute 'digest' on 'SubtleCrypto': Algorithm: Unrecognized name", 'NotSupportedError');
    return N.digest(DIGESTS[name], data).buffer;
  }
}
Object.defineProperty(SubtleCrypto.prototype, Symbol.toStringTag, { value: 'SubtleCrypto', configurable: true });
const subtle = new SubtleCrypto(tok);

// ---- structuredClone ----
let cloneWho = "structuredClone' on 'Window";
function cloneErr(v) {
  const d = typeof v === 'function' ? String(v) : typeof v === 'symbol' ? v.toString() : toTag(v) + ' object';
  return dom(`Failed to execute '${cloneWho}': ${d} could not be cloned.`, 'DataCloneError');
}
function copyBuffer(v) {
  if (!v.resizable) return v.slice(0);
  const r = new ArrayBuffer(v.byteLength, { maxByteLength: v.maxByteLength });
  new Uint8Array(r).set(new Uint8Array(v));
  return r;
}
function sclone(v, memo) {
  if (typeof v === 'function' || typeof v === 'symbol') throw cloneErr(v);
  if (typeof v !== 'object' || v === null) return v;
  if (memo.has(v)) return memo.get(v);
  const tag = toTag(v);
  let r;
  switch (tag) {
    case 'Boolean': case 'Number': case 'String': case 'BigInt': r = Object(v.valueOf()); memo.set(v, r); return r;
    case 'Date': r = new Date(v.getTime()); memo.set(v, r); return r;
    case 'RegExp': r = new RegExp(v.source, v.flags); memo.set(v, r); return r;
    case 'ArrayBuffer': {
      if (v.detached) throw dom(`Failed to execute '${cloneWho}': An ArrayBuffer is detached and could not be cloned.`, 'DataCloneError');
      r = copyBuffer(v); memo.set(v, r); return r;
    }
    case 'Blob': r = mkBlob(v[kBytes], v.type); memo.set(v, r); return r;
    case 'File': r = new File([], v.name, { type: v.type, lastModified: v.lastModified }); r[kBytes] = v[kBytes]; memo.set(v, r); return r;
    case 'DOMException': r = dom(v.message, v.name); memo.set(v, r); return r;
    case 'Map': { r = new Map(); memo.set(v, r); for (const [k, x] of v) r.set(sclone(k, memo), sclone(x, memo)); return r; }
    case 'Set': { r = new Set(); memo.set(v, r); for (const x of v) r.add(sclone(x, memo)); return r; }
    case 'Array': {
      r = new Array(v.length); memo.set(v, r);
      for (const k of Object.keys(v)) r[k] = sclone(v[k], memo);
      return r;
    }
    case 'Error': {
      const names = ['Error', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError'];
      const C = names.indexOf(v.name) >= 0 ? gl[v.name] : Error;
      const md = Object.getOwnPropertyDescriptor(v, 'message');
      r = md && 'value' in md ? new C(String(md.value)) : new C(); memo.set(v, r);
      if (v.stack !== undefined) Object.defineProperty(r, 'stack', { value: String(v.stack), writable: true, configurable: true });
      if ('cause' in v) r.cause = sclone(v.cause, memo);
      return r;
    }
    case 'DataView': { const b = sclone(v.buffer, memo); r = new DataView(b, v.byteOffset, v.byteLength); memo.set(v, r); return r; }
    case 'Object': break;
    default:
      if (ArrayBuffer.isView(v)) { const b = sclone(v.buffer, memo); r = new v.constructor(b, v.byteOffset, v.length); memo.set(v, r); return r; }
      if (tag !== 'Arguments') throw cloneErr(v);
  }
  if (typeof Node === 'function' && v instanceof Node) throw cloneErr(v);
  r = {}; memo.set(v, r);
  for (const k of Object.keys(v)) r[k] = sclone(v[k], memo);
  return r;
}
// 転送リストのものはそのまま渡す（同じスレッドなので切り離さない）。MessagePort は転送リストにあるときだけ
function cloneT(value, transfer, who) {
  const memo = new Map();
  const moved = [];
  if (transfer !== undefined && transfer !== null) {
    if (typeof transfer !== 'object' || typeof transfer[Symbol.iterator] !== 'function') throw new TypeError(`Failed to execute '${who}': The provided value cannot be converted to a sequence.`);
    let i = 0;
    for (const t of transfer) {
      if (!(t instanceof ArrayBuffer) && !(typeof MessagePort === 'function' && t instanceof MessagePort)) throw dom(`Failed to execute '${who}': Value at index ${i} does not have a transferable type.`, 'DataCloneError');
      if (memo.has(t)) throw dom(`Failed to execute '${who}': ${toTag(t)} at index ${i} is a duplicate of an earlier ${toTag(t)}.`, 'DataCloneError');
      if (t instanceof ArrayBuffer) {
        if (t.detached) throw dom(`Failed to execute '${who}': An ArrayBuffer is detached and could not be cloned.`, 'DataCloneError');
        moved.push(t);
        memo.set(t, copyBuffer(t));
      } else memo.set(t, t);
      i++;
    }
  }
  cloneWho = who;
  const r = sclone(value, memo);
  // 転送した ArrayBuffer は、元を切り離して中身を新しいものへ移す
  for (const t of moved) if (typeof t.transfer === 'function') t.transfer();
  return r;
}
defG('structuredClone', function structuredClone(value, options = undefined) {
  if (arguments.length === 0) throw new TypeError("Failed to execute 'structuredClone' on 'Window': 1 argument required, but only 0 present.");
  return cloneT(value, options && options.transfer, "structuredClone' on 'Window");
});

// ---- window.origin / isSecureContext ----
Object.defineProperty(gl, 'origin', { get() { return N.origin(); }, set(v) { Object.defineProperty(gl, 'origin', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true });
Object.defineProperty(gl, 'isSecureContext', {
  get() {
    const p = curParts();
    if (!p) return false;
    const h = p[4];
    return p[0] === 'https:' || p[0] === 'file:' || p[0] === 'wss:' || h === 'localhost' || h.endsWith('.localhost') || h === '127.0.0.1' || h === '[::1]';
  },
  enumerable: true, configurable: true,
});
// 文書ごとにメモリを分けられないので、いつも分離なし（cross-origin isolation mode が none か logical）
Object.defineProperty(gl, 'crossOriginIsolated', { get() { return false; }, enumerable: true, configurable: true });

// ---- performance ----
// fetch・XHR・スクリプトなどが、取り終えたときに resource の項目を足すための入口
const perfSink = { resource: null };
const perfResource = (url, initiator, start, end, status, size) => { if (perfSink.resource) perfSink.resource(String(url), initiator, start, end, status, size); };
{
  const perf = gl.performance;
  const pnow = perf.now.bind(perf);
  const entries = [];
  const kE = Symbol('entry');
  class PerformanceEntry {
    constructor(t, e) { if (t !== tok) illegal(); this[kE] = e; }
    get name() { return this[kE].name; }
    get entryType() { return this[kE].type; }
    get startTime() { return this[kE].start; }
    get duration() { return this[kE].dur; }
    toJSON() { const o = { name: this.name, entryType: this.entryType, startTime: this.startTime, duration: this.duration }; if ('detail' in this) o.detail = this.detail; return o; }
  }
  class PerformanceMark extends PerformanceEntry {
    constructor(name, options = undefined) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'PerformanceMark': 1 argument required, but only 0 present.");
      const st = options && options.startTime !== undefined ? Number(options.startTime) : pnow();
      if (st < 0) throw new TypeError(`Failed to construct 'PerformanceMark': '${name}' cannot have a negative start time.`);
      super(tok, { name: String(name), type: 'mark', start: st, dur: 0, detail: options && options.detail !== undefined ? structuredClone(options.detail) : null });
    }
    get detail() { return this[kE].detail; }
  }
  class PerformanceMeasure extends PerformanceEntry { get detail() { return this[kE].detail; } }
  class PerformancePaintTiming extends PerformanceEntry {}
  const resFields = ['initiatorType', 'nextHopProtocol', 'deliveryType', 'workerStart', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd', 'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'firstInterimResponseStart', 'responseStart', 'responseEnd', 'transferSize', 'encodedBodySize', 'decodedBodySize', 'responseStatus', 'contentType', 'renderBlockingStatus'];
  class PerformanceResourceTiming extends PerformanceEntry {
    get serverTiming() { return Object.freeze([]); }
    toJSON() { const o = super.toJSON(); for (const k of resFields) o[k] = this[k]; o.serverTiming = []; return o; }
  }
  for (const k of resFields) Object.defineProperty(PerformanceResourceTiming.prototype, k, { get() { return this[kE][k]; }, enumerable: true, configurable: true });
  const navFields = ['unloadEventStart', 'unloadEventEnd', 'domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd', 'redirectCount', 'notRestoredReasons', 'criticalCHRestart'];
  class PerformanceNavigationTiming extends PerformanceResourceTiming {
    toJSON() { const o = super.toJSON(); for (const k of navFields) o[k] = this[k]; o.type = this.type; return o; }
  }
  for (const k of navFields) Object.defineProperty(PerformanceNavigationTiming.prototype, k, { get() { return this[kE][k]; }, enumerable: true, configurable: true });
  Object.defineProperty(PerformanceNavigationTiming.prototype, 'type', { get() { return 'navigate'; }, enumerable: true, configurable: true });

  // 文書の時刻（ミリ秒。timeOrigin から）
  const marks = { interactive: 0, dclStart: 0, dclEnd: 0, complete: 0, loadStart: 0, loadEnd: 0 };
  const t0 = perf.timeOrigin;
  {
    const doc = document;
    const at = (k) => { if (!marks[k]) marks[k] = pnow(); };
    doc.addEventListener('readystatechange', () => { if (doc.readyState === 'interactive') at('interactive'); else if (doc.readyState === 'complete') at('complete'); }, true);
    doc.addEventListener('DOMContentLoaded', () => { at('dclStart'); setTimeout(() => at('dclEnd'), 0); }, true);
    gl.addEventListener('load', () => { at('loadStart'); setTimeout(() => at('loadEnd'), 0); }, true);
  }
  const nav = () => new PerformanceNavigationTiming(tok, { name: curURL(), type: 'navigation', start: 0, get dur() { return marks.loadEnd || marks.loadStart || pnow(); }, initiatorType: 'navigation', nextHopProtocol: '', deliveryType: '', workerStart: 0, redirectStart: 0, redirectEnd: 0, fetchStart: 0, domainLookupStart: 0, domainLookupEnd: 0, connectStart: 0, connectEnd: 0, secureConnectionStart: 0, requestStart: 0, firstInterimResponseStart: 0, responseStart: 0, responseEnd: 0, transferSize: 0, encodedBodySize: 0, decodedBodySize: 0, responseStatus: 200, contentType: 'text/html', renderBlockingStatus: 'non-blocking', unloadEventStart: 0, unloadEventEnd: 0, notRestoredReasons: null, criticalCHRestart: 0, redirectCount: 0,
    get domInteractive() { return marks.interactive; }, get domContentLoadedEventStart() { return marks.dclStart; }, get domContentLoadedEventEnd() { return marks.dclEnd; }, get domComplete() { return marks.complete; }, get loadEventStart() { return marks.loadStart; }, get loadEventEnd() { return marks.loadEnd; } });
  let navEntry = null;
  const getNav = () => navEntry || (navEntry = nav());

  const observers = new Set();
  let resourceMax = 250;
  const add = (e) => {
    if (e.entryType === 'resource') {
      let n = 0;
      for (const x of entries) if (x.entryType === 'resource') n++;
      if (n >= resourceMax) return e;
    } else if (entries.length > 5000) entries.shift();
    entries.push(e);
    for (const o of observers) o.push(e);
    return e;
  };
  const all = () => {
    const list = [getNav(), ...entries];
    return list.sort((a, b) => a.startTime - b.startTime);
  };
  const markTime = (who, v) => {
    if (typeof v === 'number') return v;
    const n = String(v);
    for (let i = entries.length - 1; i >= 0; i--) if (entries[i].entryType === 'mark' && entries[i].name === n) return entries[i].startTime;
    if (n === 'navigationStart' || n === 'fetchStart') return 0;
    throw dom(`Failed to execute '${who}' on 'Performance': The mark '${n}' does not exist.`, 'SyntaxError');
  };
  // 取り終えた resource
  perfSink.resource = (url, initiator, start, end, status, size) => {
    if (/^(data|blob|about|javascript):/i.test(url)) return;
    const e = { name: url, type: 'resource', start, dur: end - start, initiatorType: initiator, nextHopProtocol: '', deliveryType: '', workerStart: 0, redirectStart: 0, redirectEnd: 0, fetchStart: start, domainLookupStart: start, domainLookupEnd: start, connectStart: start, connectEnd: start, secureConnectionStart: 0, requestStart: start, firstInterimResponseStart: 0, responseStart: end, responseEnd: end, transferSize: size ? size + 300 : 0, encodedBodySize: size || 0, decodedBodySize: size || 0, responseStatus: status || 0, contentType: '', renderBlockingStatus: 'non-blocking' };
    const c = new PerformanceResourceTiming(tok, e);
    add(c);
  };
  // 最初の描画（文書が読めたあとの最初のフレーム）
  {
    let done = false;
    const paint = () => {
      if (done) return;
      done = true;
      const t = pnow();
      add(new PerformancePaintTiming(tok, { name: 'first-paint', type: 'paint', start: t, dur: 0 }));
      add(new PerformancePaintTiming(tok, { name: 'first-contentful-paint', type: 'paint', start: t, dur: 0 }));
    };
    document.addEventListener('DOMContentLoaded', () => { requestAnimationFrame(() => requestAnimationFrame(paint)); }, true);
  }
  const pm = {
    mark(name, options = undefined) {
      if (arguments.length === 0) throw new TypeError("Failed to execute 'mark' on 'Performance': 1 argument required, but only 0 present.");
      return add(new PerformanceMark(name, options));
    },
    measure(name, start = undefined, end = undefined) {
      if (arguments.length === 0) throw new TypeError("Failed to execute 'measure' on 'Performance': 1 argument required, but only 0 present.");
      let s = 0, e = pnow(), detail = null;
      if (start !== null && typeof start === 'object') {
        if (start.start !== undefined) s = markTime('measure', start.start);
        if (start.end !== undefined) e = markTime('measure', start.end);
        if (start.duration !== undefined) { if (start.end !== undefined) e = s + Number(start.duration); else if (start.start !== undefined) e = s + Number(start.duration); else s = e - Number(start.duration); }
        if (start.detail !== undefined) detail = structuredClone(start.detail);
      } else {
        if (start !== undefined) s = markTime('measure', start);
        if (end !== undefined) e = markTime('measure', end);
      }
      return add(new PerformanceMeasure(tok, { name: String(name), type: 'measure', start: s, dur: e - s, detail }));
    },
    getEntries() { return all(); },
    getEntriesByType(type) { type = String(type); return all().filter((e) => e.entryType === type); },
    getEntriesByName(name, type = undefined) { name = String(name); return all().filter((e) => e.name === name && (type === undefined || e.entryType === String(type))); },
    clearMarks(name = undefined) { for (let i = entries.length - 1; i >= 0; i--) if (entries[i].entryType === 'mark' && (name === undefined || entries[i].name === String(name))) entries.splice(i, 1); },
    clearMeasures(name = undefined) { for (let i = entries.length - 1; i >= 0; i--) if (entries[i].entryType === 'measure' && (name === undefined || entries[i].name === String(name))) entries.splice(i, 1); },
    clearResourceTimings() { for (let i = entries.length - 1; i >= 0; i--) if (entries[i].entryType === 'resource') entries.splice(i, 1); },
    setResourceTimingBufferSize(n) { if (arguments.length === 0) throw new TypeError("Failed to execute 'setResourceTimingBufferSize' on 'Performance': 1 argument required, but only 0 present."); resourceMax = Math.max(0, Number(n) >>> 0); },
    toJSON() { return { timeOrigin: perf.timeOrigin, timing: perf.timing, navigation: perf.navigation }; },
  };
  for (const k in pm) Object.defineProperty(perf, k, { value: pm[k], writable: true, enumerable: true, configurable: true });
  for (const k of ['addEventListener', 'removeEventListener', 'dispatchEvent']) Object.defineProperty(perf, k, { value: EventTarget.prototype[k], writable: true, enumerable: true, configurable: true });
  onProps(Object.getPrototypeOf(perf) === Object.prototype ? perf : Object.getPrototypeOf(perf), ['resourcetimingbufferfull']);
  const timing = {};
  const tk = { navigationStart: () => 0, fetchStart: () => 0, domainLookupStart: () => 0, domainLookupEnd: () => 0, connectStart: () => 0, connectEnd: () => 0, requestStart: () => 0, responseStart: () => 0, responseEnd: () => 0, domLoading: () => 0, domInteractive: () => marks.interactive, domContentLoadedEventStart: () => marks.dclStart, domContentLoadedEventEnd: () => marks.dclEnd, domComplete: () => marks.complete, loadEventStart: () => marks.loadStart, loadEventEnd: () => marks.loadEnd };
  for (const k in tk) Object.defineProperty(timing, k, { get() { const v = tk[k](); return v ? Math.round(t0 + v) : k === 'navigationStart' || k === 'fetchStart' || /^(domainLookup|connect|request|response|domLoading)/.test(k) ? Math.round(t0) : 0; }, enumerable: true });
  for (const k of ['unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'secureConnectionStart']) timing[k] = 0;
  Object.defineProperty(timing, 'toJSON', { value() { return Object.assign({}, this); } });
  Object.defineProperty(perf, 'timing', { value: timing, enumerable: true, configurable: true });
  Object.defineProperty(perf, 'navigation', { value: { type: 0, redirectCount: 0, TYPE_NAVIGATE: 0, TYPE_RELOAD: 1, TYPE_BACK_FORWARD: 2 }, enumerable: true, configurable: true });

  // ---- PerformanceObserver ----
  const kO = Symbol('observer');
  class PerformanceObserverEntryList {
    constructor(t, list) { if (t !== tok) illegal(); this[kE] = list; }
    getEntries() { return this[kE].slice(); }
    getEntriesByType(type) { type = String(type); return this[kE].filter((e) => e.entryType === type); }
    getEntriesByName(name, type = undefined) { name = String(name); return this[kE].filter((e) => e.name === name && (type === undefined || e.entryType === String(type))); }
  }
  class PerformanceObserver {
    constructor(cb) {
      if (typeof cb !== 'function') throw new TypeError("Failed to construct 'PerformanceObserver': The callback provided as parameter 1 is not a function.");
      const self = this;
      this[kO] = { cb, types: new Set(), buf: [], queued: false, mode: 0, push(e) { if (this.types.has(e.entryType)) { this.buf.push(e); this.schedule(); } },
        schedule() { if (this.queued) return; this.queued = true; setTimeout(() => { this.queued = false; this.flush(); }, 0); },
        flush() { if (!this.buf.length) return; const list = this.buf; this.buf = []; this.cb.call(self, new PerformanceObserverEntryList(tok, list), self, { droppedEntriesCount: 0 }); } };
    }
    observe(options = {}) {
      const o = this[kO];
      if (options === null || typeof options !== 'object') throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': The options parameter is not an object.");
      const types = options.entryTypes, one = options.type;
      if (types !== undefined && (one !== undefined || options.buffered !== undefined)) throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': An observe() call must not include both entryTypes and either of type or buffered.");
      if (types === undefined && one === undefined) throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': An observe() call must include either entryTypes or type.");
      if (types !== undefined) {
        if (o.mode === 2) throw dom("Failed to execute 'observe' on 'PerformanceObserver': This PerformanceObserver has already called observe() with 'type'.", 'InvalidModificationError');
        o.mode = 1;
        o.types = new Set([...types].map(String).filter((t) => supported.includes(t)));
      } else {
        if (o.mode === 1) throw dom("Failed to execute 'observe' on 'PerformanceObserver': This PerformanceObserver has already called observe() with 'entryTypes'.", 'InvalidModificationError');
        o.mode = 2;
        const t = String(one);
        if (!supported.includes(t)) return;
        o.types.add(t);
        if (options.buffered) for (const e of all()) if (e.entryType === t) o.buf.push(e);
        if (o.buf.length) o.schedule();
      }
      observers.add(o);
    }
    disconnect() { observers.delete(this[kO]); this[kO].buf = []; this[kO].types = new Set(); this[kO].mode = 0; }
    takeRecords() { const b = this[kO].buf; this[kO].buf = []; return b; }
    static get supportedEntryTypes() { return Object.freeze(supported.slice()); }
  }
  const supported = ['mark', 'measure', 'navigation', 'paint', 'resource'];
  for (const [n, c] of [['PerformanceEntry', PerformanceEntry], ['PerformanceMark', PerformanceMark], ['PerformanceMeasure', PerformanceMeasure], ['PerformancePaintTiming', PerformancePaintTiming], ['PerformanceResourceTiming', PerformanceResourceTiming], ['PerformanceNavigationTiming', PerformanceNavigationTiming], ['PerformanceObserver', PerformanceObserver], ['PerformanceObserverEntryList', PerformanceObserverEntryList]]) {
    Object.defineProperty(c.prototype, Symbol.toStringTag, { value: n, configurable: true });
    defG(n, c);
  }
}
