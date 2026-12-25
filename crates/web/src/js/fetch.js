// AbortController / AbortSignal / Headers / FormData / Request / Response / fetch
const kAb = Symbol('aborted'), kReason = Symbol('reason');
const kAlgs = Symbol('algs'), kDeps = Symbol('deps'), kSrcs = Symbol('srcs');
class AbortSignal extends EventTarget {
  constructor(t) { if (t !== tok) illegal(); super(); this[kAb] = false; this[kReason] = undefined; this[kAlgs] = null; this[kDeps] = null; this[kSrcs] = null; }
  get aborted() { return this[kAb]; }
  get reason() { return this[kReason]; }
  throwIfAborted() { if (this[kAb]) throw this[kReason]; }
  static abort(reason = undefined) {
    const s = new AbortSignal(tok);
    s[kAb] = true;
    s[kReason] = reason === undefined ? dom('signal is aborted without reason', 'AbortError') : reason;
    return s;
  }
  static timeout(ms) {
    ms = Number(ms);
    if (!(ms >= 0 && ms <= 18446744073709551615)) throw new TypeError("Failed to execute 'timeout' on 'AbortSignal': The provided value is not of type 'unsigned long long'.");
    const s = new AbortSignal(tok);
    setTimeout(() => doAbort(s, dom('signal timed out', 'TimeoutError')), ms);
    return s;
  }
  static any(signals) {
    const list = [...signals];
    for (const x of list) if (!(x instanceof AbortSignal)) throw new TypeError("Failed to execute 'any' on 'AbortSignal': The provided value is not of type 'AbortSignal'.");
    const s = new AbortSignal(tok);
    for (const x of list) if (x[kAb]) { s[kAb] = true; s[kReason] = x[kReason]; return s; }
    const srcs = new Set();
    for (const x of list) { if (x[kSrcs]) for (const y of x[kSrcs]) srcs.add(y); else srcs.add(x); }
    s[kSrcs] = srcs;
    for (const y of srcs) (y[kDeps] || (y[kDeps] = [])).push(s);
    return s;
  }
}
onProps(AbortSignal.prototype, ['abort']);
Object.defineProperty(AbortSignal.prototype, Symbol.toStringTag, { value: 'AbortSignal', configurable: true });
function abortSteps(s) {
  if (s[kAlgs]) { const l = [...s[kAlgs]]; s[kAlgs].clear(); for (const f of l) f(); }
  fire(s, 'abort');
}
function doAbort(s, reason) {
  if (s[kAb]) return;
  reason = reason === undefined ? dom('signal is aborted without reason', 'AbortError') : reason;
  s[kAb] = true;
  s[kReason] = reason;
  const rest = [];
  if (s[kDeps]) for (const d of s[kDeps]) if (!d[kAb]) { d[kAb] = true; d[kReason] = reason; rest.push(d); }
  abortSteps(s);
  for (const d of rest) abortSteps(d);
}
// 中断されたとき、イベントより先に走らせるアルゴリズム
function addAbortAlg(s, f) { (s[kAlgs] || (s[kAlgs] = new Set())).add(f); }
function removeAbortAlg(s, f) { if (s[kAlgs]) s[kAlgs].delete(f); }
const kSig = Symbol('signal');
class AbortController {
  constructor() { this[kSig] = new AbortSignal(tok); }
  get signal() { return this[kSig]; }
  abort(reason = undefined) { doAbort(this[kSig], reason); }
}
Object.defineProperty(AbortController.prototype, Symbol.toStringTag, { value: 'AbortController', configurable: true });
defG('AbortSignal', AbortSignal);
defG('AbortController', AbortController);

