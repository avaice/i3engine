// indexedDB（ページが生きている間だけメモリに持つ。IndexedDB 3.0）と navigator.storage
{
const idbTask = ((st) => (f) => { st(f, 0); })(setTimeout);
const kIR = Symbol('idbreq');
const kIDB = Symbol('idb');
const setParent = N.setEventParent;
// transaction が active なのは、イベントを配っている間と、そのあとマイクロタスクが終わるまで
const lively = new Set();
N.setCheckpointHook(() => { for (const t of lively) t.active = false; lively.clear(); });
function activate(t) { t.active = true; lively.add(t); N.armCheckpoint(); }

// ---- キー ----
const KBAD = Symbol('badkey');
const KNONE = Symbol('nokey');
const keyBad = (who) => dom(`Failed to execute '${who}': The parameter is not a valid key.`, 'DataError');
function keyOf(v, seen) {
  switch (typeof v) {
    case 'number': return v === v ? v : KBAD;
    case 'string': return v;
    case 'object': {
      if (v === null) return KBAD;
      if (v instanceof Date) { const t = v.getTime(); return t === t ? new Date(t) : KBAD; }
      if (v instanceof ArrayBuffer) return v.detached ? KBAD : v.slice(0);
      if (ArrayBuffer.isView(v)) return v.buffer.detached ? KBAD : u8of(v).slice().buffer;
      if (Array.isArray(v)) {
        seen = seen || [];
        if (seen.includes(v)) return KBAD;
        seen.push(v);
        const out = [];
        for (let i = 0; i < v.length; i++) {
          if (!Object.prototype.hasOwnProperty.call(v, i)) { seen.pop(); return KBAD; }
          const k = keyOf(v[i], seen);
          if (k === KBAD) { seen.pop(); return KBAD; }
          out.push(k);
        }
        seen.pop();
        return out;
      }
    }
  }
  return KBAD;
}
function keyOut(k) {
  if (k instanceof Date) return new Date(k.getTime());
  if (k instanceof ArrayBuffer) return k.slice(0);
  if (Array.isArray(k)) return k.map(keyOut);
  return k;
}
const krank = (v) => Array.isArray(v) ? 5 : v instanceof ArrayBuffer ? 4 : typeof v === 'string' ? 3 : v instanceof Date ? 2 : 1;
function cmpK(a, b) {
  const ta = typeof a;
  if (ta === typeof b && (ta === 'number' || ta === 'string')) return a === b ? 0 : a > b ? 1 : -1;
  const ra = krank(a), rb = krank(b);
  if (ra !== rb) return ra > rb ? 1 : -1;
  if (ra === 5) {
    const n = Math.min(a.length, b.length);
    for (let i = 0; i < n; i++) { const c = cmpK(a[i], b[i]); if (c) return c; }
    return a.length === b.length ? 0 : a.length > b.length ? 1 : -1;
  }
  if (ra === 4) {
    const x = new Uint8Array(a), y = new Uint8Array(b), n = Math.min(x.length, y.length);
    for (let i = 0; i < n; i++) if (x[i] !== y[i]) return x[i] > y[i] ? 1 : -1;
    return x.length === y.length ? 0 : x.length > y.length ? 1 : -1;
  }
  const x = ra === 2 ? a.getTime() : a, y = rb === 2 ? b.getTime() : b;
  return x === y ? 0 : x > y ? 1 : -1;
}
// キーパス
const idPart = /^[A-Za-z_$\u0080-￿][\w$\u0080-￿]*$/;
const validPath = (s) => s === '' || s.split('.').every((p) => idPart.test(p));
const hasOwn = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
function parseKeyPath(v) {
  const bad = () => dom('The keyPath argument contains an invalid key path.', 'SyntaxError');
  if (v !== null && typeof v === 'object' && typeof v[Symbol.iterator] === 'function') {
    const a = Array.from(v, String);
    if (a.length === 0 || !a.every(validPath)) throw bad();
    return Object.freeze(a);
  }
  const s = String(v);
  if (!validPath(s)) throw bad();
  return s;
}
function evalPath(v, path) {
  if (path === '') return v;
  for (const part of path.split('.')) {
    if (typeof v === 'string' && part === 'length') { v = v.length; continue; }
    if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return KNONE;
    if (typeof Blob === 'function' && v instanceof Blob && (part === 'size' || part === 'type')) { v = v[part]; continue; }
    if (typeof File === 'function' && v instanceof File && (part === 'name' || part === 'lastModified')) { v = v[part]; continue; }
    if (!hasOwn(v, part)) return KNONE;
    v = v[part];
  }
  return v;
}
// 値からキーを取り出す（無ければ KNONE、キーにならなければ KBAD）
function extractKey(v, kp) {
  if (Array.isArray(kp)) {
    const out = [];
    for (const p of kp) {
      const r = evalPath(v, p);
      if (r === KNONE) return KNONE;
      const k = keyOf(r);
      if (k === KBAD) return KBAD;
      out.push(k);
    }
    return out;
  }
  const r = evalPath(v, kp);
  return r === KNONE ? KNONE : keyOf(r);
}
function canInject(value, kp) {
  const parts = kp.split('.');
  parts.pop();
  let v = value;
  for (const p of parts) {
    if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return false;
    if (!hasOwn(v, p)) return true;
    v = v[p];
  }
  return v !== null && (typeof v === 'object' || typeof v === 'function');
}
function inject(value, kp, key) {
  const parts = kp.split('.');
  const last = parts.pop();
  let v = value;
  for (const p of parts) {
    if (!hasOwn(v, p)) Object.defineProperty(v, p, { value: {}, writable: true, enumerable: true, configurable: true });
    v = v[p];
  }
  Object.defineProperty(v, last, { value: keyOut(key), writable: true, enumerable: true, configurable: true });
}
// index に入るキー（全部）
function indexKeys(ix, v) {
  const kp = ix.keyPath;
  if (Array.isArray(kp) || !ix.multiEntry) {
    const k = extractKey(v, kp);
    return k === KNONE || k === KBAD ? [] : [k];
  }
  const r = evalPath(v, kp);
  if (r === KNONE) return [];
  if (!Array.isArray(r)) { const k = keyOf(r); return k === KBAD ? [] : [k]; }
  const out = [];
  for (let i = 0; i < r.length; i++) {
    const k = keyOf(r[i]);
    if (k === KBAD || out.some((o) => cmpK(o, k) === 0)) continue;
    out.push(k);
  }
  return out;
}

// ---- IDBKeyRange ----
const kKR = Symbol('keyrange');
class IDBKeyRange {
  constructor(t, lower, upper, lo, uo) { if (t !== tok) illegal(); this[kKR] = { lower, upper, lo, uo }; }
  get lower() { return keyOut(this[kKR].lower); }
  get upper() { return keyOut(this[kKR].upper); }
  get lowerOpen() { return this[kKR].lo; }
  get upperOpen() { return this[kKR].uo; }
  includes(k) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'includes' on 'IDBKeyRange': 1 argument required, but only 0 present.");
    const key = keyOf(k);
    if (key === KBAD) throw keyBad("includes' on 'IDBKeyRange");
    return inRange(this[kKR], key);
  }
  static only(v) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'only' on 'IDBKeyRange': 1 argument required, but only 0 present.");
    const k = keyOf(v);
    if (k === KBAD) throw keyBad("only' on 'IDBKeyRange");
    return new IDBKeyRange(tok, k, k, false, false);
  }
  static lowerBound(v, open = false) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'lowerBound' on 'IDBKeyRange': 1 argument required, but only 0 present.");
    const k = keyOf(v);
    if (k === KBAD) throw keyBad("lowerBound' on 'IDBKeyRange");
    return new IDBKeyRange(tok, k, undefined, !!open, true);
  }
  static upperBound(v, open = false) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'upperBound' on 'IDBKeyRange': 1 argument required, but only 0 present.");
    const k = keyOf(v);
    if (k === KBAD) throw keyBad("upperBound' on 'IDBKeyRange");
    return new IDBKeyRange(tok, undefined, k, true, !!open);
  }
  static bound(l, u, lo = false, uo = false) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'bound' on 'IDBKeyRange': 2 arguments required, but only ${arguments.length} present.`);
    const a = keyOf(l), b = keyOf(u);
    if (a === KBAD || b === KBAD) throw keyBad("bound' on 'IDBKeyRange");
    const c = cmpK(a, b);
    if (c > 0 || (c === 0 && (lo || uo))) throw dom("Failed to execute 'bound' on 'IDBKeyRange': The lower key is greater than the upper key.", 'DataError');
    return new IDBKeyRange(tok, a, b, !!lo, !!uo);
  }
}
function inRange(r, k) {
  if (r.lower !== undefined) { const c = cmpK(k, r.lower); if (c < 0 || (c === 0 && r.lo)) return false; }
  if (r.upper !== undefined) { const c = cmpK(k, r.upper); if (c > 0 || (c === 0 && r.uo)) return false; }
  return true;
}
// 引数 → 範囲（null は「全部」）
function toRange(q, nullOk, who) {
  if (q instanceof IDBKeyRange) return q[kKR];
  if (q === undefined || q === null) {
    if (nullOk) return null;
    throw keyBad(who);
  }
  const k = keyOf(q);
  if (k === KBAD) throw keyBad(who);
  return { lower: k, upper: k, lo: false, uo: false };
}
function toCount(c, who) {
  if (c === undefined) return 0;
  const n = Number(c);
  if (!(n >= 0 && n <= 4294967295)) throw new TypeError(`Failed to execute '${who}': Value is outside the 'unsigned long' value range.`);
  return Math.trunc(n);
}

// ---- 並んだ配列（key, primary key の順）----
// E[i].k >= key（strict なら >）になる最初の位置
function bsK(E, key, strict) {
  let lo = 0, hi = E.length;
  while (lo < hi) {
    const m = (lo + hi) >> 1, c = cmpK(E[m].k, key);
    if (strict ? c <= 0 : c < 0) lo = m + 1; else hi = m;
  }
  return lo;
}
function bsKP(E, k, p, strict) {
  let lo = 0, hi = E.length;
  while (lo < hi) {
    const m = (lo + hi) >> 1, e = E[m], c = cmpK(e.k, k) || cmpK(e.p, p);
    if (strict ? c <= 0 : c < 0) lo = m + 1; else hi = m;
  }
  return lo;
}
// 範囲に入る [s, e)
function bounds(E, r) {
  if (!r) return [0, E.length];
  const s = r.lower === undefined ? 0 : bsK(E, r.lower, r.lo);
  const e = r.upper === undefined ? E.length : bsK(E, r.upper, !r.uo);
  return [s, Math.max(s, e)];
}

// ---- データベースの中身 ----
const idbs = new Map();
function dbOf(name) {
  let D = idbs.get(name);
  if (!D) idbs.set(name, D = { name, version: 0, stores: new Map(), conns: [], txs: [], queue: [], busy: false, waiting: null });
  return D;
}
function newStore(name, keyPath, autoInc) { return { name, keyPath, autoInc, gen: 1, recs: [], indexes: new Map(), deleted: false }; }
function snapStore(st) {
  return { st, name: st.name, gen: st.gen, recs: st.recs.slice(), indexes: new Map(st.indexes), ix: [...st.indexes.values()].map((x) => ({ x, name: x.name, recs: x.recs.slice() })) };
}
function restoreStore(sn) {
  const st = sn.st;
  for (const x of st.indexes.values()) if (!sn.indexes.has(x.name) || sn.indexes.get(x.name) !== x) x.deleted = true;
  st.name = sn.name; st.gen = sn.gen; st.recs = sn.recs; st.indexes = sn.indexes;
  for (const o of sn.ix) { o.x.name = o.name; o.x.recs = o.recs; o.x.deleted = false; }
}
function touch(t, st) {
  if (t.mode !== 'readonly' && !t.snaps.has(st)) t.snaps.set(st, snapStore(st));
}
function removeRec(st, rec) {
  for (const ix of st.indexes.values()) {
    if (ix.pending) continue;
    for (const k of indexKeys(ix, rec.v)) {
      const j = bsKP(ix.recs, k, rec.p, false);
      if (j < ix.recs.length && cmpK(ix.recs[j].k, k) === 0 && cmpK(ix.recs[j].p, rec.p) === 0) ix.recs.splice(j, 1);
    }
  }
  const i = bsK(st.recs, rec.k, false);
  if (i < st.recs.length && cmpK(st.recs[i].k, rec.k) === 0) st.recs.splice(i, 1);
}
function storeInsert(t, st, key, value, noOverwrite) {
  const gen = st.gen;
  try { return storeInsert0(t, st, key, value, noOverwrite); } catch (e) { st.gen = gen; throw e; }
}
function storeInsert0(t, st, key, value, noOverwrite) {
  touch(t, st);
  if (key === undefined) {
    if (st.gen > 9007199254740992) throw dom('Failed to generate a key for the object store.', 'ConstraintError');
    key = st.gen++;
    if (st.keyPath !== null) inject(value, st.keyPath, key);
  } else if (st.autoInc && typeof key === 'number' && key >= st.gen) st.gen = key >= 9007199254740992 ? Infinity : Math.floor(key) + 1;
  const i = bsK(st.recs, key, false), old = i < st.recs.length && cmpK(st.recs[i].k, key) === 0 ? st.recs[i] : null;
  if (old && noOverwrite) throw dom('Unable to add key to object store as it already exists.', 'ConstraintError');
  const adds = [];
  for (const ix of st.indexes.values()) {
    if (ix.pending) continue;
    const ks = indexKeys(ix, value);
    if (ix.unique) {
      for (const k of ks) {
        for (let q = bsK(ix.recs, k, false); q < ix.recs.length && cmpK(ix.recs[q].k, k) === 0; q++) {
          if (cmpK(ix.recs[q].p, key) !== 0) throw dom('Unable to put a record into the object store as it violates a unique index constraint.', 'ConstraintError');
        }
      }
    }
    adds.push([ix, ks]);
  }
  if (old) removeRec(st, old);
  const rec = { k: key, p: key, v: value };
  st.recs.splice(bsK(st.recs, key, false), 0, rec);
  for (const [ix, ks] of adds) for (const k of ks) ix.recs.splice(bsKP(ix.recs, k, key, false), 0, { k, p: key });
  return key;
}
// index に今ある記録を入れる（unique が破れたら false）
function indexFill(st, ix) {
  ix.recs = [];
  for (const rec of st.recs) {
    for (const k of indexKeys(ix, rec.v)) {
      if (ix.unique) { const q = bsK(ix.recs, k, false); if (q < ix.recs.length && cmpK(ix.recs[q].k, k) === 0) return false; }
      ix.recs.splice(bsKP(ix.recs, k, rec.p, false), 0, { k, p: rec.p });
    }
  }
  return true;
}

// ---- リクエスト ----
class IDBRequest extends EventTarget {
  constructor(t) { if (t !== tok) illegal(); super(); this[kIR] = { state: 'pending', result: undefined, error: null, source: null, tx: null }; }
  get readyState() { return this[kIR].state; }
  get result() {
    if (this[kIR].state === 'pending') throw dom("Failed to read the 'result' property from 'IDBRequest': The request has not finished.", 'InvalidStateError');
    return this[kIR].result;
  }
  get error() {
    if (this[kIR].state === 'pending') throw dom("Failed to read the 'error' property from 'IDBRequest': The request has not finished.", 'InvalidStateError');
    return this[kIR].error;
  }
  get source() { return this[kIR].source; }
  get transaction() { return this[kIR].tx; }
}
onProps(IDBRequest.prototype, ['success', 'error']);
class IDBOpenDBRequest extends IDBRequest {}
onProps(IDBOpenDBRequest.prototype, ['blocked', 'upgradeneeded']);
const kV = Symbol('idbver');
const toULL = (v) => {
  const n = Number(v);
  if (!(n >= 0 && n <= 9007199254740991)) throw new TypeError("Failed to construct 'IDBVersionChangeEvent': Value is outside the 'unsigned long long' value range.");
  return Math.trunc(n);
};
class IDBVersionChangeEvent extends Event {
  constructor(type, init = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'IDBVersionChangeEvent': 1 argument required, but only 0 present.");
    super(type, init);
    const i = init || {};
    this[kV] = { o: i.oldVersion === undefined ? 0 : toULL(i.oldVersion), n: i.newVersion === undefined || i.newVersion === null ? null : toULL(i.newVersion) };
  }
  get oldVersion() { return this[kV].o; }
  get newVersion() { return this[kV].n; }
}
const fireVC = (t, type, o, n) => t.dispatchEvent(new IDBVersionChangeEvent(type, { oldVersion: o, newVersion: n }));
const abortErr = () => dom('The transaction was aborted, so the request cannot be fulfilled.', 'AbortError');

// ---- 接続のキュー（open / deleteDatabase）----
function dbNext(D) {
  if (D.busy || D.queue.length === 0) return;
  D.busy = true;
  const q = D.queue[0];
  try { if (q.del) doDelete(D, q); else doOpen(D, q); } catch (e) { dbDone(D); throw e; }
}
function dbDone(D) {
  D.queue.shift();
  D.busy = false;
  if (D.queue.length) idbTask(() => dbNext(D));
}
function openFail(D, q, err) {
  const s = q.req[kIR];
  s.state = 'done'; s.result = undefined; s.error = err; s.tx = null;
  dbDone(D);
  q.req.dispatchEvent(new Event('error', { bubbles: true, cancelable: true }));
}
function doOpen(D, q) {
  const r = q.req, s = r[kIR], old = D.version;
  const want = q.version === undefined ? (old === 0 ? 1 : old) : q.version;
  if (old > want) { openFail(D, q, dom(`The requested version (${want}) is less than the existing version (${old}).`, 'VersionError')); return; }
  if (old === want) {
    const c = new IDBDatabase(tok, D);
    s.state = 'done'; s.result = c;
    dbDone(D);
    r.dispatchEvent(new Event('success'));
    return;
  }
  for (const c of D.conns.slice()) if (!c[kIDB].closePending) fireVC(c, 'versionchange', old, want);
  const go = () => upgrade(D, q, old, want);
  if (D.conns.length) { D.waiting = go; fireVC(r, 'blocked', old, want); } else go();
}
function upgrade(D, q, old, want) {
  const r = q.req, s = r[kIR];
  const conn = new IDBDatabase(tok, D);
  const tx = new IDBTransaction(tok, conn, 'versionchange', null);
  const t = tx[kIDB];
  t.up = { q, old };
  t.metaStores = new Map(D.stores);
  for (const st of D.stores.values()) t.snaps.set(st, snapStore(st));
  D.version = want;
  conn[kIDB].version = want;
  conn[kIDB].upg = t;
  t.started = true;
  s.state = 'done'; s.result = conn; s.tx = tx;
  activate(t);
  const n = N.reportCount();
  fireVC(r, 'upgradeneeded', old, want);
  if (N.reportCount() !== n) txAbort(t, abortErr());
}
function upgradeEnd(t, ok) {
  const { q } = t.up, s = q.req[kIR], c = t.conn[kIDB];
  c.upg = null;
  s.tx = null;
  if (!ok || c.closePending) {
    c.closePending = true;
    connMaybeClosed(c);
    openFail(c.D, q, dom('The connection was closed.', 'AbortError'));
    return;
  }
  dbDone(c.D);
  q.req.dispatchEvent(new Event('success'));
}
function doDelete(D, q) {
  const r = q.req, s = r[kIR], old = D.version;
  for (const c of D.conns.slice()) if (!c[kIDB].closePending) fireVC(c, 'versionchange', old, null);
  const go = () => {
    D.version = 0;
    for (const st of D.stores.values()) st.deleted = true;
    D.stores = new Map();
    s.state = 'done'; s.result = undefined;
    dbDone(D);
    fireVC(r, 'success', old, null);
  };
  if (D.conns.length) { D.waiting = go; fireVC(r, 'blocked', old, null); } else go();
}
function connMaybeClosed(c) {
  if (!c.closePending || c.closed || c.live > 0) return;
  c.closed = true;
  const D = c.D, i = D.conns.indexOf(c.obj);
  if (i >= 0) D.conns.splice(i, 1);
  if (D.waiting && D.conns.length === 0) { const f = D.waiting; D.waiting = null; idbTask(f); }
}

// ---- IDBFactory ----
class IDBFactory {
  constructor(t) { if (t !== tok) illegal(); }
  open(name, version = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'open' on 'IDBFactory': 1 argument required, but only 0 present.");
    if (!N.mayStore()) throw dom('Access is denied for this document.', 'SecurityError');
    name = String(name);
    let v;
    if (version !== undefined) {
      const n = Math.trunc(Number(version));
      if (!(n >= 0 && n <= 9007199254740991)) throw new TypeError("Failed to execute 'open' on 'IDBFactory': Value is outside the 'unsigned long long' value range.");
      if (n === 0) throw new TypeError("Failed to execute 'open' on 'IDBFactory': The version provided must not be 0.");
      v = n;
    }
    const D = dbOf(name), r = new IDBOpenDBRequest(tok);
    D.queue.push({ req: r, version: v });
    idbTask(() => dbNext(D));
    return r;
  }
  deleteDatabase(name) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'deleteDatabase' on 'IDBFactory': 1 argument required, but only 0 present.");
    if (!N.mayStore()) throw dom('Access is denied for this document.', 'SecurityError');
    const D = dbOf(String(name)), r = new IDBOpenDBRequest(tok);
    D.queue.push({ req: r, del: true });
    idbTask(() => dbNext(D));
    return r;
  }
  databases() {
    if (!N.mayStore()) return Promise.reject(dom('Access is denied for this document.', 'SecurityError'));
    return Promise.resolve([...idbs.values()].filter((D) => D.version > 0).map((D) => ({ name: D.name, version: D.version })));
  }
  cmp(a, b) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'cmp' on 'IDBFactory': 2 arguments required, but only ${arguments.length} present.`);
    const x = keyOf(a), y = keyOf(b);
    if (x === KBAD || y === KBAD) throw keyBad("cmp' on 'IDBFactory");
    return cmpK(x, y);
  }
}

