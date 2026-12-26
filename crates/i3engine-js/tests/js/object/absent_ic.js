// 無いプロパティを読む所で、後から現れたプロパティが見える
const read = (o) => o.p;
const keyed = (o, k) => o[k];
class A {}
class B extends A {}
class C extends B {}
const all = () => [{}, Object.create(null), new A(), new B(), new C(), function () {}, [], Object.create({ q: 1 })];
const show = (list) => console.log(list.map(read).join(), list.map((o) => keyed(o, "p")).join(), list.map((o) => keyed(o, "q")).join());
for (let i = 0; i < 3; i++) show(all());
const old = all();
for (const [o, v] of [[B.prototype, 1], [A.prototype, 2], [Object.prototype, 3], [Function.prototype, 4]]) {
  o.p = v;
  show(old);
  show(all());
}
for (const o of [B.prototype, A.prototype, Object.prototype, Function.prototype]) {
  delete o.p;
  show(old);
}
Object.setPrototypeOf(A.prototype, { get p() { return this instanceof B ? "b" : "a"; } });
show(old);
Object.setPrototypeOf(B.prototype, null);
show(old);
Object.setPrototypeOf(old[0], new Proxy({}, { get: (t, k) => "proxy " + String(k) }));
show(old);
// 同じ場所でいろいろなキー
const o = { a: 1, get b() { return this.a + 1; }, 3: "three" };
for (let i = 0; i < 3; i++) console.log(["a", "b", "c", 3, "3", "toString", Symbol.iterator].map((k) => typeof keyed(o, k)).join());
// 添字は形に表れない
const first = ({ 0: a }) => a;
for (const x of [[], [], [1], {}, {}, { 0: 5 }, "", "ab"]) console.log(first(x), keyed(x, 0), keyed(x, "0"));
// f.call(...)
const f = function (...a) { return [typeof this, ...a].join(); };
for (let i = 0; i < 3; i++) console.log(f.call(), f.call(1), f.call("x", 2, 3), Object.prototype.hasOwnProperty.call(o, "a"));
try { ({}).call(); } catch (e) { console.log(e.name); }
try { Function.prototype.call.call({}); } catch (e) { console.log(e.name); }
try { (class {}).call({}); } catch (e) { console.log(e.name); }
console.log([...(function* () { yield this.v; }).call({ v: 5 })].join());
const d = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance);
console.log(d.writable, d.enumerable, d.configurable, d.value.name, d.value.length, Reflect.ownKeys(Function.prototype).map(String).sort().join());