// ---- Headers ----
const kHL = Symbol('list'), kGuard = Symbol('guard');
const tokenRe = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const normVal = (v) => String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, '');
function hdrName(fn, name) {
  name = String(name);
  if (!tokenRe.test(name)) throw new TypeError(`Failed to execute '${fn}' on 'Headers': Invalid name`);
  return name.toLowerCase();
}
function hdrValue(fn, v) {
  v = normVal(v);
  if (/[\0\r\n]/.test(v)) throw new TypeError(`Failed to execute '${fn}' on 'Headers': Invalid value`);
  return v;
}
class Headers {
  constructor(init = undefined) {
    this[kHL] = [];
    this[kGuard] = null;
    if (init === undefined) return;
    if (init === null || typeof init !== 'object' && typeof init !== 'function') throw new TypeError("Failed to construct 'Headers': The provided value is not of type '(record<ByteString, ByteString> or sequence<sequence<ByteString>>)'.");
    if (init instanceof Headers) { for (const p of init[kHL]) this[kHL].push([p[0], p[1]]); }
    else if (typeof init[Symbol.iterator] === 'function') {
      for (const pair of init) {
        const p = [...pair];
        if (p.length !== 2) throw new TypeError("Failed to construct 'Headers': Invalid value");
        this.append(p[0], p[1]);
      }
    } else {
      for (const k of Reflect.ownKeys(init)) {
        if (typeof k !== 'string') continue;
        const d = Object.getOwnPropertyDescriptor(init, k);
        if (d && d.enumerable) this.append(k, init[k]);
      }
    }
  }
  append(name, value) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'append' on 'Headers': 2 arguments required, but only ${arguments.length} present.`);
    const n = hdrName('append', name), v = hdrValue('append', value);
    if (this[kGuard] === 'immutable') throw new TypeError("Failed to execute 'append' on 'Headers': Headers are immutable");
    if (this[kGuard] === 'request-no-cors') {
      const cur = this.get(n);
      if (!noCorsSafelisted(n, cur === null ? v : cur + ', ' + v)) return;
    }
    this[kHL].push([n, v]);
  }
  delete(name) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'delete' on 'Headers': 1 argument required, but only 0 present.");
    const n = hdrName('delete', name);
    if (this[kGuard] === 'immutable') throw new TypeError("Failed to execute 'delete' on 'Headers': Headers are immutable");
    if (this[kGuard] === 'request-no-cors' && NO_CORS_NAMES.indexOf(n) < 0 && n !== 'range') return;
    this[kHL] = this[kHL].filter((p) => p[0] !== n);
  }
  get(name) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'get' on 'Headers': 1 argument required, but only 0 present.");
    const n = hdrName('get', name);
    let r = null;
    for (const p of this[kHL]) if (p[0] === n) r = r === null ? p[1] : r + ', ' + p[1];
    return r;
  }
  getSetCookie() { const r = []; for (const p of this[kHL]) if (p[0] === 'set-cookie') r.push(p[1]); return r; }
  has(name) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'has' on 'Headers': 1 argument required, but only 0 present.");
    const n = hdrName('has', name);
    return this[kHL].some((p) => p[0] === n);
  }
  set(name, value) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'set' on 'Headers': 2 arguments required, but only ${arguments.length} present.`);
    const n = hdrName('set', name), v = hdrValue('set', value);
    if (this[kGuard] === 'immutable') throw new TypeError("Failed to execute 'set' on 'Headers': Headers are immutable");
    if (this[kGuard] === 'request-no-cors' && !noCorsSafelisted(n, v)) return;
    const r = [];
    let done = false;
    for (const p of this[kHL]) {
      if (p[0] === n) { if (!done) { done = true; r.push([n, v]); } } else r.push(p);
    }
    if (!done) r.push([n, v]);
    this[kHL] = r;
  }
  forEach(cb, thisArg = undefined) {
    if (typeof cb !== 'function') throw new TypeError("Failed to execute 'forEach' on 'Headers': The callback provided as parameter 1 is not a function.");
    for (const [k, v] of this.entries()) cb.call(thisArg, v, k, this);
  }
  *entries() {
    const l = this[kHL];
    const names = [...new Set(l.map((p) => p[0]))].sort();
    for (const n of names) {
      if (n === 'set-cookie') { for (const p of l) if (p[0] === n) yield [n, p[1]]; }
      else { let r = null; for (const p of l) if (p[0] === n) r = r === null ? p[1] : r + ', ' + p[1]; yield [n, r]; }
    }
  }
  *keys() { for (const e of this.entries()) yield e[0]; }
  *values() { for (const e of this.entries()) yield e[1]; }
}
Headers.prototype[Symbol.iterator] = Headers.prototype.entries;
Object.defineProperty(Headers.prototype, Symbol.iterator, { enumerable: false });
Object.defineProperty(Headers.prototype, Symbol.toStringTag, { value: 'Headers', configurable: true });
defG('Headers', Headers);
const flatHeaders = (h) => { const r = []; for (const p of h[kHL]) r.push(p[0], p[1]); return r; };

