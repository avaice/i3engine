// MessageChannel / MessagePort / window.postMessage / BroadcastChannel（どれも 1 通を 1 つのタスクで配る）
const task = (f) => setTimeout(f, 0);
const kPort = Symbol('port');
function transferList(who, t) {
  if (t === undefined || t === null) return [];
  if (typeof t !== 'object') throw new TypeError(`Failed to execute 'postMessage' on '${who}': The provided value cannot be converted to a sequence.`);
  // StructuredSerializeOptions（{ transfer }）
  if (typeof t[Symbol.iterator] !== 'function') return transferList(who, t.transfer);
  return [...t];
}
function msgEvent(data, origin, source, ports) {
  return new MessageEvent('message', { data, origin, source, ports });
}
class MessagePort extends EventTarget {
  constructor(t) { if (t !== tok) illegal(); super(); this[kPort] = { other: null, started: false, closed: false, q: [] }; }
  postMessage(message, transfer = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'MessagePort': 1 argument required, but only 0 present.");
    const p = this[kPort];
    const tl = transferList('MessagePort', transfer);
    if (tl.indexOf(this) >= 0) throw dom("Failed to execute 'postMessage' on 'MessagePort': Port at index 0 contains the source port.", 'DataCloneError');
    const data = cloneT(message, tl, "postMessage' on 'MessagePort");
    const o = p.other;
    if (p.far && !p.closed) return void N.framePost(p.far.to, packValue(data, p.far.to, tl.filter((x) => x instanceof MessagePort)), '', '*', p.far.id);
    if (!o || p.closed) return;
    portEnqueue(o, data, tl.filter((x) => x instanceof MessagePort));
  }
  start() {
    const p = this[kPort];
    if (p.started) return;
    p.started = true;
    for (let i = 0; i < p.q.length; i++) task(() => portDeliver(this));
  }
  close() {
    const p = this[kPort];
    p.closed = true;
    if (p.other) { p.other[kPort].other = null; p.other = null; }
    if (p.far) { farPorts.delete(p.far.id); p.far = null; }
  }
}
function portEnqueue(port, data, ports) {
  const p = port[kPort];
  p.q.push([data, ports]);
  if (p.started) task(() => portDeliver(port));
}
function portDeliver(port) {
  const p = port[kPort];
  if (p.closed || !p.q.length) return;
  const [data, ports] = p.q.shift();
  if (p.relay) return p.relay.postMessage(data, ports);
  port.dispatchEvent(msgEvent(data, '', null, ports));
}
onProps(MessagePort.prototype, ['message', 'messageerror']);
{
  // onmessage を設定すると start() したことになる
  const d = Object.getOwnPropertyDescriptor(MessagePort.prototype, 'onmessage');
  Object.defineProperty(MessagePort.prototype, 'onmessage', { get: d.get, set(f) { d.set.call(this, f); this.start(); }, enumerable: true, configurable: true });
}
Object.defineProperty(MessagePort.prototype, Symbol.toStringTag, { value: 'MessagePort', configurable: true });
const kChan = Symbol('chan');
class MessageChannel {
  constructor() {
    const a = new MessagePort(tok), b = new MessagePort(tok);
    a[kPort].other = b; b[kPort].other = a;
    this[kChan] = [a, b];
  }
  get port1() { return this[kChan][0]; }
  get port2() { return this[kChan][1]; }
}
Object.defineProperty(MessageChannel.prototype, Symbol.toStringTag, { value: 'MessageChannel', configurable: true });
defG('MessagePort', MessagePort);
defG('MessageChannel', MessageChannel);

// window.postMessage(message, targetOrigin, transfer) / (message, { targetOrigin, transfer })
defG('postMessage', function postMessage(message, targetOrigin = undefined, transfer = undefined) {
  // 出どころが同じ別のフレームから呼ばれたら、そのフレームから出す
  const by = N.caller();
  const source = by === undefined ? window : N.postFrom(by, arguments);
  if (source === true) return;
  if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present.");
  let target = '/', tl = [];
  if (typeof targetOrigin === 'object' && targetOrigin !== null) {
    if (targetOrigin.targetOrigin !== undefined) target = String(targetOrigin.targetOrigin);
    tl = transferList('Window', targetOrigin.transfer);
  } else {
    if (targetOrigin !== undefined) target = String(targetOrigin);
    tl = transferList('Window', transfer);
  }
  const myOrigin = N.origin();
  if (target !== '*' && target !== '/') {
    const h = N.urlParse(target);
    if (h === undefined) throw dom(`Failed to execute 'postMessage' on 'Window': Invalid target origin '${target}' in a call to 'postMessage'.`, 'SyntaxError');
    const o = N.urlParts(h)[9];
    if (o !== myOrigin) {
      console.error(`Failed to execute 'postMessage' on 'DOMWindow': The target origin provided ('${target}') does not match the recipient window's origin ('${myOrigin}').`);
      return;
    }
  }
  const data = cloneT(message, tl, "postMessage' on 'Window");
  const ports = tl.filter((x) => x instanceof MessagePort);
  task(() => window.dispatchEvent(msgEvent(data, myOrigin, source, ports)));
});

// ---- BroadcastChannel（同じページの中だけ） ----
const kBC = Symbol('bc');
const bcOpen = [];
class BroadcastChannel extends EventTarget {
  constructor(name) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'BroadcastChannel': 1 argument required, but only 0 present.");
    super();
    this[kBC] = { name: String(name), closed: false };
    bcOpen.push(this);
  }
  get name() { return this[kBC].name; }
  postMessage(message) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'BroadcastChannel': 1 argument required, but only 0 present.");
    const s = this[kBC];
    if (s.closed) throw dom("Failed to execute 'postMessage' on 'BroadcastChannel': Channel is closed", 'InvalidStateError');
    const data = cloneT(message, undefined, "postMessage' on 'BroadcastChannel");
    const origin = N.origin();
    for (const c of bcOpen) {
      if (c === this || c[kBC].name !== s.name) continue;
      task(() => { if (!c[kBC].closed) c.dispatchEvent(msgEvent(sclone(data, new Map()), origin, null, [])); });
    }
  }
  close() {
    const s = this[kBC];
    if (s.closed) return;
    s.closed = true;
    const i = bcOpen.indexOf(this);
    if (i >= 0) bcOpen.splice(i, 1);
  }
}
onProps(BroadcastChannel.prototype, ['message', 'messageerror']);
Object.defineProperty(BroadcastChannel.prototype, Symbol.toStringTag, { value: 'BroadcastChannel', configurable: true });
defG('BroadcastChannel', BroadcastChannel);