// ---- DOMStringList ----
const kLen = Symbol('len');
class DOMStringList {
  constructor(t, names) { if (t !== tok) illegal(); this[kLen] = names.length; names.forEach((n, i) => Object.defineProperty(this, i, { value: n, enumerable: true })); }
  get length() { return this[kLen]; }
  item(i) { return arguments.length === 0 ? (() => { throw new TypeError("Failed to execute 'item' on 'DOMStringList': 1 argument required, but only 0 present."); })() : (i >>> 0) < this[kLen] ? this[i >>> 0] : null; }
  contains(s) { s = String(s); for (let i = 0; i < this[kLen]; i++) if (this[i] === s) return true; return false; }
  [Symbol.iterator]() { return Array.prototype[Symbol.iterator].call(this); }
}
const nameList = (names) => new DOMStringList(tok, names.sort());

// ---- IDBDatabase ----
class IDBDatabase extends EventTarget {
  constructor(t, D) {
    if (t !== tok) illegal();
    super();
    this[kIDB] = { D, obj: this, version: D.version, closePending: false, closed: false, live: 0, upg: null };
    D.conns.push(this);
  }
  get name() { return this[kIDB].D.name; }
  get version() { return this[kIDB].version; }
  get objectStoreNames() { return nameList([...this[kIDB].D.stores.keys()]); }
  close() {
    const c = this[kIDB];
    c.closePending = true;
    connMaybeClosed(c);
  }
  transaction(stores, mode = 'readonly', options = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'transaction' on 'IDBDatabase': 1 argument required, but only 0 present.");
    const c = this[kIDB];
    let names;
    if (stores !== null && typeof stores === 'object' && typeof stores[Symbol.iterator] === 'function') names = Array.from(stores, String);
    else names = [String(stores)];
    if (c.closePending) throw dom("Failed to execute 'transaction' on 'IDBDatabase': The database connection is closing.", 'InvalidStateError');
    if (c.upg) throw dom("Failed to execute 'transaction' on 'IDBDatabase': A version change transaction is running.", 'InvalidStateError');
    names = [...new Set(names)].sort();
    if (names.length === 0) throw dom("Failed to execute 'transaction' on 'IDBDatabase': The storeNames parameter is empty.", 'InvalidAccessError');
    for (const n of names) if (!c.D.stores.has(n)) throw dom(`Failed to execute 'transaction' on 'IDBDatabase': One of the specified object stores was not found.`, 'NotFoundError');
    mode = String(mode);
    if (mode !== 'readonly' && mode !== 'readwrite') throw new TypeError(`Failed to execute 'transaction' on 'IDBDatabase': The provided value '${mode}' is not a valid enum value of type IDBTransactionMode.`);
    let dur = 'default';
    if (options !== undefined && options !== null && options.durability !== undefined) {
      dur = String(options.durability);
      if (dur !== 'default' && dur !== 'strict' && dur !== 'relaxed') throw new TypeError(`Failed to execute 'transaction' on 'IDBDatabase': The provided value '${dur}' is not a valid enum value of type IDBTransactionDurability.`);
    }
    const tx = new IDBTransaction(tok, this, mode, new Set(names));
    tx[kIDB].durability = dur;
    return tx;
  }
  createObjectStore(name, options = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'createObjectStore' on 'IDBDatabase': 1 argument required, but only 0 present.");
    name = String(name);
    const c = this[kIDB], t = c.upg;
    if (!t) throw dom("Failed to execute 'createObjectStore' on 'IDBDatabase': The database is not running a version change transaction.", 'InvalidStateError');
    if (!t.active) throw dom("Failed to execute 'createObjectStore' on 'IDBDatabase': The transaction is not active.", 'TransactionInactiveError');
    let kp = null, auto = false;
    if (options !== undefined && options !== null) {
      if (typeof options !== 'object' && typeof options !== 'function') throw new TypeError("Failed to execute 'createObjectStore' on 'IDBDatabase': The provided value is not of type 'IDBObjectStoreParameters'.");
      const k = options.keyPath;
      if (k !== undefined && k !== null) kp = parseKeyPath(k);
      auto = !!options.autoIncrement;
    }
    if (c.D.stores.has(name)) throw dom("Failed to execute 'createObjectStore' on 'IDBDatabase': An object store with the specified name already exists.", 'ConstraintError');
    if (auto && (kp === '' || Array.isArray(kp))) throw dom("Failed to execute 'createObjectStore' on 'IDBDatabase': The autoIncrement option was set but the keyPath option was empty or an array.", 'InvalidAccessError');
    const st = newStore(name, kp, auto);
    c.D.stores.set(name, st);
    return t.obj.objectStore(name);
  }
  deleteObjectStore(name) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'deleteObjectStore' on 'IDBDatabase': 1 argument required, but only 0 present.");
    name = String(name);
    const c = this[kIDB], t = c.upg;
    if (!t) throw dom("Failed to execute 'deleteObjectStore' on 'IDBDatabase': The database is not running a version change transaction.", 'InvalidStateError');
    if (!t.active) throw dom("Failed to execute 'deleteObjectStore' on 'IDBDatabase': The transaction is not active.", 'TransactionInactiveError');
    const st = c.D.stores.get(name);
    if (!st) throw dom("Failed to execute 'deleteObjectStore' on 'IDBDatabase': The specified object store was not found.", 'NotFoundError');
    c.D.stores.delete(name);
    st.deleted = true;
    for (const ix of st.indexes.values()) ix.deleted = true;
  }
}
onProps(IDBDatabase.prototype, ['abort', 'close', 'error', 'versionchange']);

