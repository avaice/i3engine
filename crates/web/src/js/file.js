// FileReader（読み終わりはタスクで知らせる）
const kFR = Symbol('fr');
class FileReader extends EventTarget {
  constructor() { super(); this[kFR] = { state: 0, result: null, error: null, gen: 0 }; }
  get readyState() { return this[kFR].state; }
  get result() { return this[kFR].result; }
  get error() { return this[kFR].error; }
  readAsArrayBuffer(blob) { frRead(this, 'readAsArrayBuffer', blob, (u) => u.slice().buffer, arguments.length); }
  readAsBinaryString(blob) { frRead(this, 'readAsBinaryString', blob, (u) => N.latin1(u), arguments.length); }
  readAsText(blob, encoding = undefined) {
    frRead(this, 'readAsText', blob, (u) => {
      const mk = (l) => { try { return new TextDecoder(l); } catch (e) { return null; } };
      let d = encoding !== undefined && encoding !== null ? mk(String(encoding)) : null;
      if (!d && blob.type) {
        const m = /;\s*charset\s*=\s*(?:"([^"]*)"|([^;\s]*))/i.exec(blob.type);
        if (m) d = mk(m[1] !== undefined ? m[1] : m[2]);
      }
      // BOM があればそちらを優先
      if (u.length >= 3 && u[0] === 0xef && u[1] === 0xbb && u[2] === 0xbf) d = mk('utf-8');
      else if (u.length >= 2 && u[0] === 0xff && u[1] === 0xfe) d = mk('utf-16le');
      else if (u.length >= 2 && u[0] === 0xfe && u[1] === 0xff) d = mk('utf-16be');
      return (d || mk('utf-8')).decode(u);
    }, arguments.length);
  }
  readAsDataURL(blob) { frRead(this, 'readAsDataURL', blob, (u) => 'data:' + (blob.type || 'application/octet-stream') + ';base64,' + N.b64enc(u), arguments.length); }
  abort() {
    const r = this[kFR];
    if (r.state !== 1) { r.result = null; return; }
    r.state = 2; r.result = null; r.gen++;
    firePE(this, 'abort', 0, 0);
    if (r.state !== 1) firePE(this, 'loadend', 0, 0);
  }
}
function frRead(fr, fn, blob, pack, argc) {
  if (argc < 1) throw new TypeError(`Failed to execute '${fn}' on 'FileReader': 1 argument required, but only 0 present.`);
  if (!(blob instanceof Blob)) throw new TypeError(`Failed to execute '${fn}' on 'FileReader': parameter 1 is not of type 'Blob'.`);
  const r = fr[kFR];
  if (r.state === 1) throw dom(`Failed to execute '${fn}' on 'FileReader': The object is already busy reading Blobs.`, 'InvalidStateError');
  r.state = 1; r.result = null; r.error = null;
  const g = ++r.gen;
  const u = blob[kBytes], n = u.length;
  setTimeout(() => { if (r.gen === g) firePE(fr, 'loadstart', 0, n); }, 0);
  if (n) setTimeout(() => { if (r.gen === g) firePE(fr, 'progress', n, n); }, 0);
  setTimeout(() => {
    if (r.gen !== g) return;
    r.state = 2;
    let ok = true;
    try { r.result = pack(u); } catch (e) { ok = false; r.error = e; firePE(fr, 'error', 0, n); }
    if (ok) firePE(fr, 'load', n, n);
    // loadend は別のタスク（UA が発火するので、間にマイクロタスクが走る）
    setTimeout(() => { if (r.gen === g && r.state !== 1) firePE(fr, 'loadend', ok ? n : 0, n); }, 0);
  }, 0);
}
onProps(FileReader.prototype, ['loadstart', 'progress', 'load', 'abort', 'error', 'loadend']);
for (const c of [FileReader, FileReader.prototype]) {
  [['EMPTY', 0], ['LOADING', 1], ['DONE', 2]].forEach(([k, v]) => Object.defineProperty(c, k, { value: v, enumerable: true }));
}
Object.defineProperty(FileReader.prototype, Symbol.toStringTag, { value: 'FileReader', configurable: true });
defG('FileReader', FileReader);
