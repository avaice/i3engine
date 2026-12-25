// iframe の中と外のやり取り。中の文書は別の VM で動くので、値は文字にして渡す（出どころが同じときに触れるものは remote.js）
const kFrame = new WeakMap(); // iframe → WindowProxy
const farPorts = new Map();   // 番号 → 相手が別のフレームにいる MessagePort

// 値（cloneT で写したもの）を文字にする。オブジェクトは表に入れて番号で指す
function packValue(value, to, ports = []) {
  const list = [], seen = new Map();
  const put = (v) => {
    switch (typeof v) {
      case 'string': case 'boolean': return v;
      case 'undefined': return [0];
      case 'bigint': return [2, String(v)];
      case 'number': return Number.isFinite(v) && !Object.is(v, -0) ? v : [1, Object.is(v, -0) ? '-0' : String(v)];
    }
    if (v === null) return null;
    if (seen.has(v)) return [3, seen.get(v)];
    const at = list.length;
    seen.set(v, at);
    list.push(null);
    const props = () => Object.keys(v).map((k) => [k, put(v[k])]);
    const tag = toTag(v);
    let r;
    if (v instanceof MessagePort) r = ['p', sendPort(v, to)];
    else if (ArrayBuffer.isView(v)) r = ['v', tag, put(v.buffer), v.byteOffset, tag === 'DataView' ? v.byteLength : v.length];
    else if (tag === 'ArrayBuffer') r = ['b', N.b64enc(new Uint8Array(v))];
    else if (tag === 'Boolean' || tag === 'Number' || tag === 'String' || tag === 'BigInt') r = ['w', put(v.valueOf())];
    else if (tag === 'Date') r = ['d', put(v.getTime())];
    else if (tag === 'RegExp') r = ['r', v.source, v.flags];
    else if (tag === 'Blob') r = ['B', N.b64enc(v[kBytes]), v.type];
    else if (tag === 'File') r = ['F', N.b64enc(v[kBytes]), v.type, v.name, v.lastModified];
    else if (tag === 'DOMException') r = ['x', v.message, v.name];
    else if (tag === 'Error') r = ['e', v.name, v.message, v.stack === undefined ? null : String(v.stack), 'cause' in v ? [put(v.cause)] : null];
    else if (tag === 'Map') r = ['m', [...v].map(([k, x]) => [put(k), put(x)])];
    else if (tag === 'Set') r = ['s', [...v].map(put)];
    else if (Array.isArray(v)) r = ['a', v.length, props()];
    else r = ['o', props()];
    list[at] = r;
    return [3, at];
  };
  return JSON.stringify([put(value), list, ports.map(put)]);
}
function unpackValue(text, from) {
  const [root, list, sent] = JSON.parse(text);
  const made = new Array(list.length);
  const bytes = (s) => N.b64dec(s);
  const get = (v) => {
    if (!Array.isArray(v)) return v;
    switch (v[0]) {
      case 0: return undefined;
      case 1: return Number(v[1]);
      case 2: return BigInt(v[1]);
    }
    const at = v[1];
    if (at in made) return made[at];
    const r = list[at];
    const fill = (o, props) => { made[at] = o; for (const [k, x] of props) o[k] = get(x); return o; };
    switch (r[0]) {
      case 'p': return made[at] = receivePort(r[1], from);
      case 'v': return made[at] = new gl[r[1]](get(r[2]), r[3], r[4]);
      case 'b': { const b = bytes(r[1]); return made[at] = b.buffer.byteLength === b.length ? b.buffer : b.slice().buffer; }
      case 'w': return made[at] = Object(get(r[1]));
      case 'd': return made[at] = new Date(get(r[1]));
      case 'r': return made[at] = new RegExp(r[1], r[2]);
      case 'B': return made[at] = mkBlob(bytes(r[1]), r[2]);
      case 'F': { const f = new File([], r[3], { type: r[2], lastModified: r[4] }); f[kBytes] = bytes(r[1]); return made[at] = f; }
      case 'x': return made[at] = dom(r[1], r[2]);
      case 'e': {
        const C = ['EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError'].includes(r[1]) ? gl[r[1]] : Error;
        const e = made[at] = new C(r[2]);
        if (r[3] !== null) Object.defineProperty(e, 'stack', { value: r[3], writable: true, configurable: true });
        if (r[4]) e.cause = get(r[4][0]);
        return e;
      }
      case 'm': { const m = made[at] = new Map(); for (const [k, x] of r[1]) m.set(get(k), get(x)); return m; }
      case 's': { const s = made[at] = new Set(); for (const x of r[1]) s.add(get(x)); return s; }
      case 'a': return fill(new Array(r[1]), r[2]);
      default: return fill({}, r[1]);
    }
  };
  return [get(root), sent.map(get)];
}

