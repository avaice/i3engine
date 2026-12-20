// <canvas> の 2D: CanvasRenderingContext2D の状態・検査・経路と、Path2D・ImageData・CanvasGradient・CanvasPattern・TextMetrics。
// 画素に触る所は N.cv*（canvas.rs）
{
  const P = gl.CanvasRenderingContext2D.prototype;
  const PI = Math.PI, TAU = 2 * Math.PI;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const need = (args, n, what, iface = 'CanvasRenderingContext2D') => {
    if (args.length < n) throw new TypeError(`Failed to execute '${what}' on '${iface}': ${n} argument${n > 1 ? 's' : ''} required, but only ${args.length} present.`);
  };
  const idx = (msg) => dom(msg, 'IndexSizeError');
  const fin = (...a) => { for (const v of a) if (!Number.isFinite(v)) return false; return true; };
  const toLong = (v) => {
    const n = +v;
    if (!Number.isFinite(n)) throw new TypeError('The provided value is not a finite number.');
    const t = Math.trunc(n);
    if (t < -2147483648 || t > 2147483647) throw new TypeError('The provided value is outside the range of a long.');
    return t + 0;
  };
  const toULong = (v) => {
    const n = +v;
    if (!Number.isFinite(n)) throw new TypeError('The provided value is not a finite number.');
    const t = Math.trunc(n);
    if (t < 0 || t > 4294967295) throw new TypeError('The provided value is outside the range of an unsigned long.');
    return t + 0;
  };
  const defs = (target, o) => {
    for (const k of Object.getOwnPropertyNames(o)) {
      const d = Object.getOwnPropertyDescriptor(o, k);
      d.enumerable = true; d.configurable = true;
      Object.defineProperty(target, k, d);
    }
  };

  // ---- 行列 ----
  const mul = (a, b) => [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]];
  const inv = (m) => {
    const det = m[0] * m[3] - m[1] * m[2];
    if (!det || !Number.isFinite(det)) return null;
    const a = m[3] / det, b = -m[1] / det, c = -m[2] / det, d = m[0] / det;
    return [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])];
  };
  const pt = (m, x, y) => m ? [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]] : [x, y];
  const IDENT = [1, 0, 0, 1, 0, 0];

  // DOMMatrix2DInit → [a, b, c, d, e, f]
  const toMatrix2D = (init, what = 'DOMMatrix2DInit') => {
    if (init === null || init === undefined) init = {};
    else if (typeof init !== 'object' && typeof init !== 'function') throw new TypeError(`The provided value is not of type '${what}'.`);
    const pick = (a, b, def) => {
      const va = init[a], vb = init[b];
      const x = va === undefined ? undefined : +va, y = vb === undefined ? undefined : +vb;
      if (x !== undefined && y !== undefined && !Object.is(x, y) && !(x !== x && y !== y)) throw new TypeError(`The ${a} and ${b} members must be equal.`);
      return x !== undefined ? x : y !== undefined ? y : def;
    };
    const m = [pick('a', 'm11', 1), pick('b', 'm12', 0), pick('c', 'm21', 0), pick('d', 'm22', 1), pick('e', 'm41', 0), pick('f', 'm42', 0)];
    for (const v of m) if (!Number.isFinite(v)) throw new TypeError('The matrix contains a non-finite value.');
    return m;
  };
  const toDOMMatrix = (m) => new DOMMatrix([m[0], m[1], m[2], m[3], m[4], m[5]]);

  // ---- 色 ----
  const ser = (c) => {
    const [r, g, b, a] = c;
    if (a === 255) return '#' + [r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('');
    const round = (d) => Math.floor(a / 255 * d + 0.5) / d;
    const v = Math.floor(round(100) * 255 + 0.5) === a ? round(100) : round(1000);
    return `rgba(${r}, ${g}, ${b}, ${v})`;
  };
  const colorOf = (text, ctx) => {
    const v = N.cvColor(text);
    if (v) return v;
    if (/^\s*currentcolor\s*$/i.test(text)) {
      let el = null;
      try { el = ctx && ctx.canvas; } catch (e) { /* */ }
      if (el && el.isConnected) {
        const c = N.cvColor(getComputedStyle(el).color);
        if (c) return c;
      }
      return [0, 0, 0, 255];
    }
    return null;
  };

  // ---- 経路 ----
  // cmds: 0 M x y / 1 L x y / 2 C x1 y1 x2 y2 x y / 3 Z（変形済みの座標）
  class Builder {
    constructor() { this.c = []; this.sx = 0; this.sy = 0; this.cx = 0; this.cy = 0; this.has = false; }
    clone() { const b = new Builder(); b.c = this.c.slice(); b.sx = this.sx; b.sy = this.sy; b.cx = this.cx; b.cy = this.cy; b.has = this.has; return b; }
    moveTo(m, x, y) {
      const [px, py] = pt(m, x, y);
      this.c.push(0, px, py); this.sx = this.cx = px; this.sy = this.cy = py; this.has = true;
    }
    ensure(m, x, y) { if (!this.has) this.moveTo(m, x, y); }
    lineTo(m, x, y) {
      if (!this.has) { this.moveTo(m, x, y); return; }
      const [px, py] = pt(m, x, y);
      this.c.push(1, px, py); this.cx = px; this.cy = py;
    }
    close() {
      if (!this.has) return;
      this.c.push(3); this.cx = this.sx; this.cy = this.sy;
    }
    cubic(m, x1, y1, x2, y2, x, y) {
      this.ensure(m, x1, y1);
      const [a, b] = pt(m, x1, y1), [c, d] = pt(m, x2, y2), [e, f] = pt(m, x, y);
      this.c.push(2, a, b, c, d, e, f); this.cx = e; this.cy = f;
    }
    quad(m, cpx, cpy, x, y) {
      this.ensure(m, cpx, cpy);
      const [a, b] = pt(m, cpx, cpy), [e, f] = pt(m, x, y);
      const x0 = this.cx, y0 = this.cy;
      this.c.push(2, x0 + 2 / 3 * (a - x0), y0 + 2 / 3 * (b - y0), e + 2 / 3 * (a - e), f + 2 / 3 * (b - f), e, f);
      this.cx = e; this.cy = f;
    }
    rect(m, x, y, w, h) {
      this.moveTo(m, x, y); this.lineTo(m, x + w, y); this.lineTo(m, x + w, y + h); this.lineTo(m, x, y + h); this.close();
      this.moveTo(m, x, y);
    }
    // 楕円弧（中心・半径・回転・角度）。ユーザー空間の値で与え、m で動かす
    arcPath(m, x, y, rx, ry, rot, a0, a1, ccw) {
      let sweep;
      if (!ccw && a1 - a0 >= TAU) sweep = TAU;
      else if (ccw && a0 - a1 >= TAU) sweep = -TAU;
      else if (!ccw) { sweep = (a1 - a0) % TAU; if (sweep < 0) sweep += TAU; }
      else { sweep = -((a0 - a1) % TAU); if (sweep > 0) sweep -= TAU; if (sweep === 0 && a0 !== a1) sweep = 0; }
      a0 %= TAU;
      const cr = Math.cos(rot), sr = Math.sin(rot);
      const at = (u, v) => { const px = rx * u, py = ry * v; return [x + cr * px - sr * py, y + sr * px + cr * py]; };
      const [sx, sy] = at(Math.cos(a0), Math.sin(a0));
      this.lineTo(m, sx, sy);
      const n = Math.max(1, Math.ceil(Math.abs(sweep) / (PI / 2) - 1e-9));
      const d = sweep / n, k = 4 / 3 * Math.tan(d / 4);
      for (let i = 0; i < n; i++) {
        const t0 = a0 + d * i, t1 = i === n - 1 ? a0 + sweep : a0 + d * (i + 1);
        const c0 = Math.cos(t0), s0 = Math.sin(t0), c1 = Math.cos(t1), s1 = Math.sin(t1);
        const p1 = at(c0 - k * s0, s0 + k * c0), p2 = at(c1 + k * s1, s1 - k * c1), p3 = at(c1, s1);
        const [a, b] = pt(m, p1[0], p1[1]), [c, dd] = pt(m, p2[0], p2[1]), [e, f] = pt(m, p3[0], p3[1]);
        this.c.push(2, a, b, c, dd, e, f); this.cx = e; this.cy = f;
      }
    }
    arcTo(m, x1, y1, x2, y2, r) {
      this.ensure(m, x1, y1);
      const im = m ? inv(m) : IDENT;
      if (!im) return;
      const [x0, y0] = pt(im, this.cx, this.cy);
      if ((x0 === x1 && y0 === y1) || (x1 === x2 && y1 === y2) || r === 0) { this.lineTo(m, x1, y1); return; }
      const ax = x0 - x1, ay = y0 - y1, bx = x2 - x1, by = y2 - y1;
      const la = Math.hypot(ax, ay), lb = Math.hypot(bx, by);
      const cross = ax * by - ay * bx;
      if (Math.abs(cross) < 1e-12 * la * lb) { this.lineTo(m, x1, y1); return; }
      const ux = ax / la, uy = ay / la, vx = bx / lb, vy = by / lb;
      const cosT = ux * vx + uy * vy;
      const half = Math.acos(Math.max(-1, Math.min(1, cosT))) / 2;
      const dist = r / Math.tan(half);
      const t0x = x1 + ux * dist, t0y = y1 + uy * dist, t1x = x1 + vx * dist, t1y = y1 + vy * dist;
      let bxs = ux + vx, bys = uy + vy;
      const bl = Math.hypot(bxs, bys);
      bxs /= bl; bys /= bl;
      const cd = r / Math.sin(half);
      const cx = x1 + bxs * cd, cy = y1 + bys * cd;
      const a0 = Math.atan2(t0y - cy, t0x - cx), a1 = Math.atan2(t1y - cy, t1x - cx);
      this.lineTo(m, t0x, t0y);
      this.arcPath(m, cx, cy, r, r, 0, a0, a1, cross > 0);
    }
  }
  const xform = (c, m) => {
    const o = new Array(c.length);
    for (let i = 0; i < c.length;) {
      const t = c[i]; o[i] = t;
      const n = t === 2 ? 3 : t === 3 ? 0 : 1;
      for (let j = 0; j < n; j++) { const p = pt(m, c[i + 1 + j * 2], c[i + 2 + j * 2]); o[i + 1 + j * 2] = p[0]; o[i + 2 + j * 2] = p[1]; }
      i += 1 + n * 2;
    }
    return o;
  };

  // 角丸の半径 → [ul, ur, lr, ll]（それぞれ {x, y}）
  const radiiOf = (r) => {
    let list;
    if (r === undefined) list = [0];
    else if (r !== null && typeof r === 'object' && typeof r[Symbol.iterator] === 'function') list = Array.from(r);
    else list = [r];
    if (list.length < 1 || list.length > 4) throw new RangeError('radii must have 1 to 4 elements');
    const one = (v) => {
      let x, y;
      if (v !== null && typeof v === 'object') { x = v.x === undefined ? 0 : +v.x; y = v.y === undefined ? 0 : +v.y; }
      else { x = y = +v; }
      return { x, y };
    };
    const rs = list.map(one);
    for (const q of rs) if (!fin(q.x, q.y)) return null;
    for (const q of rs) if (q.x < 0 || q.y < 0) throw new RangeError('radii must be non-negative');
    switch (rs.length) {
      case 1: return [rs[0], rs[0], rs[0], rs[0]];
      case 2: return [rs[0], rs[1], rs[0], rs[1]];
      case 3: return [rs[0], rs[1], rs[2], rs[1]];
      default: return rs;
    }
  };
  const roundRect = (b, m, x, y, w, h, radii) => {
    if (!fin(x, y, w, h)) return;
    const r = radiiOf(radii);
    if (!r) return;
    let [ul, ur, lr, ll] = r.map((q) => ({ x: q.x, y: q.y }));
    if (w < 0) { x += w; w = -w; [ul, ur] = [ur, ul]; [ll, lr] = [lr, ll]; }
    if (h < 0) { y += h; h = -h; [ul, ll] = [ll, ul]; [ur, lr] = [lr, ur]; }
    const sc = Math.min(1, w / (ul.x + ur.x), w / (ll.x + lr.x), h / (ul.y + ll.y), h / (ur.y + lr.y));
    if (sc < 1) for (const q of [ul, ur, lr, ll]) { q.x *= sc; q.y *= sc; }
    b.moveTo(m, x + ul.x, y);
    b.lineTo(m, x + w - ur.x, y);
    if (ur.x || ur.y) b.arcPath(m, x + w - ur.x, y + ur.y, ur.x, ur.y, 0, -PI / 2, 0, false);
    b.lineTo(m, x + w, y + h - lr.y);
    if (lr.x || lr.y) b.arcPath(m, x + w - lr.x, y + h - lr.y, lr.x, lr.y, 0, 0, PI / 2, false);
    b.lineTo(m, x + ll.x, y + h);
    if (ll.x || ll.y) b.arcPath(m, x + ll.x, y + h - ll.y, ll.x, ll.y, 0, PI / 2, PI, false);
    b.lineTo(m, x, y + ul.y);
    if (ul.x || ul.y) b.arcPath(m, x + ul.x, y + ul.y, ul.x, ul.y, 0, PI, PI * 1.5, false);
    b.close();
    b.moveTo(m, x, y);
  };

  // 経路を作るメソッド（Path2D と context で共通）。ctx は変形を、Path2D は null を渡す
  const arcCommon = (b, m, args, what, ellipse) => {
    need(args, ellipse ? 7 : 5, what);
    const v = Array.from({ length: ellipse ? 7 : 5 }, (_, i) => +args[i]);
    const ccw = !!args[ellipse ? 7 : 5];
    const [x, y, rx, ry, rot, a0, a1] = ellipse ? v : [v[0], v[1], v[2], v[2], 0, v[3], v[4]];
    if (!fin(...v)) return;
    if (rx < 0 || ry < 0) throw idx(`Failed to execute '${what}': The radius provided (${rx < 0 ? rx : ry}) is negative.`);
    b.arcPath(m, x, y, rx, ry, rot, a0, a1, ccw);
  };
  const pathMethods = (get, what) => ({
    moveTo(x, y) { need(arguments, 2, 'moveTo'); const [b, m] = get(this); x = +x; y = +y; if (fin(x, y)) b.moveTo(m, x, y); },
    lineTo(x, y) { need(arguments, 2, 'lineTo'); const [b, m] = get(this); x = +x; y = +y; if (fin(x, y)) b.lineTo(m, x, y); },
    closePath() { get(this)[0].close(); },
    quadraticCurveTo(cx, cy, x, y) { need(arguments, 4, 'quadraticCurveTo'); const [b, m] = get(this); cx = +cx; cy = +cy; x = +x; y = +y; if (fin(cx, cy, x, y)) b.quad(m, cx, cy, x, y); },
    bezierCurveTo(a, b2, c, d, e, f) { need(arguments, 6, 'bezierCurveTo'); const [b, m] = get(this); a = +a; b2 = +b2; c = +c; d = +d; e = +e; f = +f; if (fin(a, b2, c, d, e, f)) b.cubic(m, a, b2, c, d, e, f); },
    arcTo(x1, y1, x2, y2, r) {
      need(arguments, 5, 'arcTo'); const [b, m] = get(this);
      x1 = +x1; y1 = +y1; x2 = +x2; y2 = +y2; r = +r;
      if (!fin(x1, y1, x2, y2, r)) return;
      if (r < 0) throw idx(`Failed to execute 'arcTo' on '${what}': The radius provided (${r}) is negative.`);
      b.arcTo(m, x1, y1, x2, y2, r);
    },
    rect(x, y, w, h) { need(arguments, 4, 'rect'); const [b, m] = get(this); x = +x; y = +y; w = +w; h = +h; if (fin(x, y, w, h)) b.rect(m, x, y, w, h); },
    roundRect(x, y, w, h, radii) { need(arguments, 4, 'roundRect'); const [b, m] = get(this); x = +x; y = +y; w = +w; h = +h; roundRect(b, m, x, y, w, h, radii); },
    arc(x, y, r, a0, a1, ccw) { const [b, m] = get(this); arcCommon(b, m, arguments, 'arc', false); },
    ellipse(x, y, rx, ry, rot, a0, a1, ccw) { const [b, m] = get(this); arcCommon(b, m, arguments, 'ellipse', true); },
  });

  // SVG のパス文字列 → Builder
  const svgPath = (text) => {
    const b = new Builder();
    const re = /([MmLlHhVvCcSsQqTtAaZz])|([-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)|[\s,]+|(.)/g;
    const toks = [];
    let t;
    while ((t = re.exec(text))) { if (t[1]) toks.push(t[1]); else if (t[2] !== undefined) toks.push(+t[2]); else if (t[3]) break; }
    let i = 0, cmd = '', cx = 0, cy = 0, sx = 0, sy = 0, lcx = 0, lcy = 0, prev = '';
    const num = () => (typeof toks[i] === 'number' ? toks[i++] : NaN);
    const flag = () => { const v = num(); return v === 0 || v === 1 ? v : NaN; };
    const counts = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7, Z: 0 };
    while (i < toks.length) {
      if (typeof toks[i] === 'string') cmd = toks[i++];
      else if (!cmd || cmd === 'Z' || cmd === 'z') break;
      else if (cmd === 'M') cmd = 'L'; else if (cmd === 'm') cmd = 'l';
      const up = cmd.toUpperCase(), rel = cmd !== up;
      if (!prev && up !== 'M') break;
      const n = counts[up];
      const a = [];
      if (up === 'A') {
        a.push(num(), num(), num(), flag(), flag(), num(), num());
      } else for (let j = 0; j < n; j++) a.push(num());
      if (a.some((v) => Number.isNaN(v))) break;
      const ox = rel ? cx : 0, oy = rel ? cy : 0;
      switch (up) {
        case 'M': cx = a[0] + ox; cy = a[1] + oy; sx = cx; sy = cy; b.moveTo(null, cx, cy); break;
        case 'L': cx = a[0] + ox; cy = a[1] + oy; b.lineTo(null, cx, cy); break;
        case 'H': cx = a[0] + ox; b.lineTo(null, cx, cy); break;
        case 'V': cy = a[0] + oy; b.lineTo(null, cx, cy); break;
        case 'C': b.cubic(null, a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy, a[4] + ox, a[5] + oy); lcx = a[2] + ox; lcy = a[3] + oy; cx = a[4] + ox; cy = a[5] + oy; break;
        case 'S': {
          const [c1x, c1y] = /[CcSs]/.test(prev) ? [2 * cx - lcx, 2 * cy - lcy] : [cx, cy];
          b.cubic(null, c1x, c1y, a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy); lcx = a[0] + ox; lcy = a[1] + oy; cx = a[2] + ox; cy = a[3] + oy; break;
        }
        case 'Q': b.quad(null, a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy); lcx = a[0] + ox; lcy = a[1] + oy; cx = a[2] + ox; cy = a[3] + oy; break;
        case 'T': {
          const [qx, qy] = /[QqTt]/.test(prev) ? [2 * cx - lcx, 2 * cy - lcy] : [cx, cy];
          b.quad(null, qx, qy, a[0] + ox, a[1] + oy); lcx = qx; lcy = qy; cx = a[0] + ox; cy = a[1] + oy; break;
        }
        case 'A': {
          const ex = a[5] + ox, ey = a[6] + oy;
          svgArc(b, cx, cy, a[0], a[1], a[2], a[3], a[4], ex, ey);
          cx = ex; cy = ey; break;
        }
        case 'Z': b.close(); cx = sx; cy = sy; break;
      }
      prev = cmd;
      if (up === 'Z') { cmd = 'Z'; }
    }
    return b;
  };
  const svgArc = (b, x1, y1, rx, ry, rotDeg, large, sweep, x2, y2) => {
    if (x1 === x2 && y1 === y2) return;
    rx = Math.abs(rx); ry = Math.abs(ry);
    if (rx === 0 || ry === 0) { b.lineTo(null, x2, y2); return; }
    const phi = rotDeg * PI / 180, c = Math.cos(phi), s = Math.sin(phi);
    const dx = (x1 - x2) / 2, dy = (y1 - y2) / 2;
    const x1p = c * dx + s * dy, y1p = -s * dx + c * dy;
    const lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if (lam > 1) { const q = Math.sqrt(lam); rx *= q; ry *= q; }
    const num2 = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    const den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let co = Math.sqrt(Math.max(0, num2 / den));
    if (large === sweep) co = -co;
    const cxp = co * rx * y1p / ry, cyp = -co * ry * x1p / rx;
    const cx = c * cxp - s * cyp + (x1 + x2) / 2, cy = s * cxp + c * cyp + (y1 + y2) / 2;
    const ang = (ux, uy, vx, vy) => { const a = Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy); return a; };
    const t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
    if (!sweep && dt > 0) dt -= TAU; else if (sweep && dt < 0) dt += TAU;
    b.arcPath(null, cx, cy, rx, ry, phi, t1, t1 + dt, !sweep);
  };

  const PATHS = new WeakMap();
  const pathOf = (p) => {
    const b = PATHS.get(p);
    if (!b) throw new TypeError('The provided value is not of type Path2D');
    return b;
  };
  class Path2D {
    constructor(path) {
      if (path === undefined) PATHS.set(this, new Builder());
      else if (path instanceof Path2D) PATHS.set(this, pathOf(path).clone());
      else PATHS.set(this, svgPath(String(path)));
    }
    addPath(path, transform) {
      need(arguments, 1, 'addPath', 'Path2D');
      const o = pathOf(path), b = pathOf(this);
      const m = toMatrix2D(transform);
      const c = xform(o.c, m);
      b.c.push(...c);
      if (o.c.length) {
        const p = pt(m, o.cx, o.cy), q = pt(m, o.sx, o.sy);
        b.cx = p[0]; b.cy = p[1]; b.sx = q[0]; b.sy = q[1]; b.has = o.has;
      }
    }
  }
  defs(Path2D.prototype, pathMethods((p) => [pathOf(p), null], 'Path2D'));
  tag(Path2D, 'Path2D');
  defG('Path2D', Path2D);

  // ---- CanvasGradient / CanvasPattern ----
  const GRAD = new WeakMap();
  class CanvasGradient {
    constructor() { throw new TypeError('Illegal constructor'); }
    addColorStop(offset, color) {
      need(arguments, 2, 'addColorStop', 'CanvasGradient');
      const g = GRAD.get(this);
      if (!g) throw new TypeError('Illegal invocation');
      offset = +offset;
      color = String(color);
      if (!Number.isFinite(offset) || offset < 0 || offset > 1) throw idx(`Failed to execute 'addColorStop' on 'CanvasGradient': The provided value (${offset}) is outside the range (0.0, 1.0).`);
      const c = colorOf(color);
      if (!c) throw dom(`Failed to execute 'addColorStop' on 'CanvasGradient': The value provided ('${color}') could not be parsed as a color.`, 'SyntaxError');
      let i = g.stops.length;
      while (i > 0 && g.stops[i - 1][0] > offset) i--;
      g.stops.splice(i, 0, [offset, c[0], c[1], c[2], c[3] / 255]);
    }
  }
  tag(CanvasGradient, 'CanvasGradient');
  defG('CanvasGradient', CanvasGradient);
  const newGradient = (kind, geom) => {
    const g = Object.create(CanvasGradient.prototype);
    GRAD.set(g, { kind, geom, stops: [] });
    return g;
  };
  const PAT = new WeakMap();
  class CanvasPattern {
    constructor() { throw new TypeError('Illegal constructor'); }
    setTransform(transform) {
      const p = PAT.get(this);
      if (!p) throw new TypeError('Illegal invocation');
      p.m = toMatrix2D(transform);
    }
  }
  tag(CanvasPattern, 'CanvasPattern');
  defG('CanvasPattern', CanvasPattern);

  // ---- ImageData ----
  const IDATA = new WeakMap();
  const SPACES = ['srgb', 'display-p3'];
  class ImageData {
    constructor(a, b, c, d) {
      need(arguments, 2, 'ImageData', 'ImageData');
      let data, w, h, settings;
      if (a !== null && typeof a === 'object' && ArrayBuffer.isView(a) || (a !== null && typeof a === 'object' && Object.prototype.toString.call(a) === '[object Uint8ClampedArray]')) {
        if (!(a instanceof Uint8ClampedArray)) throw new TypeError("Failed to construct 'ImageData': parameter 1 is not of type 'Uint8ClampedArray'.");
        data = a; w = toULong(b);
        if (c !== undefined && c !== null && typeof c !== 'object' && typeof c !== 'function') { h = toULong(c); settings = d; }
        else if (c === undefined) { h = undefined; settings = d; }
        else { h = undefined; settings = c; }
        if (w === 0) throw idx("Failed to construct 'ImageData': The source width is zero or not a number.");
        if (data.length === 0) throw idx("Failed to construct 'ImageData': The input data has zero elements.");
        if (data.length % 4) throw dom("Failed to construct 'ImageData': The input data length is not a multiple of 4.", 'InvalidStateError');
        const px = data.length / 4;
        if (px % w) throw idx("Failed to construct 'ImageData': The input data length is not a multiple of (4 * width).");
        const hh = px / w;
        if (h !== undefined && h !== hh) throw idx("Failed to construct 'ImageData': The input data length is not equal to (4 * width * height).");
        h = hh;
      } else {
        w = toULong(a); h = toULong(b); settings = c;
        if (w === 0) throw idx("Failed to construct 'ImageData': The source width is zero or not a number.");
        if (h === 0) throw idx("Failed to construct 'ImageData': The source height is zero or not a number.");
        if (w * h * 4 > 2147483647) throw idx("Failed to construct 'ImageData': The requested image size exceeds the supported range.");
        data = new Uint8ClampedArray(w * h * 4);
      }
      let space = 'srgb', fmt = 'rgba-unorm8';
      if (settings !== undefined && settings !== null) {
        if (typeof settings !== 'object' && typeof settings !== 'function') throw new TypeError("Failed to construct 'ImageData': The provided value is not of type 'ImageDataSettings'.");
        if (settings.colorSpace !== undefined) { space = String(settings.colorSpace); if (!SPACES.includes(space)) throw new TypeError(`The provided value '${space}' is not a valid enum value of type PredefinedColorSpace.`); }
        if (settings.pixelFormat !== undefined) { fmt = String(settings.pixelFormat); if (fmt !== 'rgba-unorm8' && fmt !== 'rgba-float16') throw new TypeError(`The provided value '${fmt}' is not a valid enum value of type ImageDataPixelFormat.`); }
      }
      if (fmt === 'rgba-float16') throw new TypeError("Failed to construct 'ImageData': rgba-float16 is not supported.");
      IDATA.set(this, { w, h, data, space, fmt });
    }
    get width() { return idata(this).w; }
    get height() { return idata(this).h; }
    get data() { return idata(this).data; }
    get colorSpace() { return idata(this).space; }
    get pixelFormat() { return idata(this).fmt; }
  }
  const idata = (o) => {
    const d = IDATA.get(o);
    if (!d) throw new TypeError('Illegal invocation');
    return d;
  };
  for (const n of ['width', 'height', 'data', 'colorSpace', 'pixelFormat']) {
    const d = Object.getOwnPropertyDescriptor(ImageData.prototype, n); d.enumerable = true; Object.defineProperty(ImageData.prototype, n, d);
  }
  tag(ImageData, 'ImageData');
  defG('ImageData', ImageData);

  // ---- ImageBitmap ----
  const BMP = new WeakMap();
  class ImageBitmap {
    constructor() { throw new TypeError('Illegal constructor'); }
    get width() { return bmp(this).w; }
    get height() { return bmp(this).h; }
    close() { const b = bmp(this); b.w = b.h = 0; b.px = null; }
  }
  const bmp = (o) => { const b = BMP.get(o); if (!b) throw new TypeError('Illegal invocation'); return b; };
  for (const n of ['width', 'height']) { const d = Object.getOwnPropertyDescriptor(ImageBitmap.prototype, n); d.enumerable = true; Object.defineProperty(ImageBitmap.prototype, n, d); }
  tag(ImageBitmap, 'ImageBitmap');
  defG('ImageBitmap', ImageBitmap);
  const newBitmap = (px, w, h) => { const o = Object.create(ImageBitmap.prototype); BMP.set(o, { px, w, h }); return o; };
  // 画素（RGBA）の取り出し
  const pixelsOf = async (image) => {
    if (image instanceof ImageBitmap) {
      const b = bmp(image);
      if (!b.px) throw dom('The ImageBitmap has been closed.', 'InvalidStateError');
      return { px: b.px, w: b.w, h: b.h };
    }
    if (image instanceof ImageData) { const d = idata(image); return { px: new Uint8Array(d.data), w: d.w, h: d.h }; }
    if (image instanceof Blob) {
      const u = new Uint8Array(await image.arrayBuffer());
      const r = N.cvDecode(u);
      if (!r) throw dom('The source image could not be decoded.', 'InvalidStateError');
      return { px: r[2], w: r[0], h: r[1] };
    }
    const s = sourceOf(image, 'createImageBitmap', true, true);
    if (!s) throw dom('The source image is not available.', 'InvalidStateError');
    return s;
  };
  gl.createImageBitmap = function createImageBitmap(image, a, b, c, d, e) {
    return (async () => {
      if (arguments.length < 1) throw new TypeError("Failed to execute 'createImageBitmap' on 'Window': 1 argument required, but only 0 present.");
      let crop = null, opts;
      if (arguments.length >= 5) { crop = [toLong(a), toLong(b), toLong(c), toLong(d)]; opts = e; } else if (arguments.length === 2 || arguments.length === 3 || arguments.length === 4) { if (arguments.length !== 2) throw new TypeError("Failed to execute 'createImageBitmap' on 'Window': Valid arities are: [ 1, 2, 5, 6 ]."); opts = a; }
      if (crop && (crop[2] === 0 || crop[3] === 0)) throw new RangeError('The crop rect width or height is 0.');
      let o = {};
      if (opts !== undefined && opts !== null) {
        if (typeof opts !== 'object' && typeof opts !== 'function') throw new TypeError('The options argument is not an object.');
        const en = (k, list) => { if (opts[k] !== undefined) { const v = String(opts[k]); if (!list.includes(v)) throw new TypeError(`The provided value '${v}' is not a valid enum value of type ${k}.`); o[k] = v; } };
        en('imageOrientation', ['from-image', 'flipY', 'none']); en('premultiplyAlpha', ['none', 'premultiply', 'default']);
        en('colorSpaceConversion', ['none', 'default']); en('resizeQuality', ['pixelated', 'low', 'medium', 'high']);
        if (opts.resizeWidth !== undefined) o.resizeWidth = toULong(opts.resizeWidth);
        if (opts.resizeHeight !== undefined) o.resizeHeight = toULong(opts.resizeHeight);
        if (o.resizeWidth === 0 || o.resizeHeight === 0) throw new RangeError('resizeWidth/resizeHeight must not be 0.');
      }
      const src = await pixelsOf(image);
      let [sx, sy, sw, sh] = crop || [0, 0, src.w, src.h];
      if (sw < 0) { sx += sw; sw = -sw; }
      if (sh < 0) { sy += sh; sh = -sh; }
      let ow = sw, oh = sh;
      if (o.resizeWidth && o.resizeHeight) { ow = o.resizeWidth; oh = o.resizeHeight; }
      else if (o.resizeWidth) { ow = o.resizeWidth; oh = Math.max(1, Math.round(sh * ow / sw)); }
      else if (o.resizeHeight) { oh = o.resizeHeight; ow = Math.max(1, Math.round(sw * oh / sh)); }
      const out = new Uint8Array(ow * oh * 4);
      const flip = o.imageOrientation === 'flipY';
      for (let y = 0; y < oh; y++) {
        const yy = flip ? oh - 1 - y : y;
        const py = sy + Math.min(sh - 1, Math.floor((yy + 0.5) * sh / oh));
        for (let x = 0; x < ow; x++) {
          const px = sx + Math.min(sw - 1, Math.floor((x + 0.5) * sw / ow));
          if (px < 0 || py < 0 || px >= src.w || py >= src.h) continue;
          const i = (py * src.w + px) * 4, j = (y * ow + x) * 4;
          out[j] = src.px[i]; out[j + 1] = src.px[i + 1]; out[j + 2] = src.px[i + 2]; out[j + 3] = src.px[i + 3];
        }
      }
      return newBitmap(out, ow, oh);
    })();
  };

  // ---- TextMetrics ----
  const TM = new WeakMap();
  class TextMetrics {
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  for (const n of ['width', 'actualBoundingBoxLeft', 'actualBoundingBoxRight', 'fontBoundingBoxAscent', 'fontBoundingBoxDescent', 'actualBoundingBoxAscent', 'actualBoundingBoxDescent', 'emHeightAscent', 'emHeightDescent', 'hangingBaseline', 'alphabeticBaseline', 'ideographicBaseline']) {
    Object.defineProperty(TextMetrics.prototype, n, { get() { const m = TM.get(this); if (!m) throw new TypeError('Illegal invocation'); return m[n]; }, enumerable: true, configurable: true });
  }
  tag(TextMetrics, 'TextMetrics');
  defG('TextMetrics', TextMetrics);

  // ---- context ----
  const OPS = ['source-over', 'source-in', 'source-out', 'source-atop', 'destination-over', 'destination-in', 'destination-out', 'destination-atop', 'lighter', 'copy', 'xor', 'multiply', 'screen', 'overlay', 'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light', 'soft-light', 'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity', 'clear'];
  const FILL = new WeakMap();
  const states = new WeakMap();
  const fresh = (gen) => ({
    gen, m: IDENT.slice(), fillStyle: { c: [0, 0, 0, 255] }, strokeStyle: { c: [0, 0, 0, 255] }, ga: 1, op: 'source-over',
    lw: 1, cap: 'butt', join: 'miter', ml: 10, dash: [], doff: 0, shC: [0, 0, 0, 0], shBlur: 0, shX: 0, shY: 0,
    font: '10px sans-serif', align: 'start', baseline: 'alphabetic', smooth: true, quality: 'low', filter: 'none', dir: 'inherit',
    kerning: 'auto', stretch: 'normal', caps: 'normal', rendering: 'auto', ls: '0px', ws: '0px', lang: 'inherit',
    stack: [], path: new Builder(),
  });
  const S = (ctx) => {
    const g = N.cvGen(ctx);
    let s = states.get(ctx);
    if (!s || s.gen !== g) { s = fresh(g); states.set(ctx, s); }
    return s;
  };
  const SAVED = ['m', 'fillStyle', 'strokeStyle', 'ga', 'op', 'lw', 'cap', 'join', 'ml', 'dash', 'doff', 'shC', 'shBlur', 'shX', 'shY', 'font', 'align', 'baseline', 'smooth', 'quality', 'filter', 'dir', 'kerning', 'stretch', 'caps', 'rendering', 'ls', 'ws', 'lang'];

  const csOf = (s) => new Float64Array([s.ga, OPS.indexOf(s.op), s.shC[0], s.shC[1], s.shC[2], s.shC[3] / 255, s.shBlur, s.shX, s.shY]);
  const stopsOf = (g) => { const o = [g.stops.length]; for (const t of g.stops) o.push(...t); return o; };
  // 塗りの記述 [desc, pixels]。描けないときは null
  const paintOf = (s, style) => {
    if (style.c) return [new Float64Array([0, 1, 0, 0, 1, 0, 0, style.c[0], style.c[1], style.c[2], style.c[3] / 255]), undefined];
    const g = GRAD.get(style);
    if (g) {
      const im = inv(s.m);
      if (!im) return null;
      const head = [g.kind, ...im];
      if (g.kind === 1) return [new Float64Array([...head, ...g.geom, ...stopsOf(g)]), undefined];
      if (g.kind === 2) return [new Float64Array([...head, ...g.geom, ...stopsOf(g)]), undefined];
      return [new Float64Array([...head, ...g.geom, ...stopsOf(g)]), undefined];
    }
    const p = PAT.get(style);
    if (p) {
      const im = inv(mul(s.m, p.m));
      if (!im) return null;
      return [new Float64Array([4, ...im, p.w, p.h, p.rx ? 1 : 0, p.ry ? 1 : 0, s.smooth ? 1 : 0, 0]), p.px];
    }
    return null;
  };
  const strokeOf = (s) => new Float64Array([s.lw, s.cap === 'butt' ? 0 : s.cap === 'round' ? 1 : 2, s.join === 'miter' ? 0 : s.join === 'round' ? 1 : 2, s.ml, s.doff, ...s.dash]);
  const ruleOf = (v, what) => {
    const r = String(v);
    if (r !== 'nonzero' && r !== 'evenodd') throw new TypeError(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The provided value '${r}' is not a valid enum value of type CanvasFillRule.`);
    return r === 'evenodd' ? 1 : 0;
  };
  const doFill = (ctx, s, cmds, rule) => {
    const p = paintOf(s, s.fillStyle);
    if (p) N.cvFill(ctx, new Float64Array(cmds), rule, p[0], p[1], csOf(s));
  };
  const doStroke = (ctx, s, cmds) => {
    const p = paintOf(s, s.strokeStyle);
    if (p) N.cvStroke(ctx, new Float64Array(cmds), new Float64Array(s.m), strokeOf(s), p[0], p[1], csOf(s));
  };
  const rectCmds = (m, x, y, w, h) => {
    const a = pt(m, x, y), b = pt(m, x + w, y), c = pt(m, x + w, y + h), d = pt(m, x, y + h);
    return [0, a[0], a[1], 1, b[0], b[1], 1, c[0], c[1], 1, d[0], d[1], 3];
  };
  const dev = (s, path) => { const b = pathOf(path); return xform(b.c, s.m); };
  const ENUM = (list, v) => list.includes(v);

  const M = {
    // 状態
    save() { const s = S(this); const o = {}; for (const k of SAVED) o[k] = s[k]; s.stack.push(o); N.cvSave(this); },
    restore() { const s = S(this); const o = s.stack.pop(); if (o) { Object.assign(s, o); N.cvRestore(this); } },
    reset() { const s = S(this); N.cvReset(this); const f = fresh(s.gen); states.set(this, f); },
    isContextLost() { S(this); return false; },
    getContextAttributes() { S(this); return { alpha: true, desynchronized: false, colorSpace: 'srgb', willReadFrequently: false }; },
    // 変形
    scale(x, y) { need(arguments, 2, 'scale'); const s = S(this); x = +x; y = +y; if (fin(x, y)) s.m = mul(s.m, [x, 0, 0, y, 0, 0]); },
    rotate(a) { need(arguments, 1, 'rotate'); const s = S(this); a = +a; if (fin(a)) { const c = Math.cos(a), n = Math.sin(a); s.m = mul(s.m, [c, n, -n, c, 0, 0]); } },
    translate(x, y) { need(arguments, 2, 'translate'); const s = S(this); x = +x; y = +y; if (fin(x, y)) s.m = mul(s.m, [1, 0, 0, 1, x, y]); },
    transform(a, b, c, d, e, f) { need(arguments, 6, 'transform'); const s = S(this); const v = [+a, +b, +c, +d, +e, +f]; if (fin(...v)) s.m = mul(s.m, v); },
    setTransform(a, b, c, d, e, f) {
      const s = S(this);
      if (arguments.length >= 2) {
        need(arguments, 6, 'setTransform');
        const v = [+a, +b, +c, +d, +e, +f];
        if (fin(...v)) s.m = v;
      } else s.m = toMatrix2D(a);
    },
    resetTransform() { S(this).m = IDENT.slice(); },
    getTransform() { return toDOMMatrix(S(this).m); },
    // 矩形
    fillRect(x, y, w, h) { need(arguments, 4, 'fillRect'); const s = S(this); x = +x; y = +y; w = +w; h = +h; if (fin(x, y, w, h) && w && h) doFill(this, s, rectCmds(s.m, x, y, w, h), 0); },
    strokeRect(x, y, w, h) {
      need(arguments, 4, 'strokeRect'); const s = S(this); x = +x; y = +y; w = +w; h = +h;
      if (!fin(x, y, w, h) || (!w && !h)) return;
      doStroke(this, s, rectCmds(s.m, x, y, w, h));
    },
    clearRect(x, y, w, h) { need(arguments, 4, 'clearRect'); const s = S(this); x = +x; y = +y; w = +w; h = +h; if (fin(x, y, w, h) && w && h) N.cvClear(this, new Float64Array(rectCmds(s.m, x, y, w, h))); },
    // 経路
    beginPath() { S(this).path = new Builder(); },
    fill(a, b) {
      const s = S(this);
      if (a instanceof Path2D) { const r = b === undefined ? 0 : ruleOf(b, 'fill'); doFill(this, s, dev(s, a), r); }
      else { const r = a === undefined ? 0 : ruleOf(a, 'fill'); doFill(this, s, s.path.c, r); }
    },
    stroke(path) {
      const s = S(this);
      if (path !== undefined && path instanceof Path2D) doStroke(this, s, dev(s, path));
      else if (path !== undefined) throw new TypeError("Failed to execute 'stroke' on 'CanvasRenderingContext2D': parameter 1 is not of type 'Path2D'.");
      else doStroke(this, s, s.path.c);
    },
    clip(a, b) {
      const s = S(this);
      if (a instanceof Path2D) N.cvClip(this, new Float64Array(dev(s, a)), b === undefined ? 0 : ruleOf(b, 'clip'));
      else N.cvClip(this, new Float64Array(s.path.c), a === undefined ? 0 : ruleOf(a, 'clip'));
    },
    isPointInPath(a, b, c, d) {
      need(arguments, 2, 'isPointInPath');
      const s = S(this);
      let cmds, x, y, rule;
      if (a instanceof Path2D) { need(arguments, 3, 'isPointInPath'); cmds = dev(s, a); x = +b; y = +c; rule = d === undefined ? 0 : ruleOf(d, 'isPointInPath'); }
      else { cmds = s.path.c; x = +a; y = +b; rule = c === undefined ? 0 : ruleOf(c, 'isPointInPath'); }
      if (!fin(x, y)) return false;
      return N.cvInPath(new Float64Array(cmds), rule, x, y);
    },
    isPointInStroke(a, b, c) {
      need(arguments, 2, 'isPointInStroke');
      const s = S(this);
      let cmds, x, y;
      if (a instanceof Path2D) { need(arguments, 3, 'isPointInStroke'); cmds = dev(s, a); x = +b; y = +c; }
      else { cmds = s.path.c; x = +a; y = +b; }
      if (!fin(x, y)) return false;
      return N.cvInStroke(new Float64Array(cmds), new Float64Array(s.m), strokeOf(s), x, y);
    },
    // スタイル
    createLinearGradient(x0, y0, x1, y1) {
      need(arguments, 4, 'createLinearGradient'); S(this);
      const v = [+x0, +y0, +x1, +y1];
      if (!fin(...v)) throw new TypeError("Failed to execute 'createLinearGradient' on 'CanvasRenderingContext2D': The provided double value is non-finite.");
      return newGradient(1, v);
    },
    createRadialGradient(x0, y0, r0, x1, y1, r1) {
      need(arguments, 6, 'createRadialGradient'); S(this);
      const v = [+x0, +y0, +r0, +x1, +y1, +r1];
      if (!fin(...v)) throw new TypeError("Failed to execute 'createRadialGradient' on 'CanvasRenderingContext2D': The provided double value is non-finite.");
      if (v[2] < 0 || v[5] < 0) throw idx("Failed to execute 'createRadialGradient' on 'CanvasRenderingContext2D': The radius provided is negative.");
      return newGradient(2, v);
    },
    createConicGradient(a, x, y) {
      need(arguments, 3, 'createConicGradient'); S(this);
      const v = [+a, +x, +y];
      if (!fin(...v)) throw new TypeError("Failed to execute 'createConicGradient' on 'CanvasRenderingContext2D': The provided double value is non-finite.");
      return newGradient(3, v);
    },
    createPattern(image, rep) {
      need(arguments, 2, 'createPattern'); S(this);
      let r = rep === null ? 'repeat' : String(rep);
      if (r === '') r = 'repeat';
      if (!['repeat', 'repeat-x', 'repeat-y', 'no-repeat'].includes(r)) throw dom(`Failed to execute 'createPattern' on 'CanvasRenderingContext2D': The provided type ('${r}') is not a valid repetition.`, 'SyntaxError');
      const src = sourceOf(image, 'createPattern');
      if (!src) return null;
      const p = Object.create(CanvasPattern.prototype);
      PAT.set(p, { px: src.px, w: src.w, h: src.h, rx: r === 'repeat' || r === 'repeat-x', ry: r === 'repeat' || r === 'repeat-y', m: IDENT.slice() });
      return p;
    },
    // 画素
    createImageData(a, b, c) {
      need(arguments, 1, 'createImageData'); S(this);
      if (a instanceof ImageData) { const d = idata(a); return new ImageData(d.w, d.h, { colorSpace: d.space }); }
      need(arguments, 2, 'createImageData');
      let w = toLong(a), h = toLong(b);
      if (!w || !h) throw idx("Failed to execute 'createImageData' on 'CanvasRenderingContext2D': The source width or height is zero.");
      return new ImageData(Math.abs(w), Math.abs(h), c);
    },
    getImageData(sx, sy, sw, sh, settings) {
      need(arguments, 4, 'getImageData'); S(this);
      sx = toLong(sx); sy = toLong(sy); sw = toLong(sw); sh = toLong(sh);
      if (!sw || !sh) throw idx("Failed to execute 'getImageData' on 'CanvasRenderingContext2D': The source width or height is zero.");
      if (sw < 0) { sx += sw; sw = -sw; }
      if (sh < 0) { sy += sh; sh = -sh; }
      const img = new ImageData(sw, sh, settings);
      N.cvGet(this, sx, sy, sw, sh, idata(img).data);
      return img;
    },
    putImageData(img, dx, dy, ddx, ddy, dw, dh) {
      need(arguments, 3, 'putImageData'); S(this);
      if (!(img instanceof ImageData)) throw new TypeError("Failed to execute 'putImageData' on 'CanvasRenderingContext2D': parameter 1 is not of type 'ImageData'.");
      dx = toLong(dx); dy = toLong(dy);
      const d = idata(img);
      let x = 0, y = 0, w = d.w, h = d.h;
      if (arguments.length > 3) {
        need(arguments, 7, 'putImageData');
        x = toLong(ddx); y = toLong(ddy); w = toLong(dw); h = toLong(dh);
        if (w < 0) { x += w; w = -w; }
        if (h < 0) { y += h; h = -h; }
        if (x < 0) { w += x; x = 0; }
        if (y < 0) { h += y; y = 0; }
        if (x + w > d.w) w = d.w - x;
        if (y + h > d.h) h = d.h - y;
        if (w <= 0 || h <= 0) return;
      }
      N.cvPut(this, d.data, d.w, d.h, dx, dy, x, y, w, h);
    },
    drawImage(image, a, b, c, d, e, f, g, h) {
      need(arguments, 3, 'drawImage');
      const s = S(this);
      const src = sourceOf(image, 'drawImage', true);
      let sx, sy, sw, sh, dx, dy, dw, dh;
      const n = arguments.length;
      if (n === 3 || n === 5) { dx = +a; dy = +b; if (n === 5) { dw = +c; dh = +d; } }
      else if (n === 9) { [sx, sy, sw, sh, dx, dy, dw, dh] = [+a, +b, +c, +d, +e, +f, +g, +h]; }
      else throw new TypeError("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': Valid arities are: [ 3, 5, 9 ], but 4 arguments provided.".replace('4', String(n)));
      if (!src) return;
      if (n < 9) { sx = 0; sy = 0; sw = src.w; sh = src.h; if (n === 3) { dw = sw; dh = sh; } }
      if (!fin(sx, sy, sw, sh, dx, dy, dw, dh)) return;
      if (!sw || !sh || !dw || !dh) return;
      // 元の矩形を画像の中に収め、先の矩形も同じ割合で縮める
      let x0 = sx, y0 = sy, x1 = sx + sw, y1 = sy + sh;
      const kx = dw / sw, ky = dh / sh;
      const cx0 = Math.max(0, Math.min(x0, x1)), cx1 = Math.min(src.w, Math.max(x0, x1));
      const cy0 = Math.max(0, Math.min(y0, y1)), cy1 = Math.min(src.h, Math.max(y0, y1));
      if (cx0 >= cx1 || cy0 >= cy1) return;
      const fx = (v) => dx + (v - sx) * kx, fy = (v) => dy + (v - sy) * ky;
      const rx0 = fx(cx0), rx1 = fx(cx1), ry0 = fy(cy0), ry1 = fy(cy1);
      const M2 = mul(s.m, [kx, 0, 0, ky, dx - sx * kx, dy - sy * ky]);
      const im = inv(M2);
      if (!im) return;
      const desc = new Float64Array([4, ...im, src.w, src.h, 0, 0, s.smooth ? 1 : 0, 1]);
      N.cvFill(this, new Float64Array(rectCmds(s.m, Math.min(rx0, rx1), Math.min(ry0, ry1), Math.abs(rx1 - rx0), Math.abs(ry1 - ry0))), 0, desc, src.px, csOf(s));
    },
    // 文字
    fillText(text, x, y, maxWidth) {
      need(arguments, 3, 'fillText');
      const s = S(this);
      text = String(text).replace(/[\t\n\f\r]/g, ' '); x = +x; y = +y;
      if (maxWidth !== undefined) { maxWidth = +maxWidth; if (Number.isNaN(maxWidth) || maxWidth <= 0) return; }
      if (!fin(x, y)) return;
      const p = paintOf(s, s.fillStyle);
      if (!p) return;
      const [px, py] = pt(s.m, x, y);
      N.cvText(this, text, px, py, s.font, s.align, s.baseline, p[0], p[1], csOf(s));
    },
    strokeText(text, x, y, maxWidth) { need(arguments, 3, 'strokeText'); S(this); },
    measureText(text) {
      need(arguments, 1, 'measureText');
      const s = S(this);
      const [w, a, d] = N.cvMeasure(s.font, String(text));
      const m = Object.create(TextMetrics.prototype);
      const sz = (parseFloat(s.font.match(/(\d*\.?\d+)px/)?.[1]) || 10);
      const off = s.align === 'center' ? w / 2 : (s.align === 'right' || s.align === 'end') ? w : 0;
      const base = s.baseline === 'top' ? -a : s.baseline === 'hanging' ? -a * 0.8 : s.baseline === 'middle' ? (d - a) / 2 : (s.baseline === 'bottom' || s.baseline === 'ideographic') ? d : 0;
      TM.set(m, {
        width: w, actualBoundingBoxLeft: off, actualBoundingBoxRight: w - off, fontBoundingBoxAscent: a - base, fontBoundingBoxDescent: d + base,
        actualBoundingBoxAscent: a - base, actualBoundingBoxDescent: d + base, emHeightAscent: sz * 0.8 - base, emHeightDescent: sz * 0.2 + base,
        hangingBaseline: a * 0.8 - base, alphabeticBaseline: -base, ideographicBaseline: -d - base,
      });
      return m;
    },
  };
  // path のメソッド（変形を掛けて s.path に足す）
  Object.assign(M, pathMethods((ctx) => { const s = S(ctx); return [s.path, s.m]; }, 'CanvasRenderingContext2D'));
  // arcTo などの変形は context の経路で行列の逆を使うので、変形が非可逆のとき何もしない
  defs(P, M);

  // ソース（canvas など）の画素
  const sourceOf = (image, what, draw, bitmap) => {
    if (!bitmap && image instanceof ImageBitmap) {
      const b = bmp(image);
      if (!b.px) throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The ImageBitmap has been closed.`, 'InvalidStateError');
      return { px: b.px, w: b.w, h: b.h };
    }
    if (image !== null && typeof image === 'object' && image.nodeType === 1 && image.localName === 'canvas') {
      const w = image.width, h = image.height;
      if (!w || !h) {
        if (draw) throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The image argument is a canvas element with a width or height of 0.`, 'InvalidStateError');
        return null;
      }
      const px = new Uint8Array(w * h * 4);
      const c = image.getContext('2d');
      if (c) N.cvGet(c, 0, 0, w, h, px);
      return { px, w, h };
    }
    if (image instanceof ImageData && what === 'createPattern') {
      const d = idata(image);
      return { px: new Uint8Array(d.data.buffer, d.data.byteOffset, d.data.length), w: d.w, h: d.h };
    }
    if (image instanceof HTMLImageElement) {
      const r = imageSource(image);
      if (r === 'broken') throw dom(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The HTMLImageElement provided is in the 'broken' state.`, 'InvalidStateError');
      return r;
    }
    if (image !== null && typeof image === 'object' && image.nodeType === 1 && (image.localName === 'img' || image.localName === 'video' || image.localName === 'image')) return null;
    throw new TypeError(`Failed to execute '${what}' on 'CanvasRenderingContext2D': The provided value is not of type '(CSSImageValue or HTMLImageElement or SVGImageElement or HTMLVideoElement or HTMLCanvasElement or ImageBitmap or OffscreenCanvas or VideoFrame)'.`);
  };

  // 属性
  const A = {
    get fillStyle() { const s = S(this); return s.fillStyle.c ? ser(s.fillStyle.c) : s.fillStyle; },
    set fillStyle(v) { const s = S(this); const st = styleOf(this, v); if (st) s.fillStyle = st; },
    get strokeStyle() { const s = S(this); return s.strokeStyle.c ? ser(s.strokeStyle.c) : s.strokeStyle; },
    set strokeStyle(v) { const s = S(this); const st = styleOf(this, v); if (st) s.strokeStyle = st; },
    get globalAlpha() { return S(this).ga; },
    set globalAlpha(v) { const s = S(this); v = +v; if (v >= 0 && v <= 1) s.ga = v; },
    get globalCompositeOperation() { return S(this).op; },
    set globalCompositeOperation(v) { const s = S(this); v = String(v); if (OPS.includes(v)) s.op = v; },
    get lineWidth() { return S(this).lw; },
    set lineWidth(v) { const s = S(this); v = +v; if (Number.isFinite(v) && v > 0) s.lw = v; },
    get lineCap() { return S(this).cap; },
    set lineCap(v) { const s = S(this); v = String(v); if (ENUM(['butt', 'round', 'square'], v)) s.cap = v; },
    get lineJoin() { return S(this).join; },
    set lineJoin(v) { const s = S(this); v = String(v); if (ENUM(['round', 'bevel', 'miter'], v)) s.join = v; },
    get miterLimit() { return S(this).ml; },
    set miterLimit(v) { const s = S(this); v = +v; if (Number.isFinite(v) && v > 0) s.ml = v; },
    get lineDashOffset() { return S(this).doff; },
    set lineDashOffset(v) { const s = S(this); v = +v; if (Number.isFinite(v)) s.doff = v; },
    get shadowColor() { return ser(S(this).shC); },
    set shadowColor(v) { const s = S(this); const c = colorOf(String(v), this); if (c) s.shC = c; },
    get shadowBlur() { return S(this).shBlur; },
    set shadowBlur(v) { const s = S(this); v = +v; if (Number.isFinite(v) && v >= 0) s.shBlur = v; },
    get shadowOffsetX() { return S(this).shX; },
    set shadowOffsetX(v) { const s = S(this); v = +v; if (Number.isFinite(v)) s.shX = v; },
    get shadowOffsetY() { return S(this).shY; },
    set shadowOffsetY(v) { const s = S(this); v = +v; if (Number.isFinite(v)) s.shY = v; },
    get imageSmoothingEnabled() { return S(this).smooth; },
    set imageSmoothingEnabled(v) { S(this).smooth = !!v; },
    get imageSmoothingQuality() { return S(this).quality; },
    set imageSmoothingQuality(v) { const s = S(this); v = String(v); if (ENUM(['low', 'medium', 'high'], v)) s.quality = v; },
    get font() { return S(this).font; },
    set font(v) { const s = S(this); v = String(v).trim().replace(/\s+/g, ' '); if (/^(?:(?:normal|italic|oblique|small-caps|bold|bolder|lighter|[1-9]00)\s+)*\d*\.?\d+px(?:\/\S+)?\s+\S/.test(v)) s.font = v.replace(/\/\S+/, ''); },
    get textAlign() { return S(this).align; },
    set textAlign(v) { const s = S(this); v = String(v); if (ENUM(['start', 'end', 'left', 'right', 'center'], v)) s.align = v; },
    get textBaseline() { return S(this).baseline; },
    set textBaseline(v) { const s = S(this); v = String(v); if (ENUM(['top', 'hanging', 'middle', 'alphabetic', 'ideographic', 'bottom'], v)) s.baseline = v; },
    get direction() { return S(this).dir; },
    set direction(v) { const s = S(this); v = String(v); if (ENUM(['ltr', 'rtl', 'inherit'], v)) s.dir = v; },
    get fontKerning() { return S(this).kerning; },
    set fontKerning(v) { const s = S(this); v = String(v); if (ENUM(['auto', 'normal', 'none'], v)) s.kerning = v; },
    get fontStretch() { return S(this).stretch; },
    set fontStretch(v) { const s = S(this); v = String(v); if (ENUM(['ultra-condensed', 'extra-condensed', 'condensed', 'semi-condensed', 'normal', 'semi-expanded', 'expanded', 'extra-expanded', 'ultra-expanded'], v)) s.stretch = v; },
    get fontVariantCaps() { return S(this).caps; },
    set fontVariantCaps(v) { const s = S(this); v = String(v); if (ENUM(['normal', 'small-caps', 'all-small-caps', 'petite-caps', 'all-petite-caps', 'unicase', 'titling-caps'], v)) s.caps = v; },
    get textRendering() { return S(this).rendering; },
    set textRendering(v) { const s = S(this); v = String(v); if (ENUM(['auto', 'optimizeSpeed', 'optimizeLegibility', 'geometricPrecision'], v)) s.rendering = v; },
    get letterSpacing() { return S(this).ls; },
    set letterSpacing(v) { const s = S(this); v = String(v); if (/^-?(\d+\.?\d*|\.\d+)(px|em|rem|pt|cm|mm|in|pc|ex|ch|vw|vh)$/.test(v) || v === '0') s.ls = v === '0' ? '0px' : v; },
    get wordSpacing() { return S(this).ws; },
    set wordSpacing(v) { const s = S(this); v = String(v); if (/^-?(\d+\.?\d*|\.\d+)(px|em|rem|pt|cm|mm|in|pc|ex|ch|vw|vh)$/.test(v) || v === '0') s.ws = v === '0' ? '0px' : v; },
    get lang() { return S(this).lang; },
    set lang(v) { S(this).lang = String(v); },
    get filter() { return S(this).filter; },
    set filter(v) { const s = S(this); v = String(v).trim(); if (v === 'none' || /^(?:(?:blur|brightness|contrast|drop-shadow|grayscale|hue-rotate|invert|opacity|saturate|sepia|url)\([^)]*\)\s*)+$/.test(v)) s.filter = v; },
  };
  const styleOf = (ctx, v) => {
    if (v instanceof CanvasGradient || v instanceof CanvasPattern) return v;
    const c = colorOf(String(v), ctx);
    return c ? { c } : null;
  };
  defs(P, A);
  M.setLineDash = function setLineDash(list) {
    need(arguments, 1, 'setLineDash');
    const s = S(this);
    if (list === null || typeof list !== 'object' || typeof list[Symbol.iterator] !== 'function') throw new TypeError("Failed to execute 'setLineDash' on 'CanvasRenderingContext2D': The provided value cannot be converted to a sequence.");
    const d = Array.from(list, Number);
    if (!d.every((v) => Number.isFinite(v) && v >= 0)) return;
    s.dash = d.length % 2 ? d.concat(d) : d;
    if (s.dash.reduce((a, b) => a + b, 0) === 0) s.dash = [];
    s.rawDash = d;
  };
  M.getLineDash = function getLineDash() { const s = S(this); return s.dash.slice(); };
  defs(P, { setLineDash: M.setLineDash, getLineDash: M.getLineDash });
  tag(gl.CanvasRenderingContext2D, 'CanvasRenderingContext2D');

  // HTMLCanvasElement
  const HP = gl.HTMLCanvasElement.prototype;
  const b64 = (u8) => N.b64enc(u8);
  defs(HP, {
    toDataURL(type, quality) {
      const w = this.width, h = this.height;
      if (!w || !h) return 'data:,';
      return 'data:image/png;base64,' + b64(N.cvPng(this));
    },
    toBlob(callback, type, quality) {
      need(arguments, 1, 'toBlob', 'HTMLCanvasElement');
      if (typeof callback !== 'function') throw new TypeError("Failed to execute 'toBlob' on 'HTMLCanvasElement': The callback provided as parameter 1 is not a function.");
      const w = this.width, h = this.height;
      const png = w && h ? N.cvPng(this) : null;
      setTimeout(() => callback(png ? new Blob([png], { type: 'image/png' }) : null), 0);
    },
  });
}
