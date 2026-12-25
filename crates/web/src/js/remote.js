// 出どころが同じ別のフレームのオブジェクト。相手の VM にある実物を、番号で指す Proxy として見せる。
// 出どころは、呼ぶたびに N.frameCall が確かめる
const links = new WeakMap(); // iframe → 相手
let upLink = null;           // 親
const remotes = new WeakMap(); // Proxy → { link, id }
const WELL_KNOWN = new Map(Object.getOwnPropertyNames(Symbol).filter((k) => typeof Symbol[k] === 'symbol').map((k) => [Symbol[k], k]));
const releases = new FinalizationRegistry(({ link, rec }) => {
  if (link.theirs.get(rec.id)?.rec === rec) link.theirs.delete(rec.id);
  if (N.framePeer(link.to) === link.serial) N.frameCall(link.to, JSON.stringify(['free', rec.id, rec.n]));
});

// to（iframe か 1 = 親）の文書に触れるなら、その相手。文書が替わっていれば作り直す
function linkOf(to) {
  const serial = N.framePeer(to);
  if (!serial) return null;
  const old = to === 1 ? upLink : links.get(to);
  if (old && old.serial === serial) return old;
  const link = { to, serial, win: to === 1 ? frameParent : to.contentWindow, mine: new Map(), ids: new Map(), next: 1, theirs: new Map() };
  if (to === 1) upLink = link; else links.set(to, link);
  return link;
}

function pack(link, v) {
  switch (typeof v) {
    case 'string': case 'boolean': return v;
    case 'undefined': return [0];
    case 'bigint': return [2, String(v)];
    case 'number': return Number.isFinite(v) && !Object.is(v, -0) ? v : [1, Object.is(v, -0) ? '-0' : String(v)];
    case 'symbol': return WELL_KNOWN.has(v) ? [3, WELL_KNOWN.get(v)] : Symbol.keyFor(v) === undefined ? [0] : [4, Symbol.keyFor(v)];
  }
  if (v === null) return null;
  if (v === gl) return [5];
  if (v === link.win) return [6];
  const far = remotes.get(v);
  if (far && far.link === link) return [7, far.id];
  let id = link.ids.get(v);
  if (id === undefined) {
    link.ids.set(v, id = link.next++);
    link.mine.set(id, { v, n: 0 });
  }
  link.mine.get(id).n++;
  return [8, id, typeof v !== 'function' ? Array.isArray(v) ? 'a' : 'o' : Object.hasOwn(v, 'prototype') ? 'c' : 'f'];
}
function unpack(link, v) {
  if (!Array.isArray(v)) return v;
  switch (v[0]) {
    case 0: return undefined;
    case 1: return Number(v[1]);
    case 2: return BigInt(v[1]);
    case 3: return Symbol[v[1]];
    case 4: return Symbol.for(v[1]);
    case 5: return link.win;
    case 6: return gl;
    case 7: { const e = link.mine.get(v[1]); if (!e) throw dead(); return e.v; }
  }
  const id = v[1], old = link.theirs.get(id), alive = old && old.ref.deref();
  if (alive) { old.rec.n++; return alive; }
  const target = v[2] === 'a' ? [] : v[2] === 'c' ? function () {} : v[2] === 'f' ? { f() {} }.f : {};
  if (v[2] === 'c') { delete target.name; delete target.length; }
  const rec = { id, n: 1 }, proxy = new Proxy(target, remoteTraps(() => link, () => [7, id]));
  remotes.set(proxy, { link, id });
  link.theirs.set(id, { ref: new WeakRef(proxy), rec });
  releases.register(proxy, { link, rec });
  return proxy;
}
const dead = () => dom('The document that owns this object has been replaced or removed.', 'InvalidStateError');

// 相手に頼む。相手で投げられたものは、ここで投げ直す
function ask(link, op, self, ...args) {
  if (N.framePeer(link.to) !== link.serial) throw dead();
  const text = N.frameCall(link.to, JSON.stringify([op, self, ...args]));
  if (text === undefined) throw dead();
  const [thrown, value] = JSON.parse(text);
  if (thrown) throw unpack(link, value);
  return value;
}

