// 専用 Worker。中のスクリプトは別の VM で動き、値は文字にして渡す（frame.js の packValue）
const workerById = new Map();
let workerSeq = 0;
const kWorker = Symbol('worker');
const workerHook = { in: null };

class Worker extends EventTarget {
  constructor(url, options = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Worker': 1 argument required, but only 0 present.");
    super();
    const h = N.urlParse(String(url), N.urlParse(curURL()));
    if (h === undefined) throw dom(`Failed to construct 'Worker': Script at '${url}' cannot be accessed from origin '${gl.origin}'.`, 'SyntaxError');
    const type = options && options.type !== undefined ? String(options.type) : 'classic';
    if (type !== 'classic' && type !== 'module') throw new TypeError(`Failed to construct 'Worker': The provided value '${type}' is not a valid enum value of type WorkerType.`);
    const name = options && options.name !== undefined ? String(options.name) : '';
    const parts = N.urlParts(h);
    const scheme = h.slice(0, h.indexOf(':') + 1);
    let source = null, refused = false;
    if (scheme === 'blob:') {
      const entry = blobURLs.get(h.replace(/#.*/s, ''));
      if (!(entry instanceof Blob)) throw dom(`Failed to construct 'Worker': Script at '${h}' cannot be accessed from origin '${gl.origin}'.`, 'SecurityError');
      source = new TextDecoder().decode(entry[kBytes]);
      refused = type === 'module' && !N.jsMime(entry.type); // モジュールは JavaScript の種類だけ
    } else if (scheme === 'data:') {
      // fetch が読む
    } else if (!parts || !N.sameOrigin(h)) {
      throw dom(`Failed to construct 'Worker': Script at '${h}' cannot be accessed from origin '${gl.origin}'.`, 'SecurityError');
    }
    const id = ++workerSeq;
    this[kWorker] = { id, closed: false };
    workerById.set(id, this);
    if (refused || !N.workerStart(id, h, type === 'module', name, source)) setTimeout(() => this.dispatchEvent(new Event('error')), 0);
  }
  postMessage(message, transfer = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Worker': 1 argument required, but only 0 present.");
    const s = this[kWorker];
    const tl = transferList('Worker', transfer);
    const data = cloneT(message, tl, "postMessage' on 'Worker");
    if (s.closed) return;
    N.workerPost(s.id, packValue(data, 1000 + s.id, tl.filter((x) => x instanceof MessagePort)));
  }
  terminate() {
    const s = this[kWorker];
    if (s.closed) return;
    s.closed = true;
    workerById.delete(s.id);
    N.workerEnd(s.id);
  }
}
onProps(Worker.prototype, ['message', 'messageerror', 'error']);
Object.defineProperty(Worker.prototype, Symbol.toStringTag, { value: 'Worker', configurable: true });

// ---- Worker の中 ----
function enterWorker(name, url, module, source) {
  const closed = { v: false };
  // ウィンドウと文書のものは持たない
  const drop = ['window', 'document', 'parent', 'top', 'frames', 'opener', 'frameElement', 'localStorage', 'sessionStorage', 'alert', 'confirm', 'prompt', 'open', 'print', 'stop', 'focus', 'blur', 'history', 'screen', 'innerWidth', 'innerHeight', 'outerWidth', 'outerHeight', 'scrollX', 'scrollY', 'pageXOffset', 'pageYOffset', 'screenX', 'screenY', 'devicePixelRatio', 'scroll', 'scrollTo', 'scrollBy', 'getComputedStyle', 'matchMedia', 'getSelection', 'visualViewport', 'customElements', 'event', 'status', 'length', 'closed', 'external', 'onload', 'ondomcontentloaded', 'speechSynthesis', 'toolbar', 'menubar', 'statusbar', 'scrollbars', 'personalbar', 'locationbar', 'Window', 'Node', 'Element', 'Document', 'DocumentFragment', 'DocumentType', 'ShadowRoot', 'Text', 'Comment', 'CDATASection', 'CharacterData', 'Attr', 'NodeList', 'HTMLCollection', 'HTMLAllCollection', 'Range', 'Selection', 'DOMParser', 'XMLSerializer', 'TreeWalker', 'NodeIterator', 'MutationObserver', 'IntersectionObserver', 'ResizeObserver', 'CustomElementRegistry', 'DOMTokenList', 'NamedNodeMap', 'StaticRange', 'AbstractRange', 'XPathResult', 'XPathEvaluator', 'XPathExpression', 'UIEvent', 'MouseEvent', 'KeyboardEvent', 'PointerEvent', 'WheelEvent', 'FocusEvent', 'InputEvent', 'TouchEvent', 'CompositionEvent', 'DragEvent'];
  for (const k of drop) { try { delete gl[k]; } catch {} }
  for (const k of Object.getOwnPropertyNames(gl)) if (/^(HTML|SVG)\w*Element$/.test(k) || /^CSS\w*(Rule|StyleSheet|StyleDeclaration)$/.test(k) || /^Document\w+$/.test(k)) { try { delete gl[k]; } catch {} }
  N.setUrl(url);
  const loc = new URL(url);
  const wl = {};
  for (const k of ['href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) Object.defineProperty(wl, k, { get() { return loc[k]; }, enumerable: true });
  Object.defineProperty(wl, 'toString', { value() { return loc.href; } });
  Object.defineProperty(wl, Symbol.toStringTag, { value: 'WorkerLocation' });
  Object.defineProperty(gl, 'location', { value: wl, writable: false, enumerable: true, configurable: true });
  Object.defineProperty(gl, 'name', { value: name, writable: true, enumerable: true, configurable: true });
  const defw = (k, v) => Object.defineProperty(gl, k, { value: v, writable: true, configurable: true, enumerable: false });
  defw('close', function close() { closed.v = true; N.workerClose(); });
  defw('postMessage', function postMessage(message, transfer = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': 1 argument required, but only 0 present.");
    const tl = transferList('DedicatedWorkerGlobalScope', transfer);
    const data = cloneT(message, tl, "postMessage' on 'DedicatedWorkerGlobalScope");
    if (!closed.v) N.workerUp(packValue(data, 1, tl.filter((x) => x instanceof MessagePort)));
  });
  defw('self', gl);
  for (const k of ['onmessage', 'onmessageerror']) { /* gl に on* があれば使う。なければ onProps で作る */ }
  if (!('onmessage' in gl)) onProps(Object.getPrototypeOf(gl) || gl, ['message', 'messageerror']);
  gl.addEventListener('error', (e) => {
    const m = e.message, f = e.filename, l = e.lineno, c = e.colno;
    setTimeout(() => { if (!e.defaultPrevented) N.workerFail(m, f, l, c); }, 0);
  });

  // importScripts は同期。先に取っておいた中身を使う
  const loaded = new Map();
  const resolveURL = (u, base) => { const h = N.urlParse(String(u), N.urlParse(base)); return h === undefined ? null : h.replace(/#.*/s, ''); };
  const http = (u) => /^https?:/i.test(u);
  const mainText = async () => {
    const r = await fetch(url, { mode: 'same-origin' });
    if (!r.ok || http(url) && !N.jsMime(r.headers.get('content-type') || '')) throw new TypeError(`Failed to fetch ${url}`);
    if (http(url)) N.cspWorker(r.headers.get('content-security-policy') || '');
    return r.text();
  };
  // 別のサイトのものは、読めない形（net.rs の seal）のまま動かす
  const importOf = async (u) => {
    const r = await fetch(u, { mode: 'no-cors', credentials: 'include', [kDest]: 'script' });
    if (r[kSealed]) return r[kSealed];
    if (!r.ok || http(u) && !N.jsMime(r.headers.get('content-type') || '')) throw new TypeError(`Failed to fetch ${u}`);
    return r.text();
  };
  const scan = async (text, base, depth) => {
    if (depth > 4) return;
    const found = [];
    for (const s of N.importsOf(text)) { const u = resolveURL(s, base); if (u && !loaded.has(u)) found.push(u); }
    await Promise.all(found.map(async (u) => {
      if (loaded.has(u)) return;
      loaded.set(u, null);
      try { const t = await importOf(u); loaded.set(u, t); await scan(t, u, depth + 1); } catch { loaded.delete(u); }
    }));
  };
  defw('importScripts', function importScripts(...urls) {
    for (const raw of urls) {
      const u = resolveURL(raw, url);
      if (u === null) throw dom(`Failed to execute 'importScripts' on 'WorkerGlobalScope': The URL '${raw}' is invalid.`, 'SyntaxError');
      const text = loaded.get(u);
      if (text === undefined || text === null) throw dom(`Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '${u}' failed to load.`, 'NetworkError');
      N.evalScript(text, u);
    }
  });

  // スクリプトが動き終わるまで、届いた知らせは取っておく
  const queue = [];
  let ready = false;
  const dispatch = (text) => {
    if (closed.v) return;
    let data, ports;
    try { [data, ports] = unpackValue(text, 1); } catch { gl.dispatchEvent(new MessageEvent('messageerror')); return; }
    gl.dispatchEvent(new MessageEvent('message', { data, origin: '', ports }));
  };
  workerHook.in = (text) => { if (ready) dispatch(text); else queue.push(text); };
  const go = () => { ready = true; for (const t of queue.splice(0)) dispatch(t); };
  const fail = (e) => { N.workerFail(`Failed to load worker script: ${e && e.message || e}`, url, 0, 0); N.workerClose(); closed.v = true; };
  (async () => {
    try {
      if (module) {
        if (source !== null) blobURLs.set(url.replace(/#.*/s, ''), new Blob([source], { type: 'text/javascript' }));
        await import(url);
        go();
        return;
      }
      const text = source !== null ? source : await mainText();
      await scan(text, url, 0);
      N.runScript(text, url);
      go();
    } catch (e) { fail(e); }
  })();
}

N.setWorkerHook((what, a, b, c, d, e) => {
  if (what === 0) { enterWorker(a, b, c, d); return; }
  if (what === 1) { if (workerHook.in) workerHook.in(a); return; }
  const w = workerById.get(a);
  if (!w) return;
  if (what === 2) {
    let data, ports;
    try { [data, ports] = unpackValue(b, 1000 + a); } catch { w.dispatchEvent(new MessageEvent('messageerror')); return; }
    w.dispatchEvent(new MessageEvent('message', { data, origin: '', ports }));
  } else if (what === 3) {
    const ev = new ErrorEvent('error', { message: b, filename: c, lineno: d, colno: e, cancelable: true });
    w.dispatchEvent(ev);
    if (!ev.defaultPrevented) console.error(b);
  }
});
if (N.hasWorkers()) defG('Worker', Worker);
