// 共通の補助
const defG = (name, v) => Object.defineProperty(globalThis, name, { value: v, writable: true, configurable: true, enumerable: false });
const kH = Symbol('handlers');
const gl = globalThis;

// DOMException（まだなければ）
if (typeof gl.DOMException !== 'function') {
  const CODES = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10, InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
  class DOMException extends Error {
    #name; #code;
    constructor(message = '', name = 'Error') {
      super(String(message));
      this.#name = String(name);
      this.#code = CODES[this.#name] || 0;
    }
    get name() { return this.#name; }
    get code() { return this.#code; }
  }
  Object.defineProperty(DOMException.prototype, Symbol.toStringTag, { value: 'DOMException', configurable: true });
  const consts = { INDEX_SIZE_ERR: 1, DOMSTRING_SIZE_ERR: 2, HIERARCHY_REQUEST_ERR: 3, WRONG_DOCUMENT_ERR: 4, INVALID_CHARACTER_ERR: 5, NO_DATA_ALLOWED_ERR: 6, NO_MODIFICATION_ALLOWED_ERR: 7, NOT_FOUND_ERR: 8, NOT_SUPPORTED_ERR: 9, INUSE_ATTRIBUTE_ERR: 10, INVALID_STATE_ERR: 11, SYNTAX_ERR: 12, INVALID_MODIFICATION_ERR: 13, NAMESPACE_ERR: 14, INVALID_ACCESS_ERR: 15, VALIDATION_ERR: 16, TYPE_MISMATCH_ERR: 17, SECURITY_ERR: 18, NETWORK_ERR: 19, ABORT_ERR: 20, URL_MISMATCH_ERR: 21, QUOTA_EXCEEDED_ERR: 22, TIMEOUT_ERR: 23, INVALID_NODE_TYPE_ERR: 24, DATA_CLONE_ERR: 25 };
  for (const k in consts) {
    Object.defineProperty(DOMException, k, { value: consts[k], enumerable: true });
    Object.defineProperty(DOMException.prototype, k, { value: consts[k], enumerable: true });
  }
  defG('DOMException', DOMException);
}
// QuotaExceededError（DOMException の派生）
if (typeof gl.QuotaExceededError !== 'function') {
  class QuotaExceededError extends DOMException {
    #quota = null; #requested = null;
    constructor(message = '', options = undefined) {
      super(message, 'QuotaExceededError');
      if (options !== undefined && options !== null && typeof options !== 'object' && typeof options !== 'function') throw new TypeError("Failed to construct 'QuotaExceededError': The provided value is not of type 'QuotaExceededErrorOptions'.");
      const q = options ? options.quota : undefined, r = options ? options.requested : undefined;
      let qv = null, rv = null;
      if (q !== undefined) { qv = Number(q); if (!(qv >= 0) || qv === Infinity) throw new TypeError("Failed to construct 'QuotaExceededError': Failed to read the 'quota' property from 'QuotaExceededErrorOptions': The provided double value is non-finite or negative."); }
      if (r !== undefined) { rv = Number(r); if (!(rv >= 0) || rv === Infinity) throw new TypeError("Failed to construct 'QuotaExceededError': Failed to read the 'requested' property from 'QuotaExceededErrorOptions': The provided double value is non-finite or negative."); }
      if (qv !== null && rv !== null && rv < qv) throw new RangeError("Failed to construct 'QuotaExceededError': quota is greater than requested.");
      this.#quota = qv; this.#requested = rv;
    }
    get quota() { return this.#quota; }
    get requested() { return this.#requested; }
  }
  Object.defineProperty(QuotaExceededError.prototype, Symbol.toStringTag, { value: 'QuotaExceededError', configurable: true });
  defG('QuotaExceededError', QuotaExceededError);
}
const dom = (msg, name) => name === 'QuotaExceededError' ? new QuotaExceededError(msg) : new DOMException(msg, name);

// on* ハンドラ（EventTarget のリスナーとして 1 つだけ持つ）
function onProps(proto, names) {
  for (const n of names) {
    Object.defineProperty(proto, 'on' + n, {
      enumerable: true, configurable: true,
      get() { const h = this[kH]; return h && h[n] ? h[n].f : null; },
      set(f) {
        const h = this[kH] || (this[kH] = {});
        let e = h[n];
        if (!e) {
          const self = this;
          e = h[n] = { f: null, w: (ev) => { const g = e.f; if (typeof g === 'function') g.call(self, ev); else if (g && typeof g.handleEvent === 'function') g.handleEvent(ev); } };
          this.addEventListener(n, e.w);
        }
        e.f = (typeof f === 'function' || (typeof f === 'object' && f !== null)) ? f : null;
      },
    });
  }
}
const fire = (t, type, init) => t.dispatchEvent(new Event(type, init));
const firePE = (t, type, loaded, total) => t.dispatchEvent(new ProgressEvent(type, { lengthComputable: total > 0, loaded, total }));
const illegal = () => { throw new TypeError('Illegal constructor'); };
const toTag = (o) => Object.prototype.toString.call(o).slice(8, -1);
const isBuf = (v) => v instanceof ArrayBuffer || ArrayBuffer.isView(v);
const u8of = (v) => v instanceof ArrayBuffer ? new Uint8Array(v) : new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
function concatU8(list) {
  if (list.length === 1) return list[0];
  let n = 0;
  for (const c of list) n += c.length;
  const r = new Uint8Array(n);
  let o = 0;
  for (const c of list) { r.set(c, o); o += c.length; }
  return r;
}
