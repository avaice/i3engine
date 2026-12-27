// 長いプロトタイプの鎖の読み取りを覚えた後で、鎖の途中を変える
class A { get getter() { return 'A' + this.id; } }
class B extends A {}
class C extends B {}
class D extends C {}
class E extends D { constructor(id) { super(); this.id = id; } }
A.prototype.data = 'data';
const objects = [new E(1), Object.assign(new E(2), { x: 1 }), Object.assign(new E(3), { y: 1 })];
const read = () => {
  let out;
  for (let i = 0; i < 300; i++) out = objects.map((o) => `${o.data} ${o.getter} ${o.absent}`);
  return out.join(' / ');
};
console.log(read());
C.prototype.data = 'C';
console.log(read());
delete C.prototype.data;
Object.prototype.absent = 'found';
console.log(read());
delete Object.prototype.absent;
Object.defineProperty(B.prototype, 'getter', { get() { return 'B'; }, configurable: true });
console.log(read());
delete B.prototype.getter;
A.prototype.data = 'changed';
console.log(read());
Object.setPrototypeOf(D.prototype, { data: 'other' });
console.log(read());
Object.setPrototypeOf(D.prototype, new Proxy(C.prototype, { get: (t, k, r) => k === 'absent' ? 'proxy' : Reflect.get(t, k, r) }));
console.log(read());

// キーを計算する書き込み
const setters = { set b(v) { this.log = 'set ' + v; } };
const copy = (from, to) => { for (const k in from) to[k] = from[k]; return to; };
const from = { a: 1, b: 2, c: 3 };
let made;
for (let i = 0; i < 300; i++) made = copy(from, {});
console.log(JSON.stringify(made));
for (let i = 0; i < 300; i++) made = copy(from, Object.create(setters));
console.log(JSON.stringify(made));
Object.defineProperty(Object.prototype, 'c', { value: 'fixed', writable: false, configurable: true });
for (let i = 0; i < 300; i++) made = copy(from, {});
console.log(JSON.stringify(made), made.c);
delete Object.prototype.c;
console.log(JSON.stringify(copy(from, {})));
try { (function () { 'use strict'; copy.call(null, from, Object.freeze({ a: 0 })); for (const k in from) Object.freeze({ a: 0 })[k] = 1; })(); } catch (e) { console.log(e.name); }

// for-in の途中で消したキー
const walk = (o, drop) => { const seen = []; for (const k in o) { seen.push(k); if (drop) delete o[drop]; } return seen.join(); };
for (let i = 0; i < 300; i++) walk({ a: 1, b: 2, c: 3 });
console.log(walk({ a: 1, b: 2, c: 3 }), walk({ a: 1, b: 2, c: 3 }, 'b'), walk(null), walk(new Proxy({ p: 1 }, {})));
const broken = new Proxy({}, { ownKeys() { throw new RangeError('keys'); } });
for (let i = 0; i < 300; i++) try { walk(broken); } catch (e) { if (i === 299) console.log(e.message); }

// 大きい添字
const big = [], at = 4000000000;
const put = (k) => { big[k] = 1; const n = big.length; delete big[k]; big.length = 0; return n; };
for (let i = 0; i < 300; i++) made = put(at);
console.log(made);