// ---- トランザクション ----
function conflicts(a, b) {
  if (a.mode === 'readonly' && b.mode === 'readonly') return false;
  if (!a.scope || !b.scope) return true;
  for (const n of a.scope) if (b.scope.has(n)) return true;
  return false;
}
function canStart(t) {
  for (const o of t.D.txs) {
    if (o === t) return true;
    if (!o.finished && conflicts(o, t)) return false;
  }
  return true;
}
function kickAll(D) { for (const o of D.txs) if (!o.started) txKick(o); }
function txKick(t) {
  if (t.sched || t.done) return;
  t.sched = true;
  idbTask(() => { t.sched = false; txStep(t); });
}
class IDBTransaction extends EventTarget {
  constructor(tk, conn, mode, scope) {
    if (tk !== tok) illegal();
    super();
    const c = conn[kIDB];
    const t = this[kIDB] = { obj: this, conn, c, D: c.D, mode, scope, queue: [], handles: new Map(), snaps: new Map(), active: true, finished: false, done: false, started: false, sched: false, error: null, up: null, durability: 'default', commit: false, metaStores: null };
    c.live++;
    c.D.txs.push(t);
    activate(t);
    setParent(this, conn);
    txKick(t);
  }
  get db() { return this[kIDB].conn; }
  get mode() { return this[kIDB].mode; }
  get durability() { return this[kIDB].durability; }
  get error() { return this[kIDB].error; }
  get objectStoreNames() {
    const t = this[kIDB];
    return nameList(t.scope ? [...t.scope] : [...t.D.stores.keys()]);
  }
  objectStore(name) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'objectStore' on 'IDBTransaction': 1 argument required, but only 0 present.");
    name = String(name);
    const t = this[kIDB];
    if (t.finished) throw dom("Failed to execute 'objectStore' on 'IDBTransaction': The transaction has finished.", 'InvalidStateError');
    const st = t.D.stores.get(name);
    if (!st || (t.scope && !t.scope.has(name))) throw dom("Failed to execute 'objectStore' on 'IDBTransaction': The specified object store was not found.", 'NotFoundError');
    let h = t.handles.get(st);
    if (!h) t.handles.set(st, h = new IDBObjectStore(tok, st, this));
    return h;
  }
  abort() {
    const t = this[kIDB];
    if (t.finished || t.commit) throw dom("Failed to execute 'abort' on 'IDBTransaction': The transaction is inactive or finished.", 'InvalidStateError');
    txAbort(t, null);
  }
  commit() {
    const t = this[kIDB];
    if (t.finished || !t.active) throw dom("Failed to execute 'commit' on 'IDBTransaction': The transaction is not active.", 'TransactionInactiveError');
    t.commit = true;
    t.active = false;
  }
}
onProps(IDBTransaction.prototype, ['abort', 'complete', 'error']);
function txStep(t) {
  if (t.done || t.finished) return;
  t.active = false;
  if (!t.started) {
    if (!canStart(t)) return;
    t.started = true;
  }
  const it = t.queue.shift();
  if (!it) { txComplete(t); return; }
  if (!it.r) {
    try { it.exec(); } catch (e) { txAbort(t, e); return; }
    txKick(t);
    return;
  }
  let ok = true, res, err;
  try { res = it.exec(); } catch (e) { ok = false; err = e; }
  const s = it.r[kIR];
  s.state = 'done';
  txKick(t);
  activate(t);
  const n = N.reportCount();
  if (ok) {
    s.result = res; s.error = null;
    it.r.dispatchEvent(new Event('success'));
    if (N.reportCount() !== n && !t.commit) txAbort(t, abortErr());
  } else {
    s.result = undefined; s.error = err;
    const go = it.r.dispatchEvent(new Event('error', { bubbles: true, cancelable: true }));
    if (N.reportCount() !== n && !t.commit) txAbort(t, abortErr());
    else if (go) txAbort(t, err);
  }
}
function txRelease(t) {
  const D = t.D, i = D.txs.indexOf(t);
  if (i >= 0) D.txs.splice(i, 1);
  t.conn[kIDB].live--;
  connMaybeClosed(t.c);
  kickAll(D);
}
function txComplete(t) {
  t.finished = true; t.done = true;
  if (t.up) { t.c.upg = null; t.scope = new Set(t.D.stores.keys()); }
  t.snaps = new Map();
  txRelease(t);
  t.obj.dispatchEvent(new Event('complete'));
  if (t.up) upgradeEnd(t, true);
}
function txAbort(t, err) {
  if (t.finished) return;
  t.finished = true; t.active = false; t.error = err;
  // 変更を戻す
  for (const sn of t.snaps.values()) restoreStore(sn);
  for (const [st, h] of t.handles) { h[kIDB].name = st.name; for (const [x, ih] of h[kIDB].ix) ih[kIDB].name = x.name; }
  if (t.up) {
    const D = t.D;
    for (const st of D.stores.values()) { st.deleted = true; for (const x of st.indexes.values()) x.deleted = true; }
    D.stores = t.metaStores;
    for (const st of D.stores.values()) st.deleted = false;
    D.version = t.up.old;
    t.c.version = t.up.old;
    t.c.closePending = true;
  }
  t.snaps = new Map();
  const pend = t.queue.splice(0);
  idbTask(() => {
    t.done = true;
    for (const it of pend) {
      const s = it.r[kIR];
      s.state = 'done'; s.result = undefined; s.error = abortErr();
      it.r.dispatchEvent(new Event('error', { bubbles: true, cancelable: true }));
    }
    txRelease(t);
    t.obj.dispatchEvent(new Event('abort', { bubbles: true }));
    if (t.up) upgradeEnd(t, false);
  });
}
// 値を複製する間、transaction は非アクティブ
function cloneIn(t, value, who) {
  const was = t.active;
  t.active = false;
  try { return cloneT(value, undefined, who); } finally { t.active = was; }
}
// 要求を積む（r は IDBRequest）
function enqueue(t, r, exec) {
  t.queue.push({ r, exec });
  txKick(t);
}
function newRequest(t, source, exec) {
  const r = new IDBRequest(tok), s = r[kIR];
  s.source = source; s.tx = t.obj;
  setParent(r, t.obj);
  enqueue(t, r, exec);
  return r;
}
const inactive = (who) => dom(`Failed to execute '${who}': The transaction is not active.`, 'TransactionInactiveError');
const deletedErr = (who) => dom(`Failed to execute '${who}': The object store has been deleted.`, 'InvalidStateError');

