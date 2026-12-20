// Geometry Interfaces: DOMMatrix・DOMPoint・DOMQuad（DOMRect は domjs/ext.js）
{
  const PI = Math.PI;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const fail = (what, name = 'SyntaxError') => { throw dom(`Failed to construct 'DOMMatrix': ${what}`, name); };
  const IDENT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  // a × b（列優先の 16 個）
  const mul = (a, b) => {
    const o = new Array(16);
    for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
      o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
    }
    return o;
  };
  const flat = (m) => [m[0], m[1], 0, 0, m[2], m[3], 0, 0, 0, 0, 1, 0, m[4], m[5], 0, 1];
  const moved = (x, y, z) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
  const scaled = (x, y, z) => [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1];
  // 4 分の 1 回転ごとに、ちょうどの値にする
  const trig = (deg) => {
    const q = deg / 90;
    if (Number.isInteger(q)) { const i = ((q % 4) + 4) % 4; return [[0, 1, 0, -1][i], [1, 0, -1, 0][i]]; }
    const r = deg * PI / 180;
    return [Math.sin(r), Math.cos(r)];
  };
  const turned = (x, y, z, deg) => {
    const len = Math.hypot(x, y, z);
    if (!len) return IDENT.slice();
    x /= len; y /= len; z /= len;
    const [s, c] = trig(deg), t = 1 - c;
    return [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0, t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0, t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0, 0, 0, 0, 1];
  };
  const skewed = (x, y) => flat([1, Math.tan(y * PI / 180), Math.tan(x * PI / 180), 1, 0, 0]);
  const invert = (m) => {
    const o = new Array(16);
    const [a, b, c, d, e, f, g, h, i, j, k, l, n, p, q, r] = m;
    const s0 = a * f - b * e, s1 = a * g - c * e, s2 = a * h - d * e, s3 = b * g - c * f, s4 = b * h - d * f, s5 = c * h - d * g;
    const t5 = k * r - l * q, t4 = j * r - l * p, t3 = j * q - k * p, t2 = i * r - l * n, t1 = i * q - k * n, t0 = i * p - j * n;
    const det = s0 * t5 - s1 * t4 + s2 * t3 + s3 * t2 - s4 * t1 + s5 * t0;
    if (!det || !Number.isFinite(det)) return null;
    o[0] = f * t5 - g * t4 + h * t3; o[1] = -b * t5 + c * t4 - d * t3; o[2] = p * s5 - q * s4 + r * s3; o[3] = -j * s5 + k * s4 - l * s3;
    o[4] = -e * t5 + g * t2 - h * t1; o[5] = a * t5 - c * t2 + d * t1; o[6] = -n * s5 + q * s2 - r * s1; o[7] = i * s5 - k * s2 + l * s1;
    o[8] = e * t4 - f * t2 + h * t0; o[9] = -a * t4 + b * t2 - d * t0; o[10] = n * s4 - p * s2 + r * s0; o[11] = -i * s4 + j * s2 - l * s0;
    o[12] = -e * t3 + f * t1 - g * t0; o[13] = a * t3 - b * t1 + c * t0; o[14] = -n * s3 + p * s1 - q * s0; o[15] = i * s3 - j * s1 + k * s0;
    return o.map((v) => v / det + 0);
  };

  // ---- 変換の文字列 ----
  const LEN = { px: 1, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, in: 96, pc: 16, pt: 96 / 72 };
  const ANGLE = { deg: 1, grad: 0.9, rad: 180 / PI, turn: 360 };
  // 値と種類（n 数・% 割合・l 長さ・a 角度）
  const scalar = (s, text) => {
    const m = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|[a-z]+)?$/i.exec(s);
    if (!m) return null;
    const v = +m[1], u = (m[2] || '').toLowerCase();
    if (!u) return [v, 'n'];
    if (u === '%') return [v, '%'];
    if (u in LEN) return [v * LEN[u], 'l'];
    if (u in ANGLE) return [v * ANGLE[u], 'a'];
    return fail('Values must be resolvable at parse time');
  };
  // calc() の中（+ - * / とかっこ）
  const calc = (s) => {
    const toks = s.match(/[()*/]|(?:(?<=[\s()*/])|^)[+-](?=\s)|[^\s()*/]+/g) || [];
    let i = 0;
    const unit = () => {
      const t = toks[i++];
      if (t === undefined) return null;
      if (t === '(' || t.toLowerCase() === 'calc') {
        if (t !== '(' && toks[i++] !== '(') return null;
        const v = sum();
        return toks[i++] === ')' ? v : null;
      }
      return scalar(t);
    };
    const product = () => {
      let a = unit();
      while (a && (toks[i] === '*' || toks[i] === '/')) {
        const op = toks[i++], b = unit();
        if (!b) return null;
        if (op === '/') { if (b[1] !== 'n') return null; a = [a[0] / b[0], a[1]]; }
        else if (b[1] === 'n') a = [a[0] * b[0], a[1]];
        else if (a[1] === 'n') a = [a[0] * b[0], b[1]];
        else return null;
      }
      return a;
    };
    const sum = () => {
      let a = product();
      while (a && (toks[i] === '+' || toks[i] === '-')) {
        const sign = toks[i++] === '+' ? 1 : -1, b = product();
        if (!b || b[1] !== a[1]) return null;
        a = [a[0] + sign * b[0], a[1]];
      }
      return a;
    };
    const v = sum();
    return i === toks.length ? v : null;
  };
  const parse = (text) => {
    const bad = () => fail(`Failed to parse '${text}'.`);
    const s = text.replace(/\/\*[^]*?\*\//g, ' ').trim();
    if (s === '' || s.toLowerCase() === 'none') return [IDENT.slice(), true];
    let m = IDENT.slice(), flat2d = true, at = 0;
    while (at < s.length) {
      const head = /^\s*([a-z0-9]+)\(/i.exec(s.slice(at));
      if (!head) return bad();
      const from = at + head[0].length;
      const parts = [];
      let depth = 1, i = from, begin = from;
      for (; i < s.length && depth; i++) {
        const c = s[i];
        if (c === '(') depth++;
        else if (c === ')') { if (!--depth) break; }
        else if (c === ',' && depth === 1) { parts.push(s.slice(begin, i)); begin = i + 1; }
      }
      parts.push(s.slice(begin, i));
      at = i + 1;
      const name = head[1].toLowerCase();
      const args = parts.map((p) => {
        p = p.trim();
        if (p.toLowerCase() === 'none' && name === 'perspective') return [0, 'n'];
        return (/^calc\(/i.test(p) ? calc(p) : scalar(p)) || bad();
      });
      // 種類を確かめて、数にする
      const take = (k, kind, def) => {
        const a = args[k];
        if (a === undefined) return def === undefined ? bad() : def;
        if (kind === 'l') {
          if (a[1] === '%') return fail('Values must be resolvable at parse time');
          return a[1] === 'l' || (a[1] === 'n' && a[0] === 0) ? a[0] : bad();
        }
        if (kind === 'a') return a[1] === 'a' || (a[1] === 'n' && a[0] === 0) ? a[0] : bad();
        if (kind === 's') return a[1] === 'n' ? a[0] : a[1] === '%' ? a[0] / 100 : bad();
        return a[1] === 'n' ? a[0] : bad();
      };
      const count = (lo, hi = lo) => { if (args.length < lo || args.length > hi) bad(); };
      let f;
      switch (name) {
        case 'matrix': count(6); f = flat(args.map((_, k) => take(k, 'n'))); break;
        case 'matrix3d': count(16); f = args.map((_, k) => take(k, 'n')); flat2d = false; break;
        case 'translate': count(1, 2); f = moved(take(0, 'l'), take(1, 'l', 0), 0); break;
        case 'translatex': count(1); f = moved(take(0, 'l'), 0, 0); break;
        case 'translatey': count(1); f = moved(0, take(0, 'l'), 0); break;
        case 'translatez': count(1); f = moved(0, 0, take(0, 'l')); flat2d = false; break;
        case 'translate3d': count(3); f = moved(take(0, 'l'), take(1, 'l'), take(2, 'l')); flat2d = false; break;
        case 'scale': count(1, 2); f = scaled(take(0, 's'), take(1, 's', take(0, 's')), 1); break;
        case 'scalex': count(1); f = scaled(take(0, 's'), 1, 1); break;
        case 'scaley': count(1); f = scaled(1, take(0, 's'), 1); break;
        case 'scalez': count(1); f = scaled(1, 1, take(0, 's')); flat2d = false; break;
        case 'scale3d': count(3); f = scaled(take(0, 's'), take(1, 's'), take(2, 's')); flat2d = false; break;
        case 'rotate': count(1); f = turned(0, 0, 1, take(0, 'a')); break;
        case 'rotatex': count(1); f = turned(1, 0, 0, take(0, 'a')); flat2d = false; break;
        case 'rotatey': count(1); f = turned(0, 1, 0, take(0, 'a')); flat2d = false; break;
        case 'rotatez': count(1); f = turned(0, 0, 1, take(0, 'a')); flat2d = false; break;
        case 'rotate3d': count(4); f = turned(take(0, 'n'), take(1, 'n'), take(2, 'n'), take(3, 'a')); flat2d = false; break;
        case 'skew': count(1, 2); f = skewed(take(0, 'a'), take(1, 'a', 0)); break;
        case 'skewx': count(1); f = skewed(take(0, 'a'), 0); break;
        case 'skewy': count(1); f = skewed(0, take(0, 'a')); break;
        case 'perspective': {
          count(1);
          const d = take(0, args[0][1] === 'n' && args[0][0] === 0 ? 'n' : 'l');
          f = IDENT.slice(); if (d) f[11] = -1 / Math.max(d, 1); flat2d = false; break;
        }
        default: return bad();
      }
      m = mul(m, f);
    }
    return [m, flat2d];
  };

  // ---- DOMMatrix ----
  const M = new WeakMap();
  const st = (o) => M.get(o) || (() => { throw new TypeError('Illegal invocation'); })();
  const NAMES = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13, m11: 0, m12: 1, m13: 2, m14: 3, m21: 4, m22: 5, m23: 6, m24: 7, m31: 8, m32: 9, m33: 10, m34: 11, m41: 12, m42: 13, m43: 14, m44: 15 };
  const make = (C, m, is2d) => { const o = new C(); M.set(o, { m, is2d }); return o; };
  const mutable = (m, is2d) => make(DOMMatrix, m, is2d);
  const fromInit = (init) => {
    if (init === undefined || init === null) return [IDENT.slice(), true];
    if (typeof init !== 'object' && typeof init !== 'function') throw new TypeError("The provided value is not of type 'DOMMatrixInit'.");
    const own = M.get(init);
    if (own) return [own.m.slice(), own.is2d];
    const num = (n) => init[n] === undefined ? undefined : +init[n];
    const m = IDENT.slice();
    for (const [x, y] of [['a', 'm11'], ['b', 'm12'], ['c', 'm21'], ['d', 'm22'], ['e', 'm41'], ['f', 'm42']]) {
      const p = num(x), q = num(y);
      if (p !== undefined && q !== undefined && p !== q && !(p !== p && q !== q)) throw new TypeError(`The ${x} and ${y} members must be equal.`);
      const v = p ?? q;
      if (v !== undefined) m[NAMES[x]] = v;
    }
    let deep = false;
    for (const n of ['m13', 'm14', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm43', 'm44']) {
      const v = num(n);
      if (v !== undefined) { m[NAMES[n]] = v; if (v !== IDENT[NAMES[n]]) deep = true; }
    }
    const is2d = init.is2D;
    if (is2d !== undefined && is2d && deep) throw new TypeError('The is2D member is set to true but the input matrix is a 3d matrix.');
    return [m, is2d === undefined ? !deep : !!is2d];
  };
  const opt = (v, d) => v === undefined ? d : +v;
  class DOMMatrixReadOnly {
    constructor(init) {
      let m, is2d = true;
      if (init === undefined) m = IDENT.slice();
      else if (init !== null && typeof init === 'object' && init[Symbol.iterator] !== undefined) {
        const l = Array.from(init, Number);
        if (l.length === 6) m = flat(l);
        else if (l.length === 16) { m = l; is2d = false; }
        else throw new TypeError("Failed to construct 'DOMMatrix': The sequence must contain 6 elements for a 2D matrix or 16 elements for a 3D matrix.");
      } else [m, is2d] = parse(String(init));
      M.set(this, { m, is2d });
    }
    static fromMatrix(other) { return make(this === DOMMatrix ? DOMMatrix : DOMMatrixReadOnly, ...fromInit(other)); }
    static fromFloat32Array(a) { if (!(a instanceof Float32Array)) throw new TypeError("parameter 1 is not of type 'Float32Array'."); return new this(a); }
    static fromFloat64Array(a) { if (!(a instanceof Float64Array)) throw new TypeError("parameter 1 is not of type 'Float64Array'."); return new this(a); }
    get is2D() { return st(this).is2d; }
    get isIdentity() { return st(this).m.every((v, i) => v === IDENT[i]); }
    translate(x, y, z) { return DOMMatrix.fromMatrix(this).translateSelf(x, y, z); }
    scale(x, y, z, ox, oy, oz) { return DOMMatrix.fromMatrix(this).scaleSelf(x, y, z, ox, oy, oz); }
    scaleNonUniform(x, y) { return DOMMatrix.fromMatrix(this).scaleSelf(opt(x, 1), opt(y, 1), 1, 0, 0, 0); }
    scale3d(s, ox, oy, oz) { return DOMMatrix.fromMatrix(this).scale3dSelf(s, ox, oy, oz); }
    rotate(x, y, z) { return DOMMatrix.fromMatrix(this).rotateSelf(x, y, z); }
    rotateFromVector(x, y) { return DOMMatrix.fromMatrix(this).rotateFromVectorSelf(x, y); }
    rotateAxisAngle(x, y, z, a) { return DOMMatrix.fromMatrix(this).rotateAxisAngleSelf(x, y, z, a); }
    skewX(a) { return DOMMatrix.fromMatrix(this).skewXSelf(a); }
    skewY(a) { return DOMMatrix.fromMatrix(this).skewYSelf(a); }
    multiply(other) { return DOMMatrix.fromMatrix(this).multiplySelf(other); }
    flipX() { const s = st(this); return mutable(mul(s.m, scaled(-1, 1, 1)), s.is2d); }
    flipY() { const s = st(this); return mutable(mul(s.m, scaled(1, -1, 1)), s.is2d); }
    inverse() { return DOMMatrix.fromMatrix(this).invertSelf(); }
    transformPoint(p = {}) {
      const { m } = st(this);
      const [x, y, z, w] = [opt(p.x, 0), opt(p.y, 0), opt(p.z, 0), opt(p.w, 1)];
      const row = (r) => m[r] * x + m[4 + r] * y + m[8 + r] * z + m[12 + r] * w;
      return new DOMPoint(row(0), row(1), row(2), row(3));
    }
    toFloat32Array() { return new Float32Array(st(this).m); }
    toFloat64Array() { return new Float64Array(st(this).m); }
    toString() {
      const { m, is2d } = st(this);
      const l = is2d ? [m[0], m[1], m[4], m[5], m[12], m[13]] : m;
      if (!l.every(Number.isFinite)) throw dom("Failed to execute 'toString' on 'DOMMatrix': DOMMatrix cannot be serialized with NaN or Infinity values.", 'InvalidStateError');
      return `${is2d ? 'matrix' : 'matrix3d'}(${l.map((v) => String(v)).join(', ')})`;
    }
    toJSON() {
      const { m } = st(this), o = {};
      for (const n in NAMES) o[n] = m[NAMES[n]];
      o.is2D = this.is2D; o.isIdentity = this.isIdentity;
      return o;
    }
  }
  class DOMMatrix extends DOMMatrixReadOnly {
    multiplySelf(other) { const s = st(this), [m, d] = fromInit(other); s.m = mul(s.m, m); s.is2d &&= d; return this; }
    preMultiplySelf(other) { const s = st(this), [m, d] = fromInit(other); s.m = mul(m, s.m); s.is2d &&= d; return this; }
    translateSelf(x, y, z) {
      const s = st(this); z = opt(z, 0);
      s.m = mul(s.m, moved(opt(x, 0), opt(y, 0), z)); if (z !== 0) s.is2d = false;
      return this;
    }
    scaleSelf(x, y, z, ox, oy, oz) {
      const s = st(this);
      x = opt(x, 1); y = opt(y, x); z = opt(z, 1); ox = opt(ox, 0); oy = opt(oy, 0); oz = opt(oz, 0);
      s.m = mul(mul(mul(s.m, moved(ox, oy, oz)), scaled(x, y, z)), moved(-ox, -oy, -oz));
      if (z !== 1 || oz !== 0) s.is2d = false;
      return this;
    }
    scale3dSelf(k, ox, oy, oz) { k = opt(k, 1); this.scaleSelf(k, k, k, ox, oy, oz); return this; }
    rotateSelf(x, y, z) {
      const s = st(this);
      x = opt(x, 0);
      if (y === undefined && z === undefined) { z = x; x = 0; y = 0; } else { y = opt(y, 0); z = opt(z, 0); }
      if (x !== 0 || y !== 0) s.is2d = false;
      s.m = mul(mul(mul(s.m, turned(0, 0, 1, z)), turned(0, 1, 0, y)), turned(1, 0, 0, x));
      return this;
    }
    rotateFromVectorSelf(x, y) {
      const s = st(this); x = opt(x, 0); y = opt(y, 0);
      s.m = mul(s.m, turned(0, 0, 1, x === 0 && y === 0 ? 0 : Math.atan2(y, x) * 180 / PI));
      return this;
    }
    rotateAxisAngleSelf(x, y, z, a) {
      const s = st(this); x = opt(x, 0); y = opt(y, 0); z = opt(z, 0);
      s.m = mul(s.m, turned(x, y, z, opt(a, 0))); if (x !== 0 || y !== 0) s.is2d = false;
      return this;
    }
    skewXSelf(a) { const s = st(this); s.m = mul(s.m, skewed(opt(a, 0), 0)); return this; }
    skewYSelf(a) { const s = st(this); s.m = mul(s.m, skewed(0, opt(a, 0))); return this; }
    invertSelf() {
      const s = st(this), m = invert(s.m);
      if (m) s.m = m; else { s.m = new Array(16).fill(NaN); s.is2d = false; }
      return this;
    }
    setMatrixValue(text) { const s = st(this); [s.m, s.is2d] = parse(String(text)); return this; }
  }
  for (const n in NAMES) {
    const i = NAMES[n];
    const get = { [n]() { return st(this).m[i]; } }[n];
    const deep = ![0, 1, 4, 5, 12, 13].includes(i);
    Object.defineProperty(DOMMatrixReadOnly.prototype, n, { get, set: undefined, enumerable: true, configurable: true });
    Object.defineProperty(DOMMatrix.prototype, n, {
      get,
      set(v) { const s = st(this); v = +v; s.m[i] = v; if (deep && v !== IDENT[i]) s.is2d = false; },
      enumerable: true, configurable: true,
    });
  }

  // ---- DOMPoint ----
  const Pt = new WeakMap();
  const pt = (o) => Pt.get(o) || (() => { throw new TypeError('Illegal invocation'); })();
  class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { Pt.set(this, { x: +x, y: +y, z: +z, w: +w }); }
    static fromPoint(p = {}) { p ??= {}; return new (this === DOMPoint ? DOMPoint : DOMPointReadOnly)(p.x, p.y, p.z, p.w); }
    matrixTransform(m) { return mutable(...fromInit(m)).transformPoint(this); }
    toJSON() { return { ...pt(this) }; }
  }
  class DOMPoint extends DOMPointReadOnly {}
  for (const n of ['x', 'y', 'z', 'w']) {
    const get = { [n]() { return pt(this)[n]; } }[n];
    Object.defineProperty(DOMPointReadOnly.prototype, n, { get, set: undefined, enumerable: true, configurable: true });
    Object.defineProperty(DOMPoint.prototype, n, { get, set(v) { pt(this)[n] = +v; }, enumerable: true, configurable: true });
  }

  // ---- DOMQuad ----
  class DOMQuad {
    #p;
    constructor(p1, p2, p3, p4) { this.#p = [p1, p2, p3, p4].map((p) => DOMPoint.fromPoint(p)); }
    static fromRect(r = {}) {
      const x = opt(r.x, 0), y = opt(r.y, 0), w = opt(r.width, 0), h = opt(r.height, 0);
      return new DOMQuad({ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h });
    }
    static fromQuad(q = {}) { return new DOMQuad(q.p1, q.p2, q.p3, q.p4); }
    get p1() { return this.#p[0]; } get p2() { return this.#p[1]; } get p3() { return this.#p[2]; } get p4() { return this.#p[3]; }
    getBounds() {
      const xs = this.#p.map((p) => p.x), ys = this.#p.map((p) => p.y);
      const x = Math.min(...xs), y = Math.min(...ys);
      return new globalThis.DOMRect(x, y, Math.max(...xs) - x, Math.max(...ys) - y);
    }
    toJSON() { return { p1: this.p1, p2: this.p2, p3: this.p3, p4: this.p4 }; }
  }

  for (const C of [DOMMatrixReadOnly, DOMMatrix, DOMPointReadOnly, DOMPoint, DOMQuad]) {
    for (const o of [C.prototype, C]) for (const n of Object.getOwnPropertyNames(o)) {
      const d = Object.getOwnPropertyDescriptor(o, n);
      if (n !== 'constructor' && n !== 'prototype' && n !== 'name' && n !== 'length' && d.configurable) Object.defineProperty(o, n, { ...d, enumerable: true });
    }
    tag(C, C.name); defG(C.name, C);
  }
  defG('WebKitCSSMatrix', DOMMatrix); defG('SVGMatrix', DOMMatrix); defG('SVGPoint', DOMPoint);
}