// ---- FormData ----
const kFL = Symbol('fd');
function fdValue(fn, name, value, filename) {
  name = String(name);
  if (value instanceof Blob) {
    if (!(value instanceof File) || filename !== undefined) value = new File([value], filename !== undefined ? String(filename) : 'blob', { type: value.type });
    return [name, value];
  }
  return [name, String(value)];
}
class FormData {
  constructor(form = undefined) { this[kFL] = []; }
  append(name, value, filename = undefined) { if (arguments.length < 2) throw new TypeError(`Failed to execute 'append' on 'FormData': 2 arguments required, but only ${arguments.length} present.`); this[kFL].push(fdValue('append', name, value, filename)); }
  delete(name) { name = String(name); this[kFL] = this[kFL].filter((p) => p[0] !== name); }
  get(name) { name = String(name); for (const p of this[kFL]) if (p[0] === name) return p[1]; return null; }
  getAll(name) { name = String(name); const r = []; for (const p of this[kFL]) if (p[0] === name) r.push(p[1]); return r; }
  has(name) { name = String(name); return this[kFL].some((p) => p[0] === name); }
  set(name, value, filename = undefined) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'set' on 'FormData': 2 arguments required, but only ${arguments.length} present.`);
    const e = fdValue('set', name, value, filename);
    const r = [];
    let done = false;
    for (const p of this[kFL]) { if (p[0] === e[0]) { if (!done) { done = true; r.push(e); } } else r.push(p); }
    if (!done) r.push(e);
    this[kFL] = r;
  }
  forEach(cb, thisArg = undefined) { for (const p of [...this[kFL]]) cb.call(thisArg, p[1], p[0], this); }
  *entries() { for (const p of this[kFL]) yield [p[0], p[1]]; }
  *keys() { for (const p of this[kFL]) yield p[0]; }
  *values() { for (const p of this[kFL]) yield p[1]; }
}
FormData.prototype[Symbol.iterator] = FormData.prototype.entries;
Object.defineProperty(FormData.prototype, Symbol.iterator, { enumerable: false });
Object.defineProperty(FormData.prototype, Symbol.toStringTag, { value: 'FormData', configurable: true });
defG('FormData', FormData);
function multipart(fd) {
  const r = new Uint8Array(12); N.random(r);
  const boundary = '----WebKitFormBoundary' + [...r].map((x) => 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'[x % 62]).join('');
  const esc = (s) => s.replace(/\r/g, '%0D').replace(/\n/g, '%0A').replace(/"/g, '%22');
  const parts = [];
  for (const [k, v] of fd[kFL]) {
    if (typeof v === 'string') parts.push(`--${boundary}\r\nContent-Disposition: form-data; name="${esc(k)}"\r\n\r\n${v.replace(/\r\n|\r|\n/g, '\r\n')}\r\n`);
    else { parts.push(`--${boundary}\r\nContent-Disposition: form-data; name="${esc(k)}"; filename="${esc(v.name)}"\r\nContent-Type: ${v.type || 'application/octet-stream'}\r\n\r\n`, v, '\r\n'); }
  }
  parts.push(`--${boundary}--\r\n`);
  return { bytes: blobBytes(parts), type: 'multipart/form-data; boundary=' + boundary };
}

// ---- Body ----
const kB = Symbol('body');
function newBody(u8) { return { chunks: u8 && u8.length ? [u8] : [], done: true, err: undefined, waiters: [], stream: null, ctl: null, used: false, clones: null, root: null, canceled: false, cancelDone: null, onCancel: null, len: 0, sink: null, fill: 0 }; }
function newStreamingBody() { const b = newBody(null); b.done = false; return b; }
// 本文を最初から 1 つの Uint8Array に入れる上限（Content-Length がこれより大きければ塊のまま持つ）
const BODY_PREALLOC = 64 << 20;
function bodyPush(b, u8) {
  if (b.ctl) { try { b.ctl.enqueue(u8); } catch (e) {} }
  else if (b.sink) {
    if (b.fill + u8.length > b.sink.length) {
      const n = new Uint8Array(Math.max(b.sink.length * 2, b.fill + u8.length));
      n.set(b.sink.subarray(0, b.fill));
      b.sink = n;
    }
    b.sink.set(u8, b.fill);
    b.fill += u8.length;
  } else if (!b.canceled) b.chunks.push(u8);
  if (b.clones) for (const c of b.clones) bodyPush(c, u8);
}
// 全部を読む人が決まったら、Content-Length の大きさの入れ物に直接ためる
function bodySink(b) {
  if (b.sink || b.ctl || !(b.len > 0 && b.len <= BODY_PREALLOC)) return;
  b.sink = new Uint8Array(b.len); b.fill = 0;
  const c = b.chunks; b.chunks = [];
  for (const x of c) bodyPush(b, x);
}
function bodyTake(b) {
  if (b.sink) { const u = b.fill === b.sink.length ? b.sink : b.sink.subarray(0, b.fill); b.sink = null; return u; }
  const c = b.chunks; b.chunks = [];
  return c.length ? concatU8(c) : new Uint8Array(0);
}
function bodyDone(b) {
  if (b.done) return;
  b.done = true;
  if (b.ctl) { try { b.ctl.close(); } catch (e) {} b.ctl = null; }
  const w = b.waiters; b.waiters = [];
  for (const f of w) f();
  if (b.clones) for (const c of b.clones) bodyDone(c);
  if (b.cancelDone) b.cancelDone.res();
}
// clone() で分けた本文は、全部が取り消されたときに通信を止める
function bodyCancel(b, reason) {
  b.ctl = null; b.canceled = true;
  const root = b.root || b;
  if (!root.cancelDone) root.cancelDone = defer();
  if (root.canceled && (!root.clones || root.clones.every((c) => c.canceled))) {
    if (root.onCancel) root.onCancel(reason);
    root.cancelDone.res();
  } else if (b.done) root.cancelDone.res();
  return root.cancelDone.p;
}
function bodyFail(b, e) {
  if (b.done) return;
  b.err = e; b.done = true;
  if (b.ctl) { try { b.ctl.error(e); } catch (x) {} b.ctl = null; }
  const w = b.waiters; b.waiters = [];
  for (const f of w) f();
  if (b.clones) for (const c of b.clones) bodyFail(c, e);
  if (b.cancelDone) b.cancelDone.res();
}
function bodyStream(b) {
  if (!b.stream) {
    if (b.used) {
      // text() などで読み始めたあと: 読み終えたストリームとして見せる
      b.stream = new ReadableStream({ start(c) { c.close(); } });
      b.stream[kS].disturbed = true;
      return b.stream;
    }
    b.stream = new ReadableStream({
      start(c) {
        for (const x of b.chunks) c.enqueue(x);
        b.chunks = [];
        if (b.err !== undefined) c.error(b.err); else if (b.done) c.close(); else b.ctl = c;
      },
      cancel(reason) { return bodyCancel(b, reason); },
    });
  }
  return b.stream;
}
function extractBody(init) {
  if (init === null || init === undefined) return null;
  if (typeof init === 'string') return { u8: N.utf8enc(init), type: 'text/plain;charset=UTF-8' };
  if (init instanceof URLSearchParams) return { u8: N.utf8enc(init.toString()), type: 'application/x-www-form-urlencoded;charset=UTF-8' };
  if (init instanceof Blob) return { u8: init[kBytes], type: init.type || null };
  if (isBuf(init)) return { u8: new Uint8Array(u8of(init)), type: null };
  if (init instanceof FormData) { const m = multipart(init); return { u8: m.bytes, type: m.type }; }
  if (init instanceof ReadableStream) return { stream: init, type: null };
  return { u8: N.utf8enc(String(init)), type: 'text/plain;charset=UTF-8' };
}
function bodyFromExtract(x) {
  if (!x) return null;
  if (x.stream) { const b = newBody(null); b.done = false; b.stream = x.stream; return b; }
  return newBody(x.u8);
}
const bodyUsed = (b) => !!b && (b.used || (b.stream !== null && b.stream[kS].disturbed === true));
function consume(self, fn, cls) {
  const b = self[kB];
  if (!b) return Promise.resolve(new Uint8Array(0));
  if (bodyUsed(b)) return Promise.reject(new TypeError(`Failed to execute '${fn}' on '${cls}': body stream already read`));
  if (b.stream && b.stream.locked) return Promise.reject(new TypeError(`Failed to execute '${fn}' on '${cls}': body stream is locked`));
  b.used = true;
  if (b.stream) {
    const rd = b.stream.getReader();
    const out = [];
    const loop = () => rd.read().then((x) => {
      if (x.done) return out.length ? concatU8(out) : new Uint8Array(0);
      if (!(x.value instanceof Uint8Array)) throw new TypeError('Received non-Uint8Array chunk');
      out.push(x.value);
      return loop();
    });
    return loop();
  }
  return new Promise((res, rej) => {
    const fin = () => { if (b.err !== undefined) { b.sink = null; b.chunks = []; rej(b.err); } else res(bodyTake(b)); };
    if (b.done) fin(); else { bodySink(b); b.waiters.push(fin); }
  });
}
function parseForm(u8, type) {
  const fd = new FormData();
  if (/^application\/x-www-form-urlencoded/i.test(type || '')) {
    for (const [k, v] of new URLSearchParams(dec8.decode(u8))) fd.append(k, v);
    return fd;
  }
  throw new TypeError('Failed to fetch');
}
function bodyMixin(proto, cls, getType) {
  const def = (n, f) => Object.defineProperty(proto, n, { value: f, writable: true, configurable: true, enumerable: true });
  def('arrayBuffer', function arrayBuffer() { return consume(this, 'arrayBuffer', cls).then((u) => u.byteOffset === 0 && u.byteLength === u.buffer.byteLength ? u.buffer : u.slice().buffer); });
  def('bytes', function bytes() { return consume(this, 'bytes', cls); });
  def('text', function text() { return consume(this, 'text', cls).then((u) => dec8.decode(u)); });
  def('json', function json() { return consume(this, 'json', cls).then((u) => JSON.parse(dec8.decode(u))); });
  def('blob', function blob() { const t = getType(this); return consume(this, 'blob', cls).then((u) => mkBlob(u, normType(t || ''))); });
  def('formData', function formData() { const t = getType(this); return consume(this, 'formData', cls).then((u) => parseForm(u, t)); });
  Object.defineProperty(proto, 'body', { enumerable: true, configurable: true, get() { const b = this[kB]; return b ? bodyStream(b) : null; } });
  Object.defineProperty(proto, 'bodyUsed', { enumerable: true, configurable: true, get() { return bodyUsed(this[kB]); } });
}
function cloneBody(b) {
  if (!b) return null;
  if (bodyUsed(b) || b.stream) {
    if (b.stream && !bodyUsed(b) && !b.stream.locked) {
      const [a, c] = teeStream(b.stream, true);
      b.stream = a;
      const n = newBody(null); n.done = false; n.stream = c;
      return n;
    }
    throw new TypeError("Failed to execute 'clone': Response body is already used");
  }
  const n = newBody(null);
  n.chunks = b.chunks.slice(); n.done = b.done; n.err = b.err;
  if (!b.done) { n.root = b.root || b; (n.root.clones || (n.root.clones = [])).push(n); }
  return n;
}

// ---- Request ----
const kReq = Symbol('req');
const REQ_PARAMS = ['mode', 'credentials', 'cache', 'redirect', 'referrer', 'referrerPolicy', 'integrity', 'keepalive', 'duplex'];
function resolveURL(s, who) {
  const base = N.urlParse(N.getUrl());
  const h = N.urlParse(s, base) ?? N.urlParse(s);
  if (h === undefined) throw new TypeError(`Failed to construct '${who}': Failed to parse URL from ${s}`);
  return h;
}
const kDest = Symbol('destination'); // init に入れると、その用途の取得になる（<img> など）
const kSealed = Symbol('sealed');    // 別のサイトの中身。スクリプトには読めない（net.rs の seal）
const REQ_ENUMS = {
  mode: ['cors', 'no-cors', 'same-origin', 'navigate'], credentials: ['omit', 'same-origin', 'include'], redirect: ['follow', 'error', 'manual'],
  cache: ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached'], duplex: ['half'],
  referrerPolicy: ['', 'no-referrer', 'no-referrer-when-downgrade', 'same-origin', 'origin', 'strict-origin', 'origin-when-cross-origin', 'strict-origin-when-cross-origin', 'unsafe-url'],
};
// CORS-safelisted なもの（Headers の guard "request-no-cors" が使う。通信を許すかの判断は net.rs）
const corsSafeMethod = (m) => m === 'GET' || m === 'HEAD' || m === 'POST';
// CORS-unsafe request-header byte
const corsUnsafeByte = /[\x00-\x08\x0a-\x1f"():<>?@[\\\]{}\x7f]/;
const MIME_ESSENCE = /^\s*([!#$%&'*+\-.^_`|~0-9A-Za-z]+\/[!#$%&'*+\-.^_`|~0-9A-Za-z]+)\s*(;|$)/;
function corsSafelistedHeader(name, value) {
  if (value.length > 128) return false;
  switch (name) {
    case 'accept': return !corsUnsafeByte.test(value);
    case 'accept-language': case 'content-language': return /^[0-9A-Za-z *,\-.;=]*$/.test(value);
    case 'content-type': {
      if (corsUnsafeByte.test(value)) return false;
      const m = MIME_ESSENCE.exec(value);
      return !!m && ['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'].indexOf(m[1].toLowerCase()) >= 0;
    }
    case 'range': return /^bytes=\d+-\d*$/.test(value);
    default: return false;
  }
}
const NO_CORS_NAMES = ['accept', 'accept-language', 'content-language', 'content-type'];
const noCorsSafelisted = (name, value) => NO_CORS_NAMES.indexOf(name) >= 0 && corsSafelistedHeader(name, value);
class Request {
  constructor(input, init = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Request': 1 argument required, but only 0 present.");
    init = init || {};
    const r = { url: '', method: 'GET', headers: null, signal: null, mode: 'cors', credentials: 'same-origin', cache: 'default', redirect: 'follow', referrer: 'about:client', referrerPolicy: '', integrity: '', keepalive: false, duplex: 'half', dest: init[kDest] || 'empty' };
    let body = null;
    if (input instanceof Request) {
      const s = input[kReq];
      Object.assign(r, s);
      r.headers = new Headers(s.headers);
      body = input[kB];
      if (body && bodyUsed(body)) throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used.");
    } else {
      r.url = resolveURL(String(input), 'Request');
      r.headers = new Headers();
      if (r.url.startsWith('blob:')) r.blobEntry = blobURLs.get(r.url.replace(/#.*/s, ''));
    }
    if (init.method !== undefined) {
      let m = String(init.method);
      if (!tokenRe.test(m)) throw new TypeError(`Failed to construct 'Request': '${m}' is not a valid HTTP method.`);
      const u = m.toUpperCase();
      if (u === 'CONNECT' || u === 'TRACE' || u === 'TRACK') throw new TypeError(`Failed to construct 'Request': '${m}' HTTP method is unsupported.`);
      r.method = ['DELETE', 'GET', 'HEAD', 'OPTIONS', 'POST', 'PUT'].indexOf(u) >= 0 ? u : m;
    }
    for (const k of REQ_PARAMS) {
      const v = init[k];
      if (v === undefined || v === null) continue;
      r[k] = k === 'keepalive' ? !!v : String(v);
      if (REQ_ENUMS[k] && !REQ_ENUMS[k].includes(r[k])) throw new TypeError(`Failed to construct 'Request': Failed to read the '${k}' property from 'RequestInit': The provided value '${r[k]}' is not a valid enum value.`);
    }
    if (r.mode === 'navigate') throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a RequestInit whose mode member is set as 'navigate'.");
    if (r.cache === 'only-if-cached' && r.mode !== 'same-origin') throw new TypeError("Failed to construct 'Request': 'only-if-cached' can be set only with 'same-origin' mode");
    if (init.signal !== undefined && init.signal !== null) {
      if (!(init.signal instanceof AbortSignal)) throw new TypeError("Failed to construct 'Request': Failed to read the 'signal' property from 'RequestInit': Failed to convert value to 'AbortSignal'.");
      r.signal = init.signal;
    }
    if (init.headers !== undefined) r.headers = new Headers(init.headers);
    if (r.mode === 'no-cors') {
      if (!corsSafeMethod(r.method)) throw new TypeError(`Failed to construct 'Request': '${r.method}' is unsupported in no-cors mode.`);
      if (r.integrity !== '') throw new TypeError("Failed to construct 'Request': The integrity attribute is unsupported in no-cors mode.");
      const old = r.headers[kHL];
      r.headers = new Headers();
      r.headers[kGuard] = 'request-no-cors';
      for (const p of old) r.headers.append(p[0], p[1]);
    }
    if (init.body !== undefined && init.body !== null) {
      if (r.method === 'GET' || r.method === 'HEAD') throw new TypeError("Failed to construct 'Request': Request with GET/HEAD method cannot have body.");
      const x = extractBody(init.body);
      body = bodyFromExtract(x);
      if (x.type && !r.headers.has('content-type')) r.headers.append('content-type', x.type);
    } else if (body) {
      if (r.method === 'GET' || r.method === 'HEAD') throw new TypeError("Failed to construct 'Request': Request with GET/HEAD method cannot have body.");
      // 中身は新しい Request に移し、元の Request は使用済みにする
      const nb = newBody(null);
      nb.chunks = body.chunks; nb.done = body.done; nb.err = body.err; nb.stream = body.stream;
      body.chunks = []; body.used = true;
      body = nb;
    }
    this[kReq] = r;
    this[kB] = body;
  }
  get url() { return this[kReq].url; }
  get method() { return this[kReq].method; }
  get headers() { return this[kReq].headers; }
  get signal() { const r = this[kReq]; return r.signal || (r.signal = new AbortSignal(tok)); }
  get destination() { return ''; }
  clone() {
    const c = Object.create(Request.prototype);
    c[kReq] = Object.assign({}, this[kReq]);
    c[kReq].headers = new Headers(this[kReq].headers);
    c[kReq].headers[kGuard] = this[kReq].headers[kGuard];
    c[kB] = cloneBody(this[kB]);
    return c;
  }
}
for (const k of REQ_PARAMS) Object.defineProperty(Request.prototype, k, { enumerable: true, configurable: true, get() { return this[kReq][k]; } });
bodyMixin(Request.prototype, 'Request', (r) => r[kReq].headers.get('content-type'));
Object.defineProperty(Request.prototype, Symbol.toStringTag, { value: 'Request', configurable: true });
defG('Request', Request);

// ---- Response ----
const kRes = Symbol('res');
const NULL_BODY = [101, 103, 204, 205, 304];
class Response {
  constructor(body = null, init = undefined) {
    init = init || {};
    const status = init.status === undefined ? 200 : Number(init.status);
    if (!(status >= 200 && status <= 599) || status !== Math.floor(status)) throw new RangeError(`Failed to construct 'Response': The status provided (${init.status}) is outside the range [200, 599].`);
    const statusText = init.statusText === undefined ? '' : String(init.statusText);
    const h = new Headers(init.headers);
    let b = null;
    if (body !== null && body !== undefined) {
      if (NULL_BODY.indexOf(status) >= 0) throw new TypeError('Failed to construct \'Response\': Response with null body status cannot have body');
      const x = extractBody(body);
      b = bodyFromExtract(x);
      if (x.type && !h.has('content-type')) h.append('content-type', x.type);
    }
    this[kRes] = { type: 'default', url: '', status, statusText, headers: h, redirected: false };
    this[kB] = b;
  }
  get type() { return this[kRes].type; }
  get url() { return this[kRes].url.replace(/#.*$/s, ''); }
  get redirected() { return this[kRes].redirected; }
  get status() { return this[kRes].status; }
  get ok() { const s = this[kRes].status; return s >= 200 && s <= 299; }
  get statusText() { return this[kRes].statusText; }
  get headers() { return this[kRes].headers; }
  clone() {
    if (bodyUsed(this[kB])) throw new TypeError("Failed to execute 'clone' on 'Response': Response body is already used");
    const c = Object.create(Response.prototype);
    const s = this[kRes];
    c[kRes] = { type: s.type, url: s.url, status: s.status, statusText: s.statusText, headers: new Headers(s.headers), redirected: s.redirected };
    c[kRes].headers[kGuard] = s.headers[kGuard];
    c[kB] = cloneBody(this[kB]);
    return c;
  }
  static error() { const r = new Response(null, { status: 200 }); r[kRes].type = 'error'; r[kRes].status = 0; return r; }
  static json(data, init = undefined) {
    const s = JSON.stringify(data);
    if (s === undefined) throw new TypeError("Failed to execute 'json' on 'Response': The data is not JSON serializable");
    const r = new Response(s, init);
    r[kRes].headers.set('content-type', 'application/json');
    return r;
  }
  static redirect(url, status = 302) {
    const u = N.urlParse(String(url), N.urlParse(N.getUrl())) ?? N.urlParse(String(url));
    if (u === undefined) throw new TypeError(`Failed to execute 'redirect' on 'Response': Invalid URL`);
    if ([301, 302, 303, 307, 308].indexOf(status) < 0) throw new RangeError("Failed to execute 'redirect' on 'Response': Invalid status code");
    const r = new Response(null, { status, headers: { location: u } });
    return r;
  }
}
bodyMixin(Response.prototype, 'Response', (r) => r[kRes].headers.get('content-type'));
Object.defineProperty(Response.prototype, Symbol.toStringTag, { value: 'Response', configurable: true });
defG('Response', Response);
function mkResponse(status, statusText, headers, url, body, redirected, type = 'basic') {
  const r = Object.create(Response.prototype);
  headers[kGuard] = 'immutable';
  r[kRes] = { type, url, status, statusText, headers, redirected };
  r[kB] = body;
  return r;
}

// ---- fetch ----
const pending = new Map();
let nextId = 1;
N.setDispatch((id, kind, a) => { const h = pending.get(id); if (h) h(kind, a); });
const CRED = { omit: 0, 'same-origin': 1, include: 2 };
const REDIR = { follow: 0, error: 1, manual: 2 };
// 応答の配列の 4 つめ（net.rs の Tainting）
const RES_TYPE = ['basic', 'cors', 'opaque', 'opaqueredirect'];
// 応答の配列 [status, text, url, 種類, k, v, ...] のヘッダーを Headers に。見せないものは net.rs が除いてある
function netHeaders(a) {
  const h = new Headers();
  for (let i = 4; i + 1 < a.length; i += 2) {
    try { h.append(a[i].toLowerCase(), a[i + 1]); } catch (e) {}
  }
  return h;
}
const NULLBODY_STATUS = (m, s) => m === 'HEAD' || NULL_BODY.indexOf(s) >= 0;
// data: / blob: の応答（{ u8, type }。なければ null）
function localResponse(url, entry, method) {
  if (/^data:/i.test(url)) {
    const s = url.replace(/#.*/s, '');
    const i = s.indexOf(',');
    if (i < 0) return null;
    let meta = s.slice(5, i).trim();
    let u8 = N.pctdec(s.slice(i + 1));
    const m = /;\s*base64$/i.exec(meta);
    if (m) {
      meta = meta.slice(0, m.index);
      u8 = N.b64dec(N.latin1(u8));
      if (u8 === undefined) return null;
    }
    if (meta.startsWith(';')) meta = 'text/plain' + meta;
    if (!/^[^\s\/;]+\/[^\s\/;]+/.test(meta)) meta = 'text/plain;charset=US-ASCII';
    return { u8, type: meta };
  }
  if (url.startsWith('blob:')) {
    // Blob URL は GET だけ。リクエストを作った時点で見つけた Blob を使う（その後 revoke されても読める）
    if (method !== 'GET') return { fail: true };
    if (entry instanceof Blob) return { u8: entry[kBytes], type: entry.type, blob: true };
    return { fail: true };
  }
  return null;
}
// リクエストに入れられないヘッダー（アプリに渡す前にも net.rs が除く）
const FORBID_REQ = /^(accept-charset|accept-encoding|access-control-request-headers|access-control-request-method|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|referer|set-cookie|te|trailer|transfer-encoding|upgrade|via|proxy-.*|sec-.*)$/;
function fetch(input, init = undefined) {
  return new Promise((resolve, reject) => {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'fetch' on 'Window': 1 argument required, but only 0 present.");
    let req;
    try { req = new Request(input, init); } catch (e) { reject(e instanceof TypeError ? new TypeError(e.message.replace("Failed to construct 'Request'", "Failed to execute 'fetch' on 'Window'")) : e); return; }
    const r = req[kReq];
    const sig = r.signal;
    if (sig && sig.aborted) { reject(sig.reason); return; }
    const url = r.url;
    const loc = localResponse(url, r.blobEntry, r.method);
    if (loc && loc.fail) { reject(new TypeError('Failed to fetch')); return; }
    if (loc) {
      const hd = new Headers(loc.blob ? [['content-length', String(loc.u8.length)], ['content-type', loc.type]] : [['content-type', loc.type]]);
      // integrity は中身を確かめてから渡す
      if (r.integrity !== '' && !N.integrityOk(r.integrity, loc.u8)) { reject(new TypeError('Failed to fetch')); return; }
      resolve(mkResponse(200, 'OK', hd, url, newBody(loc.u8), false));
      return;
    }
    if (!/^https?:/i.test(url)) { reject(new TypeError('Failed to fetch')); return; }
    const start = (bytes) => {
      if (sig && sig.aborted) { reject(sig.reason); return; }
      const id = nextId++;
      let body = null, got = false, held = null, sealed = null;
      const onabort = () => {
        pending.delete(id);
        N.netAbort(id);
        if (body && !held) bodyFail(body, sig.reason); else reject(sig.reason);
      };
      if (sig) sig.addEventListener('abort', onabort, { once: true });
      const end = () => { pending.delete(id); if (sig) sig.removeEventListener('abort', onabort); };
      const t0 = performance.now();
      let rstatus = 0, rsize = 0;
      pending.set(id, (kind, a) => {
        if (kind === 0) {
          got = true;
          rstatus = a[0];
          const status = a[0], type = RES_TYPE[a[3] & 3], redirected = (a[3] & 4) !== 0;
          if (type === 'opaque' || type === 'opaqueredirect') {
            const res = mkResponse(0, '', new Headers(), a[2], null, false, type);
            // <img> などは、読めない形の中身が届いてから
            if (r.dest === 'empty') resolve(res); else held = res;
            return;
          }
          body = NULLBODY_STATUS(r.method, status) ? null : newStreamingBody();
          const hs = netHeaders(a);
          if (body) {
            body.onCancel = () => { end(); N.netAbort(id); };
            const cl = hs.get('content-length');
            if (cl !== null && /^\d+$/.test(cl)) body.len = Number(cl);
          }
          const res = mkResponse(status, a[1], hs, a[2], body, redirected, type);
          if (r.integrity !== '') { held = res; return; }
          if (!body) end();
          resolve(res);
        } else if (kind === 1) {
          if (held && !body) { sealed = a; return; }
          rsize += a.length;
          if (body) bodyPush(body, a);
        } else {
          end();
          if (a === undefined) perfResource(url, ({ image: 'img', script: 'script', style: 'css', font: 'css', video: 'video', audio: 'audio', track: 'track', iframe: 'iframe', frame: 'iframe', embed: 'embed', object: 'other' })[r.dest] || 'fetch', t0, performance.now(), rstatus, rsize);
          if (a !== undefined) { if (!got) reject(new TypeError('Failed to fetch')); else if (body) bodyFail(body, new TypeError('network error')); }
          else if (body) bodyDone(body);
          if (held && a !== undefined) reject(new TypeError('Failed to fetch'));
          else if (held) {
            if (r.integrity !== '' && !N.integrityOk(r.integrity, body ? concatU8(body.chunks) : new Uint8Array(0))) { reject(new TypeError('Failed to fetch')); return; }
            held[kSealed] = sealed;
            resolve(held);
          }
        }
      });
      const hs = flatHeaders(r.headers).filter((v, i, a) => !FORBID_REQ.test(i % 2 ? a[i - 1] : v));
      N.netFetch(id, r.method, url, hs, bytes, CRED[r.credentials] ?? 1, REDIR[r.redirect] ?? 0, false, r.mode, r.dest, r.referrer === '' ? 'no-referrer' : r.referrerPolicy, false, undefined, true, false);
    };
    const b = req[kB];
    if (!b) start(undefined);
    else if (!b.stream) { b.used = true; start(b.chunks.length ? concatU8(b.chunks) : new Uint8Array(0)); }
    else consume(req, 'fetch', 'Window').then(start, reject);
  });
}
defG('fetch', fetch);