// getAll / getAllKeys / getAllRecords（query と count、または IDBGetAllOptions）
class IDBRecord {
  constructor(tk, key, primaryKey, value) { if (tk !== tok) illegal(); this[kRec] = { key, primaryKey, value }; }
  get key() { return this[kRec].key; }
  get primaryKey() { return this[kRec].primaryKey; }
  get value() { return this[kRec].value; }
}
const kRec = Symbol('idbrecord');
function allImpl(self, isIx, who, mode, q, count) {
  const h = self[kIDB], x = isIx ? h.x : null, st = isIx ? x.store : h.st, t = isIx ? h.store[kIDB].t : h.t;
  const W = `${who}' on '${isIx ? 'IDBIndex' : 'IDBObjectStore'}`;
  let query = q, dir = 'next';
  if (who === 'getAllRecords' || (q !== null && typeof q === 'object' && !(q instanceof IDBKeyRange) && !Array.isArray(q) && !(q instanceof Date) && !isBuf(q))) {
    if (q !== undefined && q !== null && typeof q !== 'object' && typeof q !== 'function') throw new TypeError(`Failed to execute '${W}': The provided value is not of type 'IDBGetAllOptions'.`);
    const o = q === undefined || q === null ? {} : q;
    query = o.query;
    if (o.count !== undefined) count = o.count;
    if (o.direction !== undefined) {
      dir = String(o.direction);
      if (!dirs.includes(dir)) throw new TypeError(`Failed to execute '${W}': The provided value '${dir}' is not a valid enum value of type IDBCursorDirection.`);
    }
  }
  const n = count === undefined ? 0 : toCount(count, W);
  if (st.deleted || (x && x.deleted)) throw dom(`Failed to execute '${W}': The ${isIx ? 'index or its ' : ''}object store has been deleted.`, 'InvalidStateError');
  if (!t.active || t.finished) throw inactive(W);
  const r = toRange(query, true, W);
  return newRequest(t, self, () => {
    const E = x ? x.recs : st.recs, S = st.recs, [s, e] = bounds(E, r);
    const uniq = dir === 'nextunique' || dir === 'prevunique';
    let list = E.slice(s, e);
    if (uniq) list = list.filter((ent, i, a) => i === 0 || cmpK(a[i - 1].k, ent.k) !== 0);
    if (dir === 'prev' || dir === 'prevunique') list.reverse();
    if (n && list.length > n) list = list.slice(0, n);
    return list.map((ent) => {
      if (mode === 'keys') return keyOut(x ? ent.p : ent.k);
      const v = cloneT(x ? S[bsK(S, ent.p, false)].v : ent.v);
      return mode === 'values' ? v : new IDBRecord(tok, keyOut(ent.k), keyOut(ent.p), v);
    });
  });
}

