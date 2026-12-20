// SVG の DOM（SVG 2 の 4 章・7 章・8 章の型と、図形・文字の問い合わせ）。値は属性を毎回読む。位置と大きさは N.svgGeometry
{
  const KEY = {};
  const num = (v) => { v = Number(v); if (!Number.isFinite(v)) throw new TypeError('The provided float value is non-finite.'); return Math.fround(v); };
  const cls = (name, C) => { Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true }); defG(name, C); return C; };
  const guard = (k) => { if (k !== KEY) throw new TypeError('Illegal constructor'); };
  const getters = (proto, map) => { for (const k in map) Object.defineProperty(proto, k, { ...(typeof map[k] === 'function' ? { get: map[k] } : map[k]), enumerable: true, configurable: true }); };
  const constants = (C, map) => { for (const k in map) for (const o of [C, C.prototype]) Object.defineProperty(o, k, { value: map[k], enumerable: true }); };
  const str = (v) => { const s = String(Number(v.toPrecision(6))); return s; };
  for (const [alias, name] of [['SVGMatrix', 'DOMMatrix'], ['SVGPoint', 'DOMPoint'], ['SVGRect', 'DOMRect']]) defG(alias, gl[name]);

  // 要素ごとに、同じオブジェクトを返す
  const kept = new WeakMap();
  const same = (el, name, make) => {
    let m = kept.get(el);
    if (!m) kept.set(el, m = new Map());
    let v = m.get(name);
    if (!v) m.set(name, v = make());
    return v;
  };

  // ---- SVGAnimated*（baseVal と animVal） ----
  const animated = (name) => {
    const C = cls(name, class { #g; #s; #a;
      constructor(k, get, set, anim) { guard(k); this.#g = get; this.#s = set; this.#a = anim || get; }
      static get(o) { return o.#g(); } static set(o, v) { o.#s(v); } static anim(o) { return o.#a(); } });
    const { get, set, anim } = C;
    delete C.get; delete C.set; delete C.anim;
    return [C, get, set, anim];
  };
  const value = (name, write) => {
    const [C, get, set, anim] = animated(name);
    getters(C.prototype, {
      baseVal: write ? { get() { return get(this); }, set(v) { set(this, v); } } : { get() { return get(this); } },
      animVal: { get() { return anim(this); } },
    });
    return C;
  };
  const AString = value('SVGAnimatedString', true), ABoolean = value('SVGAnimatedBoolean', true), AEnum = value('SVGAnimatedEnumeration', true);
  const AInteger = value('SVGAnimatedInteger', true), ANumber = value('SVGAnimatedNumber', true), ALength = value('SVGAnimatedLength');
  const ARect = value('SVGAnimatedRect'), AAspect = value('SVGAnimatedPreserveAspectRatio'), AAngle = value('SVGAnimatedAngle');
  const ANumberList = value('SVGAnimatedNumberList'), ALengthList = value('SVGAnimatedLengthList'), ATransformList = value('SVGAnimatedTransformList');

  // ---- 長さ ----
  const UNITS = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'];
  const PX = { '': 1, px: 1, cm: 96 / 2.54, mm: 96 / 25.4, in: 96, pt: 96 / 72, pc: 16 };
  const LENGTH = /^[ \t\n\f\r]*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|[a-z]*)[ \t\n\f\r]*$/i;
  const readLength = (s) => {
    const m = s === null ? null : LENGTH.exec(s);
    const type = m ? UNITS.indexOf(m[2].toLowerCase(), 1) : -1;
    return type < 0 ? null : [Number(m[1]), type];
  };
  const viewportOf = (el) => { let n = el && el.parentNode; while (n && !(n instanceof gl.SVGSVGElement)) n = n.parentNode; return n || el; };
  // 割合の基準。dir: 0 横、1 縦、2 どちらでもない
  const percentBase = (el, dir) => {
    const svg = viewportOf(el);
    if (!svg) return 0;
    let w, h;
    const vb = rectOf(svg.getAttribute('viewBox'));
    if (vb && svg !== el) [, , w, h] = vb;
    else { const r = svg.getBoundingClientRect(); w = r.width; h = r.height; }
    return dir === 0 ? w : dir === 1 ? h : Math.hypot(w, h) / Math.SQRT2;
  };
  const unitPx = (el, type, dir) => {
    const u = UNITS[type];
    if (u in PX) return PX[u];
    if (u === '%') return percentBase(el, dir) / 100;
    const size = el && el.isConnected ? parseFloat(gl.getComputedStyle(el).fontSize) || 16 : 16;
    return u === 'em' ? size : size / 2;
  };
  const SVGLength = cls('SVGLength', class SVGLength { #get; #set; #el; #dir;
    constructor(k, el, dir, get, set) { guard(k); this.#el = el; this.#dir = dir; this.#get = get; this.#set = set; }
    get unitType() { return this.#get()[1]; }
    get value() { const [v, t] = this.#get(); return Math.fround(v * unitPx(this.#el, t, this.#dir)); }
    set value(v) { v = num(v); const t = this.#get()[1], u = unitPx(this.#el, t, this.#dir); this.#set(u ? [v / u, t] : [v, 1]); }
    get valueInSpecifiedUnits() { return Math.fround(this.#get()[0]); }
    set valueInSpecifiedUnits(v) { this.#set([num(v), this.#get()[1]]); }
    get valueAsString() { const [v, t] = this.#get(); return str(v) + UNITS[t]; }
    set valueAsString(v) { const l = readLength(String(v)); if (!l) throw dom(`Failed to set the 'valueAsString' property on 'SVGLength': The value provided ('${v}') is invalid.`, 'SyntaxError'); this.#set(l); }
    newValueSpecifiedUnits(type, v) { if (!(type >= 1 && type <= 10)) throw dom("Failed to execute 'newValueSpecifiedUnits' on 'SVGLength': Cannot set value with unknown or invalid units.", 'NotSupportedError'); this.#set([num(v), type | 0]); }
    convertToSpecifiedUnits(type) {
      if (!(type >= 1 && type <= 10)) throw dom("Failed to execute 'convertToSpecifiedUnits' on 'SVGLength': Cannot convert to unknown or invalid units.", 'NotSupportedError');
      const px = this.value, u = unitPx(this.#el, type | 0, this.#dir);
      this.#set([u ? px / u : 0, type | 0]);
    }
  });
  constants(SVGLength, { SVG_LENGTHTYPE_UNKNOWN: 0, SVG_LENGTHTYPE_NUMBER: 1, SVG_LENGTHTYPE_PERCENTAGE: 2, SVG_LENGTHTYPE_EMS: 3, SVG_LENGTHTYPE_EXS: 4, SVG_LENGTHTYPE_PX: 5, SVG_LENGTHTYPE_CM: 6, SVG_LENGTHTYPE_MM: 7, SVG_LENGTHTYPE_IN: 8, SVG_LENGTHTYPE_PT: 9, SVG_LENGTHTYPE_PC: 10 });
  const freeLength = (el, dir, v, changed) => new SVGLength(KEY, el, dir, () => v, (n) => { v = n; if (changed) changed(); });
  const attrLength = (el, attr, dir, def) => {
    const l = new SVGLength(KEY, el, dir, () => readLength(el.getAttribute(attr)) || readLength(def), ([v, t]) => el.setAttribute(attr, str(v) + UNITS[t]));
    return new ALength(KEY, () => l);
  };

  // ---- 角度・数・矩形・比 ----
  const ANGLES = ['', '', 'deg', 'rad', 'grad'], DEG = [1, 1, 1, 180 / Math.PI, 0.9];
  const readAngle = (s) => { const m = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad)?\s*$/i.exec(s || ''); return m ? [Number(m[1]), m[2] ? ANGLES.indexOf(m[2].toLowerCase()) : 1] : null; };
  const SVGAngle = cls('SVGAngle', class SVGAngle { #get; #set;
    constructor(k, get, set) { guard(k); this.#get = get; this.#set = set; }
    get unitType() { return this.#get()[1]; }
    get value() { const [v, t] = this.#get(); return Math.fround(v * DEG[t]); }
    set value(v) { const t = this.#get()[1]; this.#set([num(v) / DEG[t], t]); }
    get valueInSpecifiedUnits() { return Math.fround(this.#get()[0]); }
    set valueInSpecifiedUnits(v) { this.#set([num(v), this.#get()[1]]); }
    get valueAsString() { const [v, t] = this.#get(); return str(v) + ANGLES[t]; }
    set valueAsString(v) { const a = readAngle(String(v)); if (!a) throw dom("Failed to set the 'valueAsString' property on 'SVGAngle': The value provided is invalid.", 'SyntaxError'); this.#set(a); }
    newValueSpecifiedUnits(t, v) { if (!(t >= 1 && t <= 4)) throw dom('Cannot set value with unknown or invalid units.', 'NotSupportedError'); this.#set([num(v), t | 0]); }
    convertToSpecifiedUnits(t) { if (!(t >= 1 && t <= 4)) throw dom('Cannot convert to unknown or invalid units.', 'NotSupportedError'); this.#set([this.value / DEG[t], t | 0]); }
  });
  constants(SVGAngle, { SVG_ANGLETYPE_UNKNOWN: 0, SVG_ANGLETYPE_UNSPECIFIED: 1, SVG_ANGLETYPE_DEG: 2, SVG_ANGLETYPE_RAD: 3, SVG_ANGLETYPE_GRAD: 4 });
  const freeAngle = () => { let v = [0, 1]; return new SVGAngle(KEY, () => v, (n) => { v = n; }); };
  const SVGNumber = cls('SVGNumber', class SVGNumber { #v; #f;
    constructor(k, v, changed) { guard(k); this.#v = v; this.#f = changed; }
    get value() { return this.#v; }
    set value(v) { this.#v = num(v); if (this.#f) this.#f(); }
  });
  const floats = (s) => (s.match(/[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?/gi) || []).map(Number);
  const rectOf = (s) => { const n = s === null ? [] : floats(s); return n.length === 4 && n[2] >= 0 && n[3] >= 0 ? n : null; };
  const attrRect = (el, attr) => {
    const R = class extends gl.DOMRect {};
    R.prototype.constructor = gl.DOMRect;
    const r = new R();
    ['x', 'y', 'width', 'height'].forEach((k, i) => Object.defineProperty(r, k, {
      get: () => (rectOf(el.getAttribute(attr)) || [0, 0, 0, 0])[i],
      set: (v) => { const n = rectOf(el.getAttribute(attr)) || [0, 0, 0, 0]; n[i] = num(v); el.setAttribute(attr, n.map(str).join(' ')); },
    }));
    return new ARect(KEY, () => r);
  };
  const ALIGN = ['', 'none', 'xMinYMin', 'xMidYMin', 'xMaxYMin', 'xMinYMid', 'xMidYMid', 'xMaxYMid', 'xMinYMax', 'xMidYMax', 'xMaxYMax'];
  const readAspect = (s) => {
    const m = /^\s*(?:defer\s+)?([a-z]+)(?:\s+(meet|slice))?\s*$/i.exec(s || ''), i = m ? ALIGN.indexOf(m[1]) : -1;
    return i < 1 ? [6, 1] : [i, m[2] === 'slice' ? 2 : 1];
  };
  const SVGPreserveAspectRatio = cls('SVGPreserveAspectRatio', class SVGPreserveAspectRatio { #el;
    constructor(k, el) { guard(k); this.#el = el; }
    #read() { return readAspect(this.#el.getAttribute('preserveAspectRatio')); }
    #write(a) { this.#el.setAttribute('preserveAspectRatio', ALIGN[a[0]] + (a[0] === 1 ? '' : a[1] === 2 ? ' slice' : ' meet')); }
    get align() { return this.#read()[0]; }
    set align(v) { v = v | 0; if (v < 1 || v > 10) throw dom('The alignment provided is invalid.', 'NotSupportedError'); this.#write([v, this.#read()[1]]); }
    get meetOrSlice() { return this.#read()[1]; }
    set meetOrSlice(v) { v = v | 0; if (v < 1 || v > 2) throw dom('The meetOrSlice provided is invalid.', 'NotSupportedError'); this.#write([this.#read()[0], v]); }
  });
  constants(SVGPreserveAspectRatio, { SVG_PRESERVEASPECTRATIO_UNKNOWN: 0, ...Object.fromEntries(ALIGN.slice(1).map((a, i) => ['SVG_PRESERVEASPECTRATIO_' + a.toUpperCase(), i + 1])), SVG_MEETORSLICE_UNKNOWN: 0, SVG_MEETORSLICE_MEET: 1, SVG_MEETORSLICE_SLICE: 2 });

  // ---- 変換 ----
  const KINDS = ['', 'matrix', 'translate', 'scale', 'rotate', 'skewX', 'skewY'];
  const SVGTransform = cls('SVGTransform', class SVGTransform { #t = 1; #a = [1, 0, 0, 1, 0, 0]; #f;
    constructor(k, type, args, changed) { guard(k); if (type) { this.#t = type; this.#a = args; } this.#f = changed; }
    static own(o, f) { o.#f = f; }
    static text(o) { return `${KINDS[o.#t]}(${o.#a.map(str).join(' ')})`; }
    #put(t, a) { this.#t = t; this.#a = a.map(num); if (this.#f) this.#f(); }
    get type() { return this.#t; }
    get angle() { return this.#t >= 4 ? this.#a[0] : 0; }
    get matrix() {
      const a = this.#a, M = gl.DOMMatrix;
      switch (this.#t) {
        case 1: return new M(a);
        case 2: return new M([1, 0, 0, 1, a[0], a[1] || 0]);
        case 3: return new M([a[0], 0, 0, a[1] ?? a[0], 0, 0]);
        case 4: return new M().translateSelf(a[1] || 0, a[2] || 0).rotateSelf(a[0]).translateSelf(-(a[1] || 0), -(a[2] || 0));
        case 5: return new M().skewXSelf(a[0]);
        default: return new M().skewYSelf(a[0]);
      }
    }
    setMatrix(m) { m = gl.DOMMatrix.fromMatrix(m); this.#put(1, [m.a, m.b, m.c, m.d, m.e, m.f]); }
    setTranslate(x, y) { this.#put(2, [x, y]); }
    setScale(x, y) { this.#put(3, [x, y]); }
    setRotate(a, x, y) { this.#put(4, [a, x, y]); }
    setSkewX(a) { this.#put(5, [a]); }
    setSkewY(a) { this.#put(6, [a]); }
  });
  const ownTransform = SVGTransform.own, transformText = SVGTransform.text;
  delete SVGTransform.own; delete SVGTransform.text;
  constants(SVGTransform, { SVG_TRANSFORM_UNKNOWN: 0, SVG_TRANSFORM_MATRIX: 1, SVG_TRANSFORM_TRANSLATE: 2, SVG_TRANSFORM_SCALE: 3, SVG_TRANSFORM_ROTATE: 4, SVG_TRANSFORM_SKEWX: 5, SVG_TRANSFORM_SKEWY: 6 });
  const readTransforms = (s) => {
    const out = [], re = /\s*,?\s*([a-zA-Z]+)\s*\(([^)]*)\)/y;
    for (let m; (m = re.exec(s));) {
      const t = KINDS.indexOf(m[1], 1), a = floats(m[2]);
      if (t < 0 || !([6, [1, 2], [1, 2], [1, 3], 1, 1][t - 1] === a.length || [0, [1, 2], [1, 2], [1, 3]][t - 1]?.includes?.(a.length))) return [];
      out.push([t, a]);
    }
    return out;
  };

  // ---- 一覧 ----
  // el の属性 attr の一覧。read(文字列) → 値、wrap(値, 変わった) → 中身、text(中身) → 文字列
  const listClass = (name, T, ops) => {
    const C = cls(name, class { #el; #attr; #seen = null; #items = [];
      constructor(k, el, attr) { guard(k); this.#el = el; this.#attr = attr; }
      #read() {
        const s = this.#el.getAttribute(this.#attr) || '';
        if (s !== this.#seen) { this.#seen = s; this.#items = ops.read(s).map((v) => ops.wrap(v, this.#save, this.#el, this.#attr)); this.#index(); }
        return this.#items;
      }
      #index() { for (let i = 0; i < this.#items.length; i++) if (!Object.hasOwn(this, i)) Object.defineProperty(this, i, { get: () => this.#read()[i], set: (v) => { this.replaceItem(v, i); }, enumerable: true, configurable: true }); for (let i = this.#items.length; Object.hasOwn(this, i); i++) delete this[i]; }
      #save = () => { this.#seen = this.#items.map(ops.text).join(' '); this.#index(); this.#el.setAttribute(this.#attr, this.#seen); };
      #own(v) { if (T !== String && !(v instanceof T)) throw new TypeError(`parameter 1 is not of type '${T.name}'.`); return ops.adopt(v, this.#save, this.#el, this.#attr); }
      #at(i) { i = i >>> 0; if (i >= this.#read().length) throw dom(`The index provided (${i}) is greater than or equal to the maximum bound (${this.#items.length}).`, 'IndexSizeError'); return i; }
      get length() { return this.#read().length; }
      get numberOfItems() { return this.#read().length; }
      clear() { this.#read(); this.#items = []; this.#save(); }
      initialize(v) { this.#read(); v = this.#own(v); this.#items = [v]; this.#save(); return v; }
      getItem(i) { i = this.#at(i); return this.#items[i]; }
      insertItemBefore(v, i) { this.#read(); v = this.#own(v); this.#items.splice(Math.min(i >>> 0, this.#items.length), 0, v); this.#save(); return v; }
      replaceItem(v, i) { i = this.#at(i); v = this.#own(v); this.#items[i] = v; this.#save(); return v; }
      removeItem(i) { i = this.#at(i); const [v] = this.#items.splice(i, 1); this.#save(); return v; }
      appendItem(v) { this.#read(); v = this.#own(v); this.#items.push(v); this.#save(); return v; }
      [Symbol.iterator]() { return this.#read()[Symbol.iterator](); }
    });
    return C;
  };
  const SVGNumberList = listClass('SVGNumberList', SVGNumber, { read: floats, wrap: (v, f) => new SVGNumber(KEY, v, f), adopt: (v, f) => new SVGNumber(KEY, v.value, f), text: (v) => str(v.value) });
  const dirOf = (attr) => /y$/i.test(attr) ? 1 : 0;
  const SVGLengthList = listClass('SVGLengthList', SVGLength, {
    read: (s) => s.split(/[\s,]+/).filter(Boolean).map(readLength).filter(Boolean),
    wrap: (v, f, el, attr) => freeLength(el, dirOf(attr), v, f),
    adopt: (v, f, el, attr) => freeLength(el, dirOf(attr), [v.valueInSpecifiedUnits, v.unitType], f), text: (v) => v.valueAsString });
  const livePoint = (x, y, changed) => {
    const p = new gl.DOMPoint(x, y);
    const proto = gl.DOMPoint.prototype;
    for (const k of ['x', 'y']) {
      const d = Object.getOwnPropertyDescriptor(proto, k);
      Object.defineProperty(p, k, { get: () => d.get.call(p), set: (v) => { d.set.call(p, v); changed(); }, configurable: true });
    }
    return p;
  };
  const SVGPointList = listClass('SVGPointList', gl.DOMPoint, {
    read: (s) => { const n = floats(s), o = []; for (let i = 0; i + 1 < n.length; i += 2) o.push([n[i], n[i + 1]]); return o; },
    wrap: (v, f) => livePoint(v[0], v[1], f), adopt: (v, f) => livePoint(v.x, v.y, f), text: (p) => `${str(p.x)} ${str(p.y)}` });
  const SVGStringList = listClass('SVGStringList', String, { read: (s) => s.split(/[\s,]+/).filter(Boolean), wrap: (v) => v, adopt: String, text: (v) => v });
  const SVGTransformList = listClass('SVGTransformList', SVGTransform, {
    read: readTransforms, wrap: ([t, a], f) => new SVGTransform(KEY, t, a, f), adopt: (v, f) => { ownTransform(v, f); return v; }, text: transformText });
  const fromMatrix = (m) => { const t = new SVGTransform(KEY); t.setMatrix(m || {}); return t; };
  Object.assign(SVGTransformList.prototype, {
    createSVGTransformFromMatrix: fromMatrix,
    consolidate() {
      if (!this.numberOfItems) return null;
      let m = new gl.DOMMatrix();
      for (const t of this) m = m.multiply(t.matrix);
      return this.initialize(fromMatrix(m));
    },
  });

  // ---- 属性 → IDL ----
  const P = (name) => gl[name].prototype;
  const each = (table, make) => { for (const name in table) for (const a of table[name]) { const [prop, ...rest] = [].concat(a); Object.defineProperty(P(name), prop, { get() { return same(this, prop, () => make(this, prop, ...rest)); }, enumerable: true, configurable: true }); } };
  const dirs = (p) => /^(?:x|cx|fx|rx|width|x1|x2|dx|refX|markerWidth)$/.test(p) ? 0 : /^(?:y|cy|fy|ry|height|y1|y2|dy|refY|markerHeight)$/.test(p) ? 1 : 2;
  const XYWH = ['x', 'y', 'width', 'height'];
  each({
    SVGSVGElement: ['x', 'y', ['width', '100%'], ['height', '100%']],
    SVGUseElement: XYWH, SVGImageElement: XYWH, SVGForeignObjectElement: XYWH, SVGPatternElement: XYWH, SVGRectElement: [...XYWH, 'rx', 'ry'],
    SVGMaskElement: [['x', '-10%'], ['y', '-10%'], ['width', '120%'], ['height', '120%']], SVGFilterElement: [['x', '-10%'], ['y', '-10%'], ['width', '120%'], ['height', '120%']],
    SVGCircleElement: ['cx', 'cy', 'r'], SVGEllipseElement: ['cx', 'cy', 'rx', 'ry'], SVGLineElement: ['x1', 'y1', 'x2', 'y2'],
    SVGLinearGradientElement: ['x1', 'y1', ['x2', '100%'], 'y2'],
    SVGRadialGradientElement: [['cx', '50%'], ['cy', '50%'], ['r', '50%'], ['fx', '50%'], ['fy', '50%'], 'fr'],
    SVGMarkerElement: ['refX', 'refY', ['markerWidth', '3'], ['markerHeight', '3']], SVGTextPathElement: ['startOffset'],
  }, (el, p, def) => attrLength(el, p, dirs(p), def || '0'));
  each({ SVGSVGElement: ['viewBox'], SVGSymbolElement: ['viewBox'], SVGMarkerElement: ['viewBox'], SVGPatternElement: ['viewBox'], SVGViewElement: ['viewBox'] }, (el, p) => attrRect(el, p));
  each({ SVGSVGElement: ['preserveAspectRatio'], SVGSymbolElement: ['preserveAspectRatio'], SVGMarkerElement: ['preserveAspectRatio'], SVGPatternElement: ['preserveAspectRatio'], SVGViewElement: ['preserveAspectRatio'], SVGImageElement: ['preserveAspectRatio'] },
    (el) => { const a = new SVGPreserveAspectRatio(KEY, el); return new AAspect(KEY, () => a); });
  each({ SVGGraphicsElement: ['transform'], SVGGradientElement: [['gradientTransform']], SVGPatternElement: ['patternTransform'], SVGClipPathElement: ['transform'] },
    (el, p) => { const l = new SVGTransformList(KEY, el, p); return new ATransformList(KEY, () => l); });
  each({ SVGTextPositioningElement: ['x', 'y', 'dx', 'dy'] }, (el, p) => { const l = new SVGLengthList(KEY, el, p); return new ALengthList(KEY, () => l); });
  each({ SVGTextPositioningElement: ['rotate'] }, (el, p) => { const l = new SVGNumberList(KEY, el, p); return new ANumberList(KEY, () => l); });
  each({ SVGPolylineElement: ['points', 'animatedPoints'], SVGPolygonElement: ['points', 'animatedPoints'] }, (el) => same(el, 'list', () => new SVGPointList(KEY, el, 'points')));
  each({ SVGGraphicsElement: ['requiredExtensions', 'systemLanguage'] }, (el, p) => new SVGStringList(KEY, el, p));
  each({ SVGGeometryElement: ['pathLength'], SVGStopElement: ['offset'] }, (el, p) => new ANumber(KEY, () => {
    const s = el.getAttribute(p), v = parseFloat(s);
    return Number.isFinite(v) ? Math.fround(/%\s*$/.test(s) ? v / 100 : v) : 0;
  }, (v) => el.setAttribute(p, str(num(v)))));
  const UNIT = ['', 'userSpaceOnUse', 'objectBoundingBox'], SPREAD = ['', 'pad', 'reflect', 'repeat'], ADJUST = ['', 'spacing', 'spacingAndGlyphs'];
  each({
    SVGGradientElement: [['gradientUnits', UNIT, 2], ['spreadMethod', SPREAD, 1]], SVGPatternElement: [['patternUnits', UNIT, 2], ['patternContentUnits', UNIT, 1]],
    SVGClipPathElement: [['clipPathUnits', UNIT, 1]], SVGMaskElement: [['maskUnits', UNIT, 2], ['maskContentUnits', UNIT, 1]], SVGFilterElement: [['filterUnits', UNIT, 2], ['primitiveUnits', UNIT, 1]],
    SVGMarkerElement: [['markerUnits', ['', 'userSpaceOnUse', 'strokeWidth'], 2]], SVGTextContentElement: [['lengthAdjust', ADJUST, 1]],
    SVGTextPathElement: [['method', ['', 'align', 'stretch'], 1], ['spacing', ['', 'auto', 'exact'], 2]],
  }, (el, p, names, def) => new AEnum(KEY, () => { const i = names.indexOf(el.getAttribute(p), 1); return i < 0 ? def : i; }, (v) => {
    v = v & 0xffff;
    if (v < 1 || v >= names.length) throw new TypeError(`Failed to set the 'baseVal' property on 'SVGAnimatedEnumeration': The enumeration value provided is ${v}, which is not valid.`);
    el.setAttribute(p, names[v]);
  }));
  const text = (attr) => (el) => new AString(KEY, () => el.getAttribute(attr) ?? '', (v) => el.setAttribute(attr, v));
  each({ SVGElement: ['className'] }, text('class'));
  each({ SVGAElement: ['target'] }, text('target'));
  const XLINK = 'http://www.w3.org/1999/xlink';
  const href = { SVGAElement: ['href'], SVGUseElement: ['href'], SVGImageElement: ['href'], SVGGradientElement: ['href'], SVGPatternElement: ['href'], SVGTextPathElement: ['href'], SVGScriptElement: ['href'], SVGFEImageElement: ['href'], SVGMPathElement: ['href'], SVGAnimationElement: ['href'] };
  each(href, (el) => new AString(KEY, () => el.getAttribute('href') ?? el.getAttributeNS(XLINK, 'href') ?? '', (v) => {
    if (!el.hasAttribute('href') && el.hasAttributeNS(XLINK, 'href')) el.setAttributeNS(XLINK, 'xlink:href', v); else el.setAttribute('href', v);
  }));
  const reflect = (name, map) => getters(P(name), Object.fromEntries(Object.entries(map).map(([k, a]) => [k, { get() { return this.getAttribute(a) ?? ''; }, set(v) { this.setAttribute(a, v); } }])));
  reflect('SVGAElement', { download: 'download', ping: 'ping', rel: 'rel', hreflang: 'hreflang', type: 'type' });
  reflect('SVGScriptElement', { type: 'type' });
  reflect('SVGStyleElement', { type: 'type', media: 'media', title: 'title' });

  // ---- 木 ----
  const svgParent = (el) => { let n = el.parentNode; while (n && n.nodeType === 1 && n.namespaceURI === SVGNS && !(n instanceof gl.SVGForeignObjectElement)) { if (n instanceof gl.SVGSVGElement) return n; n = n.parentNode; } return null; };
  const SVGNS = 'http://www.w3.org/2000/svg';
  getters(P('SVGElement'), { ownerSVGElement() { return svgParent(this); }, viewportElement() { return svgParent(this); } });
  getters(P('SVGGraphicsElement'), {
    nearestViewportElement() { return svgParent(this); },
    farthestViewportElement() { let last = null; for (let n = svgParent(this); n; n = svgParent(n)) last = n; return last; },
  });

  // ---- 位置と大きさ ----
  const methods = (name, o) => { for (const k of Object.keys(o)) Object.defineProperty(P(name), k, { value: o[k], writable: true, enumerable: true, configurable: true }); };
  const matrix = (g, at) => new gl.DOMMatrix(g.slice(at, at + 6));
  methods('SVGGraphicsElement', {
    getBBox() { const g = N.svgGeometry(this); return g ? new gl.DOMRect(g[0], g[1], g[2], g[3]) : new gl.DOMRect(); },
    getCTM() { const g = N.svgGeometry(this); return g ? matrix(g, 4) : null; },
    getScreenCTM() { const g = N.svgGeometry(this); return g ? matrix(g, 10) : null; },
  });
  // 図形を d の書き方にする
  const px = (el, p) => el[p].baseVal.value;
  const pathOf = (el) => {
    switch (el.localName) {
      case 'path': return el.getAttribute('d') || '';
      case 'line': return `M${px(el, 'x1')} ${px(el, 'y1')}L${px(el, 'x2')} ${px(el, 'y2')}`;
      case 'polyline': case 'polygon': { const n = floats(el.getAttribute('points') || ''); return n.length < 2 ? '' : 'M' + n.slice(0, n.length & ~1).join(' ') + (el.localName === 'polygon' ? 'Z' : ''); }
      case 'circle': case 'ellipse': {
        const cx = px(el, 'cx'), cy = px(el, 'cy');
        let rx, ry;
        if (el.localName === 'circle') rx = ry = px(el, 'r');
        else { const auto = (p) => !readLength(el.getAttribute(p)); rx = px(el, auto('rx') ? 'ry' : 'rx'); ry = px(el, auto('ry') ? 'rx' : 'ry'); }
        return rx > 0 && ry > 0 ? `M${cx + rx} ${cy}A${rx} ${ry} 0 0 1 ${cx} ${cy + ry}A${rx} ${ry} 0 0 1 ${cx - rx} ${cy}A${rx} ${ry} 0 0 1 ${cx} ${cy - ry}A${rx} ${ry} 0 0 1 ${cx + rx} ${cy}Z` : '';
      }
      case 'rect': {
        const x = px(el, 'x'), y = px(el, 'y'), w = px(el, 'width'), h = px(el, 'height');
        if (!(w > 0 && h > 0)) return '';
        const auto = (p) => !readLength(el.getAttribute(p));
        const rx = Math.min(px(el, auto('rx') ? 'ry' : 'rx'), w / 2), ry = Math.min(px(el, auto('ry') ? 'rx' : 'ry'), h / 2);
        if (!(rx > 0 && ry > 0)) return `M${x} ${y}H${x + w}V${y + h}H${x}Z`;
        const a = `A${rx} ${ry} 0 0 1 `;
        return `M${x + rx} ${y}H${x + w - rx}${a}${x + w} ${y + ry}V${y + h - ry}${a}${x + w - rx} ${y + h}H${x + rx}${a}${x} ${y + h - ry}V${y + ry}${a}${x + rx} ${y}Z`;
      }
      default: return '';
    }
  };
  const point = (p = {}) => [num(p.x ?? 0), num(p.y ?? 0)];
  methods('SVGGeometryElement', {
    getTotalLength() { return N.svgLength(pathOf(this)); },
    getPointAtLength(d) { const [x, y] = N.svgPoint(pathOf(this), num(d)); return new gl.DOMPoint(x, y); },
    isPointInFill(p) { const [x, y] = point(p); return N.svgInside(pathOf(this), gl.getComputedStyle(this).fillRule === 'evenodd', x, y); },
    isPointInStroke(p) { const [x, y] = point(p); return N.svgOnLine(pathOf(this), parseFloat(gl.getComputedStyle(this).strokeWidth) || 1, x, y); },
  });
  const chars = (el) => el.textContent.replace(/[ \t\r\n]+/g, ' ').trim();
  methods('SVGTextContentElement', {
    getNumberOfChars() { return chars(this).length; },
    getComputedTextLength() { const g = N.svgGeometry(this); return g ? g[16] : 0; },
  });
  each({ SVGTextContentElement: ['textLength'] }, (el, p) => {
    const l = new SVGLength(KEY, el, 2, () => readLength(el.getAttribute(p)) || [el.getComputedTextLength(), 1], ([v, t]) => el.setAttribute(p, str(v) + UNITS[t]));
    return new ALength(KEY, () => l);
  });
  constants(gl.SVGTextContentElement, { LENGTHADJUST_UNKNOWN: 0, LENGTHADJUST_SPACING: 1, LENGTHADJUST_SPACINGANDGLYPHS: 2 });
  constants(gl.SVGGradientElement, { SVG_SPREADMETHOD_UNKNOWN: 0, SVG_SPREADMETHOD_PAD: 1, SVG_SPREADMETHOD_REFLECT: 2, SVG_SPREADMETHOD_REPEAT: 3 });

  // ---- svg 要素 ----
  const time = new WeakMap(); // 止めた時刻
  methods('SVGSVGElement', {
    createSVGNumber: () => new SVGNumber(KEY, 0),
    createSVGLength() { return freeLength(this, 2, [0, 1]); },
    createSVGAngle: freeAngle,
    createSVGPoint: () => new gl.DOMPoint(),
    createSVGMatrix: () => new gl.DOMMatrix(),
    createSVGRect: () => new gl.DOMRect(),
    createSVGTransform: () => new SVGTransform(KEY),
    createSVGTransformFromMatrix: (m) => fromMatrix(m),
    getElementById(id) { id = String(id); for (const e of this.querySelectorAll('[id]')) if (e.id === id) return e; return null; },
    suspendRedraw: () => 1, unsuspendRedraw() {}, unsuspendRedrawAll() {}, forceRedraw() {}, deselectAll() { gl.getSelection().removeAllRanges(); },
    pauseAnimations() { if (!time.has(this)) time.set(this, this.getCurrentTime()); },
    unpauseAnimations() { time.delete(this); },
    animationsPaused() { return time.has(this); },
    getCurrentTime() { return time.get(this) ?? gl.performance.now() / 1000; },
    setCurrentTime(t) { num(t); },
  });
  getters(P('SVGSVGElement'), { currentScale: { get() { return 1; }, set(v) { num(v); } }, currentTranslate() { return same(this, 'currentTranslate', () => new gl.DOMPoint()); } });
}
