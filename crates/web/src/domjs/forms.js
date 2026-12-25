// フォーム: input の type ごとの値・step・制約の検証
const HI = HTMLInputElement.prototype;
const nat = (p, k) => Object.getOwnPropertyDescriptor(p, k);
const nVal = nat(HI, 'value'), nType = nat(HI, 'type');
const nValGet = nVal.get, nValSet = nVal.set, nTypeGet = nType.get, nTypeSet = nType.set;
const typeOf = el => nTypeGet.call(el);

// 値の持ち方: value / default / default/on / filename
const MODE = { hidden: 'default', submit: 'default', image: 'default', reset: 'default', button: 'default', checkbox: 'on', radio: 'on', file: 'filename' };
const modeOf = t => MODE[t] || 'value';
const TEXTUAL = ['text', 'search', 'tel', 'url', 'email', 'password'];
const NUMERIC = ['date', 'month', 'week', 'time', 'datetime-local', 'number', 'range'];

// ---- 日付・時刻 ----
const isLeap = y => (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0;
const dim = (y, m) => m === 2 ? (isLeap(y) ? 29 : 28) : (m === 4 || m === 6 || m === 9 || m === 11) ? 30 : 31;
function daysFromCivil(y, m, d) {
  y -= m <= 2 ? 1 : 0;
  const era = Math.floor(y / 400), yoe = y - era * 400;
  const doy = Math.floor((153 * (m + (m > 2 ? -3 : 9)) + 2) / 5) + d - 1;
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146097 + doe - 719468;
}
function civilFromDays(z) {
  z += 719468;
  const era = Math.floor(z / 146097), doe = z - era * 146097;
  const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36524) - Math.floor(doe / 146096)) / 365);
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
  const mp = Math.floor((5 * doy + 2) / 153);
  const d = doy - Math.floor((153 * mp + 2) / 5) + 1;
  const m = mp < 10 ? mp + 3 : mp - 9;
  return [yoe + era * 400 + (m <= 2 ? 1 : 0), m, d];
}
const DAY = 86400000;
const p2 = n => (n < 10 ? '0' : '') + n;
const pYear = y => String(y).padStart(4, '0');
const weekdayOf = days => (((days + 3) % 7) + 7) % 7; // 月曜 = 0
function weeksIn(y) {
  const wd = weekdayOf(daysFromCivil(y, 1, 1));
  return wd === 3 || (isLeap(y) && wd === 2) ? 53 : 52;
}
function week1Monday(y) {
  const j4 = daysFromCivil(y, 1, 4);
  return j4 - weekdayOf(j4);
}
function isoWeekOf(days) {
  const thu = days - weekdayOf(days) + 3;
  const y = civilFromDays(thu)[0];
  return [y, Math.floor((thu - daysFromCivil(y, 1, 1)) / 7) + 1];
}