// ---- IDBObjectStore ----
const need = (n, args, who, iface) => { if (args.length < n) throw new TypeError(`Failed to execute '${who}' on '${iface}': ${n} argument${n > 1 ? 's' : ''} required, but only ${args.length} present.`); };
class IDBObjectStore {
  constructor(tk, st, tx) { if (tk !== tok) illegal(); this[kIDB] = { st, tx, t: tx[kIDB], ix: new Map(), name: st.name }; }
  get name() { return this[kIDB].name; }
  set name(v) {
    v = String(v);
    const h = this[kIDB], { st, t } = h, D = t.D;
    if (t.mode !== 'versionchange') throw dom("Failed to set the 'name' property on 'IDBObjectStore': The database is not running a version change transaction.", 'InvalidStateError');
    if (st.deleted) throw dom("Failed to set the 'name' property on 'IDBObjectStore': The object store has been deleted.", 'InvalidStateError');
    if (!t.active) throw inactive("set the 'name' property on 'IDBObjectStore");
    if (v === h.name) return;
    if (D.stores.has(v)) throw dom("Failed to set the 'name' property on 'IDBObjectStore': An object store with the specified name already exists.", 'ConstraintError');
    D.stores.delete(st.name);
    st.name = v; h.name = v;
    D.stores.set(v, st);
  }
  get keyPath() { const h = this[kIDB], k = h.st.keyPath; return Array.isArray(k) ? (h.kp || (h.kp = Object.freeze(k.slice()))) : k; }
  get indexNames() { const st = this[kIDB].st; return nameList(st.deleted ? [] : [...st.indexes.keys()]); }
  get transaction() { return this[kIDB].tx; }
  get autoIncrement() { return this[kIDB].st.autoInc; }
  _w(who, key, value, over) {
    const { st, tx, t } = this[kIDB];
    const W = `${who}' on 'IDBObjectStore`;
    if (st.deleted) throw deletedErr(W);
    if (!t.active || t.finished) throw inactive(W);
    if (t.mode === 'readonly') throw dom(`Failed to execute '${W}': The transaction is read-only.`, 'ReadOnlyError');
    let k;
    if (st.keyPath !== null && key !== undefined) throw dom(`Failed to execute '${W}': The object store uses in-line keys and the key parameter was provided.`, 'DataError');
    if (st.keyPath === null && key === undefined && !st.autoInc) throw dom(`Failed to execute '${W}': The object store uses out-of-line keys and has no key generator and the key parameter was not provided.`, 'DataError');
    if (key !== undefined) { k = keyOf(key); if (k === KBAD) throw keyBad(W); }
    const v = cloneIn(t, value, W);
    if (st.keyPath !== null) {
      const x = extractKey(v, st.keyPath);
      if (x === KBAD) throw dom(`Failed to execute '${W}': Evaluating the object store's key path yielded a value that is not a valid key.`, 'DataError');
      if (x === KNONE) {
        if (!st.autoInc) throw dom(`Failed to execute '${W}': Evaluating the object store's key path did not yield a value.`, 'DataError');
        if (!canInject(v, st.keyPath)) throw dom(`Failed to execute '${W}': A generated key could not be inserted into the value.`, 'DataError');
      } else k = x;
    }
    return newRequest(t, this, () => keyOut(storeInsert(t, st, k, v, !over)));
  }
  put(value, key = undefined) { need(1, arguments, 'put', 'IDBObjectStore'); return this._w('put', key, value, true); }
  add(value, key = undefined) { need(1, arguments, 'add', 'IDBObjectStore'); return this._w('add', key, value, false); }
  delete(query) {
    need(1, arguments, 'delete', 'IDBObjectStore');
    const { st, t } = this[kIDB], W = "delete' on 'IDBObjectStore";
    if (st.deleted) throw deletedErr(W);
    if (!t.active || t.finished) throw inactive(W);
    if (t.mode === 'readonly') throw dom(`Failed to execute '${W}': The transaction is read-only.`, 'ReadOnlyError');
    const r = toRange(query, false, W);
    return newRequest(t, this, () => {
      touch(t, st);
      const [s, e] = bounds(st.recs, r);
      for (const rec of st.recs.slice(s, e)) removeRec(st, rec);
      return undefined;
    });
  }
  clear() {
    const { st, t } = this[kIDB], W = "clear' on 'IDBObjectStore";
    if (st.deleted) throw deletedErr(W);
    if (!t.active || t.finished) throw inactive(W);
    if (t.mode === 'readonly') throw dom(`Failed to execute '${W}': The transaction is read-only.`, 'ReadOnlyError');
    return newRequest(t, this, () => {
      touch(t, st);
      st.recs = [];
      for (const ix of st.indexes.values()) ix.recs = [];
      return undefined;
    });
  }
  _r(who, query, nullOk, count, run) {
    const { st, t } = this[kIDB], W = `${who}' on 'IDBObjectStore`;
    if (st.deleted) throw deletedErr(W);
    if (!t.active || t.finished) throw inactive(W);
    const r = toRange(query, nullOk, W);
    const n = count === undefined ? 0 : toCount(count, W);
    return newRequest(t, this, () => run(st.recs, r, n));
  }
  get(query) { need(1, arguments, 'get', 'IDBObjectStore'); return this._r('get', query, false, undefined, (E, r) => { const [s, e] = bounds(E, r); return s < e ? cloneT(E[s].v) : undefined; }); }
  getKey(query) { need(1, arguments, 'getKey', 'IDBObjectStore'); return this._r('getKey', query, false, undefined, (E, r) => { const [s, e] = bounds(E, r); return s < e ? keyOut(E[s].k) : undefined; }); }
  getAll(query = null, count = undefined) { return allImpl(this, false, 'getAll', 'values', query, count); }
  getAllKeys(query = null, count = undefined) { return allImpl(this, false, 'getAllKeys', 'keys', query, count); }
  getAllRecords(options = undefined) { return allImpl(this, false, 'getAllRecords', 'records', options, undefined); }
  count(query = null) { return this._r('count', query, true, undefined, (E, r) => { const [s, e] = bounds(E, r); return e - s; }); }
  openCursor(query = null, direction = 'next') { return openCursor(this, 'openCursor', query, direction, false); }
  openKeyCursor(query = null, direction = 'next') { return openCursor(this, 'openKeyCursor', query, direction, true); }
  index(name) {
    need(1, arguments, 'index', 'IDBObjectStore');
    name = String(name);
    const { st, tx, t, ix } = this[kIDB];
    if (st.deleted) throw deletedErr("index' on 'IDBObjectStore");
    if (t.finished) throw dom("Failed to execute 'index' on 'IDBObjectStore': The transaction has finished.", 'InvalidStateError');
    const x = st.indexes.get(name);
    if (!x) throw dom("Failed to execute 'index' on 'IDBObjectStore': The specified index was not found.", 'NotFoundError');
    let h = ix.get(x);
    if (!h) ix.set(x, h = new IDBIndex(tok, x, this));
    return h;
  }
  createIndex(name, keyPath, options = undefined) {
    need(2, arguments, 'createIndex', 'IDBObjectStore');
    name = String(name);
    const { st, t, ix } = this[kIDB], W = "createIndex' on 'IDBObjectStore";
    if (t.mode !== 'versionchange') throw dom(`Failed to execute '${W}': The database is not running a version change transaction.`, 'InvalidStateError');
    if (st.deleted) throw deletedErr(W);
    if (!t.active) throw inactive(W);
    const kp = parseKeyPath(keyPath);
    let unique = false, multi = false;
    if (options !== undefined && options !== null) { unique = !!options.unique; multi = !!options.multiEntry; }
    if (st.indexes.has(name)) throw dom(`Failed to execute '${W}': An index with the specified name already exists.`, 'ConstraintError');
    if (Array.isArray(kp) && multi) throw dom(`Failed to execute '${W}': The keyPath argument was an array and the multiEntry option is true.`, 'InvalidAccessError');
    const x = { name, store: st, keyPath: kp, unique, multiEntry: multi, recs: [], deleted: false, pending: true };
    st.indexes.set(name, x);
    // 先に出した要求が済んでから、今ある記録を入れる
    t.queue.push({ r: null, exec: () => {
      if (x.deleted || st.deleted) return;
      if (!indexFill(st, x)) throw dom('Unable to add an index: existing records violate the unique constraint.', 'ConstraintError');
      x.pending = false;
    } });
    txKick(t);
    return this.index(name);
  }
  deleteIndex(name) {
    need(1, arguments, 'deleteIndex', 'IDBObjectStore');
    name = String(name);
    const { st, t } = this[kIDB], W = "deleteIndex' on 'IDBObjectStore";
    if (t.mode !== 'versionchange') throw dom(`Failed to execute '${W}': The database is not running a version change transaction.`, 'InvalidStateError');
    if (st.deleted) throw deletedErr(W);
    if (!t.active) throw inactive(W);
    const x = st.indexes.get(name);
    if (!x) throw dom(`Failed to execute '${W}': The specified index was not found.`, 'NotFoundError');
    st.indexes.delete(name);
    x.deleted = true;
  }
}