// ポートを to のフレームへ渡す。残る側は番号で相手とつながる
function newPortId() { let id; do id = 1 + Math.floor(Math.random() * 0x7ffffffe); while (farPorts.has(id)); return id; }
function sendPort(port, to) {
  let p = port[kPort], other = p.other;
  if (!other) {
    // 相手がもう別のフレームにいる（か閉じている）ので、ここで中継する
    const pair = new MessageChannel(), near = pair.port1;
    other = pair.port2;
    p.relay = other;
    port.start();
    other[kPort].relay = port;
    other.start();
    p = near[kPort];
    for (const item of port[kPort].q) p.q.push(item);
  }
  const id = newPortId();
  farPorts.set(id, other);
  other[kPort].other = null;
  other[kPort].far = { to, id };
  for (const [data, ports] of p.q) N.framePost(to, packValue(data, to, ports), '', '*', id);
  p.other = null; p.q = [];
  return id;
}
function receivePort(id, from) {
  const port = new MessagePort(tok);
  port[kPort].far = { to: from, id };
  farPorts.set(id, port);
  return port;
}

function postAcross(to, args) {
  const [message, targetOrigin, transfer] = args;
  if (args.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present.");
  let target = '/', tl = [];
  if (typeof targetOrigin === 'object' && targetOrigin !== null) {
    if (targetOrigin.targetOrigin !== undefined) target = String(targetOrigin.targetOrigin);
    tl = transferList('Window', targetOrigin.transfer);
  } else {
    if (targetOrigin !== undefined) target = String(targetOrigin);
    tl = transferList('Window', transfer);
  }
  if (target === '/') target = myOrigin();
  else if (target !== '*') {
    const h = N.urlParse(target);
    if (h === undefined) throw dom(`Failed to execute 'postMessage' on 'Window': Invalid target origin '${target}' in a call to 'postMessage'.`, 'SyntaxError');
    target = N.urlParts(h)[9];
  }
  const data = cloneT(message, tl, "postMessage' on 'Window");
  N.framePost(to, packValue(data, to, tl.filter((x) => x instanceof MessagePort)), '', target, 0);
}
const myOrigin = () => N.origin();

// 空の iframe（about:blank）は、外と同じ出どころ。文書はこの VM の中に作り、書き込まれたものは外の Frame が絵にする。
// 組み込みのオブジェクト（Array など）は外のものを見せる
const blanks = new Map(); // iframe → { doc, own }
function blankOf(el, win) {
  let b = blanks.get(el);
  if (b) return b;
  for (const [old] of blanks) if (!old.isConnected) { blanks.delete(old); N.frameDoc(old, null); }
  const doc = document.implementation.createHTMLDocument();
  doc.firstChild.remove();
  const location = { href: 'about:blank', protocol: 'about:', host: '', hostname: '', port: '', pathname: 'blank', search: '', hash: '', origin: 'null', assign(url) { win.location = url; }, replace(url) { win.location = url; }, reload() {}, toString() { return 'about:blank'; } };
  const et = new EventTarget();
  const own = { document: doc, location, frameElement: el, name: el.name, onload: null, onerror: null, onmessage: null };
  for (const k of ['addEventListener', 'removeEventListener', 'dispatchEvent']) own[k] = et[k].bind(et);
  let text = null;
  const clear = () => { while (doc.firstChild) doc.firstChild.remove(); };
  const def = (k, value) => Object.defineProperty(doc, k, { value, writable: true, enumerable: false, configurable: true });
  Object.defineProperty(doc, 'defaultView', { get() { return el.isConnected ? win : null; }, configurable: true });
  def('open', function open() { text = ''; clear(); return doc; });
  def('write', function write(...parts) {
    if (text === null) doc.open();
    text += parts.map(String).join('');
    clear();
    for (const n of [...new DOMParser().parseFromString(text, 'text/html').childNodes]) doc.appendChild(n);
  });
  def('writeln', function writeln(...parts) { doc.write(...parts, '\n'); });
  def('close', function close() { text = null; });
  blanks.set(el, b = { doc, own });
  N.frameDoc(el, doc);
  return b;
}

// 別のフレームの window。出どころが違えば、使えるものだけを見せる
const OWN = ['window', 'self', 'postMessage', 'closed']; // 出どころが同じでも、こちらで答えるもの
function windowProxy(to, up) {
  const t = Object.create(null);
  const traps = windowTraps(to);
  // 出どころが同じ文書なら、traps か、Proxy を返す
  const same = () => { const r = remoteWindow(to); return r && (remotes.has(r) ? { far: r } : traps); };
  const pass = (name, args) => {
    const s = same();
    if (!s) return undefined;
    return { r: s.far ? Reflect[name](s.far, ...args) : s[name](t, ...args) };
  };
  const inner = () => (up || !N.frameBlank(to) ? null : blankOf(to, win).own);
  const win = new Proxy(t, {
    get(_, k) {
      const own = inner();
      if (own) {
        if (Object.hasOwn(own, k)) return own[k];
        if (k in t) return t[k];
        const v = gl[k];
        return typeof v === 'function' && /^[a-z]/.test(String(k)) ? own[k] = v.bind(gl) : v;
      }
      if (OWN.includes(k)) return t[k];
      const far = pass('get', [k]);
      if (far) return far.r;
      if (k in t) return t[k];
      if (k === 'then' || k === Symbol.toStringTag || k === Symbol.hasInstance || k === Symbol.isConcatSpreadable) return undefined;
      throw blocked(k);
    },
    set(_, k, v) {
      const own = inner();
      if (k === 'location') { go(v); return true; }
      if (own) { own[k] = v; return true; }
      const far = pass('set', [k, v]);
      if (!far) throw blocked(k);
      return far.r;
    },
    has(_, k) { const own = inner(); if (own) return k in own || k in t || k in gl; const far = pass('has', [k]); if (far) return far.r; if (k in t) return true; if (k === 'then' || typeof k === 'symbol') return false; throw blocked(k); },
    ownKeys() { const far = inner() ? null : pass('ownKeys', []); return far ? far.r : Reflect.ownKeys(t); },
    getOwnPropertyDescriptor(_, k) { const far = inner() ? null : pass('getOwnPropertyDescriptor', [k]); return far ? far.r : Reflect.getOwnPropertyDescriptor(t, k); },
    getPrototypeOf() { return inner() ? Window.prototype : pass('getPrototypeOf', [])?.r ?? null; },
    setPrototypeOf(_, p) { return p === null; },
    preventExtensions() { return false; },
    defineProperty(_, k, d) { const own = inner(); if (!own) { const far = pass('defineProperty', [k, d]); if (far) return far.r; throw blocked(k); } Object.defineProperty(own, k, { ...d, configurable: true }); return true; },
    deleteProperty(_, k) { const own = inner(); if (!own) { const far = pass('deleteProperty', [k]); if (far) return far.r; throw blocked(k); } return delete own[k]; },
  });
  const blocked = (k) => dom(`Failed to read a named property '${String(k)}' from 'Window': Blocked a frame with origin "${myOrigin()}" from accessing a cross-origin frame.`, 'SecurityError');
  const go = (v) => { N.frameNav(to, absURL(v, 'assign')); };
  const loc = Object.create(null);
  Object.defineProperty(loc, 'href', { set: go, enumerable: true });
  loc.replace = function replace(url) { go(url); };
  const location = new Proxy(loc, {
    get(_, k) { if (k === 'replace') return loc.replace; if (k === 'then' || typeof k === 'symbol') return undefined; throw blocked(k); },
    set(_, k, v) { if (k !== 'href') throw blocked(k); go(v); return true; },
    getPrototypeOf() { return null; },
  });
  Object.assign(t, {
    window: win, self: win, frames: win, opener: null, length: 0, location,
    postMessage: function postMessage(message, targetOrigin, transfer) { postAcross(to, arguments); },
    focus() {}, blur() {}, close() {},
  });
  Object.defineProperty(t, 'closed', { get() { return !up && !to.isConnected; }, enumerable: true, configurable: true });
  Object.defineProperty(t, 'parent', { get() { return up ? (gl.top === win ? win : gl.top) : gl; }, enumerable: true, configurable: true });
  Object.defineProperty(t, 'top', { get() { return gl.top; }, enumerable: true, configurable: true });
  return win;
}

// window.open で開いたウィンドウ。別のタスクで動いてつながらないので、中が読み込まれたら閉じたものとして見せる
// （Cross-Origin-Opener-Policy で切り離されたときと同じ）。URL が空なら、location が決まってから開く
function popupWindow(referrer, waiting) {
  let closed = false;
  const opened = () => { waiting = false; setTimeout(() => { closed = true; }, 0); };
  const go = (v) => {
    const url = absURL(v, 'assign');
    if (waiting && !closed && N.openWindow(url, referrer, true)) opened();
  };
  const location = { get href() { return 'about:blank'; }, set href(v) { go(v); }, assign(v) { go(v); }, replace(v) { go(v); }, reload() {}, toString() { return 'about:blank'; } };
  const win = {
    get closed() { return closed; },
    get location() { return location; }, set location(v) { go(v); },
    document: document.implementation.createHTMLDocument(), name: '', opener: gl, length: 0,
    postMessage() {}, focus() {}, blur() {}, close() { closed = true; },
    [Symbol.toStringTag]: 'Window',
  };
  win.window = win.self = win.frames = win.parent = win.top = win;
  if (!waiting) opened();
  return win;
}
// window.open の features のうち、使うもの
function openFeatures(text) {
  const on = new Set();
  for (const [, name, value] of text.matchAll(/([^\s=,]+)\s*(?:=\s*([^\s=,]*))?/g)) {
    const yes = value === undefined || value === '' || /^(yes|true)$/i.test(value) || !!parseInt(value, 10);
    on[yes ? 'add' : 'delete'](name.toLowerCase());
  }
  return on;
}
function openWindow(url, target, features) {
  const href = url === '' ? '' : N.urlParse(url, N.urlParse(curURL()));
  if (href === undefined) throw dom(`Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '${url}'.`, 'SyntaxError');
  const on = openFeatures(features);
  const referrer = !on.has('noreferrer'), alone = !referrer || on.has('noopener');
  const name = target.toLowerCase();
  const inner = frameParent !== null;
  let win;
  if (name === '_self' || !inner && (name === '_parent' || name === '_top')) {
    win = gl;
    if (href) navigateTo(href, false);
  } else if (name === '_parent' || name === '_top') {
    win = name === '_top' ? gl.top : frameParent;
    if (href) N.frameNav(name === '_top' ? 2 : 1, href);
  } else {
    const frame = name === '' || name === '_blank' ? undefined : N.frameNamed(target);
    if (frame) {
      win = frame.contentWindow;
      if (href) N.frameNav(frame, href);
    } else {
      const waiting = href === '' || href.startsWith('about:blank');
      if (!N.openWindow(waiting ? '' : href, referrer, false)) return null;
      win = alone ? null : popupWindow(referrer, waiting);
    }
  }
  return alone ? null : win;
}

if (N.hasFrames()) {
  const p = HTMLIFrameElement.prototype;
  Object.defineProperty(p, 'contentWindow', {
    get() {
      if (!this.isConnected) return null;
      let w = kFrame.get(this);
      if (!w) kFrame.set(this, w = windowProxy(this, false));
      return w;
    },
    enumerable: true, configurable: true,
  });
  Object.defineProperty(p, 'contentDocument', { get() { return this.isConnected && (N.frameBlank(this) || N.framePeer(this)) ? this.contentWindow.document : null; }, enumerable: true, configurable: true });
  Object.defineProperty(gl, 'length', { get() { return N.frameAt(-1); }, set(v) { Object.defineProperty(gl, 'length', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true });
}
if (typeof document === 'object') Object.defineProperty(gl, 'frameElement', { get() { const link = frameParent && linkOf(1); return link ? unpack(link, ask(link, 'element', [6])) : null; }, enumerable: true, configurable: true });
let frameParent = null, frameReferrer = '', frameOrigins = [];
N.setFrameHook((what, a, b, c, d, e) => {
  if (what === 0) {
    frameReferrer = a;
    gl.name = b;
    frameOrigins = c.split('\n');
    frameParent = windowProxy(1, true);
    const top = frameOrigins.length > 1 ? windowProxy(2, true) : frameParent;
    Object.defineProperty(gl, 'parent', { value: frameParent, writable: true, enumerable: true, configurable: true });
    Object.defineProperty(gl, 'top', { value: top, enumerable: true });
    return;
  }
  if (what === 2) return serve(a, b);
  // a 出した所（iframe か 1 = 親）、b 値、c 出どころ、e ポート
  if (e) {
    const port = farPorts.get(e);
    if (port) { const [data, ports] = unpackValue(b, a); portEnqueue(port, data, ports); }
    return;
  }
  const [data, ports] = unpackValue(b, a);
  window.dispatchEvent(msgEvent(data, c, a === 1 ? frameParent : a === null ? null : a.contentWindow, ports));
});
