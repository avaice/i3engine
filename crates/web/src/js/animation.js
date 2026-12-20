// Web Animations: KeyframeEffect・Animation・Element.animate()。見た目はスタイルの計算（effect.rs）が作る
{
  const kA = Symbol('animation');
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const def = (o, name, v) => Object.defineProperty(o, name, { value: v, writable: true, configurable: true, enumerable: true });
  const bad = (m) => { throw new TypeError(m); };
  const oneOf = (v, list, what) => list.includes(v) ? v : bad(`The provided value '${v}' is not a valid enum value of type ${what}.`);
  const clock = () => performance.now();

  // ---- 時間 ----
  const FILLS = ['none', 'forwards', 'backwards', 'both', 'auto'];
  const DIRECTIONS = ['normal', 'reverse', 'alternate', 'alternate-reverse'];
  const COMPOSITES = ['replace', 'add', 'accumulate'];
  const TIMING = { delay: 0, endDelay: 0, fill: 'auto', iterationStart: 0, iterations: 1, duration: 'auto', direction: 'normal', easing: 'linear' };
  const easings = new Map([['linear', true]]);
  const easingOf = (v) => {
    v = String(v).trim();
    if (!easings.has(v)) easings.set(v, N.cssSupports('animation-timing-function', v) && !/^(?:initial|inherit|unset|revert|revert-layer)$/i.test(v) && !/\bvar\(/i.test(v));
    return easings.get(v) ? v : bad(`'${v}' is not a valid value for easing`);
  };
  const finite = (v, what) => { const n = Number(v); return Number.isFinite(n) ? n : bad(`Failed to read the '${what}' property: The provided double value is non-finite.`); };
  const timingOf = (base, o) => {
    const t = Object.assign({}, base);
    if (o.delay !== undefined) t.delay = finite(o.delay, 'delay');
    if (o.endDelay !== undefined) t.endDelay = finite(o.endDelay, 'endDelay');
    if (o.fill !== undefined) t.fill = oneOf(String(o.fill), FILLS, 'FillMode');
    if (o.iterationStart !== undefined) { t.iterationStart = finite(o.iterationStart, 'iterationStart'); if (t.iterationStart < 0) bad('iterationStart must be non-negative.'); }
    if (o.iterations !== undefined) { t.iterations = Number(o.iterations); if (!(t.iterations >= 0)) bad('iterationCount must be non-negative.'); }
    if (o.duration !== undefined) {
      if (typeof o.duration === 'string') { if (o.duration !== 'auto') bad(`'${o.duration}' is not a valid value for duration`); t.duration = 'auto'; }
      else { t.duration = Number(o.duration); if (!(t.duration >= 0)) bad('duration must be non-negative or auto.'); }
    }
    if (o.direction !== undefined) t.direction = oneOf(String(o.direction), DIRECTIONS, 'PlaybackDirection');
    if (o.easing !== undefined) t.easing = easingOf(o.easing);
    return t;
  };
  const activeOf = (t) => t.duration === 'auto' || t.duration === 0 || t.iterations === 0 ? 0 : t.duration * t.iterations;
  const endOf = (t) => Math.max(0, t.delay + activeOf(t) + t.endDelay);

  // ---- キーフレーム ----
  const META = ['offset', 'easing', 'composite', 'computedOffset'];
  const names = new Map();
  // IDL の名前 → CSS の名前（動かせないものは null）
  const cssName = (k) => {
    let v = names.get(k);
    if (v === undefined) {
      if (k.startsWith('--')) v = k;
      else if (k === 'cssFloat') v = 'float';
      else if (k === 'cssOffset') v = 'offset';
      else if (k === 'float' || k === 'offset' || k.includes('-')) v = null;
      else v = k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^webkit-/, '-webkit-');
      if (v && (/^(?:animation|transition)(?:-|$)/.test(v) || !(v.startsWith('--') || N.cssSupports(v, 'initial')))) v = null;
      names.set(k, v);
    }
    return v;
  };
  const offsetOf = (v) => {
    if (v === undefined || v === null) return null;
    v = finite(v, 'offset');
    return v >= 0 && v <= 1 ? v : bad('Offsets must be null or in the range [0,1].');
  };
  const compositeOf = (v) => v === undefined ? 'auto' : oneOf(String(v), [...COMPOSITES, 'auto'], 'CompositeOperationOrAuto');
  // 決まっていない位置を、前後から等分する
  const spread = (list) => {
    const n = list.length;
    for (const f of list) f.computedOffset = f.offset;
    if (!n) return list;
    if (list[n - 1].computedOffset === null) list[n - 1].computedOffset = 1;
    if (n > 1 && list[0].computedOffset === null) list[0].computedOffset = 0;
    for (let i = 1; i < n; i++) {
      if (list[i].computedOffset !== null) continue;
      let j = i;
      while (list[j].computedOffset === null) j++;
      const from = list[i - 1].computedOffset, step = (list[j].computedOffset - from) / (j - i + 1);
      for (let k = i; k < j; k++) list[k].computedOffset = from + step * (k - i + 1);
      i = j;
    }
    return list;
  };
  const ordered = (list) => {
    let last = 0;
    for (const f of list) if (f.offset !== null) { if (f.offset < last) bad('Offsets must be monotonically non-decreasing.'); last = f.offset; }
    return list;
  };
  const framesOf = (k) => {
    if (k === null || k === undefined) return [];
    if (typeof k !== 'object' && typeof k !== 'function') bad('Keyframes must be specified as an object or an array.');
    let list;
    if (k[Symbol.iterator] !== undefined && k[Symbol.iterator] !== null) {
      list = ordered(Array.from(k, (f) => {
        if (f === null || f === undefined) f = {};
        if (typeof f !== 'object' && typeof f !== 'function') bad('Keyframes must be objects, null, or undefined.');
        const out = { offset: offsetOf(f.offset), computedOffset: null, easing: f.easing === undefined ? 'linear' : String(f.easing), composite: compositeOf(f.composite) };
        for (const p of Object.keys(f)) if (!META.includes(p) && cssName(p)) out[p] = String(f[p]);
        return out;
      }));
      spread(list);
    } else {
      // プロパティごとの値の並び。位置が同じものを 1 つにまとめる
      const all = (v) => v !== null && typeof v === 'object' && v[Symbol.iterator] ? Array.from(v) : [v];
      const at = new Map();
      for (const p of Object.keys(k)) {
        if (META.includes(p) || !cssName(p)) continue;
        const vs = all(k[p]);
        vs.forEach((v, i) => {
          const o = vs.length === 1 ? 1 : i / (vs.length - 1);
          if (!at.has(o)) at.set(o, { offset: null, computedOffset: o, easing: 'linear', composite: 'auto' });
          at.get(o)[p] = String(v);
        });
      }
      list = Array.from(at.values()).sort((a, b) => a.computedOffset - b.computedOffset);
      const offsets = k.offset === undefined ? [] : all(k.offset).map(offsetOf);
      const es = k.easing === undefined ? [] : all(k.easing).map(String);
      const cs = k.composite === undefined ? [] : all(k.composite).map(compositeOf);
      list.forEach((f, i) => {
        if (i < offsets.length) f.offset = offsets[i];
        if (es.length) f.easing = es[i % es.length];
        if (cs.length) f.composite = cs[i % cs.length];
      });
      ordered(list);
      if (offsets.length) spread(list);
      es.forEach(easingOf);
    }
    for (const f of list) f.easing = easingOf(f.easing);
    return list;
  };
  const cssOf = (f) => {
    let css = '';
    for (const p of Object.keys(f)) if (!META.includes(p)) css += `${cssName(p)}:${f[p]};`;
    return css;
  };

  // ---- 効果 ----
  class AnimationEffect {
    constructor() { throw new TypeError('Illegal constructor'); }
    getTiming() { return Object.assign({}, this[kA].timing); }
    getComputedTiming() {
      const e = this[kA], t = e.timing, duration = t.duration === 'auto' ? 0 : t.duration;
      const out = Object.assign({}, t, { duration, fill: t.fill === 'auto' ? 'none' : t.fill, activeDuration: activeOf(t), endTime: endOf(t), localTime: null, progress: null, currentIteration: null });
      const local = e.owner ? e.owner.currentTime : null;
      if (local === null) return out;
      out.localTime = local;
      const total = out.activeDuration, back = e.owner.playbackRate < 0;
      const lo = Math.max(Math.min(t.delay, out.endTime), 0), hi = Math.max(Math.min(t.delay + total, out.endTime), 0);
      const before = local < lo || (back && local === lo), after = !before && (local > hi || (!back && local === hi));
      let active;
      if (before) { if (out.fill !== 'backwards' && out.fill !== 'both') return out; active = Math.max(local - t.delay, 0); }
      else if (after) { if (out.fill !== 'forwards' && out.fill !== 'both') return out; active = Math.max(Math.min(local - t.delay, total), 0); }
      else active = local - t.delay;
      const overall = (duration ? active / duration : before ? 0 : t.iterations) + t.iterationStart;
      let simple = overall === Infinity ? t.iterationStart % 1 : overall % 1;
      if (simple === 0 && (after || (!before && active === total)) && active === total && t.iterations !== 0) simple = 1;
      out.currentIteration = after && t.iterations === Infinity ? Infinity : simple === 1 ? Math.floor(overall) - 1 : Math.floor(overall);
      const odd = out.currentIteration % 2 === 1;
      const flip = t.direction === 'reverse' || (t.direction === 'alternate' && odd) || (t.direction === 'alternate-reverse' && !odd);
      out.progress = flip ? 1 - simple : simple;
      return out;
    }
    updateTiming(o) { const e = this[kA]; e.timing = timingOf(e.timing, o === undefined || o === null ? {} : o); if (e.owner) arm(e.owner); }
  }
  const optionsOf = (o) => o === undefined || o === null ? {} : typeof o === 'object' || typeof o === 'function' ? o : { duration: Number(o) };
  const pseudoOf = (v) => {
    if (v === undefined || v === null) return null;
    v = String(v);
    if (/^:(?:before|after|first-line|first-letter)$/.test(v)) return ':' + v;
    if (!/^::[a-z-]+(?:\(.*\))?$/i.test(v)) throw dom(`'${v}' is not a valid pseudo-element.`, 'SyntaxError');
    return v;
  };
  class KeyframeEffect extends AnimationEffect {
    constructor(target, keyframes, options) {
      const self = Object.create(new.target.prototype);
      if (target instanceof KeyframeEffect && arguments.length === 1) {
        const e = target[kA];
        self[kA] = { target: e.target, frames: e.frames.map((f) => Object.assign({}, f)), timing: Object.assign({}, e.timing), composite: e.composite, pseudo: e.pseudo, owner: null };
        return self;
      }
      if (target !== null && target !== undefined && !(target instanceof Element)) bad("Failed to construct 'KeyframeEffect': parameter 1 is not of type 'Element'.");
      const o = optionsOf(options);
      self[kA] = {
        target: target || null, pseudo: pseudoOf(o.pseudoElement), timing: timingOf(TIMING, o), owner: null,
        composite: o.composite === undefined ? 'replace' : oneOf(String(o.composite), COMPOSITES, 'CompositeOperation'), frames: framesOf(keyframes),
      };
      return self;
    }
    get target() { return this[kA].target; }
    set target(v) { change(this, 'target', v || null); }
    get pseudoElement() { return this[kA].pseudo; }
    set pseudoElement(v) { change(this, 'pseudo', pseudoOf(v)); }
    get composite() { return this[kA].composite; }
    set composite(v) { v = String(v); if (COMPOSITES.includes(v)) this[kA].composite = v; }
    getKeyframes() { return this[kA].frames.map((f) => Object.assign({}, f)); }
    setKeyframes(k) { change(this, 'frames', framesOf(k)); }
  }
  const change = (effect, name, v) => {
    const e = effect[kA];
    if (e.owner) lift(e.owner);
    e[name] = v;
    if (e.owner) put(e.owner);
  };

  class AnimationTimeline { constructor() { throw new TypeError('Illegal constructor'); } get currentTime() { return clock() - this[kA]; } get duration() { return null; } }
  class DocumentTimeline extends AnimationTimeline {
    constructor(o = {}) { const self = Object.create(new.target.prototype); self[kA] = Number(o.originTime || 0); return self; }
  }
  const timeline = new DocumentTimeline();
  Object.defineProperty(document, 'timeline', { get() { return timeline; }, enumerable: true, configurable: true });
  class AnimationPlaybackEvent extends Event {
    constructor(type, init = {}) {
      super(type, init);
      Object.defineProperty(this, 'currentTime', { value: init.currentTime === undefined ? null : init.currentTime, enumerable: true });
      Object.defineProperty(this, 'timelineTime', { value: init.timelineTime === undefined ? null : init.timelineTime, enumerable: true });
    }
  }

  // ---- アニメーション ----
  let serial = 0;
  // 動いているか、終わっても見た目に残っているもの
  const alive = new Set();
  const settle = (a) => {
    a.promise = new Promise((resolve, reject) => { a.resolve = resolve; a.reject = reject; });
    a.promise.catch(() => {});
  };
  const endTime = (a) => (a.effect ? endOf(a.effect[kA].timing) : 0);
  const current = (a) => {
    if (a.hold !== null) return a.hold;
    if (a.start === null) return null;
    return (clock() - a.start) * a.rate;
  };
  // 文書から外す
  const lift = (self) => {
    const a = self[kA];
    if (a.on) { N.effectRemove(a.on, a.seq); a.on = null; }
  };
  // 今の様子を文書にかける
  const put = (self) => {
    const a = self[kA], e = a.effect && a.effect[kA], local = current(a);
    const over = a.finished && e && (a.rate > 0 ? !/^(?:forwards|both)$/.test(e.timing.fill) : !/^(?:backwards|both)$/.test(e.timing.fill));
    if (!e || !e.target || local === null || over || !e.frames.length) {
      lift(self);
      if (local === null || over) alive.delete(self);
      return;
    }
    alive.add(self);
    if (a.on && a.on !== e.target) lift(self);
    a.on = e.target;
    const t = e.timing, frames = [];
    for (const f of e.frames) frames.push(f.computedOffset, cssOf(f), f.easing);
    N.effectSet(e.target, a.seq, e.pseudo || '', frames, t.easing, t.duration === 'auto' ? 0 : t.duration, t.delay, t.endDelay, t.iterations, t.iterationStart, t.direction, t.fill, local, a.start === null ? 0 : a.rate);
  };
  // 終わりの時刻に備えて、見た目にも入れる
  const arm = (self) => {
    const a = self[kA];
    clearTimeout(a.timer);
    a.timer = 0;
    put(self);
    if (a.start === null || a.rate === 0) return;
    const now = current(a);
    const left = a.rate > 0 ? endTime(a) - now : now;
    if (left === Infinity) return;
    a.timer = setTimeout(() => { a.timer = 0; done(self); }, Math.max(0, left / Math.abs(a.rate)));
  };
  const done = (self) => {
    const a = self[kA];
    a.hold = a.rate >= 0 ? endTime(a) : 0;
    a.start = null;
    a.finished = true;
    put(self);
    a.resolve(self);
    self.dispatchEvent(new AnimationPlaybackEvent('finish', { currentTime: a.hold, timelineTime: clock() }));
  };
  class Animation extends EventTarget {
    constructor(effect = null, line = timeline) {
      super();
      if (effect !== null && !(effect instanceof AnimationEffect)) bad("Failed to construct 'Animation': parameter 1 is not of type 'AnimationEffect'.");
      this[kA] = { effect: null, id: '', seq: ++serial, rate: 1, start: null, hold: null, finished: false, timer: 0, on: null, line, promise: null, resolve: null, reject: null, ready: Promise.resolve(this) };
      settle(this[kA]);
      if (effect) this.effect = effect;
    }
    get id() { return this[kA].id; }
    set id(v) { this[kA].id = String(v); }
    get effect() { return this[kA].effect; }
    set effect(v) {
      const a = this[kA];
      v = v || null;
      if (a.effect === v) return;
      lift(this);
      if (a.effect) a.effect[kA].owner = null;
      if (v && v[kA].owner) v[kA].owner.effect = null;
      a.effect = v;
      if (v) v[kA].owner = this;
      arm(this);
    }
    get timeline() { return this[kA].line; }
    set timeline(v) { this[kA].line = v; }
    get playbackRate() { return this[kA].rate; }
    set playbackRate(v) { this.updatePlaybackRate(v); }
    get pending() { return false; }
    get replaceState() { return 'active'; }
    get overallProgress() { const t = this.currentTime, end = endTime(this[kA]); return t === null ? null : end === 0 ? (t < 0 ? 0 : 1) : end === Infinity ? 0 : Math.min(Math.max(t / end, 0), 1); }
    get ready() { return this[kA].ready; }
    get finished() { return this[kA].promise; }
    get startTime() { return this[kA].start; }
    set startTime(v) {
      const a = this[kA], at = current(a);
      a.start = v === null ? null : Number(v);
      a.hold = v === null ? at : null;
      if (a.finished) { a.finished = false; settle(a); }
      arm(this);
    }
    get currentTime() {
      const a = this[kA], t = current(a);
      if (t === null || a.hold !== null) return t;
      return a.rate > 0 ? Math.min(t, endTime(a)) : a.rate < 0 ? Math.max(t, 0) : t;
    }
    set currentTime(v) {
      const a = this[kA];
      if (v === null) { if (current(a) !== null) bad('currentTime may not be changed from resolved to unresolved'); return; }
      v = Number(v);
      if (a.finished && (a.rate >= 0 ? v < endTime(a) : v > 0)) {
        a.finished = false;
        settle(a);
        a.hold = null;
        a.start = clock() - v / (a.rate || 1);
      } else if (a.hold !== null || a.start === null || a.rate === 0) a.hold = v;
      else a.start = clock() - v / a.rate;
      arm(this);
    }
    get playState() {
      const a = this[kA];
      if (a.start === null && a.hold === null) return 'idle';
      if (a.finished) return 'finished';
      if (a.start === null) return 'paused';
      const t = current(a);
      return (a.rate > 0 && t >= endTime(a)) || (a.rate < 0 && t <= 0) ? 'finished' : 'running';
    }
    play() {
      const a = this[kA], end = endTime(a);
      let at = current(a);
      if (a.rate >= 0 ? at === null || at < 0 || at >= end : at === null || at <= 0 || at > end) {
        if (a.rate < 0 && end === Infinity) throw dom("Failed to execute 'play' on 'Animation': Cannot play reversed Animation with infinite target effect end.", 'InvalidStateError');
        at = a.rate >= 0 ? 0 : end;
      }
      if (a.finished) { a.finished = false; settle(a); }
      a.hold = null;
      a.start = clock() - at / (a.rate || 1);
      arm(this);
    }
    pause() {
      const a = this[kA];
      if (a.start === null && a.hold !== null && !a.finished) return;
      a.hold = this.currentTime ?? (a.rate >= 0 ? 0 : endTime(a));
      a.start = null;
      if (a.finished) { a.finished = false; settle(a); }
      arm(this);
    }
    finish() {
      const a = this[kA];
      if (a.rate === 0 || (a.rate > 0 && endTime(a) === Infinity)) throw dom("Failed to execute 'finish' on 'Animation': Cannot finish Animation with an infinite target effect end.", 'InvalidStateError');
      clearTimeout(a.timer);
      a.timer = 0;
      if (!a.finished) done(this);
    }
    cancel() {
      const a = this[kA];
      const idle = a.start === null && a.hold === null;
      a.start = null;
      a.hold = null;
      arm(this);
      if (idle) return;
      if (!a.finished) a.reject(dom('The user aborted a request.', 'AbortError'));
      a.finished = false;
      settle(a);
      this.dispatchEvent(new AnimationPlaybackEvent('cancel', { currentTime: null, timelineTime: clock() }));
    }
    reverse() {
      const a = this[kA], at = this.currentTime;
      a.rate = -a.rate;
      a.hold = at;
      a.start = null;
      this.play();
    }
    updatePlaybackRate(v) {
      const a = this[kA], at = this.currentTime;
      a.rate = finite(v, 'playbackRate');
      if (a.start !== null && at !== null) a.start = clock() - at / (a.rate || 1);
      arm(this);
    }
    persist() {}
    commitStyles() {
      const e = this[kA].effect && this[kA].effect[kA], target = e && e.target;
      if (!target) return;
      if (e.pseudo || !target.style) throw dom("Failed to execute 'commitStyles' on 'Animation': Animation targets a pseudo-element.", 'NoModificationAllowedError');
      if (!target.isConnected || getComputedStyle(target).display === 'none') throw dom("Failed to execute 'commitStyles' on 'Animation': Target element is not rendered.", 'InvalidStateError');
      const style = getComputedStyle(target), values = new Map();
      for (const f of e.frames) for (const p of Object.keys(f)) if (!META.includes(p)) values.set(cssName(p), style.getPropertyValue(cssName(p)));
      for (const [p, v] of values) target.style.setProperty(p, v);
    }
  }
  onProps(Animation.prototype, ['finish', 'cancel', 'remove']);
  class CSSAnimation extends Animation { constructor() { throw new TypeError('Illegal constructor'); } }
  class CSSTransition extends Animation { constructor() { throw new TypeError('Illegal constructor'); } }
  for (const C of [AnimationEffect, KeyframeEffect, AnimationTimeline, DocumentTimeline, AnimationPlaybackEvent, Animation, CSSAnimation, CSSTransition]) { tag(C, C.name); defG(C.name, C); }

  def(Element.prototype, 'animate', function animate(keyframes, options) {
    const a = new Animation(new KeyframeEffect(this, keyframes, options));
    if (typeof options === 'object' && options !== null && options.id !== undefined) a.id = options.id;
    a.play();
    return a;
  });
  const animationsOf = (root, deep) => Array.from(alive).filter((a) => {
    const e = a[kA].effect && a[kA].effect[kA], t = e && e.target;
    return t && ((t === root && (deep || !e.pseudo)) || (deep && root.contains(t)));
  }).sort((a, b) => a[kA].seq - b[kA].seq);
  def(Element.prototype, 'getAnimations', function getAnimations(options) { return animationsOf(this, !!(options && options.subtree)); });
  def(Document.prototype, 'getAnimations', function getAnimations() { return animationsOf(this, true); });
}