// 実物を触る代わりに、相手へ頼む
function remoteTraps(linkOf, self) {
  const call = (op, ...args) => { const link = linkOf(); return ask(link, op, self(), ...args.map((a) => pack(link, a))); };
  const value = (op, ...args) => { const r = call(op, ...args); return unpack(linkOf(), r); };
  const nameless = (k) => typeof k === 'symbol' && !WELL_KNOWN.has(k) && Symbol.keyFor(k) === undefined;
  const fixed = (t, k) => Reflect.getOwnPropertyDescriptor(t, k)?.configurable === false;
  return {
    get: (t, k) => nameless(k) ? undefined : value('get', k),
    set: (t, k, v) => !nameless(k) && value('set', k, v),
    has: (t, k) => fixed(t, k) || !nameless(k) && value('has', k),
    deleteProperty: (t, k) => nameless(k) || value('delete', k),
    ownKeys(t) {
      const link = linkOf(), keys = call('keys').map((k) => unpack(link, k));
      return [...new Set([...keys, ...Reflect.ownKeys(t).filter((k) => fixed(t, k))])];
    },
    getOwnPropertyDescriptor(t, k) {
      const d = nameless(k) ? null : call('desc', k);
      if (!d) return fixed(t, k) ? Reflect.getOwnPropertyDescriptor(t, k) : undefined;
      const link = linkOf(), flags = d[0], out = { enumerable: !!(flags & 1), configurable: true };
      if (flags & 4) { out.get = unpack(link, d[1]); out.set = unpack(link, d[2]); } else { out.value = unpack(link, d[1]); out.writable = !!(flags & 2); }
      if (fixed(t, k)) Object.assign(out, { enumerable: false, configurable: false, writable: true });
      return out;
    },
    defineProperty(t, k, d) {
      if (nameless(k)) return false;
      const link = linkOf(), names = Object.keys(d);
      return unpack(link, ask(link, 'define', self(), pack(link, k), names, ...names.map((n) => pack(link, d[n]))));
    },
    getPrototypeOf: () => value('proto'),
    setPrototypeOf: (t, p) => value('setProto', p),
    preventExtensions: () => false,
    apply: (t, that, args) => value('call', that, ...args),
    construct: (t, args) => value('new', ...args),
  };
}

// 相手から頼まれたことをする。to は相手
function serve(to, text) {
  const link = linkOf(to);
  if (!link) return undefined;
  const [op, at, ...rest] = JSON.parse(text);
  if (op === 'free') {
    const e = link.mine.get(at);
    if (e && (e.n -= rest[0]) <= 0) { link.mine.delete(at); link.ids.delete(e.v); }
    return undefined;
  }
  let r;
  try {
    const o = unpack(link, at);
    if (op === 'define') {
      const d = {};
      rest[1].forEach((name, i) => { d[name] = unpack(link, rest[i + 2]); });
      r = Reflect.defineProperty(o, unpack(link, rest[0]), d);
    } else {
      const [a, ...more] = rest.map((v) => unpack(link, v));
      switch (op) {
        case 'get': r = o[a]; break;
        case 'set': r = Reflect.set(o, a, more[0]); break;
        case 'has': r = Reflect.has(o, a); break;
        case 'delete': r = Reflect.deleteProperty(o, a); break;
        case 'keys': return JSON.stringify([0, Reflect.ownKeys(o).filter((k) => typeof k === 'string' || WELL_KNOWN.has(k) || Symbol.keyFor(k) !== undefined).map((k) => pack(link, k))]);
        case 'desc': {
          const d = Reflect.getOwnPropertyDescriptor(o, a);
          if (!d) return '[0,null]';
          const flags = d.enumerable | (d.writable ? 2 : 0);
          return JSON.stringify([0, 'value' in d ? [flags, pack(link, d.value)] : [flags | 4, pack(link, d.get), pack(link, d.set)]]);
        }
        case 'proto': r = Reflect.getPrototypeOf(o); break;
        case 'setProto': r = Reflect.setPrototypeOf(o, a); break;
        case 'call': r = Reflect.apply(o, a, more); break;
        case 'new': r = Reflect.construct(o, rest.length ? [a, ...more] : []); break;
        case 'element': r = to; break;
      }
    }
    return JSON.stringify([0, pack(link, r)]);
  } catch (e) {
    return JSON.stringify([1, pack(link, e)]);
  }
}

// 別のフレームの window（kFrame の Proxy）が、出どころが同じときに使う動き。触れなければ null
function remoteWindow(to) {
  // 一番上は、親をたどって探す
  if (to === 2) { const link = linkOf(1), top = link && gl.parent.top; return top && remotes.has(top) ? top : null; }
  return linkOf(to);
}
const windowTraps = (to) => remoteTraps(() => linkOf(to) || (() => { throw dead(); })(), () => [6]);
