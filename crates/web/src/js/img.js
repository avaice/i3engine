// <img>: 画像の読み込み。HTML の update the image data・srcset・sizes・picture・list of available images
// DOM の変化は img.rs が imgChanged として伝える。通信は fetch、検査は N.imgInfo、画素の復号は N.cvDecode
let imageSource;
let imageCandidate; // link rel=preload as=image の imagesrcset から選ぶ
{
  const P = gl.HTMLImageElement.prototype;
  const states = new WeakMap();
  // list of available images（キー → 画像のバイト列と大きさ）。古い順に捨てる
  const avail = new Map();
  let availBytes = 0;
  const AVAIL_MAX = 16 << 20;
  const task = (f) => setTimeout(f, 0);
  // 文書の解析中の img のイベントは、DOMContentLoaded まで待つ（あとのスクリプトがハンドラーを付けられるように）
  const held = [];
  document.addEventListener('DOMContentLoaded', () => { for (const f of held.splice(0)) task(f); }, true);
  const hold = (el, f) => { if (isLazy(el)) { later(f); return; } N.imgBusy(1); later(() => { f(); N.imgBusy(-1); }); };
  const later = (f) => { if (document.readyState === 'loading') held.push(f); else task(f); };
  const WS = /[ \t\n\f\r]/;

  const newReq = (url) => ({ state: 'unavailable', url, data: null, density: 1, sel: null, loading: false, counted: false, aborted: false, abort: null, waiters: [] });
  const S = (el) => {
    let s = states.get(el);
    if (!s) states.set(el, s = { deferred: false, mode: null, ref: '', dirty: false, gen: 0, cur: newReq(''), pending: null });
    return s;
  };

  // ---- srcset・sizes ----
  const NNINT = /^[0-9]+$/;
  const FLOAT = /^-?(?:[0-9]+|[0-9]*\.[0-9]+)(?:[eE][-+]?[0-9]+)?$/;
  // parse a srcset attribute
  const parseSrcset = (input) => {
    const out = [];
    const len = input.length;
    let pos = 0;
    for (;;) {
      while (pos < len && (WS.test(input[pos]) || input[pos] === ',')) pos++;
      if (pos >= len) return out;
      let start = pos;
      while (pos < len && !WS.test(input[pos])) pos++;
      let url = input.slice(start, pos);
      const descs = [];
      if (url.endsWith(',')) {
        url = url.replace(/,+$/, '');
      } else {
        let cur = '', state = 0; // 0 in descriptor、1 in parens、2 after descriptor
        for (;; pos++) {
          const c = pos < len ? input[pos] : null;
          if (state === 0) {
            if (c === null) { if (cur) descs.push(cur); break; }
            if (WS.test(c)) { if (cur) { descs.push(cur); cur = ''; } state = 2; }
            else if (c === ',') { pos++; if (cur) descs.push(cur); break; }
            else { cur += c; if (c === '(') state = 1; }
          } else if (state === 1) {
            if (c === null) { descs.push(cur); break; }
            cur += c;
            if (c === ')') state = 0;
          } else {
            if (c === null) break;
            if (!WS.test(c)) { state = 0; pos--; }
          }
        }
      }
      if (!url) continue;
      let err = false, w, d, h;
      for (const desc of descs) {
        const last = desc[desc.length - 1], rest = desc.slice(0, -1);
        if (last === 'w' && NNINT.test(rest)) {
          if (w !== undefined || d !== undefined) err = true;
          const v = parseInt(rest, 10);
          if (v === 0) err = true;
          w = v;
        } else if (last === 'x' && FLOAT.test(rest)) {
          if (w !== undefined || d !== undefined) err = true;
          const v = parseFloat(rest);
          if (v < 0) err = true;
          d = v;
        } else if (last === 'h' && NNINT.test(rest)) {
          if (h !== undefined || d !== undefined) err = true;
          h = parseInt(rest, 10);
          if (h === 0) err = true;
        } else err = true;
      }
      if (h !== undefined && w === undefined) err = true;
      if (!err) out.push({ url, w, d });
    }
  };

  // 長さ（px）。calc・min・max と四則だけ。読めなければ null
  const UNITS = { px: 1, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, in: 96, pc: 16, pt: 96 / 72 };
  const evalLength = (text) => {
    const e = N.env();
    const rem = (() => { try { return parseFloat(gl.getComputedStyle(document.documentElement).fontSize) || 16; } catch { return 16; } })();
    const toks = text.match(/[0-9.]+(?:[eE][-+]?[0-9]+)?[a-zA-Z%]*|[a-zA-Z-]+\(|[()+\-*/,]|\s+/g);
    if (!toks || toks.join('') !== text) return null;
    const t = toks.filter((x) => !/^\s+$/.test(x));
    let i = 0;
    const fail = Symbol();
    const num = (tok) => {
      const m = /^([0-9.]+(?:[eE][-+]?[0-9]+)?)([a-zA-Z%]*)$/.exec(tok);
      if (!m) throw fail;
      const v = parseFloat(m[1]), u = m[2].toLowerCase();
      if (u === '') return v;
      if (u in UNITS) return v * UNITS[u];
      if (u === 'em' || u === 'rem') return v * rem;
      if (u === 'ex' || u === 'ch') return v * rem / 2;
      if (u === 'vw') return v * e[0] / 100;
      if (u === 'vh') return v * e[1] / 100;
      if (u === 'vmin') return v * Math.min(e[0], e[1]) / 100;
      if (u === 'vmax') return v * Math.max(e[0], e[1]) / 100;
      throw fail;
    };
    const expr = () => {
      let v = term();
      while (t[i] === '+' || t[i] === '-') { const op = t[i++]; const r = term(); v = op === '+' ? v + r : v - r; }
      return v;
    };
    const term = () => {
      let v = factor();
      while (t[i] === '*' || t[i] === '/') { const op = t[i++]; const r = factor(); v = op === '*' ? v * r : v / r; }
      return v;
    };
    const factor = () => {
      const tok = t[i++];
      if (tok === undefined) throw fail;
      if (tok === '(') { const v = expr(); if (t[i++] !== ')') throw fail; return v; }
      if (tok.endsWith('(')) {
        const name = tok.slice(0, -1).toLowerCase();
        if (name !== 'calc' && name !== 'min' && name !== 'max' && name !== '') throw fail;
        const args = [expr()];
        while (t[i] === ',' && name !== 'calc') { i++; args.push(expr()); }
        if (t[i++] !== ')') throw fail;
        return name === 'min' ? Math.min(...args) : name === 'max' ? Math.max(...args) : args[0];
      }
      if (tok === '-') return -factor();
      if (tok === '+') return factor();
      return num(tok);
    };
    try {
      const v = expr();
      return i === t.length && Number.isFinite(v) ? v : null;
    } catch (x) { if (x === fail) return null; throw x; }
  };

  // parse a sizes attribute → 画像の表示幅（px）
  const sourceSize = (text, el) => {
    const vw100 = () => N.env()[0];
    if (text === null || text === undefined) return vw100();
    // loading=lazy の img は、sizes が auto で始まれば、表示される幅を使う
    if (el && hasLazy(el) && /^auto\s*(,|$)/i.test(text.trim())) {
      const r = renderedBox(el);
      if (r) return Math.max(0, r[0]);
      const w = attrInt(el, 'width');
      return w !== null ? w : 300;
    }
    const parts = [];
    let depth = 0, from = 0;
    for (let k = 0; k < text.length; k++) {
      if (text[k] === '(') depth++;
      else if (text[k] === ')') depth--;
      else if (text[k] === ',' && depth === 0) { parts.push(text.slice(from, k)); from = k + 1; }
    }
    parts.push(text.slice(from));
    for (let part of parts) {
      part = part.trim();
      if (!part) continue;
      let len, cond;
      if (part.endsWith(')')) {
        let d = 0, k = part.length - 1;
        for (; k >= 0; k--) { if (part[k] === ')') d++; else if (part[k] === '(') { d--; if (d === 0) break; } }
        if (k < 0) continue;
        while (k > 0 && /[a-zA-Z-]/.test(part[k - 1])) k--;
        len = part.slice(k); cond = part.slice(0, k).trim();
      } else {
        const k = Math.max(part.lastIndexOf(' '), part.lastIndexOf('\t'), part.lastIndexOf('\n'));
        len = part.slice(k + 1); cond = part.slice(0, k + 1).trim();
      }
      const v = evalLength(len);
      if (v === null || v < 0) continue;
      if (cond === '') return v;
      let ok = false;
      ok = mediaMatches(cond);
      if (ok) return v;
    }
    return vw100();
  };

  // 文法を外れた問い合わせは not all（どれにも合わない）
  const mediaMatches = (q) => {
    if (q.trim() === '') return true;
    for (const part of q.split(',')) {
      const t = part.trim();
      if (!t) continue;
      const ok = /^(?:(?:not|only)\s+)?(?:[a-z-]+|\(\s*[a-z-]+\s*(?::[^()]*)?\))(?:\s+and\s+\(\s*[a-z-]+\s*(?::[^()]*)?\))*$/i.test(t) || /^\(\s*[a-z-]+\s*(?::[^()]*)?\)(?:\s+and\s+\(\s*[a-z-]+\s*(?::[^()]*)?\))*$/i.test(t);
      if (!ok) continue;
      try { if (evalMedia(t, N.env())) return true; } catch { /* 合わない */ }
    }
    return false;
  };
  const TYPES = ['image/svg+xml', 'image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/apng', 'image/pjpeg', 'image/x-png']; // 復号できるもの（crates/image と svg）
  const typeSupported = (t) => TYPES.includes(t.split(';')[0].trim().toLowerCase());

  const inPicture = (el) => { const p = el.parentNode; return p !== null && p.nodeType === 1 && p.localName === 'picture' && p.namespaceURI === el.namespaceURI; };

  // select an image source → { url, density, source（大きさの属性を持つ source）, plain（src そのまま） } か null
  const selectSource = (el) => {
    let cands = [], sizes = null, source = null;
    if (inPicture(el)) {
      for (const child of el.parentNode.children) {
        if (child === el) break;
        if (child.localName !== 'source' || child.namespaceURI !== el.namespaceURI) continue;
        const ss = child.getAttribute('srcset');
        if (ss === null) continue;
        const media = child.getAttribute('media');
        if (media !== null) { let ok = false; ok = mediaMatches(media); if (!ok) continue; }
        const type = child.getAttribute('type');
        if (type !== null && type.trim() !== '' && !typeSupported(type)) continue;
        const list = parseSrcset(ss);
        if (!list.length) continue;
        cands = list; sizes = child.getAttribute('sizes');
        if (child.hasAttribute('width') || child.hasAttribute('height')) source = child;
        if (sizes === null && /^auto\s*(,|$)/i.test((el.getAttribute('sizes') || '').trim())) sizes = el.getAttribute('sizes');
        break;
      }
    }
    if (!cands.length) {
      const ss = el.getAttribute('srcset');
      if (ss !== null) cands = parseSrcset(ss);
      sizes = el.getAttribute('sizes');
      const src = el.getAttribute('src');
      if (src !== null && src !== '' && !cands.some((c) => c.w !== undefined)) cands.push({ url: src, w: undefined, d: undefined, plain: true });
    }
    if (!cands.length) return null;
    // 密度をそろえ、同じ密度は先のものだけ残す
    let size = null;
    const dense = [];
    for (const c of cands) {
      let d = c.d;
      if (d === undefined) {
        if (c.w !== undefined) { if (size === null) size = sourceSize(sizes, el); d = c.w / size; }
        else d = 1;
      }
      if (!dense.some((x) => x.density === d)) dense.push({ url: c.url, density: d, source, plain: c.plain === true });
    }
    dense.sort((a, b) => a.density - b.density);
    const dpr = N.env()[6] || 1;
    const pick = dense.find((c) => c.density >= dpr) || dense[dense.length - 1];
    // すでに読んである（または data:）密度の高い候補があれば、取りに行かずにそれを使う
    const have = (c) => /^data:/i.test(c.url) || avail.has(keyOf(el, c));
    if (!have(pick)) {
      const better = dense.find((c) => c.density > pick.density && have(c));
      if (better) return better;
    }
    return pick;
  };

  // 選んだものをレイアウトに伝える
  const show = (el, req) => {
    const sel = req && req.sel;
    if (!sel) { N.imgPick(el, null, 1, null, 0, 0); return; }
    const d = req.data && req.data.sized ? req.data : { w: 0, h: 0 };
    N.imgPick(el, sel.plain ? null : req.url, sel.density, sel.source, d.w, d.h);
  };

  // ---- 読み込み ----
  const corsOf = (el) => {
    const v = el.getAttribute('crossorigin');
    if (v === null) return null;
    return v.toLowerCase() === 'use-credentials' ? 'use-credentials' : 'anonymous';
  };

  const settle = (req, ok) => {
    const w = req.waiters;
    req.waiters = [];
    for (const [res, rej] of w) ok ? res() : rej(dom('The source image cannot be decoded.', 'EncodingError'));
  };
  const uncount = (req) => { if (req.counted) { req.counted = false; N.imgBusy(-1); } };
  const abortReq = (req) => {
    if (!req || req.aborted) return;
    req.aborted = true;
    req.loading = false;
    uncount(req);
    if (req.abort) req.abort();
    settle(req, false);
  };

  const sizeOf = (data) => data.bytes.length || 65536; // 別のサイトの画像の大きさは分からない
  const remember = (key, data) => {
    const old = avail.get(key);
    if (old) { availBytes -= sizeOf(old); avail.delete(key); }
    avail.set(key, data);
    availBytes += sizeOf(data);
    for (const k of avail.keys()) {
      if (availBytes <= AVAIL_MAX || k === key) break;
      availBytes -= sizeOf(avail.get(k));
      avail.delete(k);
    }
  };

  const finish = (el, s, req, bytes) => {
    req.loading = false;
    if (req.aborted) return;
    const info = bytes && N.imgInfo(bytes);
    if (!info) {
      req.state = 'broken';
      if (s.pending === req) { s.cur = req; s.pending = null; }
      settle(req, false);
      later(() => { fire(el, 'error'); uncount(req); });
      return;
    }
    req.data = { bytes, w: info[0], h: info[1], sized: info[2] };
    remember(req.key, req.data);
    req.state = 'complete';
    if (s.pending === req) { s.cur = req; s.pending = null; }
    if (s.cur === req) show(el, req);
    settle(req, true);
    later(() => { fire(el, 'load'); uncount(req); });
  };

  // 取りに行っている途中のもの（キー → { users, abort }）。同じ画像は一度だけ取る
  const flights = new Map();
  const start = (el, s, req, mode) => {
    req.loading = true;
    req.counted = !isLazy(el);
    if (req.counted) N.imgBusy(1);
    const key = req.key + '|' + el.referrerPolicy;
    const user = [el, s, req];
    let flight = flights.get(key);
    req.abort = () => {
      flight.users.delete(user);
      if (flight.users.size === 0) { if (flights.get(key) === flight) flights.delete(key); flight.abort(); }
    };
    if (flight) { flight.users.add(user); return; }
    const ac = new AbortController();
    flight = { users: new Set([user]), abort: () => ac.abort() };
    flights.set(key, flight);
    const done = (bytes) => {
      if (flights.get(key) === flight) flights.delete(key);
      for (const [e, st, r] of flight.users) finish(e, st, r, bytes);
    };
    const init = {
      signal: ac.signal,
      credentials: mode === 'anonymous' ? 'same-origin' : 'include',
      mode: mode ? 'cors' : 'no-cors',
      headers: { accept: 'image/webp,image/png,image/*;q=0.8,*/*;q=0.5' },
      referrerPolicy: el.referrerPolicy,
      [kDest]: 'image',
    };
    let p;
    try { p = fetch(req.url, init); } catch { p = Promise.reject(0); }
    p.then((res) => res[kSealed] || res.arrayBuffer().then((buf) => new Uint8Array(buf))).then(done, () => done(null));
  };

  // update the image data
  const hasLazy = (el) => (el.getAttribute('loading') || '').toLowerCase() === 'lazy';
  // スクリプトを止めた文書では、読んだ所がサーバーに伝わらないように、すぐに読む
  const isLazy = (el) => hasLazy(el) && N.env()[12];
  // loading=lazy: 表示領域（の周り 1250px）に入るまで読まない。レイアウトの変化は受け取れないので、間隔を空けて調べる
  const lazyList = new Set();
  let lazyTimer = false;
  const MARGIN = 1250;
  const renders = (el) => {
    if (!el.isConnected) return false;
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) if (gl.getComputedStyle(n).display === 'none') return false;
    return true;
  };
  const near = (el) => {
    if (!renders(el)) return false;
    if (el.getClientRects().length === 0) return true;
    const r = el.getBoundingClientRect();
    return r.bottom >= -MARGIN && r.top <= gl.innerHeight + MARGIN && r.right >= -MARGIN && r.left <= gl.innerWidth + MARGIN;
  };
  const lazyCheck = () => {
    lazyTimer = false;
    for (const el of Array.from(lazyList)) {
      const st = states.get(el);
      if (!st || !st.deferred) { lazyList.delete(el); continue; }
      if (near(el)) { lazyList.delete(el); st.deferred = false; update(el, st, true); }
    }
    lazySchedule(100);
  };
  const lazySchedule = (ms) => { if (!lazyTimer && lazyList.size) { lazyTimer = true; setTimeout(lazyCheck, ms); } };
  const defer = (el, s) => {
    s.deferred = true;
    lazyList.add(el);
    lazySchedule(0);
  };
  const resume = (el, s) => {
    s.deferred = false;
    lazyList.delete(el);
    update(el, s, true);
  };
  const keyOf = (el, sel) => {
    try { const u = new URL(sel.url, el.ownerDocument.baseURI).href; return (corsOf(el) || '') + '|' + u; } catch { return null; }
  };

  const update = (el, s, force) => {
    s.dirty = false;
    if (el.ownerDocument !== document) return;
    const sel = selectSource(el);
    if (!force && isLazy(el)) {
      const k = sel && keyOf(el, sel);
      if (!k || !avail.has(k)) {
        if (k && s.cur.state === 'unavailable') show(el, { sel, url: new URL(sel.url, el.ownerDocument.baseURI).href });
        defer(el, s);
        return;
      }
    }
    if (s.deferred) { s.deferred = false; lazyList.delete(el); }
    const broken = (url) => { const r = newReq(url); r.state = 'broken'; return r; };
    if (!sel) {
      abortReq(s.pending); s.pending = null;
      abortReq(s.cur);
      s.cur = broken(s.cur.url);
      show(el, null);
      const uses = el.hasAttribute('src') || (el.getAttribute('srcset') || '').trim() !== '';
      hold(el, () => { s.cur.url = ''; if (uses) fire(el, 'error'); });
      return;
    }
    let url;
    try { url = new URL(sel.url, el.ownerDocument.baseURI).href; } catch {
      abortReq(s.pending); s.pending = null;
      abortReq(s.cur);
      s.cur = broken(s.cur.url);
      hold(el, () => { s.cur.url = sel.url; fire(el, 'error'); });
      return;
    }
    const mode = corsOf(el);
    const key = (mode || '') + '|' + url;
    if (s.pending && s.pending.key === key) return;
    const hit = avail.get(key);
    if (hit) {
      abortReq(s.pending); s.pending = null;
      abortReq(s.cur);
      const r = newReq(url);
      r.key = key; r.state = 'complete'; r.data = hit; r.density = sel.density; r.sel = sel;
      s.cur = r;
      show(el, r);
      remember(key, hit);
      hold(el, () => { r.url = url; fire(el, 'load'); });
      return;
    }
    const req = newReq(url);
    req.key = key; req.density = sel.density; req.sel = sel;
    if (s.cur.state === 'unavailable' || s.cur.state === 'broken') {
      abortReq(s.pending); s.pending = null;
      abortReq(s.cur);
      s.cur = req;
      show(el, req);
    } else {
      abortReq(s.pending);
      s.pending = req;
    }
    start(el, s, req, mode);
  };

  const REFS = ['no-referrer', 'no-referrer-when-downgrade', 'same-origin', 'origin', 'strict-origin', 'origin-when-cross-origin', 'strict-origin-when-cross-origin', 'unsafe-url'];
  const refOf = (el) => { const v = (el.getAttribute('referrerpolicy') || '').toLowerCase(); return REFS.includes(v) ? v : ''; };
  // kind: 0 属性、1 img が入った、2 入った木の中の img、3 picture から外れた、4 前の source が変わった
  N.imgHooks((el, kind, name) => {
    let s = states.get(el);
    const uses = el.hasAttribute('src') || el.hasAttribute('srcset') || inPicture(el);
    if (kind === 0) {
      if (name === 'loading') {
        if (s && s.deferred && !isLazy(el)) resume(el, s);
        return;
      }
      if (name === 'crossorigin' || name === 'referrerpolicy') {
        if (!s || !uses) return;
        const m = corsOf(el), r = refOf(el);
        const same = name === 'crossorigin' ? m === s.mode : r === s.ref;
        s.mode = m; s.ref = r;
        if (same) return;
      } else if (!s && !uses) return;
    } else if (kind === 3 || kind === 4) {
      if (!s) return;
    } else if (s) {
      if (kind === 2 || !inPicture(el)) return;
    } else if (!uses) return;
    s = S(el);
    s.mode = corsOf(el); s.ref = refOf(el);
    const g = ++s.gen;
    if (!el.hasAttribute('src') && !el.hasAttribute('srcset') && !inPicture(el)) {
      // 取りに行くものがない: 今すぐ空にする
      abortReq(s.pending); s.pending = null;
      abortReq(s.cur);
      const r = newReq('');
      s.cur = r;
      show(el, null);
      s.dirty = false;
      return;
    }
    const sel = selectSource(el);
    const k = sel && keyOf(el, sel);
    if (k && avail.has(k)) { update(el, s); return; }
    s.dirty = true;
    queueMicrotask(() => { if (g === s.gen) update(el, s); });
  });

  // ---- IDL ----
  const brand = (t) => {
    if (!(t instanceof gl.HTMLImageElement)) throw new TypeError('Illegal invocation');
    return t;
  };
  const natural = (el, axis) => {
    const r = S(el).cur;
    if (r.state !== 'complete') return 0;
    const v = (axis ? r.data.h : r.data.w) / (r.density || 1);
    return Math.round(v);
  };
  const attrInt = (el, name) => {
    const v = el.getAttribute(name);
    if (v === null) return null;
    const m = /^[ \t\n\f\r]*([+-]?)([0-9]+)/.exec(v);
    if (!m) return null;
    const n = parseInt(m[2], 10);
    if (m[1] === '-' && n !== 0) return null;
    return n > 2147483647 ? null : n;
  };
  const renderedBox = rendered;
  function rendered(el) {
    if (!el.isConnected || el.getClientRects().length === 0) return null;
    const r = el.getBoundingClientRect();
    const cs = gl.getComputedStyle(el);
    const px = (k) => parseFloat(cs[k]) || 0;
    return [r.width - px('paddingLeft') - px('paddingRight') - px('borderLeftWidth') - px('borderRightWidth'),
      r.height - px('paddingTop') - px('paddingBottom') - px('borderTopWidth') - px('borderBottomWidth'), r];
  }
  const dim = (el, name, axis) => {
    const r = rendered(el);
    if (r) return Math.max(0, Math.round(r[axis]));
    const v = attrInt(el, name);
    return v !== null ? v : natural(el, axis);
  };
  const setDim = (el, name, v) => {
    let u = Number(v);
    u = Number.isFinite(u) ? Math.trunc(u) % 4294967296 : 0;
    if (u < 0) u += 4294967296;
    el.setAttribute(name, String(u > 2147483647 ? 0 : u));
  };

  const A = {
    get complete() {
      const el = brand(this);
      const s = S(el);
      const src = el.getAttribute('src');
      if (!el.hasAttribute('srcset') && (src === null || src === '')) return true;
      if (s.dirty) return false;
      return s.pending === null && (s.cur.state === 'complete' || s.cur.state === 'broken');
    },
    get currentSrc() { return S(brand(this)).cur.url; },
    get naturalWidth() { return natural(brand(this), 0); },
    get naturalHeight() { return natural(brand(this), 1); },
    get width() { return dim(brand(this), 'width', 0); },
    set width(v) { setDim(brand(this), 'width', v); },
    get height() { return dim(brand(this), 'height', 1); },
    set height(v) { setDim(brand(this), 'height', v); },
    get x() { const el = brand(this); const r = rendered(el); return r ? r[2].left + gl.scrollX : 0; },
    get y() { const el = brand(this); const r = rendered(el); return r ? r[2].top + gl.scrollY : 0; },
    decode() {
      let el;
      try { el = brand(this); } catch (e) { return Promise.reject(e); }
      return new Promise((resolve, reject) => {
        queueMicrotask(() => {
          if (el.ownerDocument !== document) { reject(dom('The source image cannot be decoded.', 'EncodingError')); return; }
          const s = S(el);
          const r = s.pending || s.cur;
          if (r.loading) r.waiters.push([resolve, reject]);
          else if (r.state === 'complete') resolve();
          else reject(dom('The source image cannot be decoded.', 'EncodingError'));
        });
      });
    },
  };
  for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(A))) {
    d.enumerable = true; d.configurable = true;
    Object.defineProperty(P, k, d);
  }

  // canvas の drawImage・createPattern へ: 'broken'（例外）、null（まだ使えない）、{ px, w, h }
  imageCandidate = (srcset, sizes, src) => {
    const attrs = { srcset, sizes, src };
    const pick = selectSource({ parentNode: null, getAttribute: (name) => attrs[name] ?? null });
    return pick && pick.url;
  };
  imageCandidate.supports = typeSupported;
  imageSource = (el) => {
    const s = S(el);
    if (s.dirty) return null;
    const r = s.cur;
    if (r.state === 'broken') return 'broken';
    if (r.state !== 'complete') return null;
    const d = N.imgPixels(r.data.bytes);
    if (!d) return null;
    return { px: d[2], w: d[0], h: d[1] };
  };
}
