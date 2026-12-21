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
function newBody(u8) { return { chunks: u8 && u8.length ? [u8] : [], done: true, err: undefined, waiters: [], stream: null, ctl: null, used: false, clones: null, onCancel: null, len: 0, sink: null, fill: 0 }; }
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
  } else b.chunks.push(u8);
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
}
function bodyFail(b, e) {
  if (b.done) return;
  b.err = e; b.done = true;
  if (b.ctl) { try { b.ctl.error(e); } catch (x) {} b.ctl = null; }
  const w = b.waiters; b.waiters = [];
  for (const f of w) f();
  if (b.clones) for (const c of b.clones) bodyFail(c, e);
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
      cancel(reason) { b.ctl = null; if (b.onCancel) b.onCancel(reason); },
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
      const [a, c] = b.stream.tee();
      b.stream = a;
      const n = newBody(null); n.done = false; n.stream = c;
      return n;
    }
    throw new TypeError("Failed to execute 'clone': Response body is already used");
  }
  const n = newBody(null);
  n.chunks = b.chunks.slice(); n.done = b.done; n.err = b.err;
  if (!b.done) (b.clones || (b.clones = [])).push(n);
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
    for (const k of REQ_PARAMS) if (init[k] !== undefined && init[k] !== null) r[k] = k === 'keepalive' ? !!init[k] : String(init[k]);
    if (init.signal !== undefined && init.signal !== null) {
      if (!(init.signal instanceof AbortSignal)) throw new TypeError("Failed to construct 'Request': Failed to read the 'signal' property from 'RequestInit': Failed to convert value to 'AbortSignal'.");
      r.signal = init.signal;
    }
    if (init.headers !== undefined) r.headers = new Headers(init.headers);
    if (r.mode === 'no-cors') {
      if (!corsSafeMethod(r.method)) throw new TypeError(`Failed to construct 'Request': '${r.method}' is unsupported in no-cors mode.`);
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
function mkResponse(status, statusText, headers, url, body, redirected) {
  const r = Object.create(Response.prototype);
  headers[kGuard] = 'immutable';
  r[kRes] = { type: 'basic', url, status, statusText, headers, redirected };
  r[kB] = body;
  return r;
}

// ---- fetch ----
const pending = new Map();
let nextId = 1;
N.setDispatch((id, kind, a) => { const h = pending.get(id); if (h) h(kind, a); });
const CRED = { omit: 0, 'same-origin': 1, include: 2 };
const REDIR = { follow: 0, error: 1, manual: 2 };
// 応答のヘッダー配列 [status, text, url, k, v, ...] を Headers に
function netHeaders(a) {
  const h = new Headers();
  for (let i = 3; i + 1 < a.length; i += 2) {
    const k = a[i].toLowerCase();
    if (k === 'set-cookie' || k === 'set-cookie2') continue;
    try { h.append(k, a[i + 1]); } catch (e) {}
  }
  return h;
}
const NULLBODY_STATUS = (m, s) => m === 'HEAD' || NULL_BODY.indexOf(s) >= 0;
function sameOrigin(a, b) { const x = N.urlParts(a), y = N.urlParts(b); return !!x && !!y && x[9] === y[9]; }

// ---- Fetch の main fetch（応答の種類・CORS・プリフライト・リダイレクト） ----
const REDIRECT_STATUS = [301, 302, 303, 307, 308];
const originOf = (u) => { const p = N.urlParts(u); return p ? p[9] : 'null'; };
const sameOrig = (a, b) => a !== 'null' && a === b;
const isHttp = (u) => /^https?:/i.test(u);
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
// CORS-unsafe request-header names（小文字・重複なし・並べたもの）
function corsUnsafeNames(list) {
  const unsafe = [], maybe = [];
  let size = 0;
  for (const [n, v] of list) {
    if (!corsSafelistedHeader(n, v)) unsafe.push(n);
    else { maybe.push(n); size += v.length; }
  }
  if (size > 1024) unsafe.push(...maybe);
  return [...new Set(unsafe)].sort();
}
// 名前ごとにまとめた値（Headers の get と同じ）
function listGet(list, name) {
  let r = null;
  for (const p of list) if (p[0] === name) r = r === null ? p[1] : r + ', ' + p[1];
  return r;
}
// ヘッダーの値を , で分けた列（get, decode, and split の近似。"…" の中の , では分けない）
function listSplit(list, name) {
  const v = listGet(list, name);
  if (v === null) return null;
  const out = [];
  let cur = '', q = false;
  for (let i = 0; i < v.length; i++) {
    const c = v[i];
    if (q) { cur += c; if (c === '\\' && i + 1 < v.length) cur += v[++i]; else if (c === '"') q = false; }
    else if (c === '"') { q = true; cur += c; }
    else if (c === ',') { out.push(cur.replace(/^[\t ]+|[\t ]+$/g, '')); cur = ''; }
    else cur += c;
  }
  out.push(cur.replace(/^[\t ]+|[\t ]+$/g, ''));
  return out;
}
// 応答のヘッダー配列 [status, text, url, k, v, ...] を [[k, v], ...] に（小文字。Set-Cookie は渡さない）
function netList(a) {
  const l = [];
  for (let i = 3; i + 1 < a.length; i += 2) {
    const k = String(a[i]).toLowerCase();
    if (k === 'set-cookie' || k === 'set-cookie2' || !tokenRe.test(k)) continue;
    l.push([k, normVal(a[i + 1])]);
  }
  return l;
}
function listHeaders(list) {
  const h = new Headers();
  for (const p of list) if (!/[\0\r\n]/.test(p[1])) h[kHL].push([p[0], p[1]]);
  h[kGuard] = 'immutable';
  return h;
}
const CORS_SAFE_RESPONSE = ['cache-control', 'content-language', 'content-length', 'content-type', 'expires', 'last-modified', 'pragma'];
// CORS-preflight cache: { origin, url, expires, credentials, method } / { ..., header }
const preflightCache = [];
const MAX_AGE_LIMIT = 7200;
function cacheMatch(st, e) {
  return e.origin === reqOrigin(st) && e.url === st.url && (e.credentials || !credInclude(st)) && e.expires > performance.now();
}
const methodCached = (st, m) => preflightCache.some((e) => cacheMatch(st, e) && e.method !== undefined && (e.method === m || (e.method === '*' && !credInclude(st))));
const headerCached = (st, n) => preflightCache.some((e) => cacheMatch(st, e) && e.header !== undefined && (e.header === n || (e.header === '*' && !credInclude(st) && n !== 'authorization')));
function cachePut(st, key, value, maxAge) {
  const e = preflightCache.find((e) => e.origin === reqOrigin(st) && e.url === st.url && e.credentials === credInclude(st) && e[key] === value);
  const expires = performance.now() + maxAge * 1000;
  if (e) e.expires = expires;
  else preflightCache.push({ origin: reqOrigin(st), url: st.url, credentials: credInclude(st), expires, [key]: value });
}
function cacheClear(st) {
  for (let i = preflightCache.length - 1; i >= 0; i--) {
    const e = preflightCache[i];
    if (e.origin === reqOrigin(st) && e.url === st.url) preflightCache.splice(i, 1);
  }
}
// request の origin を直列化したもの（リダイレクトで汚れていれば "null"）
const reqOrigin = (st) => (st.tainted ? 'null' : st.origin);
const credInclude = (st) => st.q.credentials === 'include';
// CORS check
function corsCheck(st, list) {
  const o = listGet(list, 'access-control-allow-origin');
  if (o === null) return false;
  if (!credInclude(st) && o === '*') return true;
  if (reqOrigin(st) !== o) return false;
  if (!credInclude(st)) return true;
  return listGet(list, 'access-control-allow-credentials') === 'true';
}
// 送るヘッダー（Origin を足す）
function hopHeaders(st, method, list, cors) {
  const h = list.slice();
  if (!st.cors) return [].concat(...h);
  let o = null;
  const so = reqOrigin(st);
  if (cors) o = so;
  else if (method !== 'GET' && method !== 'HEAD') {
    o = so;
    if (st.q.mode !== 'cors') {
      const pol = st.q.policy || 'strict-origin-when-cross-origin';
      const down = /^https:/i.test(st.origin) && !/^https:/i.test(st.url);
      if (pol === 'no-referrer') o = 'null';
      else if ((pol === 'no-referrer-when-downgrade' || pol === 'strict-origin' || pol === 'strict-origin-when-cross-origin') && down) o = 'null';
      else if (pol === 'same-origin' && !sameOrig(st.origin, originOf(st.url))) o = 'null';
    }
  }
  if (o !== null) h.push(['origin', o]);
  return [].concat(...h);
}
// q: { method, url, headers: [[小文字の名前, 値]...], body, mode, credentials, redirect, dest, policy, xhr, preflight, internal }
// cb: { head(res), data(u8), done(err) }。res: { type, status, statusText, url, urlList, headers, redirected, body }
// 戻りは abort() を持つもの
function mainFetch(q, cb) {
  const st = { q, url: q.url, urlList: [q.url], method: q.method, headers: q.headers.slice(), body: q.body, tainting: 'basic', tainted: false, count: 0, id: 0, dead: false, origin: originOf(N.getUrl()), cors: N.netCors() };
  // Accept は CORS-unsafe request-header names に数えない（送るときに足す）
  const accept = listGet(st.headers, 'accept') === null;
  const fail = (why) => { if (st.dead) return; st.dead = true; stop(); cb.done(why || 'network error'); };
  const stop = () => { if (st.id) { pending.delete(st.id); N.netAbort(st.id); st.id = 0; } };
  // 1 回の通信。onHead(status, text, url, list) → true なら本文を受ける
  const hop = (method, url, list, body, cred, onHead, onData, onDone) => {
    const id = nextId++;
    st.id = id;
    pending.set(id, (kind, a) => {
      if (st.dead || st.id !== id) return;
      if (kind === 0) onHead(a[0], a[1], a[2], netList(a));
      else if (kind === 1) onData(a);
      else { pending.delete(id); st.id = 0; onDone(a); }
    });
    N.netFetch(id, method, url, list, body, cred, 2, !!q.xhr, q.mode, q.dest, q.policy || undefined);
  };
  const run = () => {
    const cur = originOf(st.url);
    // CORS を検査しない実行環境では、どこへの通信も同一オリジンのものとして扱う
    if (!st.cors || (sameOrig(cur, st.origin) && st.tainting === 'basic')) return network(false);
    if (q.mode === 'same-origin') return fail();
    if (q.mode === 'no-cors') {
      if (q.redirect !== 'follow') return fail();
      st.tainting = 'opaque';
      return network(false);
    }
    if (!isHttp(st.url)) return fail();
    st.tainting = 'cors';
    const unsafe = corsUnsafeNames(st.headers);
    if (q.preflight || !corsSafeMethod(st.method) || unsafe.length) {
      const needMethod = !methodCached(st, st.method) && (!corsSafeMethod(st.method) || q.preflight);
      const needHeader = unsafe.some((n) => !headerCached(st, n));
      if (needMethod || needHeader) return preflight(unsafe);
    }
    return network(true);
  };
  const preflight = (unsafe) => {
    const list = [['accept', '*/*'], ['access-control-request-method', st.method]];
    if (unsafe.length) list.push(['access-control-request-headers', unsafe.join(',')]);
    hop('OPTIONS', st.url, hopHeaders(st, 'OPTIONS', list, true), undefined, 0, (status, text, url, rl) => {
      stop();
      if (!corsCheck(st, rl) || status < 200 || status > 299) return fail();
      let methods = listSplit(rl, 'access-control-allow-methods');
      let names = listSplit(rl, 'access-control-allow-headers');
      if ((methods && methods.some((m) => !tokenRe.test(m))) || (names && names.some((n) => !tokenRe.test(n)))) return fail();
      if (methods === null && q.preflight) methods = [st.method];
      methods = methods || [];
      names = (names || []).map((n) => n.toLowerCase());
      if (methods.indexOf(st.method) < 0 && !corsSafeMethod(st.method) && (credInclude(st) || methods.indexOf('*') < 0)) return fail();
      if (st.headers.some((p) => p[0] === 'authorization') && names.indexOf('authorization') < 0) return fail();
      for (const n of unsafe) if (names.indexOf(n) < 0 && (credInclude(st) || names.indexOf('*') < 0)) return fail();
      const ma = listGet(rl, 'access-control-max-age');
      let maxAge = ma !== null && /^\d+$/.test(ma) ? Number(ma) : 5;
      if (maxAge > MAX_AGE_LIMIT) maxAge = MAX_AGE_LIMIT;
      for (const m of methods) cachePut(st, 'method', m, maxAge);
      for (const n of names) cachePut(st, 'header', n, maxAge);
      network(true);
    }, () => {}, (err) => { if (!st.dead) fail(err); });
  };
  const network = (cors) => {
    // 0 omit / 1 same-origin（同一オリジンの basic のときだけ来る）/ 2 include
    const cred = q.credentials === 'include' ? 2 : q.credentials === 'same-origin' && st.tainting === 'basic' ? 1 : 0;
    const sent = st.url;
    let res = null, opaqueBody = false;
    hop(st.method, sent, hopHeaders(st, st.method, accept ? [['accept', '*/*'], ...st.headers] : st.headers, cors), st.body, cred, (status, text, url, rl) => {
      const noFrag = (u) => u.replace(/#.*$/s, '');
      if (url && noFrag(url) !== noFrag(sent)) {
        // アプリが自分でリダイレクトを追った（途中の応答は見えない）。最後の URL で判断する
        st.url = url; st.urlList.push(url);
        if (st.cors && st.tainting === 'basic' && !sameOrig(originOf(url), st.origin)) {
          if (q.mode === 'same-origin') return fail();
          st.tainting = q.mode === 'no-cors' ? 'opaque' : 'cors';
        }
      }
      if (st.tainting === 'cors' && !corsCheck(st, rl)) { cacheClear(st); return fail(); }
      const loc = REDIRECT_STATUS.indexOf(status) >= 0 ? listGet(rl, 'location') : null;
      if (loc !== null) {
        stop();
        if (q.redirect === 'error') return fail();
        if (q.redirect === 'manual') return deliver({ type: 'opaqueredirect', status: 0, statusText: '', list: [], body: false, internal: { status, statusText: text, list: rl } });
        return redirect(status, loc);
      }
      const t = st.tainting;
      let list = rl;
      if (t === 'cors') {
        const expose = listSplit(rl, 'access-control-expose-headers') || [];
        const all = !credInclude(st) && expose.indexOf('*') >= 0;
        const names = expose.map((n) => n.toLowerCase());
        list = rl.filter((p) => all || CORS_SAFE_RESPONSE.indexOf(p[0]) >= 0 || names.indexOf(p[0]) >= 0);
      }
      if (t === 'opaque' && !q.internal) {
        opaqueBody = true;
        return deliver({ type: 'opaque', status: 0, statusText: '', list: [], body: false, url: '', urlList: [] });
      }
      res = deliver({ type: t === 'opaque' ? 'opaque' : t, status, statusText: text, list: q.internal ? rl : list, body: true });
    }, (u8) => { if (res && !opaqueBody) cb.data(u8); }, (err) => {
      if (st.dead) return;
      if (err !== undefined) return fail(err);
      st.dead = true;
      cb.done(undefined);
    });
  };
  const deliver = (r) => {
    const res = { type: r.type, status: r.status, statusText: r.statusText, url: r.url !== undefined ? r.url : st.url, urlList: r.urlList || st.urlList.slice(), headers: listHeaders(r.list), redirected: st.urlList.length > 1, body: r.body };
    if (!r.body) { stop(); st.dead = true; }
    cb.head(res);
    if (!r.body) cb.done(undefined);
    return res;
  };
  const redirect = (status, loc) => {
    let to = N.urlParse(loc, N.urlParse(st.url));
    if (to === undefined) return fail();
    if (!/#/.test(to) && /#/.test(st.url)) to += st.url.slice(st.url.indexOf('#'));
    if (!isHttp(to)) return fail();
    if (st.count >= 20) return fail();
    st.count++;
    const p = N.urlParts(to);
    const creds = !!p && (p[1] !== '' || p[2] !== '');
    if (st.cors && q.mode === 'cors' && creds && !sameOrig(st.origin, originOf(to))) return fail();
    if (st.tainting === 'cors' && creds) return fail();
    const from = originOf(st.url), toO = originOf(to);
    if (!sameOrig(toO, from) && !sameOrig(st.origin, from)) st.tainted = true;
    if (((status === 301 || status === 302) && st.method === 'POST') || (status === 303 && st.method !== 'GET' && st.method !== 'HEAD')) {
      st.method = 'GET'; st.body = undefined;
      st.headers = st.headers.filter((h) => ['content-encoding', 'content-language', 'content-location', 'content-type'].indexOf(h[0]) < 0);
    }
    if (!sameOrig(from, toO)) st.headers = st.headers.filter((h) => h[0] !== 'authorization');
    st.url = to; st.urlList.push(to);
    run();
  };
  // 失敗も含めて、結果は send / fetch から戻ったあとに届ける
  Promise.resolve().then(() => { if (!st.dead) run(); });
  return { abort() { if (!st.dead) { st.dead = true; stop(); } } };
}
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
// fetch がアプリに渡さないリクエストヘッダー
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
      resolve(mkResponse(200, 'OK', hd, url, newBody(loc.u8), false));
      return;
    }
    if (!/^https?:/i.test(url)) { reject(new TypeError('Failed to fetch')); return; }
    const start = (bytes) => {
      if (sig && sig.aborted) { reject(sig.reason); return; }
      let body = null, got = false, ctl = null;
      const onabort = () => {
        if (ctl) ctl.abort();
        if (got) bodyFail(body, sig.reason); else reject(sig.reason);
      };
      if (sig) sig.addEventListener('abort', onabort, { once: true });
      const end = () => { if (sig) sig.removeEventListener('abort', onabort); };
      const t0 = performance.now();
      let rstatus = 0, rsize = 0;
      const hs = flatHeaders(r.headers);
      const list = [];
      for (let i = 0; i + 1 < hs.length; i += 2) if (!FORBID_REQ.test(hs[i])) list.push([hs[i], hs[i + 1]]);
      ctl = mainFetch({ method: r.method, url, headers: list, body: bytes, mode: r.mode, credentials: r.credentials, redirect: r.redirect, dest: r.dest, policy: r.referrer === '' ? 'no-referrer' : r.referrerPolicy, xhr: false, preflight: false, internal: r.dest !== 'empty' }, {
        head(res) {
          got = true;
          rstatus = res.status;
          body = !res.body || NULLBODY_STATUS(r.method, res.status) ? null : newStreamingBody();
          if (body) {
            body.onCancel = () => { end(); ctl.abort(); };
            const cl = res.headers.get('content-length');
            if (cl !== null && /^\d+$/.test(cl)) body.len = Number(cl);
          }
          const o = Object.create(Response.prototype);
          o[kRes] = { type: res.type, url: res.url, status: res.status, statusText: res.statusText, headers: res.headers, redirected: res.redirected };
          o[kB] = body;
          resolve(o);
        },
        data(u8) { rsize += u8.length; if (body) bodyPush(body, u8); },
        done(err) {
          end();
          if (err === undefined) perfResource(url, ({ image: 'img', script: 'script', style: 'css', font: 'css', video: 'video', audio: 'audio', track: 'track', iframe: 'iframe', frame: 'iframe', embed: 'embed', object: 'other' })[r.dest] || 'fetch', t0, performance.now(), rstatus, rsize);
          if (err !== undefined) { if (!got) reject(new TypeError('Failed to fetch')); else if (body) bodyFail(body, new TypeError('network error')); }
          else if (body) bodyDone(body);
        },
      });
    };
    const b = req[kB];
    if (!b) start(undefined);
    else if (!b.stream) { b.used = true; start(b.chunks.length ? concatU8(b.chunks) : new Uint8Array(0)); }
    else consume(req, 'fetch', 'Window').then(start, reject);
  });
}
defG('fetch', fetch);