// ---- IDBIndex ----
class IDBIndex {
  constructor(tk, x, store) { if (tk !== tok) illegal(); this[kIDB] = { x, store, name: x.name }; }
  get name() { return this[kIDB].name; }
  set name(v) {
    v = String(v);
    const h = this[kIDB], { x, store } = h, st = x.store, t = store[kIDB].t;
    const W = "set the 'name' property on 'IDBIndex";
    if (t.mode !== 'versionchange') throw dom(`Failed to ${W}': The database is not running a version change transaction.`, 'InvalidStateError');
    if (x.deleted || st.deleted) throw dom(`Failed to ${W}': The index or its object store has been deleted.`, 'InvalidStateError');
    if (!t.active) throw inactive(W);
    if (v === h.name) return;
    if (st.indexes.has(v)) throw dom(`Failed to ${W}': An index with the specified name already exists.`, 'ConstraintError');
    st.indexes.delete(x.name);
    x.name = v; h.name = v;
    st.indexes.set(v, x);
  }
  get objectStore() { return this[kIDB].store; }
  get keyPath() { const h = this[kIDB], k = h.x.keyPath; return Array.isArray(k) ? (h.kp || (h.kp = Object.freeze(k.slice()))) : k; }
  get multiEntry() { return this[kIDB].x.multiEntry; }
  get unique() { return this[kIDB].x.unique; }
  _r(who, query, nullOk, count, run) {
    const { x, store } = this[kIDB], st = x.store, t = store[kIDB].t, W = `${who}' on 'IDBIndex`;
    if (x.deleted || st.deleted) throw dom(`Failed to execute '${W}': The index or its object store has been deleted.`, 'InvalidStateError');
    if (!t.active || t.finished) throw inactive(W);
    const r = toRange(query, nullOk, W);
    const n = count === undefined ? 0 : toCount(count, W);
    return newRequest(t, this, () => run(x.recs, r, n, st.recs));
  }
  get(query) {
    need(1, arguments, 'get', 'IDBIndex');
    return this._r('get', query, false, undefined, (E, r, n, S) => { const [s, e] = bounds(E, r); return s < e ? cloneT(S[bsK(S, E[s].p, false)].v) : undefined; });
  }
  getKey(query) { need(1, arguments, 'getKey', 'IDBIndex'); return this._r('getKey', query, false, undefined, (E, r) => { const [s, e] = bounds(E, r); return s < e ? keyOut(E[s].p) : undefined; }); }
  getAll(query = null, count = undefined) { return allImpl(this, true, 'getAll', 'values', query, count); }
  getAllKeys(query = null, count = undefined) { return allImpl(this, true, 'getAllKeys', 'keys', query, count); }
  getAllRecords(options = undefined) { return allImpl(this, true, 'getAllRecords', 'records', options, undefined); }
  count(query = null) { return this._r('count', query, true, undefined, (E, r) => { const [s, e] = bounds(E, r); return e - s; }); }
  openCursor(query = null, direction = 'next') { return openCursor(this, 'openCursor', query, direction, false); }
  openKeyCursor(query = null, direction = 'next') { return openCursor(this, 'openKeyCursor', query, direction, true); }
}

