// Observable / Subscriber / EventTarget.when()（WICG Observable）
{
  const kObs = Symbol('observable'), kSub = Symbol('subscriber');
  const isObj = v => (typeof v === 'object' && v !== null) || typeof v === 'function';
  const report = e => gl.reportError(e);
  const brandErr = () => new TypeError('Illegal invocation');
  const needFn = (f, what, i = 1) => { if (typeof f !== 'function') throw new TypeError(`Failed to execute '${what}' on 'Observable': parameter ${i} is not of type 'Function'.`); return f; };

  // ---- Subscriber ----
  function closeSub(st, reason) {
    if (!st.active) return;
    st.active = false;
    if (st.cleanup) { st.cleanup(); st.cleanup = null; }
    st.ctl.abort(reason);
    const t = st.teardowns;
    st.teardowns = [];
    for (let i = t.length - 1; i >= 0; i--) { try { t[i](); } catch (e) { report(e); } }
  }
  function errorSub(st, e) {
    if (!st.active) { report(e); return; }
    closeSub(st, e);
    const f = st.observer.error;
    if (f) { try { f(e); } catch (x) { report(x); } } else report(e);
  }
  function completeSub(st) {
    if (!st.active) return;
    closeSub(st, undefined);
    const f = st.observer.complete;
    if (f) { try { f(); } catch (x) { report(x); } }
  }
  function nextSub(st, v) {
    if (!st.active) return;
    const f = st.observer.next;
    if (f) { try { f(v); } catch (x) { report(x); } }
  }
  const stOf = o => { const s = isObj(o) ? o[kSub] : undefined; if (s === undefined) throw brandErr(); return s; };
  class Subscriber {
    constructor() { illegal(); }
    next(value) { const st = stOf(this); if (arguments.length < 1) throw new TypeError("Failed to execute 'next' on 'Subscriber': 1 argument required, but only 0 present."); nextSub(st, value); }
    error(error) { const st = stOf(this); if (arguments.length < 1) throw new TypeError("Failed to execute 'error' on 'Subscriber': 1 argument required, but only 0 present."); errorSub(st, error); }
    complete() { completeSub(stOf(this)); }
    addTeardown(callback) {
      const st = stOf(this);
      if (typeof callback !== 'function') throw new TypeError("Failed to execute 'addTeardown' on 'Subscriber': parameter 1 is not of type 'VoidFunction'.");
      if (st.active) st.teardowns.push(callback); else { try { callback(); } catch (e) { report(e); } }
    }
    get active() { return stOf(this).active; }
    get signal() { return stOf(this).ctl.signal; }
  }
  Object.defineProperty(Subscriber.prototype, Symbol.toStringTag, { value: 'Subscriber', configurable: true });
  defG('Subscriber', Subscriber);
  for (const k of ['next', 'error', 'complete', 'addTeardown']) Object.defineProperty(Subscriber.prototype, k, { enumerable: true });

  // 内部の購読。observer は {next, error, complete}（関数かなし）
  function subscribeInner(source, observer, signal) {
    const st = { active: true, ctl: new AbortController(), teardowns: [], observer, cleanup: null };
    const sub = Object.create(Subscriber.prototype);
    Object.defineProperty(sub, kSub, { value: st });
    if (signal) {
      if (signal.aborted) closeSub(st, signal.reason);
      else {
        const alg = () => closeSub(st, signal.reason);
        addAbortAlg(signal, alg);
        st.cleanup = () => removeAbortAlg(signal, alg);
      }
    }
    try { source[kObs].callback(sub); } catch (e) { errorSub(st, e); }
  }
  // 利用者の observer（関数か辞書）を内部の形にする
  function toObserver(o) {
    if (o === undefined || o === null) return {};
    if (typeof o === 'function') return { next: o };
    if (!isObj(o)) throw new TypeError("Failed to execute 'subscribe' on 'Observable': The provided value is not of type 'SubscriptionObserver'.");
    const r = {};
    for (const k of ['complete', 'error', 'next']) {
      const v = o[k];
      if (v === undefined) continue;
      if (typeof v !== 'function') throw new TypeError(`Failed to execute 'subscribe' on 'Observable': The callback provided as member '${k}' is not a function.`);
      r[k] = v;
    }
    return r;
  }
  function toSignal(opts, what) {
    if (opts === undefined || opts === null) return null;
    if (!isObj(opts)) throw new TypeError(`Failed to execute '${what}' on 'Observable': The provided value is not of type 'SubscribeOptions'.`);
    const s = opts.signal;
    if (s === undefined) return null;
    if (!(s instanceof AbortSignal)) throw new TypeError(`Failed to execute '${what}' on 'Observable': Failed to read the 'signal' property: Failed to convert value to 'AbortSignal'.`);
    return s;
  }
  const obsOf = o => { if (!isObj(o) || o[kObs] === undefined) throw brandErr(); return o; };
  const make = cb => { const o = Object.create(Observable.prototype); Object.defineProperty(o, kObs, { value: { callback: cb } }); return o; };

  // ---- Observable ----
  class Observable {
    constructor(callback) {
      needFn(callback, 'construct', 1);
      Object.defineProperty(this, kObs, { value: { callback: s => callback.call(undefined, s) } });
    }
    subscribe(observer = {}, options = {}) {
      obsOf(this);
      const o = toObserver(observer);
      const sig = toSignal(options, 'subscribe');
      subscribeInner(this, o, sig);
    }
    static from(value) {
      if (isObj(value) && value[kObs] !== undefined) return value;
      if (!isObj(value)) throw new TypeError("Failed to execute 'from' on 'Observable': The provided value cannot be converted to an Observable.");
      const getMethod = (o, k) => { const m = o[k]; if (m === undefined || m === null) return undefined; if (typeof m !== 'function') throw new TypeError(`Failed to execute 'from' on 'Observable': ${String(k)} is not a function.`); return m; };
      if (getMethod(value, Symbol.asyncIterator) !== undefined) return fromIter(value, true);
      if (getMethod(value, Symbol.iterator) !== undefined) return fromIter(value, false);
      if (value instanceof Promise) {
        return make(sub => {
          const st = stOf(sub);
          Promise.prototype.then.call(value, v => { nextSub(st, v); completeSub(st); }, e => errorSub(st, e));
        });
      }
      throw new TypeError("Failed to execute 'from' on 'Observable': The provided value cannot be converted to an Observable.");
    }
  }
  Object.defineProperty(Observable.prototype, Symbol.toStringTag, { value: 'Observable', configurable: true });
  defG('Observable', Observable);
  Object.defineProperty(Observable.prototype, 'subscribe', { enumerable: true });
  Object.defineProperty(Observable, 'from', { enumerable: true });

  const notObj = what => new TypeError(`The result of ${what} is not an Object.`);
  // 反復可能なものを Observable にする。購読が重なる間は 1 つの反復を共有する
  function fromIter(value, isAsync) {
    const key = isAsync ? Symbol.asyncIterator : Symbol.iterator;
    const p = { list: [], active: false, done: true, iter: null };
    const finishAll = (how, e) => {
      p.done = true; p.active = false;
      const l = p.list; p.list = [];
      for (const st of l) { if (how) errorSub(st, e); else completeSub(st); }
    };
    // 最後の購読者がいなくなった: 反復を閉じる
    const leave = (st, reason) => {
      const i = p.list.indexOf(st);
      if (i < 0) return;
      p.list.splice(i, 1);
      if (p.list.length > 0 || p.done) return;
      p.done = true; p.active = false;
      const r = p.iter.return;
      if (r === undefined || r === null) return;
      const res = isAsync ? r.call(p.iter, reason) : r.call(p.iter);
      if (isAsync) Promise.resolve(res).then(x => { if (!isObj(x)) throw notObj('return()'); });
      else if (!isObj(res)) throw notObj('return()');
    };
    const deliver = v => { for (const st of [...p.list]) nextSub(st, v); };
    const start = () => {
      p.active = true; p.done = false;
      let next;
      try {
        const m = value[key];
        if (typeof m !== 'function') throw new TypeError(`${String(key)} is not a function.`);
        p.iter = m.call(value);
        if (!isObj(p.iter)) throw notObj(`[${String(key)}]()`);
        next = p.iter.next;
      } catch (e) { finishAll(true, e); return; }
      const iter = p.iter;
      if (!isAsync) {
        while (!p.done && p.iter === iter) {
          let r, done, v;
          try { r = next.call(iter); if (!isObj(r)) throw notObj('next()'); done = r.done; if (!done) v = r.value; } catch (e) { finishAll(true, e); return; }
          if (done) { finishAll(false); return; }
          deliver(v);
        }
        return;
      }
      const step = () => {
        if (p.done || p.iter !== iter) return;
        let pr;
        try { pr = next.call(iter); } catch (e) { finishAll(true, e); return; }
        Promise.resolve(pr).then(r => {
          if (p.done || p.iter !== iter) return;
          let done, v;
          try { if (!isObj(r)) throw notObj('next()'); done = r.done; if (!done) v = r.value; } catch (e) { finishAll(true, e); return; }
          if (done) { finishAll(false); return; }
          deliver(v);
          step();
        }, e => { if (!p.done && p.iter === iter) finishAll(true, e); });
      };
      step();
    };
    return make(sub => {
      const st = stOf(sub);
      if (!st.active) return;
      p.list.push(st);
      addAbortAlg(st.ctl.signal, () => leave(st, st.ctl.signal.reason));
      if (!p.active) start();
    });
  }

  // ---- 演算子 ----
  const toU64 = n => { n = Number(n); if (!isFinite(n)) return 0; n = Math.trunc(n); return n < 0 ? n + 18446744073709551616 : n; };
  const def2 = (name, len, f) => { Object.defineProperty(f, 'name', { value: name }); Object.defineProperty(f, 'length', { value: len }); Object.defineProperty(Observable.prototype, name, { value: f, writable: true, configurable: true, enumerable: true }); };
  // 上流の購読。ハンドラは subscriber（下流）を使って書く
  const pass = sub => ({ error: e => sub.error(e), complete: () => sub.complete() });
  def2('map', 1, function (mapper) {
    obsOf(this); needFn(mapper, 'map'); const src = this;
    return make(sub => { let i = 0; subscribeInner(src, { ...pass(sub), next: v => { let m; try { m = mapper.call(undefined, v, i++); } catch (e) { sub.error(e); return; } sub.next(m); } }, sub.signal); });
  });
  def2('filter', 1, function (predicate) {
    obsOf(this); needFn(predicate, 'filter'); const src = this;
    return make(sub => { let i = 0; subscribeInner(src, { ...pass(sub), next: v => { let m; try { m = predicate.call(undefined, v, i++); } catch (e) { sub.error(e); return; } if (m) sub.next(v); } }, sub.signal); });
  });
  def2('take', 1, function (amount) {
    obsOf(this); const n = toU64(amount); const src = this;
    return make(sub => {
      if (n === 0) { sub.complete(); return; }
      let c = n;
      subscribeInner(src, { ...pass(sub), next: v => { sub.next(v); if (--c === 0) sub.complete(); } }, sub.signal);
    });
  });
  def2('drop', 1, function (amount) {
    obsOf(this); const n = toU64(amount); const src = this;
    return make(sub => { let c = n; subscribeInner(src, { ...pass(sub), next: v => { if (c > 0) c--; else sub.next(v); } }, sub.signal); });
  });
  def2('flatMap', 1, function (mapper) {
    obsOf(this); needFn(mapper, 'flatMap'); const src = this;
    return make(sub => {
      const queue = [];
      let inner = false, outerDone = false, i = 0;
      const pump = () => {
        if (inner) return;
        if (queue.length === 0) { if (outerDone) sub.complete(); return; }
        const o = queue.shift();
        inner = true;
        subscribeInner(o, { next: v => sub.next(v), error: e => sub.error(e), complete: () => { inner = false; pump(); } }, sub.signal);
      };
      subscribeInner(src, {
        next: v => {
          let o;
          try { o = Observable.from(mapper.call(undefined, v, i++)); } catch (e) { sub.error(e); return; }
          queue.push(o); pump();
        },
        error: e => sub.error(e),
        complete: () => { outerDone = true; if (!inner && queue.length === 0) sub.complete(); },
      }, sub.signal);
    });
  });
  def2('switchMap', 1, function (mapper) {
    obsOf(this); needFn(mapper, 'switchMap'); const src = this;
    return make(sub => {
      let innerCtl = null, innerActive = false, outerDone = false, i = 0;
      subscribeInner(src, {
        next: v => {
          if (innerCtl) innerCtl.abort();
          let o;
          try { o = Observable.from(mapper.call(undefined, v, i++)); } catch (e) { sub.error(e); return; }
          const ctl = new AbortController();
          innerCtl = ctl; innerActive = true;
          const sigs = AbortSignal.any([sub.signal, ctl.signal]);
          subscribeInner(o, { next: x => sub.next(x), error: e => sub.error(e), complete: () => { if (innerCtl === ctl) { innerActive = false; if (outerDone) sub.complete(); } } }, sigs);
        },
        error: e => sub.error(e),
        complete: () => { outerDone = true; if (!innerActive) sub.complete(); },
      }, sub.signal);
    });
  });
  def2('inspect', 0, function (inspector = {}) {
    obsOf(this); const src = this;
    let h;
    if (typeof inspector === 'function') h = { next: inspector };
    else if (inspector === undefined || inspector === null) h = {};
    else if (!isObj(inspector)) throw new TypeError("Failed to execute 'inspect' on 'Observable': The provided value is not of type 'ObservableInspector'.");
    else {
      h = {};
      for (const k of ['abort', 'complete', 'error', 'next', 'subscribe']) {
        const v = inspector[k];
        if (v === undefined) continue;
        if (typeof v !== 'function') throw new TypeError(`Failed to execute 'inspect' on 'Observable': The callback provided as member '${k}' is not a function.`);
        h[k] = v;
      }
    }
    return make(sub => {
      if (h.subscribe) { try { h.subscribe(); } catch (e) { sub.error(e); return; } }
      let done = false;
      if (h.abort) {
        addAbortAlg(sub.signal, () => { if (done) return; try { h.abort(sub.signal.reason); } catch (e) { report(e); } });
      }
      subscribeInner(src, {
        next: v => { if (h.next) { try { h.next(v); } catch (e) { sub.error(e); return; } } sub.next(v); },
        error: e => { done = true; if (h.error) { try { h.error(e); } catch (x) { sub.error(x); return; } } sub.error(e); },
        complete: () => { done = true; if (h.complete) { try { h.complete(); } catch (e) { sub.error(e); return; } } sub.complete(); },
      }, sub.signal);
    });
  });
  def2('catch', 1, function (callback) {
    obsOf(this); needFn(callback, 'catch'); const src = this;
    return make(sub => {
      subscribeInner(src, {
        next: v => sub.next(v),
        complete: () => sub.complete(),
        error: e => {
          let o;
          try { o = Observable.from(callback.call(undefined, e)); } catch (x) { sub.error(x); return; }
          subscribeInner(o, pass2(sub), sub.signal);
        },
      }, sub.signal);
    });
  });
  const pass2 = sub => ({ next: v => sub.next(v), error: e => sub.error(e), complete: () => sub.complete() });
  def2('finally', 1, function (callback) {
    obsOf(this); needFn(callback, 'finally'); const src = this;
    return make(sub => {
      sub.addTeardown(callback);
      subscribeInner(src, pass2(sub), sub.signal);
    });
  });
  def2('takeUntil', 1, function (notifier) {
    obsOf(this); const src = this;
    const n = Observable.from(notifier);
    return make(sub => {
      subscribeInner(n, { next: () => sub.complete(), error: () => sub.complete() }, sub.signal);
      if (!sub.active) return;
      subscribeInner(src, pass2(sub), sub.signal);
    });
  });

  // ---- Promise を返す演算子 ----
  // mk(fin, fail) は上流への observer を返す。fin(値) で解決して購読をやめる
  function run(src, options, what, mk) {
    let sig;
    try { obsOf(src); sig = toSignal(options, what); } catch (e) { return Promise.reject(e); }
    return new Promise((resolve, reject) => {
      if (sig && sig.aborted) { reject(sig.reason); return; }
      const ctl = new AbortController();
      let alg = null;
      if (sig) { alg = () => { reject(sig.reason); ctl.abort(sig.reason); }; addAbortAlg(sig, alg); }
      const done = () => { if (alg) removeAbortAlg(sig, alg); };
      const fin = v => { done(); resolve(v); ctl.abort(); };
      const fail = e => { done(); reject(e); ctl.abort(e); };
      let observer;
      try { observer = mk(fin, fail); } catch (e) { fail(e); return; }
      subscribeInner(src, observer, sig ? AbortSignal.any([sig, ctl.signal]) : ctl.signal);
    });
  }
  const cb = (f, what) => { if (typeof f !== 'function') return Promise.reject(new TypeError(`Failed to execute '${what}' on 'Observable': parameter 1 is not of type 'Function'.`)); return null; };
  def2('toArray', 0, function (options = {}) {
    return run(this, options, 'toArray', (fin, fail) => { const a = []; return { next: v => a.push(v), error: fail, complete: () => fin(a) }; });
  });
  def2('forEach', 1, function (callback, options = {}) {
    const bad = cb(callback, 'forEach'); if (bad) return bad;
    return run(this, options, 'forEach', (fin, fail) => { let i = 0; return { next: v => { try { callback.call(undefined, v, i++); } catch (e) { fail(e); } }, error: fail, complete: () => fin(undefined) }; });
  });
  def2('every', 1, function (predicate, options = {}) {
    const bad = cb(predicate, 'every'); if (bad) return bad;
    return run(this, options, 'every', (fin, fail) => { let i = 0; return { next: v => { let r; try { r = predicate.call(undefined, v, i++); } catch (e) { fail(e); return; } if (!r) fin(false); }, error: fail, complete: () => fin(true) }; });
  });
  def2('some', 1, function (predicate, options = {}) {
    const bad = cb(predicate, 'some'); if (bad) return bad;
    return run(this, options, 'some', (fin, fail) => { let i = 0; return { next: v => { let r; try { r = predicate.call(undefined, v, i++); } catch (e) { fail(e); return; } if (r) fin(true); }, error: fail, complete: () => fin(false) }; });
  });
  def2('find', 1, function (predicate, options = {}) {
    const bad = cb(predicate, 'find'); if (bad) return bad;
    return run(this, options, 'find', (fin, fail) => { let i = 0; return { next: v => { let r; try { r = predicate.call(undefined, v, i++); } catch (e) { fail(e); return; } if (r) fin(v); }, error: fail, complete: () => fin(undefined) }; });
  });
  def2('first', 0, function (options = {}) {
    return run(this, options, 'first', (fin, fail) => ({ next: v => fin(v), error: fail, complete: () => fail(new RangeError('No values in Observable')) }));
  });
  def2('last', 0, function (options = {}) {
    return run(this, options, 'last', (fin, fail) => { let has = false, last; return { next: v => { has = true; last = v; }, error: fail, complete: () => { if (has) fin(last); else fail(new RangeError('No values in Observable')); } }; });
  });
  def2('reduce', 1, function (reducer, ...rest) {
    const bad = cb(reducer, 'reduce'); if (bad) return bad;
    const options = rest[1];
    return run(this, options === undefined ? {} : options, 'reduce', (fin, fail) => {
      let has = rest.length > 0, acc = rest[0], i = 0;
      return {
        next: v => {
          if (!has) { has = true; acc = v; i++; return; }
          try { acc = reducer.call(undefined, acc, v, i++); } catch (e) { fail(e); }
        },
        error: fail,
        complete: () => { if (has) fin(acc); else fail(new TypeError('Reduce of an empty Observable with no initial value')); },
      };
    });
  });

  // ---- EventTarget.when ----
  Object.defineProperty(EventTarget.prototype, 'when', {
    value: function when(type, options = {}) {
      type = String(type);
      const target = this;
      if (!(target instanceof EventTarget)) throw brandErr();
      let capture = false, passive;
      if (isObj(options)) { capture = !!options.capture; passive = options.passive; }
      return make(sub => {
        const o = { capture, signal: sub.signal };
        if (passive !== undefined) o.passive = !!passive;
        target.addEventListener(type, e => sub.next(e), o);
      });
    },
    writable: true, configurable: true, enumerable: true,
  });
}
