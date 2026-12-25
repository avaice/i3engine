// クリップボード: copy・cut・paste イベントと、navigator.clipboard（Clipboard API and events）
let copied = null; // この文書のスクリプトが入れた中身。text が同じ間は、ほかの形式も貼り付けに渡す

// 例外と戻り値を決めるため。書いてよいかは N.clipboardWrite が確かめ直す
const userActive = () => (N.userActivation() & 2) !== 0;

// 選んでいる所に copy・cut・paste を出す。キャンセルされたら false
function fireClipboard(type, clipboardData) {
  const active = document.activeElement;
  const at = isField(active) ? null : theSelection.focusNode;
  const target = at && at.isConnected ? (at.nodeType === ELEMENT ? at : at.parentElement) : active || document.body;
  if (!target) return true;
  return N.fire(target, N.event('ClipboardEvent', type, true, true, ['composed', true, 'clipboardData', clipboardData]));
}
// text は選んでいる字。[クリップボードに書く文字列（書かないなら null）, キャンセルされたか] を返す
function copy(cut, text) {
  const dt = new forms.kept.DataTransfer();
  if (fireClipboard(cut ? 'cut' : 'copy', dt)) {
    if (!text) return [null, false];
    if (cut && hostOf(document.activeElement)) edit('deleteByCut');
    copied = null;
    return [text, false];
  }
  if (!dt.types.length) return [null, true];
  copied = { text: dt.getData('text/plain'), items: dt.types.filter(t => t !== 'Files').map(t => [t, dt.getData(t)]) };
  return [copied.text, true];
}
// 貼り付ける。入力欄の既定の動作（呼び出し側がする）が残っていれば false
function paste(text, png) {
  const dt = new forms.kept.DataTransfer();
  for (const [type, data] of copied && copied.text === text ? copied.items : text ? [['text/plain', text]] : []) dt.setData(type, data);
  if (png) dt.items.add(new forms.kept.File([png], 'image.png', { type: 'image/png' }));
  if (!fireClipboard('paste', dt)) return true;
  if (!hostOf(document.activeElement)) return false;
  if (text) edit('insertFromPaste', text, false, dt);
  return true;
}
// document.execCommand('copy' / 'cut')。利用者の操作の中でだけ書ける
function copyCommand(cut) {
  if (!userActive()) return false;
  const el = document.activeElement;
  const field = isField(el);
  const text = field ? (el.type === 'password' ? '' : el.value.slice(el.selectionStart, el.selectionEnd)) : theSelection.toString();
  const [out, prevented] = copy(cut, text);
  if (out === null || !N.clipboardWrite(out)) return false;
  if (cut && field && !prevented) fieldCommand(el, 'delete');
  return true;
}

const denied = m => new DOMException(m, 'NotAllowedError');
const mayWrite = () => { if (!userActive() || !N.clipboardWrite) throw denied('Write permission denied.'); };
const kItems = Symbol('items'), making = Symbol('making');
class ClipboardItem {
  constructor(items, options = {}) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'ClipboardItem': 1 argument required, but only 0 present.");
    const list = Object.entries(items);
    if (!list.length) throw new TypeError("Failed to construct 'ClipboardItem': Empty dictionary argument");
    this[kItems] = { list, style: options.presentationStyle ?? 'unspecified', types: Object.freeze(list.map(([type]) => type)) };
  }
  get presentationStyle() { return this[kItems].style; }
  get types() { return this[kItems].types; }
  async getType(type) {
    const item = this[kItems].list.find(([t]) => t === String(type));
    if (!item) throw new DOMException('The type was not found', 'NotFoundError');
    const data = await item[1];
    return data instanceof Blob ? data : new Blob([data], { type: item[0] });
  }
  static supports(type) { return String(type) === 'text/plain'; }
}
class Clipboard extends EventTarget {
  constructor(t) { if (t !== making) throw new TypeError('Illegal constructor'); super(); }
  // 読み取りは、利用者に確かめる手段がないので断る（貼り付けは paste イベントで届く）
  async read() { throw denied('Read permission denied.'); }
  async readText() { throw denied('Read permission denied.'); }
  async writeText(data) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'writeText' on 'Clipboard': 1 argument required, but only 0 present.");
    data = String(data);
    mayWrite();
    if (!N.clipboardWrite(data)) throw denied('Write permission denied.');
    copied = null;
  }
  async write(data) {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'write' on 'Clipboard': 1 argument required, but only 0 present.");
    const items = Array.from(data);
    if (!items.every(item => item instanceof ClipboardItem)) throw new TypeError("Failed to execute 'write' on 'Clipboard': Failed to convert value to 'ClipboardItem'.");
    mayWrite();
    if (items.length > 1) throw denied('Support for multiple ClipboardItems is not implemented.');
    const bad = items.flatMap(item => item.types).find(type => type !== 'text/plain' && type !== 'text/html');
    if (bad !== undefined) throw denied(`Type ${bad} not supported on write.`);
    const list = [];
    for (const type of items.length ? items[0].types : []) list.push([type, await (await items[0].getType(type)).text()]);
    const text = (list.find(([type]) => type === 'text/plain') || ['', ''])[1];
    if (!N.clipboardWrite(text)) throw denied('Write permission denied.');
    copied = { text, items: list };
  }
}
// [SecureContext]: 文書の URL が決まったときに、安全な文脈なら足す
function exposeClipboard() {
  if (!gl.isSecureContext || 'clipboard' in Navigator.prototype) return;
  const clipboard = new Clipboard(making);
  for (const [name, type] of Object.entries({ Clipboard, ClipboardItem })) {
    Object.defineProperty(type.prototype, Symbol.toStringTag, { value: name, configurable: true });
    defG(name, type);
  }
  Object.defineProperty(Navigator.prototype, 'clipboard', { get() { return clipboard; }, enumerable: true, configurable: true });
}