const RE_DATE = /^(\d{4,})-(\d\d)-(\d\d)$/, RE_MONTH = /^(\d{4,})-(\d\d)$/, RE_WEEK = /^(\d{4,})-W(\d\d)$/;
const RE_TIME = /^(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/;
function parseDay(s) {
  const m = RE_DATE.exec(s);
  if (!m) return NaN;
  const y = +m[1], mo = +m[2], d = +m[3];
  if (y < 1 || mo < 1 || mo > 12 || d < 1 || d > dim(y, mo)) return NaN;
  return daysFromCivil(y, mo, d);
}
function parseTime(s) {
  const m = RE_TIME.exec(s);
  if (!m) return NaN;
  const h = +m[1], mi = +m[2], se = m[3] === undefined ? 0 : +m[3];
  if (h > 23 || mi > 59 || se > 59) return NaN;
  const ms = m[4] === undefined ? 0 : +m[4].padEnd(3, '0');
  return h * 3600000 + mi * 60000 + se * 1000 + ms;
}
const RE_FLOAT = /^-?(?:\d+|\d*\.\d+)(?:[eE][-+]?\d+)?$/;
function parseFloatStr(s) {
  if (!RE_FLOAT.test(s)) return NaN;
  const n = +s;
  return Number.isFinite(n) ? n : NaN;
}
// 文字列 → 数（その type の valueAsNumber）。不正なら NaN
function toNum(t, s) {
  switch (t) {
    case 'number': case 'range': return parseFloatStr(s);
    case 'date': { const d = parseDay(s); return d * DAY; }
    case 'month': {
      const m = RE_MONTH.exec(s);
      if (!m) return NaN;
      const y = +m[1], mo = +m[2];
      return y < 1 || mo < 1 || mo > 12 ? NaN : (y - 1970) * 12 + mo - 1;
    }
    case 'week': {
      const m = RE_WEEK.exec(s);
      if (!m) return NaN;
      const y = +m[1], w = +m[2];
      if (y < 1 || w < 1 || w > weeksIn(y)) return NaN;
      return (week1Monday(y) + (w - 1) * 7) * DAY;
    }
    case 'time': return parseTime(s);
    case 'datetime-local': {
      const i = s.search(/[T ]/);
      if (i < 0) return NaN;
      const d = parseDay(s.slice(0, i)), t2 = parseTime(s.slice(i + 1));
      return d * DAY + t2;
    }
  }
  return NaN;
}
function timeStr(ms) {
  const h = Math.floor(ms / 3600000), mi = Math.floor(ms / 60000) % 60, se = Math.floor(ms / 1000) % 60, f = ms % 1000;
  let r = p2(h) + ':' + p2(mi);
  if (se || f) { r += ':' + p2(se); if (f) r += '.' + String(f).padStart(3, '0').replace(/0+$/, ''); }
  return r;
}
// 数 → 文字列。表せなければ ''
function fromNum(t, n) {
  if (Number.isNaN(n)) return '';
  switch (t) {
    case 'number': case 'range': return String(n);
    case 'date': case 'datetime-local': case 'week': {
      if (!Number.isFinite(n) || Math.abs(n) > 8.64e15) return '';
      const days = Math.floor(n / DAY);
      if (t === 'week') {
        const [y, w] = isoWeekOf(days);
        return y < 1 ? '' : pYear(y) + '-W' + p2(w);
      }
      const [y, m, d] = civilFromDays(days);
      if (y < 1) return '';
      const ds = pYear(y) + '-' + p2(m) + '-' + p2(d);
      return t === 'date' ? ds : ds + 'T' + timeStr(Math.floor(n - days * DAY));
    }
    case 'month': {
      if (!Number.isFinite(n)) return '';
      const mo = Math.floor(n), y = 1970 + Math.floor(mo / 12);
      return y < 1 ? '' : pYear(y) + '-' + p2(((mo % 12) + 12) % 12 + 1);
    }
    case 'time': {
      if (!Number.isFinite(n)) return '';
      return timeStr((((Math.floor(n)) % DAY) + DAY) % DAY);
    }
  }
  return '';
}

// ---- 値の整形（sanitization） ----
const stripNl = s => s.replace(/[\r\n]/g, '');
const trimWs = s => s.replace(/^[ \t\n\f\r]+|[ \t\n\f\r]+$/g, '');
// ---- color ----
const p3Space = el => /^display-p3$/i.test(el.getAttribute('colorspace') || '');
const lin = c => { const a = Math.abs(c); return (c < 0 ? -1 : 1) * (a <= 0.04045 ? a / 12.92 : ((a + 0.055) / 1.055) ** 2.4); };
const enc = c => { const a = Math.abs(c); return (c < 0 ? -1 : 1) * (a <= 0.0031308 ? a * 12.92 : 1.055 * a ** (1 / 2.4) - 0.055); };
const mul = (m, v) => m.map(r => r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
const SRGB_XYZ = [[0.41239079926595934, 0.357584339383878, 0.1804807884018343], [0.21263900587151027, 0.715168678767756, 0.07219231536073371], [0.01933081871559182, 0.11919477979462598, 0.9505321522496607]];
const XYZ_P3 = [[2.4934969119414245, -0.9313836179191242, -0.40271078445071684], [-0.8294889695615749, 1.7626640603183463, 0.023624685841943577], [0.03584583024378447, -0.07617238926804182, 0.9568845240076872]];
const P3_XYZ = [[0.4865709486482162, 0.26566769316909306, 0.1982172852343625], [0.2289745640697488, 0.6917385218365064, 0.079286914093745], [0, 0.04511338185890264, 1.043944368900976]];
const XYZ_SRGB = [[3.2409699419045226, -1.537383177570094, -0.4986107602930034], [-0.9692436362808796, 1.8759675015077202, 0.04155505740717559], [0.05563007969699366, -0.20397695888897652, 1.0569715142428786]];
const srgbToP3 = c => mul(XYZ_P3, mul(SRGB_XYZ, c.map(lin))).map(enc);
const p3ToSrgb = c => mul(XYZ_SRGB, mul(P3_XYZ, c.map(lin))).map(enc);
const fmtN = n => String(+(Math.abs(n) < 5e-7 ? 0 : n).toFixed(6));
function parseColorValue(s) {
  s = trimWs(s);
  let m = /^color\(\s*(display-p3|srgb)\s+(\S+)\s+(\S+)\s+(\S+)\s*(?:\/\s*(\S+)\s*)?\)$/i.exec(s);
  if (m) {
    const comp = (x, pct) => {
      if (/^none$/i.test(x)) return 0;
      const q = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%?)$/i.exec(x);
      if (!q) return NaN;
      return q[2] ? Number(q[1]) / 100 : Number(q[1]);
    };
    const c = [comp(m[2]), comp(m[3]), comp(m[4])], a = m[5] === undefined ? 1 : Math.min(1, Math.max(0, comp(m[5])));
    return c.some(Number.isNaN) || Number.isNaN(a) ? null : { p3: m[1].toLowerCase() === 'display-p3', c, a };
  }
  const h = N.parseColor(s);
  if (!h) return null;
  return { p3: false, c: [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255), a: parseInt(h.slice(7, 9), 16) / 255 };
}
function sanitizeColor(el, s) {
  const p3 = p3Space(el), alpha = el.hasAttribute('alpha');
  const v = parseColorValue(s);
  if (!v) return p3 ? 'color(display-p3 0 0 0)' : alpha ? 'color(srgb 0 0 0)' : '#000000';
  let c = v.c;
  if (v.p3 !== p3) c = p3 ? srgbToP3(c) : p3ToSrgb(c);
  if (!p3) c = c.map(x => Math.min(1, Math.max(0, x)));
  const a = alpha ? v.a : 1;
  if (!p3 && !alpha) return '#' + c.map(x => Math.round(x * 255).toString(16).padStart(2, '0')).join('');
  return `color(${p3 ? 'display-p3' : 'srgb'} ${c.map(fmtN).join(' ')}${a === 1 ? '' : ' / ' + fmtN(a)})`;
}
function attrNum(el, name, t) {
  const v = el.getAttribute(name);
  if (v === null) return NaN;
  return toNum(t, v);
}
function sanitize(el, t, s) {
  switch (t) {
    case 'text': case 'search': case 'tel': case 'password': return stripNl(s);
    case 'url': return trimWs(stripNl(s));
    case 'email':
      s = stripNl(s);
      return el.hasAttribute('multiple') ? s.split(',').map(trimWs).join(',') : trimWs(s);
    case 'date': case 'month': case 'week': case 'time': return Number.isNaN(toNum(t, s)) ? '' : s;
    case 'datetime-local': {
      const n = toNum(t, s);
      return Number.isNaN(n) ? '' : fromNum(t, n);
    }
    case 'number': return Number.isNaN(parseFloatStr(s)) ? '' : s;
    case 'color': return sanitizeColor(el, s);
    case 'range': return sanitizeRange(el, s);
  }
  return s;
}
function sanitizeRange(el, s) {
  const min = rangeMin(el), max = rangeMax(el);
  let n = parseFloatStr(s);
  if (Number.isNaN(n)) n = max < min ? min : min + (max - min) / 2;
  const { step, base } = stepInfo(el, 'range');
  const hi = max < min ? min : max;
  if (n < min) n = min;
  if (n > hi) n = hi;
  if (step) {
    const q = (n - base) / step;
    if (!isInt(q)) {
      let r = base + Math.round(q) * step;
      if (r < min) r += step;
      if (r > hi) r -= step;
      n = r;
    }
  }
  const cur = parseFloatStr(s);
  return n === cur ? s : String(n);
}
const isInt = q => Math.abs(q - Math.round(q)) <= 1e-9 * Math.max(1, Math.abs(q));
function rangeMin(el) { const n = attrNum(el, 'min', 'range'); return Number.isNaN(n) ? 0 : n; }
function rangeMax(el) { const n = attrNum(el, 'max', 'range'); return Number.isNaN(n) ? 100 : n; }

// step の情報: { step: 許す刻み（なければ 0）, base }
const SCALE = { number: 1, range: 1, date: DAY, month: 1, week: 7 * DAY, time: 1000, 'datetime-local': 1000 };
const DEF_STEP = { number: 1, range: 1, date: 1, month: 1, week: 1, time: 60, 'datetime-local': 60 };
function stepInfo(el, t) {
  let step = DEF_STEP[t] * SCALE[t];
  const a = el.getAttribute('step');
  if (a !== null) {
    if (a.toLowerCase() === 'any') step = 0;
    else {
      const v = parseFloatStr(a);
      if (v > 0) step = v * SCALE[t];
    }
  }
  let base = t === 'week' ? -3 * DAY : 0;
  const mn = attrNum(el, 'min', t);
  if (!Number.isNaN(mn)) base = mn;
  else {
    const v = attrNum(el, 'value', t);
    if (!Number.isNaN(v)) base = v;
  }
  return { step, base };
}

// ---- type の変更 ----
const nChecked = nat(HI, 'checked'), nCheckedGet = nChecked.get, nCheckedSet = nChecked.set;
const checkedState = new WeakMap();
const lastType = new WeakMap();
function sync(el) {
  const t = typeOf(el), old = lastType.get(el);
  if (old === undefined) { lastType.set(el, t); return t; }
  if (old === t) return t;
  lastType.set(el, t);
  const om = modeOf(old), nm = modeOf(t);
  const oc = isCheckable(old), nc = isCheckable(t);
  const uv = N.userValue(el); // 利用者の値（なければ null）
  if (oc && !nc) checkedState.set(el, { v: uv === null ? el.hasAttribute('checked') : uv !== '', dirty: uv !== null });
  if (nm === 'filename') { N.clearDirty(el); return t; }
  if (om === 'value' && (nm === 'default' || nm === 'on')) {
    if (uv !== null) el.setAttribute('value', uv);
    N.clearDirty(el);
  } else if (om !== 'value' && nm === 'value') {
    N.clearDirty(el);
  }
  if (!oc && nc) {
    const saved = checkedState.get(el);
    N.clearDirty(el);
    if (saved && saved.dirty) nCheckedSet.call(el, saved.v);
  }
  if (nm === 'value') {
    const cur = nValGet.call(el);
    const s = sanitize(el, t, cur);
    if (s !== cur && N.dirty(el)) nValSet.call(el, s);
  }
  return t;
}
const isCheckable = t => t === 'checkbox' || t === 'radio';
Object.defineProperty(HI, 'type', { get() { sync(this); return nTypeGet.call(this); }, set(v) { sync(this); nTypeSet.call(this, v); sync(this); }, enumerable: true, configurable: true });
Object.defineProperty(HI, 'value', {
  get() {
    const t = sync(this), raw = nValGet.call(this);
    return modeOf(t) === 'value' ? sanitize(this, t, raw) : raw;
  },
  set(v) {
    const t = sync(this);
    if (modeOf(t) === 'value') {
      v = v === null ? '' : String(v);
      nValSet.call(this, sanitize(this, t, v));
    } else nValSet.call(this, v);
  },
  enumerable: true, configurable: true,
});

Object.defineProperty(HI, 'checked', {
  get() {
    if (isCheckable(sync(this))) return nCheckedGet.call(this);
    const st = checkedState.get(this);
    return st && st.dirty ? st.v : this.hasAttribute('checked');
  },
  set(v) {
    if (isCheckable(sync(this))) nCheckedSet.call(this, v);
    else checkedState.set(this, { v: !!v, dirty: true });
  },
  enumerable: true, configurable: true,
});

// ---- valueAsNumber / valueAsDate / stepUp / stepDown ----
const invalidState = (m) => new DOMException(m, 'InvalidStateError');
Object.defineProperty(HI, 'valueAsNumber', {
  get() {
    const t = sync(this);
    return NUMERIC.includes(t) ? toNum(t, this.value) : NaN;
  },
  set(v) {
    v = +v;
    if (!Number.isNaN(v) && !Number.isFinite(v)) throw new TypeError("Failed to set the 'valueAsNumber' property on 'HTMLInputElement': The value provided is infinite.");
    const t = sync(this);
    if (!NUMERIC.includes(t)) throw invalidState("Failed to set the 'valueAsNumber' property on 'HTMLInputElement': This input element does not support Number values.");
    this.value = fromNum(t, v);
  },
  enumerable: true, configurable: true,
});
const DATE_TYPES = ['date', 'month', 'week', 'time'];
Object.defineProperty(HI, 'valueAsDate', {
  get() {
    const t = sync(this);
    if (!DATE_TYPES.includes(t)) return null;
    let n = toNum(t, this.value);
    if (Number.isNaN(n)) return null;
    if (t === 'month') n = daysFromCivil(1970 + Math.floor(n / 12), (((n % 12) + 12) % 12) + 1, 1) * DAY;
    return new Date(n);
  },
  set(v) {
    const t = sync(this);
    if (v !== null && !(v instanceof Date)) throw new TypeError("Failed to set the 'valueAsDate' property on 'HTMLInputElement': The provided value is not a Date.");
    if (!DATE_TYPES.includes(t)) throw invalidState("Failed to set the 'valueAsDate' property on 'HTMLInputElement': This input element does not support Date values.");
    if (v === null) { this.value = ''; return; }
    const ms = v.getTime();
    if (Number.isNaN(ms)) { this.value = ''; return; }
    let n = ms;
    if (t === 'month') { const c = civilFromDays(Math.floor(ms / DAY)); n = (c[0] - 1970) * 12 + c[1] - 1; }
    this.value = fromNum(t, n);
  },
  enumerable: true, configurable: true,
});
function step(el, dir, n) {
  const t = sync(el);
  if (!NUMERIC.includes(t)) throw invalidState('This form element is not steppable.');
  const { step: st, base } = stepInfo(el, t);
  if (!st) throw invalidState('This form element does not have an allowed value step.');
  const mn = attrNum(el, 'min', t), mx = attrNum(el, 'max', t);
  const hasMin = !Number.isNaN(mn) || t === 'range', hasMax = !Number.isNaN(mx) || t === 'range';
  const lo = t === 'range' ? rangeMin(el) : mn, hi = t === 'range' ? rangeMax(el) : mx;
  if (hasMin && hasMax && lo > hi) return;
  if (hasMin && hasMax) {
    const first = base + Math.ceil((lo - base) / st - 1e-9) * st;
    if (first > hi) return;
  }
  let value = toNum(t, el.value);
  const hadValue = !Number.isNaN(value);
  if (!hadValue) value = 0;
  const before = value;
  let delta = st * n;
  if (dir < 0) delta = -delta;
  const q = (value - base) / st;
  if (!isInt(q)) value = base + (dir < 0 ? Math.floor(q) : Math.ceil(q)) * st;
  else value += delta;
  if (hasMin && value < lo) value = base + Math.ceil((lo - base) / st - 1e-9) * st;
  if (hasMax && value > hi) value = base + Math.floor((hi - base) / st + 1e-9) * st;
  if (hadValue && ((dir < 0 && value > before) || (dir > 0 && value < before))) return;
  value = +value.toPrecision(15);
  el.value = fromNum(t, value);
}
function stepArg(n) { return n === undefined ? 1 : (n | 0) === n ? n : Math.trunc(+n) || 0; }
Object.defineProperty(HI, 'alpha', { get() { return this.hasAttribute('alpha'); }, set(v) { if (v) this.setAttribute('alpha', ''); else this.removeAttribute('alpha'); }, enumerable: true, configurable: true });
Object.defineProperty(HI, 'colorSpace', {
  get() { return p3Space(this) ? 'display-p3' : 'limited-srgb'; },
  set(v) { this.setAttribute('colorspace', String(v)); },
  enumerable: true, configurable: true,
});
// ---- HTMLOptionsCollection ----
{
  const HS = HTMLSelectElement.prototype;
  const nOpts = Object.getOwnPropertyDescriptor(HS, 'options').get;
  const nLen = Object.getOwnPropertyDescriptor(HTMLCollection.prototype, 'length').get;
  const owners = new WeakMap();
  function HTMLOptionsCollection() { illegal(); }
  HTMLOptionsCollection.prototype = Object.create(HTMLCollection.prototype, { constructor: { value: HTMLOptionsCollection, writable: true, configurable: true } });
  Object.setPrototypeOf(HTMLOptionsCollection, HTMLCollection);
  Object.defineProperty(HTMLOptionsCollection.prototype, Symbol.toStringTag, { value: 'HTMLOptionsCollection', configurable: true });
  const HC = HTMLOptionsCollection.prototype;
  Object.defineProperty(HC, 'selectedIndex', { get() { return owners.get(this).selectedIndex; }, set(v) { owners.get(this).selectedIndex = v; }, enumerable: true, configurable: true });
  def(HC, 'add', function add(el, before) { owners.get(this).add(el, before); });
  def(HC, 'remove', function remove(i) { i = i >>> 0; if (i < nLen.call(this)) this[i].remove(); });
  defG('HTMLOptionsCollection', HTMLOptionsCollection);
  Object.defineProperty(HS, 'options', {
    get() {
      const c = nOpts.call(this);
      if (!owners.has(c)) { owners.set(c, this); Object.setPrototypeOf(c, HC); }
      return c;
    },
    enumerable: true, configurable: true,
  });
}
// ---- progress ----
{
  const HP = HTMLProgressElement.prototype;
  const num = (el) => {
    const a = el.getAttribute('value');
    if (a === null) return null;
    const m = /^[ \t\n\f\r]*(-?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?)/.exec(a);
    return m ? Number(m[1]) : null;
  };
  Object.defineProperty(HP, 'value', {
    get() { const n = num(this); return n === null || n <= 0 ? 0 : Math.min(n, this.max); },
    set(v) {
      v = Number(v);
      if (!Number.isFinite(v)) throw new TypeError("Failed to set the 'value' property on 'HTMLProgressElement': The provided double value is non-finite.");
      this.setAttribute('value', String(v < 0 ? 0 : v));
    },
    enumerable: true, configurable: true,
  });
  getters(HP, { position() { return num(this) === null ? -1 : this.value / this.max; } });
}
// ---- showPicker ----
function pickerChecks(el, name, mutable) {
  const fail = (m, n) => new DOMException(`Failed to execute 'showPicker' on '${name}': ${m}`, n);
  if (!mutable) throw fail('HTMLInputElement::showPicker() cannot be used on immutable controls.', 'InvalidStateError');
  try { if (window.top !== window) void window.top.document; } catch (_) { throw fail('showPicker() called from a cross-origin iframe.', 'SecurityError'); }
  if (!navigator.userActivation.isActive) throw fail('showPicker() requires a user gesture.', 'NotAllowedError');
}
def(HI, 'showPicker', function showPicker() {
  pickerChecks(this, 'HTMLInputElement', isMutable(this));
  N.consumeActivation();
});
def(HTMLSelectElement.prototype, 'showPicker', function showPicker() {
  pickerChecks(this, 'HTMLSelectElement', !isDisabled(this));
  if (this.getClientRects().length === 0) throw new DOMException("Failed to execute 'showPicker' on 'HTMLSelectElement': select is not being rendered.", 'NotSupportedError');
  N.consumeActivation();
});
def(HI, 'stepUp', function stepUp(n) { step(this, 1, stepArg(n)); });
def(HI, 'stepDown', function stepDown(n) { step(this, -1, stepArg(n)); });

// ---- 制約の検証 ----
const custom = new WeakMap();
const FLAGS = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
const kV = Symbol('validity');
class ValidityState { constructor(t, el) { if (t !== tok) illegal(); def(this, kV, el); } }
const flagsOf = el => computeFlags(el);
for (const k of FLAGS) {
  Object.defineProperty(ValidityState.prototype, k, { get() { return flagsOf(this[kV])[k]; }, enumerable: true, configurable: true });
}
Object.defineProperty(ValidityState.prototype, 'valid', { get() { const f = flagsOf(this[kV]); return !FLAGS.some(k => f[k]); }, enumerable: true, configurable: true });
tag(ValidityState, 'ValidityState');
defG('ValidityState', ValidityState);
const validities = new WeakMap();

function ancestorDisabled(el) {
  let leg = null;
  for (let p = el.parentElement; p; leg = p, p = p.parentElement) {
    if (p.localName === 'fieldset' && p.hasAttribute('disabled')) {
      let first = null;
      for (let c = p.firstElementChild; c; c = c.nextElementSibling) if (c.localName === 'legend') { first = c; break; }
      if (!(first && first === leg)) return true;
    }
  }
  return false;
}
const isDisabled = el => el.hasAttribute('disabled') && ['input', 'select', 'textarea', 'button', 'fieldset'].includes(el.localName) || ancestorDisabled(el);
const READONLY_TYPES = ['text', 'search', 'url', 'tel', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number'];
function isMutable(el) {
  if (isDisabled(el)) return false;
  if (el.localName === 'textarea') return !el.hasAttribute('readonly');
  if (el.localName === 'input') return !(READONLY_TYPES.includes(typeOf(el)) && el.hasAttribute('readonly'));
  return true;
}
function barred(el) {
  switch (el.localName) {
    case 'input': { const t = typeOf(el); if (t === 'hidden' || t === 'reset' || t === 'button') return true; break; }
    case 'button': { const t = el.type; if (t === 'reset' || t === 'button') return true; break; }
    case 'fieldset': case 'output': case 'object': return true;
  }
  if (isDisabled(el)) return true;
  if (el.localName === 'textarea' || (el.localName === 'input' && READONLY_TYPES.includes(typeOf(el)))) { if (el.hasAttribute('readonly')) return true; }
  return !!el.closest('datalist');
}

const RE_EMAIL = /^[a-zA-Z0-9.!#$%&'*+\/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/;
function radioGroup(el) {
  const name = el.getAttribute('name');
  if (!name) return [el];
  const root = el.getRootNode();
  const out = [];
  for (const o of root.querySelectorAll('input')) {
    if (typeOf(o) === 'radio' && o.getAttribute('name') === name && o.form === el.form) out.push(o);
  }
  return out;
}
function displaySize(sel) {
  if (sel.hasAttribute('multiple')) return 4;
  const s = parseInt(sel.getAttribute('size'), 10);
  return s > 0 ? s : 1;
}
function computeFlags(el) {
  const f = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false, customError: !!custom.get(el) };
  const ln = el.localName;
  if (ln === 'input') {
    const t = sync(el), v = el.value;
    const required = el.hasAttribute('required');
    if (required && isMutable(el)) {
      if (t === 'checkbox') f.valueMissing = !el.checked;
      else if (t === 'radio') f.valueMissing = !radioGroup(el).some(r => r.checked);
      else if (t === 'file') f.valueMissing = !(el.files && el.files.length);
      else if (TEXTUAL.includes(t) || NUMERIC.includes(t) || t === 'color') f.valueMissing = v === '';
    }
    if (v !== '') {
      if (t === 'email') {
        const parts = el.hasAttribute('multiple') ? v.split(',').map(trimWs) : [v];
        f.typeMismatch = !parts.every(p => RE_EMAIL.test(p));
      } else if (t === 'url') {
        try { new URL(v); } catch (e) { f.typeMismatch = true; }
      }
      if (TEXTUAL.includes(t) && el.hasAttribute('pattern')) {
        let re = null;
        try { re = new RegExp('^(?:' + el.getAttribute('pattern') + ')$', 'v'); } catch (e) { re = null; }
        if (re) {
          const parts = t === 'email' && el.hasAttribute('multiple') ? v.split(',').map(trimWs) : [v];
          f.patternMismatch = !parts.every(p => re.test(p));
        }
      }
      if (NUMERIC.includes(t)) {
        const n = toNum(t, v);
        if (!Number.isNaN(n)) {
          const mn = t === 'range' ? rangeMin(el) : attrNum(el, 'min', t);
          const mx = t === 'range' ? rangeMax(el) : attrNum(el, 'max', t);
          const hasMin = !Number.isNaN(mn), hasMax = !Number.isNaN(mx);
          const wrap = t === 'time' && hasMin && hasMax && mx < mn;
          if (wrap) { if (n < mn && n > mx) f.rangeUnderflow = f.rangeOverflow = true; }
          else {
            if (hasMin && n < mn) f.rangeUnderflow = true;
            if (hasMax && n > mx) f.rangeOverflow = true;
          }
          const { step: st, base } = stepInfo(el, t);
          if (st && !isInt((n - base) / st)) f.stepMismatch = true;
        }
      }
    }
  } else if (ln === 'textarea') {
    if (el.hasAttribute('required') && isMutable(el) && el.value === '') f.valueMissing = true;
  } else if (ln === 'select') {
    if (el.hasAttribute('required') && isMutable(el)) {
      const multi = el.hasAttribute('multiple');
      const sel = Array.from(el.options).filter(o => o.selected);
      if (sel.length === 0) f.valueMissing = true;
      else if (!multi && displaySize(el) === 1) {
        const first = el.options[0];
        const og = first && first.closest('optgroup');
        if (sel[0].value === '' && sel[0] === first && !(og && el.contains(og))) f.valueMissing = true;
      }
    }
  }
  return f;
}
const MESSAGES = {
  valueMissing: 'Please fill out this field.', typeMismatch: 'Please enter a valid value.', patternMismatch: 'Please match the requested format.',
  tooLong: 'Please shorten this text.', tooShort: 'Please lengthen this text.', rangeUnderflow: 'Value must be greater than or equal to the minimum.',
  rangeOverflow: 'Value must be less than or equal to the maximum.', stepMismatch: 'Please enter a valid value.', badInput: 'Please enter a valid value.',
};
const validityOf = el => { let v = validities.get(el); if (!v) { v = new ValidityState(tok, el); validities.set(el, v); } return v; };
const isValid = el => { const f = computeFlags(el); return !FLAGS.some(k => f[k]); };
function messageOf(el) {
  if (barred(el)) return '';
  const f = computeFlags(el);
  if (f.customError) return custom.get(el);
  for (const k of FLAGS) if (f[k]) return MESSAGES[k] || '';
  return '';
}
function fireInvalid(el) { return el.dispatchEvent(new Event('invalid', { cancelable: true })); }
function check(el) {
  if (barred(el) || isValid(el)) return true;
  fireInvalid(el);
  return false;
}
for (const C of [HTMLInputElement, HTMLSelectElement, HTMLTextAreaElement, HTMLButtonElement, HTMLOutputElement, HTMLFieldSetElement, HTMLObjectElement]) {
  getters(C.prototype, {
    validity() { return validityOf(this); },
    validationMessage() { return messageOf(this); },
    willValidate() { return !barred(this); },
  });
  def(C.prototype, 'checkValidity', function checkValidity() { return check(this); });
  def(C.prototype, 'reportValidity', function reportValidity() { return check(this); });
  def(C.prototype, 'setCustomValidity', function setCustomValidity(m) { custom.set(this, String(m)); });
}
const SUBMITTABLE = ['button', 'input', 'select', 'textarea', 'object'];
function formInvalids(form) {
  return Array.from(form.elements).filter(e => SUBMITTABLE.includes(e.localName) && !barred(e) && !isValid(e));
}
def(HTMLFormElement.prototype, 'checkValidity', function checkValidity() {
  const bad = formInvalids(this);
  for (const e of bad) fireInvalid(e);
  return bad.length === 0;
});
def(HTMLFormElement.prototype, 'reportValidity', function reportValidity() {
  const bad = formInvalids(this);
  for (const e of bad) fireInvalid(e);
  return bad.length === 0;
});

// ---- select イベント（選択が変わったら非同期に送る） ----
function selState(el) { return [el.selectionStart, el.selectionEnd, el.selectionDirection]; }
function afterSel(el, b) {
  const c = selState(el);
  if (b[0] !== c[0] || b[1] !== c[1] || b[2] !== c[2]) setTimeout(() => N.fireSimple(el, 'select'), 0);
}
for (const P of [HTMLInputElement.prototype, HTMLTextAreaElement.prototype]) {
  for (const k of ['selectionStart', 'selectionEnd', 'selectionDirection']) {
    const d = nat(P, k), set = d.set;
    d.set = { [k](v) { const b = selState(this); set.call(this, v); afterSel(this, b); } }[k];
    Object.defineProperty(P, k, d);
  }
  for (const k of ['select', 'setSelectionRange', 'setRangeText']) {
    const d = nat(P, k), f = d.value;
    const w = { [k](...a) { const b = selState(this); const r = f.apply(this, a); afterSel(this, b); return r; } }[k];
    Object.defineProperty(w, 'length', { value: f.length, configurable: true });
    d.value = w;
    Object.defineProperty(P, k, d);
  }
}

// ---- autocomplete ----
const AC_NORMAL = new Set(['name', 'honorific-prefix', 'given-name', 'additional-name', 'family-name', 'honorific-suffix', 'nickname', 'username', 'new-password', 'current-password', 'one-time-code', 'organization-title', 'organization', 'street-address', 'address-line1', 'address-line2', 'address-line3', 'address-level4', 'address-level3', 'address-level2', 'address-level1', 'country', 'country-name', 'postal-code', 'cc-name', 'cc-given-name', 'cc-additional-name', 'cc-family-name', 'cc-number', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-csc', 'cc-type', 'transaction-currency', 'transaction-amount', 'language', 'bday', 'bday-day', 'bday-month', 'bday-year', 'sex', 'url', 'photo']);
const AC_CONTACT = new Set(['tel', 'tel-country-code', 'tel-national', 'tel-area-code', 'tel-local', 'tel-local-prefix', 'tel-local-suffix', 'tel-extension', 'email', 'impp']);
function autofill(el) {
  const v = el.getAttribute('autocomplete');
  if (v === null) return '';
  const t = v.toLowerCase().split(/[ \t\n\f\r]+/).filter(x => x !== '');
  if (t.length === 0) return '';
  if (t.length === 1 && (t[0] === 'on' || t[0] === 'off')) return el.localName === 'input' && typeOf(el) === 'hidden' ? '' : t[0];
  let i = 0, end = t.length;
  if (t[end - 1] === 'webauthn') end--;
  if (end <= 0 && t.length === 1) return 'webauthn';
  if (i < end && t[i].startsWith('section-')) i++;
  if (i < end && (t[i] === 'shipping' || t[i] === 'billing')) i++;
  let contact = false;
  if (i < end && ['home', 'work', 'mobile', 'fax', 'pager'].includes(t[i])) { contact = true; i++; }
  if (end - i !== 1) return '';
  const f = t[i];
  if (!(contact ? AC_CONTACT.has(f) : AC_NORMAL.has(f) || AC_CONTACT.has(f))) return '';
  return t.join(' ');
}
for (const C of [HTMLInputElement, HTMLSelectElement, HTMLTextAreaElement]) {
  Object.defineProperty(C.prototype, 'autocomplete', { get() { return autofill(this); }, set(v) { this.setAttribute('autocomplete', v); }, enumerable: true, configurable: true });
}
Object.defineProperty(HTMLFormElement.prototype, 'autocomplete', {
  get() { const v = this.getAttribute('autocomplete'); return v !== null && v.toLowerCase() === 'off' ? 'off' : 'on'; },
  set(v) { this.setAttribute('autocomplete', v); },
  enumerable: true, configurable: true,
});

// ---- フォームの送信前の検証 ----
const submitForm = (form, submitter) => form.hasAttribute('novalidate') || (submitter && submitter.hasAttribute('formnovalidate')) || form.reportValidity();

// ---- FormData(form) と formdata イベント ----
const RTL_RE = /[֐-ࣿיִ-﷿ﹰ-﻿]/, LTR_RE = /[A-Za-zÀ-ʸͰ-֏ऀ-῿Ⰰ-﬜]/;
function autoDir(text) {
  for (const ch of text) { if (RTL_RE.test(ch)) return 'rtl'; if (LTR_RE.test(ch)) return 'ltr'; }
  return null;
}
function directionality(el) {
  for (let e = el; e; e = e.parentElement) {
    const d = (e.getAttribute('dir') || '').toLowerCase();
    if (d === 'ltr' || d === 'rtl') return d;
    if (d === 'auto') {
      const text = e === el && (e.localName === 'input' || e.localName === 'textarea') ? e.value : e.textContent;
      return autoDir(text) || 'ltr';
    }
  }
  return 'ltr';
}
const DIRNAME_TYPES = ['hidden', 'text', 'search', 'tel', 'url', 'email', 'password', 'submit'];
function entryList(form, submitter) {
  const list = [];
  for (const el of form.elements) {
    const ln = el.localName;
    if (ln !== 'input' && ln !== 'button' && ln !== 'select' && ln !== 'textarea') continue;
    if (el.closest('datalist') || isDisabled(el)) continue;
    const t = ln === 'input' ? typeOf(el) : ln === 'button' ? el.type : '';
    if (ln === 'button' && el !== submitter) continue;
    if (t === 'checkbox' || t === 'radio') { if (!el.checked) continue; }
    if (t === 'image') {
      if (el !== submitter) continue;
      const n = el.getAttribute('name');
      list.push([n ? n + '.x' : 'x', '0'], [n ? n + '.y' : 'y', '0']);
      continue;
    }
    if (t === 'submit' || t === 'reset' || t === 'button') { if (el !== submitter) continue; }
    const name = el.getAttribute('name');
    if (!name) continue;
    if (t === 'file') {
      const fs = el.files;
      if (fs && fs.length) for (const f of fs) list.push([name, f]);
      else list.push([name, new File([], '', { type: 'application/octet-stream' })]);
    } else if (ln === 'select') {
      for (const o of el.options) {
        if (o.selected && !o.disabled && !(o.parentElement && o.parentElement.localName === 'optgroup' && isDisabled(o.parentElement))) list.push([name, o.value]);
      }
    } else if (t === 'checkbox' || t === 'radio') {
      list.push([name, el.hasAttribute('value') ? el.getAttribute('value') : 'on']);
    } else if (t === 'hidden' && name.toLowerCase() === '_charset_') {
      list.push([name, 'UTF-8']);
    } else {
      list.push([name, el.value]);
    }
    const dn = el.getAttribute('dirname');
    if (dn && (ln === 'textarea' || DIRNAME_TYPES.includes(t))) list.push([dn, directionality(el)]);
  }
  return list;
}
// prelude のあとに呼ばれる（FormData が要る）
const kept = {}; // ページが差し替える前のコンストラクタ
const lateInstall = () => {
  kept.File = gl.File;
const kFD = Symbol('formData');
class FormDataEvent extends Event {
  constructor(type, init) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'FormDataEvent': 2 arguments required, but only ${arguments.length} present.`);
    super(type, init);
    if (!init || !(init.formData instanceof FormData)) throw new TypeError("Failed to construct 'FormDataEvent': Failed to read the 'formData' property from 'FormDataEventInit': Required member is undefined.");
    def(this, kFD, init.formData);
  }
  get formData() { return this[kFD]; }
}
tag(FormDataEvent, 'FormDataEvent');
defG('FormDataEvent', FormDataEvent);
const FD = FormData, constructing = new WeakSet();
const NewFormData = function FormData(form) {
  if (!new.target) throw new TypeError("Failed to construct 'FormData': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
  const fd = Reflect.construct(FD, [], new.target);
  if (form !== undefined) {
    if (!(form instanceof HTMLFormElement)) throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
    if (constructing.has(form)) throw new DOMException("Failed to construct 'FormData': The form is already being constructed.", 'InvalidStateError');
    for (const e of entryList(form, null)) fd.append(e[0], e[1]);
    constructing.add(form);
    try { form.dispatchEvent(new FormDataEvent('formdata', { bubbles: true, formData: fd })); } finally { constructing.delete(form); }
  }
  return fd;
};
NewFormData.prototype = FD.prototype;
def(FD.prototype, 'constructor', NewFormData);
defG('FormData', NewFormData);

// ---- FileList / DataTransfer / input.files ----
const kL = Symbol('list');
const setIdx = (o) => {
  const a = o[kL];
  for (let i = 0; i < a.length; i++) Object.defineProperty(o, i, { value: a[i], writable: false, enumerable: true, configurable: true });
};
const resetIdx = (o, oldLen) => {
  for (let i = 0; i < oldLen; i++) delete o[i];
  setIdx(o);
};
class FileList {
  constructor(t) { if (t !== tok) illegal(); this[kL] = []; }
  get length() { return this[kL].length; }
  item(i) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'item' on 'FileList': 1 argument required, but only 0 present.");
    return this[kL][i >>> 0] || null;
  }
}
FileList.prototype[Symbol.iterator] = Array.prototype[Symbol.iterator];
Object.defineProperty(FileList.prototype, Symbol.toStringTag, { value: 'FileList', configurable: true });
defG('FileList', FileList);
const setList = (fl, files) => { const n = fl[kL].length; fl[kL] = files; resetIdx(fl, n); };

const kE = Symbol('entry');
class DataTransferItem {
  constructor(t, e) { if (t !== tok) illegal(); this[kE] = e; }
  get kind() { return this[kE].file ? 'file' : 'string'; }
  get type() { return this[kE].type; }
  getAsFile() { return this[kE].file || null; }
  getAsString(cb) {
    if (cb === null || cb === undefined) return;
    if (typeof cb !== 'function') throw new TypeError("Failed to execute 'getAsString' on 'DataTransferItem': The callback provided as parameter 1 is not a function.");
    const e = this[kE];
    if (e.file) return;
    setTimeout(() => cb(e.data), 0);
  }
  webkitGetAsEntry() { return null; }
}
Object.defineProperty(DataTransferItem.prototype, Symbol.toStringTag, { value: 'DataTransferItem', configurable: true });
defG('DataTransferItem', DataTransferItem);

class DataTransferItemList {
  constructor(t, dt) { if (t !== tok) illegal(); this[kDT] = dt; this[kL] = []; }
  get length() { return this[kL].length; }
  add(data, type) {
    const dt = this[kDT];
    if (data instanceof File) {
      const e = { file: data, type: data.type };
      const it = new DataTransferItem(tok, e);
      this[kL].push(it); dt[kF][kL].push(data);
      setIdx1(this); setIdx1(dt[kF]);
      return it;
    }
    if (arguments.length < 2) throw new TypeError("Failed to execute 'add' on 'DataTransferItemList': parameter 1 is not of type 'File'.");
    data = String(data); type = String(type).toLowerCase();
    if (this[kL].some((i) => !i[kE].file && i[kE].type === type)) throw new DOMException("Failed to execute 'add' on 'DataTransferItemList': An item already exists for type '" + type + "'.", 'NotSupportedError');
    const it = new DataTransferItem(tok, { data, type });
    this[kL].push(it);
    setIdx1(this);
    return it;
  }
  remove(i) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'remove' on 'DataTransferItemList': 1 argument required, but only 0 present.");
    i = i >>> 0;
    const a = this[kL];
    if (i >= a.length) return;
    const n = a.length, e = a[i][kE];
    a.splice(i, 1);
    if (e.file) { const fl = this[kDT][kF], m = fl[kL].length; fl[kL].splice(fl[kL].indexOf(e.file), 1); resetIdx(fl, m); }
    resetIdx(this, n);
  }
  clear() {
    const n = this[kL].length; this[kL] = []; resetIdx(this, n);
    setList(this[kDT][kF], []);
  }
}
const setIdx1 = (o) => { for (let i = 0; i < o[kL].length; i++) if (!o.hasOwnProperty(i)) Object.defineProperty(o, i, { value: o[kL][i], writable: false, enumerable: true, configurable: true }); };
DataTransferItemList.prototype[Symbol.iterator] = Array.prototype[Symbol.iterator];
Object.defineProperty(DataTransferItemList.prototype, Symbol.toStringTag, { value: 'DataTransferItemList', configurable: true });
defG('DataTransferItemList', DataTransferItemList);

const kDT = Symbol('dt'), kF = Symbol('files'), kI = Symbol('items');
const EFFECTS = ['none', 'copy', 'copyLink', 'copyMove', 'link', 'linkMove', 'move', 'all', 'uninitialized'];
const DROPS = ['none', 'copy', 'link', 'move'];
const fmt = (f) => { f = String(f).toLowerCase(); return f === 'text' ? 'text/plain' : f === 'url' ? 'text/uri-list' : f; };
class DataTransfer {
  constructor() {
    this[kF] = new FileList(tok);
    this[kI] = new DataTransferItemList(tok, this);
    this._de = 'none'; this._ea = 'all';
  }
  get dropEffect() { return this._de; }
  set dropEffect(v) { v = String(v); if (DROPS.includes(v)) this._de = v; }
  get effectAllowed() { return this._ea; }
  set effectAllowed(v) { v = String(v); if (EFFECTS.includes(v)) this._ea = v; }
  get items() { return this[kI]; }
  get files() { return this[kF]; }
  get types() {
    const t = [];
    let files = false;
    for (const i of this[kI][kL]) { const e = i[kE]; if (e.file) files = true; else t.push(e.type); }
    if (files) t.push('Files');
    return Object.freeze(t);
  }
  getData(f) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'getData' on 'DataTransfer': 1 argument required, but only 0 present.");
    f = fmt(f);
    const i = this[kI][kL].find((i) => !i[kE].file && i[kE].type === f);
    return i ? i[kE].data : '';
  }
  setData(f, d) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'setData' on 'DataTransfer': 2 arguments required, but only " + arguments.length + " present.");
    f = fmt(f); d = String(d);
    const l = this[kI][kL], at = l.findIndex((i) => !i[kE].file && i[kE].type === f);
    if (at >= 0) l[at][kE].data = d;
    else { l.push(new DataTransferItem(tok, { data: d, type: f })); setIdx1(this[kI]); }
  }
  clearData(f) {
    const l = this[kI][kL], n = l.length;
    if (f === undefined) this[kI][kL] = l.filter((i) => i[kE].file);
    else { f = fmt(f); this[kI][kL] = l.filter((i) => i[kE].file || i[kE].type !== f); }
    resetIdx(this[kI], n);
  }
  setDragImage() {}
}
Object.defineProperty(DataTransfer.prototype, Symbol.toStringTag, { value: 'DataTransfer', configurable: true });
defG('DataTransfer', DataTransfer);
kept.DataTransfer = DataTransfer;

const inputFiles = new WeakMap();
Object.defineProperty(HI, 'files', {
  get() {
    if (sync(this) !== 'file') return null;
    let l = inputFiles.get(this);
    if (!l) inputFiles.set(this, l = new FileList(tok));
    return l;
  },
  set(v) {
    if (v !== null && !(v instanceof FileList)) throw new TypeError("Failed to set the 'files' property on 'HTMLInputElement': The provided value is not of type 'FileList'.");
    if (sync(this) === 'file' && v !== null) inputFiles.set(this, v);
  },
  enumerable: true, configurable: true,
});
const valD = Object.getOwnPropertyDescriptor(HI, 'value');
Object.defineProperty(HI, 'value', {
  get() {
    if (sync(this) === 'file') { const l = this.files[kL]; return l.length ? 'C:\\fakepath\\' + l[0].name : ''; }
    return valD.get.call(this);
  },
  set(v) {
    if (sync(this) === 'file' && (v === null ? '' : String(v)) === '') { setList(this.files, []); return; }
    valD.set.call(this, v);
  },
  enumerable: true, configurable: true,
});

};

const cloneSteps = (from, to) => {
  const st = checkedState.get(from);
  if (st) checkedState.set(to, { v: st.v, dirty: st.dirty });
};

// click がキャンセルされたとき、もうチェックできない type の input の checkedness を戻す
const restoreChecked = (el, v) => {
  sync(el);
  checkedState.set(el, { v, dirty: true });
};

return { submitForm, cloneSteps, lateInstall, restoreChecked, kept };