// ---- IDBCursor ----
const kC = Symbol('idbcursor');
const dirs = ['next', 'nextunique', 'prev', 'prevunique'];
function openCursor(src, who, query, direction, keyOnly) {
  const isIx = src instanceof IDBIndex;
  const x = isIx ? src[kIDB].x : null, st = isIx ? x.store : src[kIDB].st;
  const t = isIx ? src[kIDB].store[kIDB].t : src[kIDB].t;
  const W = `${who}' on '${isIx ? 'IDBIndex' : 'IDBObjectStore'}`;
  direction = String(direction);
  if (!dirs.includes(direction)) throw new TypeError(`Failed to execute '${W}': The provided value '${direction}' is not a valid enum value of type IDBCursorDirection.`);
  if (st.deleted || (x && x.deleted)) throw dom(`Failed to execute '${W}': The ${isIx ? 'index or its ' : ''}object store has been deleted.`, 'InvalidStateError');
  if (!t.active || t.finished) throw inactive(W);
  const range = toRange(query, true, W);
  const c = new (keyOnly ? IDBCursor : IDBCursorWithValue)(tok);
  const k = c[kC] = { src, x, st, t, dir: direction, range, keyOnly, pos: null, key: undefined, pk: undefined, kOut: undefined, pkOut: undefined, val: undefined, got: false, req: null };
  const r = new IDBRequest(tok);
  r[kIR].source = src; r[kIR].tx = t.obj;
  setParent(r, t.obj);
  k.req = r;
  enqueue(t, r, () => cursorStep(c, undefined, undefined, 1));
  return r;
}
// 次の位置へ（count 回）。見つからなければ null
function cursorStep(c, target, tpk, count) {
  const k = c[kC], E = k.x ? k.x.recs : k.st.recs;
  const [s, e] = bounds(E, k.range);
  const fwd = k.dir === 'next' || k.dir === 'nextunique', uniq = k.dir === 'nextunique' || k.dir === 'prevunique';
  let found = null;
  for (let n = 0; n < count; n++) {
    let i;
    if (fwd) {
      i = s;
      if (k.pos) i = Math.max(i, uniq ? bsK(E, k.pos.k, true) : bsKP(E, k.pos.k, k.pos.p, true));
      if (target !== undefined && n === 0) i = Math.max(i, tpk !== undefined ? bsKP(E, target, tpk, false) : bsK(E, target, false));
      if (i >= e) { found = null; break; }
    } else {
      i = e - 1;
      if (k.pos) i = Math.min(i, uniq ? bsK(E, k.pos.k, false) - 1 : bsKP(E, k.pos.k, k.pos.p, false) - 1);
      if (target !== undefined && n === 0) i = Math.min(i, tpk !== undefined ? bsKP(E, target, tpk, true) - 1 : bsK(E, target, true) - 1);
      if (i < s) { found = null; break; }
      if (uniq) while (i > s && cmpK(E[i - 1].k, E[i].k) === 0) i--;
    }
    found = E[i];
    k.pos = { k: found.k, p: found.p };
  }
  if (!found) { k.got = false; k.val = undefined; return null; }
  k.key = found.k; k.pk = found.p; k.kOut = keyOut(found.k); k.pkOut = keyOut(found.p);
  if (!k.keyOnly) {
    if (k.x) { const S = k.st.recs; k.val = cloneT(S[bsK(S, found.p, false)].v); } else k.val = cloneT(found.v);
  }
  k.got = true;
  return c;
}
class IDBCursor {
  constructor(tk) { if (tk !== tok) illegal(); }
  get source() { return this[kC].src; }
  get direction() { return this[kC].dir; }
  get key() { return this[kC].kOut; }
  get primaryKey() { return this[kC].pkOut; }
  get request() { return this[kC].req; }
  _chk(who) {
    const k = this[kC], W = `${who}' on 'IDBCursor`;
    if (!k.t.active || k.t.finished) throw inactive(W);
    if (k.st.deleted || (k.x && k.x.deleted)) throw dom(`Failed to execute '${W}': The cursor's source has been deleted.`, 'InvalidStateError');
    if (!k.got) throw dom(`Failed to execute '${W}': The cursor is being iterated or has iterated past its end.`, 'InvalidStateError');
    return k;
  }
  _go(k, target, tpk, count) {
    k.got = false;
    const s = k.req[kIR];
    s.state = 'pending'; s.result = undefined; s.error = null;
    enqueue(k.t, k.req, () => cursorStep(this, target, tpk, count));
  }
  advance(count) {
    need(1, arguments, 'advance', 'IDBCursor');
    const n = Number(count);
    if (!(n >= 0 && n <= 4294967295)) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': Value is outside the 'unsigned long' value range.");
    if (Math.trunc(n) === 0) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': A count argument with value 0 (zero) was supplied, must be greater than 0.");
    const k = this._chk('advance');
    this._go(k, undefined, undefined, Math.trunc(n));
  }
  continue(key = undefined) {
    const k = this._chk('continue');
    let target;
    if (key !== undefined) {
      target = keyOf(key);
      if (target === KBAD) throw keyBad("continue' on 'IDBCursor");
      const c = cmpK(target, k.pos.k), fwd = k.dir === 'next' || k.dir === 'nextunique';
      if (fwd ? c <= 0 : c >= 0) throw dom("Failed to execute 'continue' on 'IDBCursor': The parameter is less than or equal to this cursor's position.", 'DataError');
    }
    this._go(k, target, undefined, 1);
  }
  continuePrimaryKey(key, primaryKey) {
    need(2, arguments, 'continuePrimaryKey', 'IDBCursor');
    const k = this[kC], W = "continuePrimaryKey' on 'IDBCursor";
    if (!k.t.active || k.t.finished) throw inactive(W);
    if (k.st.deleted || (k.x && k.x.deleted)) throw dom(`Failed to execute '${W}': The cursor's source has been deleted.`, 'InvalidStateError');
    if (!k.x) throw dom(`Failed to execute '${W}': The cursor's source is not an index.`, 'InvalidAccessError');
    if (k.dir !== 'next' && k.dir !== 'prev') throw dom(`Failed to execute '${W}': The cursor's direction is not 'next' or 'prev'.`, 'InvalidAccessError');
    if (!k.got) throw dom(`Failed to execute '${W}': The cursor is being iterated or has iterated past its end.`, 'InvalidStateError');
    const a = keyOf(key), b = keyOf(primaryKey);
    if (a === KBAD || b === KBAD) throw keyBad(W);
    const c = cmpK(a, k.pos.k), fwd = k.dir === 'next';
    if (fwd ? (c < 0 || (c === 0 && cmpK(b, k.pos.p) <= 0)) : (c > 0 || (c === 0 && cmpK(b, k.pos.p) >= 0))) throw dom(`Failed to execute '${W}': The parameters are less than or equal to this cursor's position.`, 'DataError');
    this._go(k, a, b, 1);
  }
  update(value) {
    need(1, arguments, 'update', 'IDBCursor');
    const k = this[kC], W = "update' on 'IDBCursor";
    if (!k.t.active || k.t.finished) throw inactive(W);
    if (k.st.deleted || (k.x && k.x.deleted)) throw dom(`Failed to execute '${W}': The cursor's source has been deleted.`, 'InvalidStateError');
    if (k.t.mode === 'readonly') throw dom(`Failed to execute '${W}': The transaction is read-only.`, 'ReadOnlyError');
    if (!k.got || k.keyOnly) throw dom(`Failed to execute '${W}': The cursor is being iterated, has iterated past its end, or is a key cursor.`, 'InvalidStateError');
    const v = cloneIn(k.t, value, W), st = k.st;
    if (st.keyPath !== null) {
      const x = extractKey(v, st.keyPath);
      if (x === KBAD || x === KNONE || cmpK(x, k.pk) !== 0) throw dom(`Failed to execute '${W}': The effective key of the provided value differs from the cursor's primary key.`, 'DataError');
    }
    const pk = k.pk, t = k.t;
    return newRequest(t, this, () => keyOut(storeInsert(t, st, pk, v, false)));
  }
  delete() {
    const k = this[kC], W = "delete' on 'IDBCursor";
    if (!k.t.active || k.t.finished) throw inactive(W);
    if (k.st.deleted || (k.x && k.x.deleted)) throw dom(`Failed to execute '${W}': The cursor's source has been deleted.`, 'InvalidStateError');
    if (k.t.mode === 'readonly') throw dom(`Failed to execute '${W}': The transaction is read-only.`, 'ReadOnlyError');
    if (!k.got || k.keyOnly) throw dom(`Failed to execute '${W}': The cursor is being iterated, has iterated past its end, or is a key cursor.`, 'InvalidStateError');
    const pk = k.pk, st = k.st, t = k.t;
    return newRequest(t, this, () => {
      touch(t, st);
      const i = bsK(st.recs, pk, false);
      if (i < st.recs.length && cmpK(st.recs[i].k, pk) === 0) removeRec(st, st.recs[i]);
      return undefined;
    });
  }
}
class IDBCursorWithValue extends IDBCursor {
  get value() { return this[kC].val; }
}

