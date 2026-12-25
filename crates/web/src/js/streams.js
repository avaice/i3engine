// Blob / File / ReadableStream
const kBytes = Symbol('bytes');
const dec8 = new TextDecoder();

function blobBytes(parts, endings) {
  const list = [];
  for (const p of parts) {
    if (p instanceof Blob) list.push(p[kBytes]);
    else if (p instanceof ArrayBuffer) list.push(p.detached ? new Uint8Array(0) : new Uint8Array(u8of(p)));
    else if (ArrayBuffer.isView(p)) list.push(p.buffer.detached ? new Uint8Array(0) : new Uint8Array(u8of(p)));
    else {
      let s = p;
      if (endings && s.indexOf('\r') >= 0) s = s.replace(/\r\n?/g, '\n');
      list.push(N.utf8enc(s));
    }
  }
  return list.length === 0 ? new Uint8Array(0) : list.length === 1 ? list[0] : concatU8(list);
}
function normType(t) {
  t = String(t);
  for (let i = 0; i < t.length; i++) { const c = t.charCodeAt(i); if (c < 0x20 || c > 0x7e) return ''; }
  return t.toLowerCase();
}
// BlobPropertyBag / FilePropertyBag の endings
function bagEndings(who, options) {
  if (options !== undefined && options !== null && typeof options !== 'object' && typeof options !== 'function') {
    throw new TypeError(`Failed to construct '${who}': The provided value is not of type '${who === 'File' ? 'FilePropertyBag' : 'BlobPropertyBag'}'.`);
  }
  if (options === undefined || options === null) return false;
  const e = options.endings;
  if (e === undefined) return false;
  const v = String(e);
  if (v !== 'transparent' && v !== 'native') throw new TypeError(`Failed to construct '${who}': The provided value '${v}' is not a valid enum value of type EndingType.`);
  return v === 'native';
}
function seqToArray(who, parts) {
  if (parts === undefined) return [];
  const m = (typeof parts === 'object' || typeof parts === 'function') && parts !== null ? parts[Symbol.iterator] : undefined;
  if (typeof m !== 'function') throw new TypeError(`Failed to construct '${who}': The provided value cannot be converted to a sequence.`);
  const it = m.call(parts);
  if ((typeof it !== 'object' && typeof it !== 'function') || it === null) throw new TypeError(`Failed to construct '${who}': The object returned from @@iterator is not an object.`);
  const next = it.next, out = [];
  for (;;) {
    const r = next.call(it);
    if ((typeof r !== 'object' && typeof r !== 'function') || r === null) throw new TypeError('Iterator result is not an object');
    if (r.done) break;
    const v = r.value;
    // 要素の変換は取り出すたびに行う（Blob・バッファ以外は文字列へ）
    out.push(v instanceof Blob || v instanceof ArrayBuffer || ArrayBuffer.isView(v) ? v : String(v));
  }
  return out;
}
// [Clamp] long long: 最も近い整数へ丸める（半端は偶数側）
function clampLL(v) {
  v = Number(v);
  if (v !== v) return 0;
  if (v === Infinity || v === -Infinity) return v;
  const f = Math.floor(v), d = v - f;
  return d < 0.5 ? f : d > 0.5 ? f + 1 : (f % 2 === 0 ? f : f + 1);
}
class Blob {
  constructor(parts = undefined, options = undefined) {
    const arr = seqToArray('Blob', parts);
    const nat = bagEndings('Blob', options);
    const t = options ? options.type : undefined;
    this[kBytes] = blobBytes(arr, nat);
    this._t = t !== undefined ? normType(t) : '';
  }
  get size() { return this[kBytes].length; }
  get type() { return this._t; }
  slice(start = undefined, end = undefined, type = undefined) {
    const n = this[kBytes].length;
    let s = start === undefined ? 0 : clampLL(start);
    let e = end === undefined ? n : clampLL(end);
    s = s < 0 ? Math.max(n + s, 0) : Math.min(s, n);
    e = e < 0 ? Math.max(n + e, 0) : Math.min(e, n);
    const b = new Blob([], { type: type === undefined ? '' : type });
    b[kBytes] = this[kBytes].slice(s, Math.max(s, e));
    return b;
  }
  text() { return Promise.resolve(dec8.decode(this[kBytes])); }
  arrayBuffer() { return Promise.resolve(this[kBytes].slice().buffer); }
  bytes() { return Promise.resolve(this[kBytes].slice()); }
  stream() {
    const b = this[kBytes];
    return new ReadableStream({ start(c) { if (b.length) c.enqueue(b.slice()); c.close(); } });
  }
}
Object.defineProperty(Blob.prototype, '_t', { writable: true, enumerable: false });
Object.defineProperty(Blob.prototype, Symbol.toStringTag, { value: 'Blob', configurable: true });
class File extends Blob {
  constructor(parts, name, options = undefined) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'File': 2 arguments required, but only ${arguments.length} present.`);
    const arr = seqToArray('File', parts);
    const nm = String(name);
    const nat = bagEndings('File', options);
    const lm = options && options.lastModified !== undefined ? options.lastModified : undefined;
    const t = options ? options.type : undefined;
    super([], undefined);
    this[kBytes] = blobBytes(arr, nat);
    this._t = t !== undefined ? normType(t) : '';
    this._n = nm;
    this._m = lm !== undefined ? Math.trunc(Number(lm)) || 0 : Date.now();
  }
  get name() { return this._n; }
  get lastModified() { return this._m; }
  get webkitRelativePath() { return ''; }
}
Object.defineProperty(File.prototype, Symbol.toStringTag, { value: 'File', configurable: true });
const mkBlob = (u8, type) => { const b = new Blob([], { type }); b[kBytes] = u8; return b; };

// ---- ReadableStream ----
const kS = Symbol('stream'), kC = Symbol('ctl'), kR = Symbol('reader');
const tok = {};
class ReadableStreamDefaultController {
  constructor(t, s) { if (t !== tok) illegal(); this[kS] = s; }
  get desiredSize() { const s = this[kS]; return s.state === 'errored' ? null : s.state === 'closed' ? 0 : s.hwm - s.queue.length; }
  enqueue(chunk = undefined) {
    const s = this[kS];
    if (s.closeRequested || s.state !== 'readable') throw new TypeError("Failed to execute 'enqueue' on 'ReadableStreamDefaultController': Cannot enqueue a chunk into a " + (s.state === 'readable' ? 'closing' : s.state) + ' readable stream');
    if (s.reads.length) s.reads.shift().resolve({ value: chunk, done: false });
    else s.queue.push(chunk);
    pullIfNeeded(s);
  }
  close() {
    const s = this[kS];
    if (s.closeRequested || s.state !== 'readable') throw new TypeError("Failed to execute 'close' on 'ReadableStreamDefaultController': Cannot close a " + (s.state === 'readable' ? 'closing' : s.state) + ' readable stream');
    s.closeRequested = true;
    if (s.queue.length === 0) finishClose(s);
  }
  error(e = undefined) { errorStream(this[kS], e); }
}
function finishClose(s) {
  s.state = 'closed';
  for (const r of s.reads) r.resolve({ value: undefined, done: true });
  s.reads = [];
  if (s.reader) s.reader._cr();
}
function errorStream(s, e) {
  if (s.state !== 'readable') return;
  s.state = 'errored'; s.err = e; s.queue = [];
  for (const r of s.reads) r.reject(e);
  s.reads = [];
  if (s.reader) s.reader._er(e);
}
function pullIfNeeded(s) {
  if (s.state !== 'readable' || s.closeRequested || !s.started) return;
  if (!(s.reads.length > 0 || s.hwm - s.queue.length > 0)) return;
  if (!s.src.pull) return;
  if (s.pulling) { s.pullAgain = true; return; }
  s.pulling = true;
  let p;
  try { p = Promise.resolve(s.src.pull(s.ctl)); } catch (e) { errorStream(s, e); return; }
  p.then(() => { s.pulling = false; if (s.pullAgain) { s.pullAgain = false; pullIfNeeded(s); } }, (e) => errorStream(s, e));
}
class ReadableStreamDefaultReader {
  constructor(stream) {
    if (!(stream instanceof ReadableStream)) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
    const s = stream[kS];
    if (s.reader) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': Cannot construct a ReadableStreamDefaultReader for a locked ReadableStream");
    s.reader = this;
    this[kS] = s;
    this._p = new Promise((res, rej) => { this._res = res; this._rej = rej; });
    this._p.catch(() => {});
    if (s.state === 'closed') this._res(undefined);
    else if (s.state === 'errored') this._rej(s.err);
  }
  _cr() { this._res(undefined); }
  _er(e) { this._rej(e); }
  get closed() { return this._p; }
  read() {
    const s = this[kS];
    if (!s) return Promise.reject(new TypeError('This readable stream reader has been released and cannot be used to read from its previous owner stream'));
    s.disturbed = true;
    if (s.state === 'closed') return Promise.resolve({ value: undefined, done: true });
    if (s.state === 'errored') return Promise.reject(s.err);
    if (s.queue.length) {
      const v = s.queue.shift();
      if (s.closeRequested && s.queue.length === 0) finishClose(s); else pullIfNeeded(s);
      return Promise.resolve({ value: v, done: false });
    }
    return new Promise((resolve, reject) => { s.reads.push({ resolve, reject }); pullIfNeeded(s); });
  }
  cancel(reason = undefined) {
    const s = this[kS];
    if (!s) return Promise.reject(new TypeError('This readable stream reader has been released and cannot be used to cancel its previous owner stream'));
    return cancelStream(s, reason);
  }
  releaseLock() {
    const s = this[kS];
    if (!s) return;
    const e = new TypeError('Reader was released');
    for (const r of s.reads) r.reject(e);
    s.reads = [];
    if (s.state === 'readable') this._rej(new TypeError('Reader was released')); else this._p = Promise.reject(new TypeError('Reader was released')), this._p.catch(() => {});
    s.reader = null; this[kS] = null;
  }
}
Object.defineProperty(ReadableStreamDefaultReader.prototype, Symbol.toStringTag, { value: 'ReadableStreamDefaultReader', configurable: true });
for (const k of ['_cr', '_er', '_p', '_res', '_rej']) Object.defineProperty(ReadableStreamDefaultReader.prototype, k, { enumerable: false, writable: true });
function cancelStream(s, reason) {
  s.disturbed = true;
  if (s.state === 'closed') return Promise.resolve();
  if (s.state === 'errored') return Promise.reject(s.err);
  s.state = 'closed'; s.queue = [];
  for (const r of s.reads) r.resolve({ value: undefined, done: true });
  s.reads = [];
  if (s.reader) s.reader._cr();
  let r;
  try { r = s.src.cancel ? s.src.cancel(reason) : undefined; } catch (e) { return Promise.reject(e); }
  return Promise.resolve(r).then(() => undefined);
}
// ReadableStreamDefaultTee。元を取り消すのは、両方の枝が取り消されたとき
function teeStream(stream, cloneForBranch2) {
  const r = new ReadableStreamDefaultReader(stream);
  const canceled = [false, false], reasons = [undefined, undefined], ctl = [];
  const cancelDone = defer();
  let reading = false, readAgain = false;
  const each = (f) => { for (let i = 0; i < 2; i++) if (!canceled[i]) f(ctl[i], i); };
  const settle = () => { if (!canceled[0] || !canceled[1]) cancelDone.res(); };
  const pull = () => {
    if (reading) { readAgain = true; return; }
    reading = true;
    r.read().then((x) => {
      reading = false;
      if (x.done) { each((c) => c.close()); settle(); return; }
      let v2 = x.value;
      if (cloneForBranch2 && !canceled[1]) {
        try { v2 = cloneT(x.value, undefined, "clone' on 'Response"); } catch (e) { each((c) => c.error(e)); cancelDone.res(r.cancel(e)); return; }
      }
      readAgain = false;
      reading = true;
      each((c, i) => c.enqueue(i ? v2 : x.value));
      reading = false;
      if (readAgain) pull();
    }, () => { reading = false; });
  };
  const branch = (i) => new ReadableStream({
    start(c) { ctl[i] = c; },
    pull,
    cancel(reason) {
      canceled[i] = true; reasons[i] = reason;
      if (canceled[1 - i]) cancelDone.res(r.cancel(reasons));
      return cancelDone.p;
    },
  });
  const branches = [branch(0), branch(1)];
  r.closed.catch((e) => { each((c) => c.error(e)); settle(); });
  return branches;
}
class ReadableStream {
  constructor(src = undefined, strategy = undefined) {
    if (src === null) src = {};
    src = src || {};
    if (src.type !== undefined && String(src.type) === 'bytes') src = Object.assign({}, src, { type: undefined });
    const hwm = strategy && strategy.highWaterMark !== undefined ? Number(strategy.highWaterMark) : 1;
    const s = { state: 'readable', queue: [], reads: [], reader: null, src, hwm, started: false, pulling: false, pullAgain: false, closeRequested: false, err: undefined, ctl: null };
    this[kS] = s;
    s.ctl = new ReadableStreamDefaultController(tok, s);
    let r;
    try { r = src.start ? src.start(s.ctl) : undefined; } catch (e) { errorStream(s, e); return; }
    Promise.resolve(r).then(() => { s.started = true; pullIfNeeded(s); }, (e) => errorStream(s, e));
  }
  get locked() { return !!this[kS].reader; }
  getReader(options = undefined) {
    if (options && options.mode === 'byob') throw new TypeError("Failed to execute 'getReader' on 'ReadableStream': BYOB readers are not supported");
    return new ReadableStreamDefaultReader(this);
  }
  cancel(reason = undefined) {
    const s = this[kS];
    if (s.reader) return Promise.reject(new TypeError("Failed to execute 'cancel' on 'ReadableStream': Cannot cancel a locked stream"));
    return cancelStream(s, reason);
  }
  tee() { return teeStream(this, false); }
  values(options = undefined) {
    const r = this.getReader();
    const preventCancel = !!(options && options.preventCancel);
    return {
      next() { return r.read().then((x) => { if (x.done) r.releaseLock(); return x; }); },
      return(v) { if (!preventCancel) { const p = r.cancel(v); r.releaseLock(); return p.then(() => ({ value: v, done: true })); } r.releaseLock(); return Promise.resolve({ value: v, done: true }); },
      [Symbol.asyncIterator]() { return this; },
    };
  }
}
ReadableStream.prototype[Symbol.asyncIterator] = ReadableStream.prototype.values;
Object.defineProperty(ReadableStream.prototype, Symbol.asyncIterator, { enumerable: false });
Object.defineProperty(ReadableStream.prototype, Symbol.toStringTag, { value: 'ReadableStream', configurable: true });
Object.defineProperty(ReadableStreamDefaultController.prototype, Symbol.toStringTag, { value: 'ReadableStreamDefaultController', configurable: true });
defG('Blob', Blob);
defG('File', File);
defG('ReadableStream', ReadableStream);
defG('ReadableStreamDefaultReader', ReadableStreamDefaultReader);
defG('ReadableStreamDefaultController', ReadableStreamDefaultController);

// ---- WritableStream / TransformStream / pipeTo（キューは簡単なもの。書き込みは 1 つずつ順に） ----
const kW = Symbol('ws');
const defer = () => { let res, rej; const p = new Promise((a, b) => { res = a; rej = b; }); p.catch(() => {}); return { p, res, rej }; };
class WritableStreamDefaultController {
  constructor(t, s) { if (t !== tok) illegal(); this[kW] = s; this._ac = new AbortController(); }
  get signal() { return this._ac.signal; }
  error(e = undefined) { wsError(this[kW], e); }
}
Object.defineProperty(WritableStreamDefaultController.prototype, '_ac', { writable: true, enumerable: false });
function wsError(s, e) {
  if (s.state !== 'writable' && s.state !== 'erroring') return;
  s.state = 'errored'; s.err = e;
  for (const w of s.queue) w.rej(e);
  s.queue = [];
  if (s.closeReq) { s.closeReq.rej(e); s.closeReq = null; }
  if (s.writer) { s.writer._closed.rej(e); s.writer._ready.rej(e); }
}
function wsAdvance(s) {
  if (!s.started || s.writing || s.state !== 'writable') return;
  if (s.queue.length) {
    const w = s.queue.shift();
    s.writing = true;
    let p;
    try { p = Promise.resolve(s.sink.write ? s.sink.write.call(s.sink, w.chunk, s.ctl) : undefined); } catch (e) { p = Promise.reject(e); }
    p.then(() => { s.writing = false; w.res(); wsAdvance(s); }, (e) => { s.writing = false; w.rej(e); wsError(s, e); });
  } else if (s.closeReq) {
    const c = s.closeReq;
    s.writing = true;
    let p;
    try { p = Promise.resolve(s.sink.close ? s.sink.close.call(s.sink) : undefined); } catch (e) { p = Promise.reject(e); }
    p.then(() => { s.writing = false; s.state = 'closed'; s.closeReq = null; c.res(); if (s.writer) s.writer._closed.res(); }, (e) => { s.writing = false; wsError(s, e); });
  }
}
function wsAbort(s, reason) {
  if (s.state === 'closed' || s.state === 'errored') return Promise.resolve();
  s.ctl._ac.abort(reason);
  wsError(s, reason);
  let p;
  try { p = Promise.resolve(s.sink.abort ? s.sink.abort.call(s.sink, reason) : undefined); } catch (e) { p = Promise.reject(e); }
  return p.then(() => undefined);
}
function wsClose(s) {
  if (s.state !== 'writable' || s.closeReq) return Promise.reject(new TypeError('Cannot close a stream that is closed, closing or errored'));
  s.closeReq = defer();
  wsAdvance(s);
  return s.closeReq.p;
}
class WritableStreamDefaultWriter {
  constructor(stream) {
    if (!(stream instanceof WritableStream)) throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': parameter 1 is not of type 'WritableStream'.");
    const s = stream[kW];
    if (s.writer) throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': Cannot create writer when WritableStream is locked");
    s.writer = this; this[kW] = s;
    this._closed = defer(); this._ready = defer();
    if (s.state === 'errored') { this._closed.rej(s.err); this._ready.rej(s.err); }
    else { this._ready.res(); if (s.state === 'closed') this._closed.res(); }
  }
  get closed() { return this._closed.p; }
  get ready() { return this._ready.p; }
  get desiredSize() { const s = this[kW]; if (!s) throw new TypeError('Writer was released'); return s.state === 'errored' ? null : s.state === 'closed' ? 0 : s.hwm - s.queue.length - (s.writing ? 1 : 0); }
  write(chunk = undefined) {
    const s = this[kW];
    if (!s) return Promise.reject(new TypeError('This writable stream writer has been released and cannot be written to'));
    if (s.state === 'errored') return Promise.reject(s.err);
    if (s.state !== 'writable' || s.closeReq) return Promise.reject(new TypeError('Cannot write to a closing writable stream'));
    const w = defer(); w.chunk = chunk;
    s.queue.push(w);
    wsAdvance(s);
    return w.p;
  }
  close() { const s = this[kW]; return s ? wsClose(s) : Promise.reject(new TypeError('Writer was released')); }
  abort(reason = undefined) { const s = this[kW]; return s ? wsAbort(s, reason) : Promise.reject(new TypeError('Writer was released')); }
  releaseLock() {
    const s = this[kW];
    if (!s) return;
    const e = new TypeError('Writer was released');
    this._closed = defer(); this._closed.rej(e); this._ready = defer(); this._ready.rej(e);
    s.writer = null; this[kW] = null;
  }
}
for (const k of ['_closed', '_ready']) Object.defineProperty(WritableStreamDefaultWriter.prototype, k, { writable: true, enumerable: false });
class WritableStream {
  constructor(sink = undefined, strategy = undefined) {
    sink = sink || {};
    const hwm = strategy && strategy.highWaterMark !== undefined ? Number(strategy.highWaterMark) : 1;
    const s = { state: 'writable', sink, queue: [], writing: false, writer: null, err: undefined, closeReq: null, started: false, hwm, ctl: null };
    this[kW] = s;
    s.ctl = new WritableStreamDefaultController(tok, s);
    let r;
    try { r = sink.start ? sink.start.call(sink, s.ctl) : undefined; } catch (e) { wsError(s, e); return; }
    Promise.resolve(r).then(() => { s.started = true; wsAdvance(s); }, (e) => wsError(s, e));
  }
  get locked() { return !!this[kW].writer; }
  getWriter() { return new WritableStreamDefaultWriter(this); }
  abort(reason = undefined) { const s = this[kW]; return s.writer ? Promise.reject(new TypeError("Failed to execute 'abort' on 'WritableStream': Cannot abort a locked stream")) : wsAbort(s, reason); }
  close() { const s = this[kW]; return s.writer ? Promise.reject(new TypeError("Failed to execute 'close' on 'WritableStream': Cannot close a locked stream")) : wsClose(s); }
}
ReadableStream.prototype.pipeTo = function pipeTo(dest, options = undefined) {
  if (!(this instanceof ReadableStream)) return Promise.reject(new TypeError('Illegal invocation'));
  if (!(dest instanceof WritableStream)) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': parameter 1 is not of type 'WritableStream'."));
  if (this.locked) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': Cannot pipe a locked stream"));
  if (dest.locked) return Promise.reject(new TypeError("Failed to execute 'pipeTo' on 'ReadableStream': Cannot pipe to a locked stream"));
  const o = options || {};
  const r = this.getReader(), w = dest.getWriter();
  return new Promise((resolve, reject) => {
    let done = false;
    const finish = (err, failed) => {
      if (done) return;
      done = true;
      if (o.signal) o.signal.removeEventListener('abort', onAbort);
      r.releaseLock(); w.releaseLock();
      if (failed) reject(err); else resolve();
    };
    const onAbort = () => {
      const e = o.signal.reason;
      if (!o.preventAbort) w.abort(e);
      if (!o.preventCancel) r.cancel(e);
      finish(e, true);
    };
    if (o.signal) { if (o.signal.aborted) { onAbort(); return; } o.signal.addEventListener('abort', onAbort); }
    const loop = () => {
      if (done) return;
      r.read().then((x) => {
        if (done) return;
        if (x.done) { if (o.preventClose) finish(); else w.close().then(() => finish(), (e) => finish(e, true)); return; }
        w.write(x.value).then(loop, (e) => { if (!o.preventCancel) r.cancel(e); finish(e, true); });
      }, (e) => { if (!o.preventAbort) w.abort(e); finish(e, true); });
    };
    loop();
  });
};
ReadableStream.prototype.pipeThrough = function pipeThrough(pair, options = undefined) {
  if (!pair || !(pair.writable instanceof WritableStream) || !(pair.readable instanceof ReadableStream)) throw new TypeError("Failed to execute 'pipeThrough' on 'ReadableStream': Failed to read the 'readable' property from 'ReadableWritablePair'.");
  this.pipeTo(pair.writable, options).catch(() => {});
  return pair.readable;
};
ReadableStream.from = function from(iterable) {
  const it = iterable[Symbol.asyncIterator] ? iterable[Symbol.asyncIterator]() : iterable[Symbol.iterator]();
  return new ReadableStream({
    pull(c) { return Promise.resolve(it.next()).then((x) => Promise.resolve(x.value).then((v) => { if (x.done) c.close(); else c.enqueue(v); })); },
    cancel(r) { if (typeof it.return === 'function') return it.return(r); },
  }, { highWaterMark: 0 });
};
for (const k of ['pipeTo', 'pipeThrough']) Object.defineProperty(ReadableStream.prototype, k, { enumerable: false });
Object.defineProperty(ReadableStream, 'from', { enumerable: false });
const kT = Symbol('ts');
class TransformStreamDefaultController {
  constructor(t, st) { if (t !== tok) illegal(); this[kT] = st; }
  get desiredSize() { return this[kT].rc.desiredSize; }
  enqueue(chunk = undefined) { this[kT].rc.enqueue(chunk); }
  error(e = undefined) { const st = this[kT]; try { st.rc.error(e); } catch (x) {} wsError(st.ws, e); }
  terminate() { const st = this[kT]; try { st.rc.close(); } catch (e) {} wsError(st.ws, new TypeError('The transform stream has been terminated')); }
}
class TransformStream {
  constructor(transformer = undefined, writableStrategy = undefined, readableStrategy = undefined) {
    const tr = transformer || {};
    const st = { rc: null, ws: null };
    const tc = new TransformStreamDefaultController(tok, st);
    let startP;
    // transform / flush の誤りは、読む側にも伝える
    const fail = (e) => { try { st.rc.error(e); } catch (x) {} throw e; };
    this._r = new ReadableStream({ start(c) { st.rc = c; }, cancel(reason) { wsError(st.ws, reason); if (tr.cancel) return tr.cancel.call(tr, reason); } }, readableStrategy);
    this._w = new WritableStream({
      start() { return startP; },
      write(chunk) {
        if (!tr.transform) return tc.enqueue(chunk);
        try { return Promise.resolve(tr.transform.call(tr, chunk, tc)).catch(fail); } catch (e) { fail(e); }
      },
      close() {
        let p;
        try { p = tr.flush ? tr.flush.call(tr, tc) : undefined; } catch (e) { fail(e); }
        return Promise.resolve(p).then(() => { try { st.rc.close(); } catch (e) {} }, fail);
      },
      abort(reason) { try { st.rc.error(reason); } catch (e) {} if (tr.cancel) return tr.cancel.call(tr, reason); },
    }, writableStrategy);
    st.ws = this._w[kW];
    startP = Promise.resolve(tr.start ? tr.start.call(tr, tc) : undefined);
  }
  get readable() { return this._r; }
  get writable() { return this._w; }
}
for (const k of ['_r', '_w']) Object.defineProperty(TransformStream.prototype, k, { writable: true, enumerable: false });
// TextDecoderStream / TextEncoderStream
class TextDecoderStream extends TransformStream {
  constructor(label = 'utf-8', options = undefined) {
    const d = new TextDecoder(label, options);
    super({
      transform(c, ctl) { if (!isBuf(c)) throw new TypeError('The provided value is not of type \'(ArrayBuffer or ArrayBufferView)\''); const s = d.decode(c, { stream: true }); if (s) ctl.enqueue(s); },
      flush(ctl) { const s = d.decode(); if (s) ctl.enqueue(s); },
    });
    this._d = d;
  }
  get encoding() { return this._d.encoding; }
  get fatal() { return this._d.fatal; }
  get ignoreBOM() { return this._d.ignoreBOM; }
}
Object.defineProperty(TextDecoderStream.prototype, '_d', { writable: true, enumerable: false });
class TextEncoderStream extends TransformStream {
  constructor() {
    let hi = '';
    super({
      transform(c, ctl) { let s = hi + String(c); hi = ''; const l = s.charCodeAt(s.length - 1); if (l >= 0xd800 && l < 0xdc00) { hi = s.slice(-1); s = s.slice(0, -1); } if (s) ctl.enqueue(N.utf8enc(s)); },
      flush(ctl) { if (hi) ctl.enqueue(N.utf8enc('�')); },
    });
  }
  get encoding() { return 'utf-8'; }
}
// CompressionStream / DecompressionStream（終わらなかったものは、回収されたときに捨てる）
const ZIPS = ['deflate-raw', 'deflate', 'gzip'];
const zipLeft = new FinalizationRegistry((id) => N.zipDrop(id));
function zipSides(self, name, format, out) {
  const kind = ZIPS.indexOf(String(format));
  if (kind < 0) throw new TypeError(`Failed to construct '${name}': The provided value '${format}' is not a valid enum value of type CompressionFormat.`);
  const id = N.zipNew(kind, out);
  const give = (ctl, [data, bad]) => {
    if (data.length) ctl.enqueue(data);
    if (bad) { zipLeft.unregister(self); N.zipDrop(id); throw new TypeError('The compressed data was not valid.'); }
  };
  self[kT] = new TransformStream({
    transform(c, ctl) { if (!isBuf(c)) throw new TypeError("The provided value is not of type '(ArrayBuffer or ArrayBufferView)'"); give(ctl, N.zipPush(id, c)); },
    flush(ctl) { zipLeft.unregister(self); give(ctl, N.zipEnd(id)); },
  });
  zipLeft.register(self[kT], id, self);
}
class CompressionStream {
  constructor(format) { if (!arguments.length) throw new TypeError("Failed to construct 'CompressionStream': 1 argument required, but only 0 present."); zipSides(this, 'CompressionStream', format, false); }
  get readable() { return this[kT].readable; }
  get writable() { return this[kT].writable; }
}
class DecompressionStream {
  constructor(format) { if (!arguments.length) throw new TypeError("Failed to construct 'DecompressionStream': 1 argument required, but only 0 present."); zipSides(this, 'DecompressionStream', format, true); }
  get readable() { return this[kT].readable; }
  get writable() { return this[kT].writable; }
}
for (const [n, c] of [['CompressionStream', CompressionStream], ['DecompressionStream', DecompressionStream], ['WritableStream', WritableStream], ['WritableStreamDefaultWriter', WritableStreamDefaultWriter], ['WritableStreamDefaultController', WritableStreamDefaultController], ['TransformStream', TransformStream], ['TransformStreamDefaultController', TransformStreamDefaultController], ['TextDecoderStream', TextDecoderStream], ['TextEncoderStream', TextEncoderStream]]) {
  Object.defineProperty(c.prototype, Symbol.toStringTag, { value: n, configurable: true });
  defG(n, c);
}
