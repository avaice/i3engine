// XMLHttpRequest（非同期のみ）
const kX = Symbol('xhr');
const XH_FORBID = /^(accept-charset|accept-encoding|access-control-request-headers|access-control-request-method|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|referer|set-cookie|te|trailer|transfer-encoding|upgrade|via|proxy-.*|sec-.*)$/i;
// 応答を最初から 1 つの Uint8Array に入れる上限（Content-Length がこれより大きければ塊のまま持つ）
const XH_PREALLOC = 64 << 20;
const perfNow = performance.now.bind(performance);
class XMLHttpRequestEventTarget extends EventTarget {}
onProps(XMLHttpRequestEventTarget.prototype, ['loadstart', 'progress', 'abort', 'error', 'load', 'timeout', 'loadend']);
class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {
  constructor(t) { if (t !== tok) illegal(); super(); }
}
const xhrErr = (fn, msg, name) => dom(`Failed to execute '${fn}' on 'XMLHttpRequest': ${msg}`, name);
const xhrGetErr = (prop, msg) => dom(`Failed to read the '${prop}' property from 'XMLHttpRequest': ${msg}`, 'InvalidStateError');
const xhrSetErr = (prop, msg) => dom(`Failed to set the '${prop}' property on 'XMLHttpRequest': ${msg}`, 'InvalidStateError');
function xhrCharset(ct) {
  const m = /;\s*charset\s*=\s*"?([^";\s]+)/i.exec(ct || '');
  return m ? encName(m[1]) : null;
}
function xhrReset(x) {
  x.resp = null; x.failed = false; x.loaded = 0; x.length = 0; x.lastProg = -1;
  x.chunks = []; x.buf = null; x.fill = 0;
  x.text = ''; x.dec = null; x.flushed = false;
  x.obj = undefined;
}
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() {
    super();
    const x = { state: 0, method: 'GET', url: '', async: true, hdrs: [], withCredentials: false, timeout: 0, rtype: '', send: false, id: 0, up: null, upDone: true, upListen: false, bodyBytes: null, timer: 0, mime: null };
    xhrReset(x);
    this[kX] = x;
  }
  get readyState() { return this[kX].state; }
  get upload() { const x = this[kX]; return x.up || (x.up = new XMLHttpRequestUpload(tok)); }
  get withCredentials() { return this[kX].withCredentials; }
  set withCredentials(v) {
    const x = this[kX];
    if ((x.state !== 0 && x.state !== 1) || x.send) throw xhrSetErr('withCredentials', "The value may only be set if the object's state is UNSENT or OPENED.");
    x.withCredentials = !!v;
  }
  get timeout() { return this[kX].timeout; }
  set timeout(v) { this[kX].timeout = Number(v) >>> 0; }
  get responseType() { return this[kX].rtype; }
  set responseType(v) {
    const x = this[kX];
    v = String(v);
    if (['', 'arraybuffer', 'blob', 'document', 'json', 'text'].indexOf(v) < 0) return;
    if (x.state === 3 || x.state === 4) throw xhrSetErr('responseType', "The response type cannot be set if the object's state is LOADING or DONE.");
    x.rtype = v;
  }
  get responseURL() { const r = this[kX].resp; return r ? r.url.replace(/#.*/s, '') : ''; }
  get status() { const r = this[kX].resp; return r ? r.status : 0; }
  get statusText() { const r = this[kX].resp; return r ? r.statusText : ''; }
  get responseXML() {
    const x = this[kX];
    if (x.rtype !== '' && x.rtype !== 'document') throw xhrGetErr('responseXML', "The value is only accessible if the object's 'responseType' is '' or 'document' (was '" + x.rtype + "').");
    return null;
  }
  get responseText() {
    const x = this[kX];
    if (x.rtype !== '' && x.rtype !== 'text') throw xhrGetErr('responseText', "The value is only accessible if the object's 'responseType' is '' or 'text' (was '" + x.rtype + "').");
    return xhrText(x);
  }
  get response() {
    const x = this[kX];
    if (x.rtype === '' || x.rtype === 'text') return xhrText(x);
    if (x.state !== 4 || x.failed) return null;
    if (x.obj !== undefined) return x.obj;
    const u = xhrBytes(x);
    switch (x.rtype) {
      case 'arraybuffer': x.obj = u.byteOffset === 0 && u.byteLength === u.buffer.byteLength ? u.buffer : u.slice().buffer; break;
      case 'blob': x.obj = mkBlob(u, normType(x.mime ?? (x.resp.headers.get('content-type') || ''))); break;
      case 'json': try { x.obj = JSON.parse(dec8.decode(u)); } catch (e) { x.obj = null; } break;
      default: x.obj = null;
    }
    // 本文は応答のオブジェクトが持つ
    x.chunks = []; x.buf = null;
    return x.obj;
  }
  open(method, url, async = true, user = undefined, password = undefined) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'open' on 'XMLHttpRequest': 2 arguments required, but only ${arguments.length} present.`);
    const x = this[kX];
    method = String(method);
    if (!tokenRe.test(method)) throw xhrErr('open', `'${method}' is not a valid HTTP method.`, 'SyntaxError');
    const u = method.toUpperCase();
    if (u === 'CONNECT' || u === 'TRACE' || u === 'TRACK') throw xhrErr('open', `'${method}' HTTP method is unsupported.`, 'SecurityError');
    const h = N.urlParse(String(url), N.urlParse(N.getUrl()));
    if (h === undefined) throw xhrErr('open', 'Invalid URL', 'SyntaxError');
    xhrTerminate(x);
    x.method = ['DELETE', 'GET', 'HEAD', 'OPTIONS', 'POST', 'PUT', 'PATCH'].indexOf(u) >= 0 ? u : method;
    x.blobEntry = h.startsWith('blob:') ? blobURLs.get(h.replace(/#.*/s, '')) : undefined;
    x.url = h; x.async = arguments.length < 3 ? true : !!async;
    x.hdrs = []; x.send = false; x.upDone = true; x.upListen = false; x.bodyBytes = null;
    xhrReset(x);
    if (x.state !== 1) { x.state = 1; fire(this, 'readystatechange'); }
  }
  setRequestHeader(name, value) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'setRequestHeader' on 'XMLHttpRequest': 2 arguments required, but only ${arguments.length} present.`);
    const x = this[kX];
    if (x.state !== 1 || x.send) throw xhrErr('setRequestHeader', "The object's state must be OPENED.", 'InvalidStateError');
    name = String(name);
    if (!tokenRe.test(name)) throw xhrErr('setRequestHeader', `'${name}' is not a valid HTTP header field name.`, 'SyntaxError');
    value = normVal(value);
    if (/[\0\r\n]/.test(value)) throw xhrErr('setRequestHeader', `'${value}' is not a valid HTTP header field value.`, 'SyntaxError');
    if (XH_FORBID.test(name)) return;
    const n = name.toLowerCase();
    for (const p of x.hdrs) if (p[0] === n) { p[1] += ', ' + value; return; }
    x.hdrs.push([n, value]);
  }
  overrideMimeType(mime) {
    const x = this[kX];
    if (x.state === 3 || x.state === 4) throw xhrErr('overrideMimeType', 'MimeType cannot be overridden when the state is LOADING or DONE.', 'InvalidStateError');
    const m = String(mime).trim();
    x.mime = /^[^\s\/;]+\/[^\s\/;]+/.test(m) ? m : 'application/octet-stream';
  }
  getResponseHeader(name) {
    const x = this[kX];
    if (x.state < 2 || !x.resp) return null;
    name = String(name);
    if (!tokenRe.test(name)) return null;
    return x.resp.headers.get(name);
  }
  getAllResponseHeaders() {
    const x = this[kX];
    if (x.state < 2 || !x.resp) return '';
    let s = '';
    for (const [k, v] of x.resp.headers) s += k + ': ' + v + '\r\n';
    return s;
  }
  send(body = null) {
    const x = this[kX];
    if (x.state !== 1 || x.send) throw xhrErr('send', "The object's state must be OPENED.", 'InvalidStateError');
    if (!x.async) throw xhrErr('send', 'Synchronous XMLHttpRequest is not supported', 'NetworkError');
    let bytes = null;
    if (x.method !== 'GET' && x.method !== 'HEAD' && body !== null && body !== undefined) {
      const e = extractBody(body);
      if (e.stream) throw new TypeError("Failed to execute 'send' on 'XMLHttpRequest': ReadableStream is not supported");
      bytes = e.u8;
      if (e.type && !x.hdrs.some((p) => p[0] === 'content-type')) x.hdrs.push(['content-type', e.type]);
    }
    x.send = true; x.bodyBytes = bytes;
    x.upDone = bytes === null;
    // upload を取り出していればリスナーがあるとみなす
    x.upListen = !!x.up;
    xhrReset(x);
    firePE(this, 'loadstart', 0, 0);
    if (!x.upDone && x.upListen) firePE(x.up, 'loadstart', 0, bytes.length);
    if (x.state !== 1 || !x.send) return;
    const id = nextId++;
    x.id = id;
    const self = this;
    const t0 = performance.now();
    const loc = localResponse(x.url, x.blobEntry, x.method);
    if (loc && loc.fail) {
      setTimeout(() => { if (x.id === id) xhrEvent(self, x, 2, 'unsupported'); }, 0);
    } else if (loc) {
      const hd = [200, 'OK', x.url, 'content-type', loc.type];
      if (loc.blob) hd.push('content-length', String(loc.u8.length));
      setTimeout(() => { if (x.id === id) xhrEvent(self, x, 0, hd); if (x.id === id && loc.u8.length) xhrEvent(self, x, 1, loc.u8); if (x.id === id) xhrEvent(self, x, 2, undefined); }, 0);
    } else if (!/^https?:/i.test(x.url)) {
      setTimeout(() => { if (x.id === id) xhrEvent(self, x, 2, 'unsupported'); }, 0);
    } else {
      const ev = (kind, a) => { if (x.id === id) xhrEvent(self, x, kind, a); };
      x.ctl = mainFetch({ method: x.method, url: x.url, headers: x.hdrs.map((p) => [p[0], p[1]]), body: bytes || undefined, mode: 'cors', credentials: x.withCredentials ? 'include' : 'same-origin', redirect: 'follow', dest: 'empty', policy: '', xhr: true, preflight: x.upListen && bytes !== null, internal: false }, {
        head(res) { ev(0, res); },
        data(u8) { ev(1, u8); },
        done(err) { if (x.id === id && err === undefined) perfResource(x.url, 'xmlhttprequest', t0, performance.now(), x.status, x.loaded); ev(2, err); },
      });
    }
    if (x.timeout > 0) x.timer = setTimeout(() => { if (x.id === id && x.send) { xhrTerminate(x); xhrFail(self, x, 'timeout'); } }, x.timeout);
  }
  abort() {
    const x = this[kX];
    xhrTerminate(x);
    if ((x.state === 1 && x.send) || x.state === 2 || x.state === 3) xhrFail(this, x, 'abort');
    if (x.state === 4) { x.state = 0; xhrReset(x); }
  }
}
// 受け取った本文（arraybuffer / blob / json 用）
function xhrBytes(x) {
  if (x.buf) return x.fill === x.buf.length ? x.buf : x.buf.subarray(0, x.fill);
  if (x.chunks.length > 1) x.chunks = [concatU8(x.chunks)];
  return x.chunks.length ? x.chunks[0] : new Uint8Array(0);
}
function xhrPush(x, u8) {
  x.loaded += u8.length;
  if (x.rtype === '' || x.rtype === 'text') { x.chunks.push(u8); return; }
  if (!x.buf && x.chunks.length === 0 && x.length > 0 && x.length <= XH_PREALLOC) x.buf = new Uint8Array(x.length);
  if (x.buf) {
    if (x.fill + u8.length > x.buf.length) {
      const nb = new Uint8Array(Math.max(x.buf.length * 2, x.fill + u8.length));
      nb.set(x.buf.subarray(0, x.fill));
      x.buf = nb;
    }
    x.buf.set(u8, x.fill);
    x.fill += u8.length;
  } else x.chunks.push(u8);
}
// 文字列の応答。届いた分だけ順に（ストリームとして）デコードする
function xhrText(x) {
  if ((x.state !== 3 && x.state !== 4) || x.failed) return '';
  if (x.chunks.length || (x.state === 4 && !x.flushed)) {
    if (!x.dec) {
      const cs = xhrCharset(x.mime ?? (x.resp && x.resp.headers.get('content-type')));
      x.dec = new TextDecoder(cs || 'utf-8');
    }
    let s = '';
    for (const c of x.chunks) s += x.dec.decode(c, { stream: true });
    x.chunks = [];
    if (x.state === 4) { s += x.dec.decode(); x.flushed = true; }
    x.text += s;
  }
  return x.text;
}
function xhrTerminate(x) {
  if (x.ctl) { x.ctl.abort(); x.ctl = null; }
  x.id = 0;
  if (x.timer) { clearTimeout(x.timer); x.timer = 0; }
}
// request error steps（type: error / timeout / abort）
function xhrFail(self, x, type) {
  x.state = 4; x.send = false;
  xhrReset(x);
  x.failed = true;
  fire(self, 'readystatechange');
  if (!x.upDone) {
    x.upDone = true;
    if (x.upListen) { firePE(x.up, type, 0, 0); firePE(x.up, 'loadend', 0, 0); }
  }
  firePE(self, type, 0, 0);
  firePE(self, 'loadend', 0, 0);
}
function xhrEvent(self, x, kind, a) {
  if (kind === 0) {
    const r = Array.isArray(a) ? { status: a[0], statusText: a[1], url: a[2], headers: netHeaders(a) } : a;
    const h = r.headers;
    if (!x.upDone) {
      x.upDone = true;
      if (x.upListen) { const n = x.bodyBytes.length; firePE(x.up, 'progress', n, n); firePE(x.up, 'load', n, n); firePE(x.up, 'loadend', n, n); }
    }
    x.resp = { status: r.status, statusText: r.statusText, url: r.url, headers: h };
    const cl = h.get('content-length');
    x.length = cl !== null && /^\d+$/.test(cl) ? Number(cl) : 0;
    x.state = 2;
    fire(self, 'readystatechange');
  } else if (kind === 1) {
    xhrPush(x, a);
    // progress は 50ms に 1 回まで
    const now = perfNow();
    if (x.lastProg >= 0 && now - x.lastProg < 50) return;
    x.lastProg = now;
    if (x.state === 2) x.state = 3;
    fire(self, 'readystatechange');
    firePE(self, 'progress', x.loaded, x.length);
  } else {
    x.id = 0; x.ctl = null;
    if (x.timer) { clearTimeout(x.timer); x.timer = 0; }
    if (a !== undefined) { xhrFail(self, x, 'error'); return; }
    if (!x.resp) return;
    firePE(self, 'progress', x.loaded, x.length);
    x.state = 4; x.send = false;
    fire(self, 'readystatechange');
    firePE(self, 'load', x.loaded, x.length);
    firePE(self, 'loadend', x.loaded, x.length);
  }
}
for (const c of [XMLHttpRequest, XMLHttpRequest.prototype]) {
  [['UNSENT', 0], ['OPENED', 1], ['HEADERS_RECEIVED', 2], ['LOADING', 3], ['DONE', 4]].forEach(([k, v]) => Object.defineProperty(c, k, { value: v, enumerable: true }));
}
onProps(XMLHttpRequest.prototype, ['readystatechange']);
Object.defineProperty(XMLHttpRequest.prototype, Symbol.toStringTag, { value: 'XMLHttpRequest', configurable: true });
Object.defineProperty(XMLHttpRequestUpload.prototype, Symbol.toStringTag, { value: 'XMLHttpRequestUpload', configurable: true });
Object.defineProperty(XMLHttpRequestEventTarget.prototype, Symbol.toStringTag, { value: 'XMLHttpRequestEventTarget', configurable: true });
defG('XMLHttpRequestEventTarget', XMLHttpRequestEventTarget);
defG('XMLHttpRequestUpload', XMLHttpRequestUpload);
defG('XMLHttpRequest', XMLHttpRequest);
