// そのほかの小さな API
{
  // ---- requestIdleCallback ----
  const idle = new Map();
  let idleId = 0;
  defG('requestIdleCallback', function requestIdleCallback(callback) {
    if (typeof callback !== 'function') throw new TypeError("Failed to execute 'requestIdleCallback' on 'Window': parameter 1 is not of type 'Function'.");
    const id = ++idleId;
    idle.set(id, setTimeout(() => {
      idle.delete(id);
      const start = performance.now();
      callback({ didTimeout: false, timeRemaining() { return Math.max(0, 50 - (performance.now() - start)); } });
    }, 1));
    return id;
  });
  defG('cancelIdleCallback', function cancelIdleCallback(id) {
    const t = idle.get(id);
    if (t !== undefined) { clearTimeout(t); idle.delete(id); }
  });

  // ---- CSS ----
  // プロパティと値を 1 つずつ。エンジンのスタイルシートの解析が受け付けるかで決める
  const supports = (prop, value) => {
    prop = String(prop); value = String(value).trim();
    if (prop.startsWith('--')) return true;
    if (value === '' || /[;{}]/.test(value)) return false;
    const r = N.cssSupports(prop, value);
    if (r >= 0) return r === 1;
    // エンジンがまだ知らないプロパティは、名前と構文だけで決める
    const st = document.createElement('i').style;
    st.setProperty(prop, value);
    return st.getPropertyValue(prop) !== '';
  };
  // 条件: not <括弧> | <括弧> (and <括弧>)* | <括弧> (or <括弧>)*
  function supportsCondition(text) {
    const t = text.trim();
    let i = 0;
    const skipWs = () => { while (i < t.length && /\s/.test(t[i])) i++; };
    const word = () => { const m = /^[A-Za-z-]+/.exec(t.slice(i)); return m ? m[0].toLowerCase() : ''; };
    function group() {
      skipWs();
      if (t.startsWith('selector(', i) || /^selector\(/i.test(t.slice(i, i + 9))) {
        let d = 0, j = i + 8;
        for (; j < t.length; j++) { if (t[j] === '(') d++; else if (t[j] === ')') { d--; if (d === 0) break; } }
        if (j >= t.length) return null;
        const sel = t.slice(i + 9, j);
        i = j + 1;
        try { document.createDocumentFragment().querySelector(sel.trim()); return true; } catch (e) { return false; }
      }
      if (t[i] !== '(') return null;
      let d = 0, j = i;
      for (; j < t.length; j++) {
        if (t[j] === '"' || t[j] === "'") { const q = t[j]; j++; while (j < t.length && t[j] !== q) { if (t[j] === '\\') j++; j++; } continue; }
        if (t[j] === '(') d++; else if (t[j] === ')') { d--; if (d === 0) break; }
      }
      if (j >= t.length) return null;
      const inner = t.slice(i + 1, j);
      i = j + 1;
      const m = /^\s*([^\s:()]+)\s*:([\s\S]*)$/.exec(inner);
      if (m && !/^\s*(not|\()/i.test(inner)) {
        const v = m[2].replace(/!\s*important\s*$/i, '');
        return supports(m[1], v);
      }
      const r = supportsCondition(inner);
      return r === null ? false : r;
    }
    skipWs();
    if (word() === 'not') {
      i += 3;
      if (!/\s/.test(t[i] || '')) return null;
      const g = group();
      skipWs();
      if (g === null || i < t.length) return null;
      return !g;
    }
    let acc = group();
    if (acc === null) return null;
    skipWs();
    let op = '';
    while (i < t.length) {
      const w = word();
      if ((w !== 'and' && w !== 'or') || (op && op !== w)) return null;
      op = w; i += w.length;
      if (!/\s/.test(t[i] || '') && t[i] !== '(') return null;
      const g = group();
      if (g === null) return null;
      acc = w === 'and' ? acc && g : acc || g;
      skipWs();
    }
    return acc;
  }
  const cssEscape = (value) => {
    const s = String(value);
    let out = '';
    for (let i = 0; i < s.length; i++) {
      const c = s.charCodeAt(i);
      if (c === 0) out += '�';
      else if ((c >= 1 && c <= 0x1f) || c === 0x7f || (i === 0 && c >= 0x30 && c <= 0x39) || (i === 1 && c >= 0x30 && c <= 0x39 && s.charCodeAt(0) === 0x2d)) out += '\\' + c.toString(16) + ' ';
      else if (i === 0 && s.length === 1 && c === 0x2d) out += '\\' + s[i];
      else if (c >= 0x80 || c === 0x2d || c === 0x5f || (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5a) || (c >= 0x61 && c <= 0x7a)) out += s[i];
      else out += '\\' + s[i];
    }
    return out;
  };
  const CSSNs = {};
  Object.defineProperty(CSSNs, Symbol.toStringTag, { value: 'CSS', configurable: true });
  Object.defineProperty(CSSNs, 'supports', { value: function supports_(a, b) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'supports' on 'CSS': 1 argument required, but only 0 present.");
    if (arguments.length >= 2) return supports(a, b);
    // そのままで真でなければ、丸括弧で包んで判定する（"color: red"）
    const t = String(a);
    return supportsCondition(t) === true || supportsCondition('(' + t + ')') === true;
  }, writable: true, configurable: true, enumerable: true });
  Object.defineProperty(CSSNs, 'escape', { value: function escape(value) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'escape' on 'CSS': 1 argument required, but only 0 present.");
    return cssEscape(value);
  }, writable: true, configurable: true, enumerable: true });
  defG('CSS', CSSNs);

  // ---- 大きさと交差の監視（ResizeObserver / IntersectionObserver） ----
  // レイアウトが変わった知らせはまだ受け取れないので、見張っている間だけ間隔を空けて調べる
  const watchers = new Set();
  let polling = false;
  const POLL_MS = 100;
  function poll() {
    polling = false;
    for (const w of Array.from(watchers)) {
      try { w(); } catch (e) { gl.reportError(e); }
    }
    schedule(POLL_MS);
  }
  function schedule(ms) {
    if (!polling && watchers.size) { polling = true; setTimeout(poll, ms); }
  }
  const needElement = (t, what, name) => {
    if (!(t instanceof Element)) throw new TypeError(`Failed to execute '${what}' on '${name}': parameter 1 is not of type 'Element'.`);
  };
  const needFn = (f, name) => {
    if (typeof f !== 'function') throw new TypeError(`Failed to construct '${name}': parameter 1 is not of type 'Function'.`);
  };

  class ResizeObserver {
    #cb; #seen = new Map(); #check;
    constructor(callback) {
      needFn(callback, 'ResizeObserver');
      this.#cb = callback;
      this.#check = () => {
        const entries = [];
        for (const [el, last] of this.#seen) {
          const r = el.getBoundingClientRect();
          if (r.width === last.w && r.height === last.h) continue;
          last.w = r.width; last.h = r.height;
          const size = [{ inlineSize: r.width, blockSize: r.height }];
          const dpr = gl.devicePixelRatio || 1;
          entries.push({
            target: el,
            contentRect: new DOMRectReadOnly(0, 0, r.width, r.height),
            borderBoxSize: size, contentBoxSize: size,
            devicePixelContentBoxSize: [{ inlineSize: Math.round(r.width * dpr), blockSize: Math.round(r.height * dpr) }],
          });
        }
        if (entries.length) this.#cb.call(this, entries, this);
      };
    }
    observe(target) {
      needElement(target, 'observe', 'ResizeObserver');
      if (!this.#seen.has(target)) this.#seen.set(target, { w: 0, h: 0 });
      watchers.add(this.#check);
      schedule(0);
    }
    unobserve(target) {
      needElement(target, 'unobserve', 'ResizeObserver');
      this.#seen.delete(target);
      if (!this.#seen.size) watchers.delete(this.#check);
    }
    disconnect() { this.#seen.clear(); watchers.delete(this.#check); }
  }
  defG('ResizeObserver', ResizeObserver);

  const parseMargin = (s) => {
    const p = String(s === undefined ? '0px' : s).trim().split(/\s+/).map((x) => {
      const m = /^(-?[\d.]+)(px|%)$/.exec(x);
      if (!m) throw new SyntaxError("Failed to construct 'IntersectionObserver': rootMargin must be specified in pixels or percent.");
      return { v: +m[1], pct: m[2] === '%' };
    });
    const [t, r = t, b = t, l = r] = p;
    return [t, r, b, l];
  };

  class IntersectionObserver {
    #cb; #root; #margin; #marginText; #thresholds; #seen = new Map(); #queue = []; #check;
    constructor(callback, options = {}) {
      needFn(callback, 'IntersectionObserver');
      options = options || {};
      this.#cb = callback;
      this.#root = options.root || null;
      this.#margin = parseMargin(options.rootMargin);
      this.#marginText = this.#margin.map((m) => m.v + (m.pct ? '%' : 'px')).join(' ');
      let th = options.threshold === undefined ? [0] : [].concat(options.threshold);
      th = th.map(Number);
      if (th.some((t) => !(t >= 0 && t <= 1))) throw new RangeError("Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1.");
      this.#thresholds = th.sort((a, b) => a - b);
      this.#check = () => {
        for (const [el, last] of this.#seen) {
          const e = this.#measure(el);
          // 越えたしきい値の数が変わったら知らせる
          let idx = -1;
          if (e.isIntersecting) { idx = 0; for (const t of this.#thresholds) if (e.intersectionRatio >= t) idx++; }
          if (idx !== last.idx) { last.idx = idx; this.#queue.push(e); }
        }
        if (this.#queue.length) this.#cb.call(this, this.#queue.splice(0), this);
      };
    }
    #measure(el) {
      const b = el.getBoundingClientRect();
      let root;
      const R = this.#root;
      if (R && R.nodeType === 1) { const r = R.getBoundingClientRect(); root = { l: r.left, t: r.top, r: r.right, b: r.bottom }; }
      else root = { l: 0, t: 0, r: gl.innerWidth, b: gl.innerHeight };
      const [mt, mr, mb, ml] = this.#margin;
      const w = root.r - root.l, h = root.b - root.t;
      const px = (m, base) => (m.pct ? (m.v * base) / 100 : m.v);
      root = { l: root.l - px(ml, w), t: root.t - px(mt, h), r: root.r + px(mr, w), b: root.b + px(mb, h) };
      const l = Math.max(b.left, root.l), t = Math.max(b.top, root.t), r = Math.min(b.right, root.r), bt = Math.min(b.bottom, root.b);
      const connected = el.isConnected && (el.getClientRects().length > 0);
      const hit = connected && r >= l && bt >= t;
      const area = b.width * b.height;
      const ir = hit ? new DOMRectReadOnly(l, t, r - l, bt - t) : new DOMRectReadOnly(0, 0, 0, 0);
      return {
        target: el, time: performance.now(), isIntersecting: hit,
        intersectionRatio: hit ? (area > 0 ? Math.min(1, (ir.width * ir.height) / area) : 1) : 0,
        boundingClientRect: b, intersectionRect: ir, isVisible: false,
        rootBounds: new DOMRectReadOnly(root.l, root.t, root.r - root.l, root.b - root.t),
      };
    }
    get root() { return this.#root; }
    get rootMargin() { return this.#marginText; }
    get thresholds() { return this.#thresholds.slice(); }
    observe(target) {
      needElement(target, 'observe', 'IntersectionObserver');
      if (!this.#seen.has(target)) this.#seen.set(target, { idx: -2 });
      watchers.add(this.#check);
      schedule(0);
    }
    unobserve(target) {
      needElement(target, 'unobserve', 'IntersectionObserver');
      this.#seen.delete(target);
      if (!this.#seen.size) watchers.delete(this.#check);
    }
    disconnect() { this.#seen.clear(); this.#queue.length = 0; watchers.delete(this.#check); }
    takeRecords() { return this.#queue.splice(0); }
  }
  defG('IntersectionObserver', IntersectionObserver);
  defG('IntersectionObserverEntry', class IntersectionObserverEntry { constructor() { throw new TypeError('Illegal constructor'); } });

  // ---- window のこまごま ----
  const vv = Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, scale: 1, onresize: null, onscroll: null });
  for (const [k, f] of [['width', () => gl.innerWidth], ['height', () => gl.innerHeight], ['pageLeft', () => gl.scrollX], ['pageTop', () => gl.scrollY]]) {
    Object.defineProperty(vv, k, { get: f, enumerable: true });
  }
  defG('visualViewport', vv);
  const stub = (name, f) => { if (typeof gl[name] === 'undefined') defG(name, f); };
  stub('open', function open(url = '', target = '_blank', features = '') { return openWindow(String(url), String(target), String(features)); });
  stub('close', function close() {});
  stub('focus', function focus() {});
  stub('blur', function blur() {});
  stub('print', function print() {});
  // alert() と alert(undefined) は違う
  stub('alert', function alert() { N.alert(arguments.length === 0 ? '' : arguments[0]); });
  stub('confirm', function confirm(message = '') { return N.confirm(message); });
  stub('prompt', function prompt(message = '', defaultValue = '') { return N.prompt(message, defaultValue); });
  stub('stop', function stop() {});
  if (!('name' in gl)) gl.name = '';
  if (!('opener' in gl)) gl.opener = null;
  if (typeof gl.Performance === 'undefined' && typeof performance === 'object') {
    const C = Object.getPrototypeOf(performance).constructor;
    if (typeof C === 'function' && C !== Object) defG('Performance', C);
  }

  // ---- navigator のこまごま ----
  const NP = Object.getPrototypeOf(navigator);
  const nav = (name, v) => { if (!(name in navigator)) Object.defineProperty(NP, name, { get() { return v; }, enumerable: true, configurable: true }); };
  const permissions = ['accelerometer', 'background-sync', 'camera', 'clipboard-read', 'clipboard-write', 'geolocation', 'gyroscope', 'magnetometer', 'microphone', 'midi', 'notifications', 'persistent-storage', 'push', 'screen-wake-lock', 'storage-access'];
  nav('permissions', {
    async query(descriptor) {
      if (Object(descriptor) !== descriptor || descriptor.name === undefined) throw new TypeError("Failed to execute 'query' on 'Permissions': required member name is undefined.");
      const name = String(descriptor.name);
      if (!permissions.includes(name)) throw new TypeError(`Failed to execute 'query' on 'Permissions': '${name}' is not a supported permission.`);
      const allowed = name === 'clipboard-write' ? N.hasClipboardWrite() : undefined;
      return Object.assign(new EventTarget(), { name, state: allowed === undefined ? 'prompt' : allowed ? 'granted' : 'denied', onchange: null });
    },
  });
  class MediaMetadata {
    constructor(init = {}) {
      this.title = String(init.title || ''); this.artist = String(init.artist || ''); this.album = String(init.album || '');
      this.artwork = Object.freeze((init.artwork || []).map((a) => Object.freeze({ src: String(a.src), sizes: String(a.sizes || ''), type: String(a.type || '') })));
    }
  }
  defG('MediaMetadata', MediaMetadata);
  nav('mediaSession', { metadata: null, playbackState: 'none', setActionHandler() {}, setPositionState() {}, setMicrophoneActive() {}, setCameraActive() {} });
}
