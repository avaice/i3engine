const wm = new WeakMap(); const k1 = {}, k2 = function () {}, k3 = {};
console.log(wm.set(k1, 1) === wm, wm.set(k2, 2) === wm, wm.set(k3, 3) === wm);
console.log(wm.get(k1), wm.get(k2), wm.get(k3), wm.get({}), wm.get(1), wm.has(k1), wm.has(1), wm.has({}));
console.log(wm.delete(k1), wm.delete(k1), wm.delete(5), wm.has(k1));
const wm2 = new WeakMap([[k1, 'a'], [k2, 'b']]); console.log(wm2.get(k1), wm2.get(k2));
const keys = []; for (let i = 0; i < 300; i++) { keys[i] = {}; wm.set(keys[i], i) }
let ok = true; for (let i = 0; i < 300; i++) if (wm.get(keys[i]) !== i) ok = false; console.log(ok);
const ws = new WeakSet([k1, k2]); console.log(ws.has(k1), ws.has({}), ws.add(k3) === ws, ws.has(k3), ws.delete(k1), ws.has(k1), ws.has(1));
const r = new WeakRef(k1); console.log(r.deref() === k1, typeof r.deref);
const reg = new FinalizationRegistry(() => {}); const tok = {};
console.log(reg.register(k1, 'held', tok), reg.unregister(tok), reg.unregister(tok), reg.unregister({}));
console.log(WeakMap.length, WeakRef.length, FinalizationRegistry.length, WeakMap.prototype.set.length, FinalizationRegistry.prototype.register.length);
class W extends WeakMap { z() { return 1 } } console.log(new W().z(), new W() instanceof WeakMap);
