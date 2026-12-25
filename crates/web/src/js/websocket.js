// WebSocket。手順は websocket.rs、ここは見える所だけ
{
  const kWS = Symbol('ws');
  const open = new Map(); // 番号 → WebSocket（つながっている間は GC されない）
  let seq = 0;
  const CLOSE_WAIT = 10000; // 相手が close に答えるのを待つ時間
  const toURL = (url) => {
    const h = N.urlParse(url, N.urlParse(curURL()));
    const u = h === undefined ? null : new URL(h);
    if (!u) throw dom(`Failed to construct 'WebSocket': The URL '${url}' is invalid.`, 'SyntaxError');
    if (u.protocol === 'http:') u.protocol = 'ws:'; else if (u.protocol === 'https:') u.protocol = 'wss:';
    if (u.protocol !== 'ws:' && u.protocol !== 'wss:') throw dom(`Failed to construct 'WebSocket': The URL's scheme must be either 'http', 'https', 'ws', or 'wss'. '${u.protocol.slice(0, -1)}' is not allowed.`, 'SyntaxError');
    if (u.href.includes('#')) throw dom(`Failed to construct 'WebSocket': The URL contains a fragment identifier ('${u.hash.slice(1)}'). Fragment identifiers are not allowed in WebSocket URLs.`, 'SyntaxError');
    return u;
  };
  // (DOMString or sequence<DOMString> or WebSocketOptions)
  const toProtocols = (v) => {
    if (v === undefined || v === null) return [];
    if (typeof v !== 'object' && typeof v !== 'function') return [String(v)];
    if (v[Symbol.iterator] !== undefined && v[Symbol.iterator] !== null) return [...v].map(String);
    return v.protocols === undefined ? [] : typeof v.protocols === 'object' && v.protocols !== null ? [...v.protocols].map(String) : [String(v.protocols)];
  };
  class WebSocket extends EventTarget {
    constructor(url, protocols = undefined) {
      if (arguments.length === 0) throw new TypeError("Failed to construct 'WebSocket': 1 argument required, but only 0 present.");
      super();
      url = String(url);
      const list = toProtocols(protocols);
      const u = toURL(url);
      list.forEach((p, i) => {
        if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(p)) throw dom(`Failed to construct 'WebSocket': The subprotocol '${p}' is invalid.`, 'SyntaxError');
        if (list.findIndex((q) => q.toLowerCase() === p.toLowerCase()) !== i) throw dom(`Failed to construct 'WebSocket': The subprotocol '${p}' is duplicated.`, 'SyntaxError');
      });
      const id = ++seq;
      this[kWS] = { id, url: u.href, origin: u.origin, state: 0, protocol: '', type: 'blob', lost: 0, timer: 0 };
      open.set(id, this);
      if (!N.socketOpen(id, u.href, list)) task(() => closed(this, 1006, '', false, true));
    }
    get url() { return this[kWS].url; }
    get readyState() { return this[kWS].state; }
    get bufferedAmount() { const s = this[kWS]; return s.lost + N.socketBuffered(s.id); }
    get extensions() { return this[kWS], ''; }
    get protocol() { return this[kWS].protocol; }
    get binaryType() { return this[kWS].type; }
    set binaryType(v) { const s = this[kWS]; v = String(v); if (v === 'blob' || v === 'arraybuffer') s.type = v; }
    close(code = undefined, reason = undefined) {
      const s = this[kWS];
      if (code !== undefined) {
        code = Math.min(Math.max(Number(code) || 0, 0), 65535); // [Clamp] unsigned short
        const low = Math.floor(code), rest = code - low;
        code = rest > 0.5 || rest === 0.5 && low % 2 ? low + 1 : low;
        if (code !== 1000 && !(code >= 3000 && code <= 4999)) throw dom(`Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999. ${code} is neither.`, 'InvalidAccessError');
      }
      const bytes = N.utf8enc(reason === undefined ? '' : String(reason));
      if (bytes.length > 123) throw dom("Failed to execute 'close' on 'WebSocket': The close reason must not be greater than 123 UTF-8 bytes.", 'SyntaxError');
      if (s.state >= 2) return;
      s.state = 2;
      if (N.socketClose(s.id, code === undefined && bytes.length ? 1000 : code, dec8.decode(bytes))) s.timer = setTimeout(() => N.socketDrop(s.id), CLOSE_WAIT);
      else task(() => closed(this, 1006, '', false, true));
    }
    send(data) {
      const s = this[kWS];
      if (arguments.length === 0) throw new TypeError("Failed to execute 'send' on 'WebSocket': 1 argument required, but only 0 present.");
      const binary = data instanceof Blob || isBuf(data);
      const bytes = data instanceof Blob ? data[kBytes] : binary ? u8of(data) : N.utf8enc(String(data));
      if (s.state === 0) throw dom("Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.", 'InvalidStateError');
      if (!N.socketSend(s.id, bytes, !binary)) s.lost += bytes.length;
    }
  }
  for (const [k, v] of [['CONNECTING', 0], ['OPEN', 1], ['CLOSING', 2], ['CLOSED', 3]]) for (const o of [WebSocket, WebSocket.prototype]) Object.defineProperty(o, k, { value: v, enumerable: true });
  for (const k of ['url', 'readyState', 'bufferedAmount', 'extensions', 'protocol', 'binaryType', 'close', 'send']) Object.defineProperty(WebSocket.prototype, k, { enumerable: true });
  onProps(WebSocket.prototype, ['open', 'error', 'close', 'message']);
  Object.defineProperty(WebSocket.prototype, Symbol.toStringTag, { value: 'WebSocket', configurable: true });
  defG('WebSocket', WebSocket);

  function closed(ws, code, reason, wasClean, failed) {
    const s = ws[kWS];
    s.state = 3;
    open.delete(s.id);
    clearTimeout(s.timer);
    if (failed) ws.dispatchEvent(new Event('error'));
    ws.dispatchEvent(new CloseEvent('close', { wasClean, code, reason }));
  }
  const message = (ws, data) => { const s = ws[kWS]; if (s.state === 1) ws.dispatchEvent(new MessageEvent('message', { data, origin: s.origin })); };
  // kind: 0 つながった、1 文字、2 バイト列、3 終わった
  N.setSocketHook((kind, id, a, reason, clean, failed, left) => {
    const ws = open.get(id);
    if (!ws) return;
    const s = ws[kWS];
    if (kind === 0) { s.state = 1; s.protocol = a; ws.dispatchEvent(new Event('open')); }
    else if (kind === 1) message(ws, a);
    else if (kind === 2) message(ws, s.type === 'blob' ? mkBlob(a, '') : a.buffer);
    else { s.lost += left; closed(ws, a, reason, clean, failed); }
  });
}
