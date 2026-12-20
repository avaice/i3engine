// TextEncoder / TextDecoder
class TextEncoder {
  get encoding() { return 'utf-8'; }
  encode(input = '') { return N.utf8enc(input); }
  encodeInto(src, dst) {
    if (arguments.length < 2) throw new TypeError("Failed to execute 'encodeInto' on 'TextEncoder': 2 arguments required, but only " + arguments.length + ' present.');
    if (!(dst instanceof Uint8Array)) throw new TypeError("Failed to execute 'encodeInto' on 'TextEncoder': parameter 2 is not of type 'Uint8Array'.");
    const r = N.encInto(String(src), dst);
    return { read: r[0], written: r[1] };
  }
}
Object.defineProperty(TextEncoder.prototype, Symbol.toStringTag, { value: 'TextEncoder', configurable: true });

// ラベル → 変換できる文字コードの名前（なければ null）
function encName(label) {
  const e = N.encLabel(String(label));
  return e === null || e[1] < 0 ? null : e[0].toLowerCase();
}
const kDec = Symbol('dec');
class TextDecoder {
  constructor(label = 'utf-8', options = undefined) {
    label = String(label);
    const e = N.encLabel(label);
    if (e === null || e[0] === 'replacement') throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${label}') is invalid.`);
    // 仕様にあるが変換表を持たない文字コード
    if (e[1] < 0) throw new RangeError(`Failed to construct 'TextDecoder': The encoding '${e[0]}' is not supported.`);
    const o = options || {};
    this[kDec] = { name: e[0].toLowerCase(), kind: e[1], fatal: !!o.fatal, ignoreBOM: !!o.ignoreBOM, pend: [], bomDone: false };
  }
  get encoding() { return this[kDec].name; }
  get fatal() { return this[kDec].fatal; }
  get ignoreBOM() { return this[kDec].ignoreBOM; }
  decode(input = undefined, options = undefined) {
    const d = this[kDec];
    const stream = !!(options && options.stream);
    if (input !== undefined && !isBuf(input)) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.");
    let s;
    try { s = N.dec(d.kind, input, d.fatal, stream, d.pend); }
    catch (e) { d.pend.length = 0; d.bomDone = false; throw e; }
    if (!d.bomDone && s.length > 0) {
      if (!d.ignoreBOM && (d.kind <= 1 || d.kind === 3) && s.charCodeAt(0) === 0xFEFF) s = s.slice(1);
      d.bomDone = true;
    }
    if (!stream) { d.bomDone = false; d.pend.length = 0; }
    return s;
  }
}
Object.defineProperty(TextDecoder.prototype, Symbol.toStringTag, { value: 'TextDecoder', configurable: true });
defG('TextEncoder', TextEncoder);
defG('TextDecoder', TextDecoder);