for (const [n, c] of [['IDBRequest', IDBRequest], ['IDBOpenDBRequest', IDBOpenDBRequest], ['IDBFactory', IDBFactory], ['IDBKeyRange', IDBKeyRange], ['IDBDatabase', IDBDatabase], ['IDBTransaction', IDBTransaction], ['IDBObjectStore', IDBObjectStore], ['IDBIndex', IDBIndex], ['IDBCursor', IDBCursor], ['IDBCursorWithValue', IDBCursorWithValue], ['IDBVersionChangeEvent', IDBVersionChangeEvent], ['DOMStringList', DOMStringList], ['IDBRecord', IDBRecord]]) {
  Object.defineProperty(c.prototype, Symbol.toStringTag, { value: n, configurable: true });
  defG(n, c);
}
{ const f = new IDBFactory(tok); Object.defineProperty(gl, 'indexedDB', { get() { return f; }, enumerable: true, configurable: true }); }

}

// ---- navigator.storage ----
// 保存できない文書では TypeError（Storage Standard の obtain a local storage shelf の失敗）
const shelf = (v) => N.mayStore() ? Promise.resolve(v) : Promise.reject(new TypeError('Storage is not available for this document.'));
class StorageManager {
  constructor(t) { if (t !== tok) illegal(); }
  estimate() { return shelf({ quota: 50 * 1024 * 1024, usage: 0, usageDetails: {} }); }
  persisted() { return shelf(false); }
  persist() { return shelf(false); }
  getDirectory() { return Promise.reject(dom('Storage directory access is denied.', 'SecurityError')); }
}
Object.defineProperty(StorageManager.prototype, Symbol.toStringTag, { value: 'StorageManager', configurable: true });
defG('StorageManager', StorageManager);
{ const s = new StorageManager(tok); Object.defineProperty(Navigator.prototype, 'storage', { get() { return s; }, enumerable: true, configurable: true }); }
