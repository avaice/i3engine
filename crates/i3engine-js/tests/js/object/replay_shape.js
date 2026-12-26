// 属性やプロトタイプを変えても、並び・値・IC の結果が正しい
const print = (...a) => console.log(a.map(String).join(" "));
function desc(o, k) { const d = Object.getOwnPropertyDescriptor(o, k); return d && [d.value, !!d.get, d.writable, d.enumerable, d.configurable].join(); }

const o = { a: 1, b: 2, c: 3 };
function readB(x) { return x.b; }
for (let i = 0; i < 5; i++) readB(o);
Object.defineProperty(o, 'b', { writable: false });
o.b = 9;
print(Object.keys(o).join(), readB(o), desc(o, 'b'));
print(readB({ a: 1, b: 5, c: 3 }), desc({ a: 1, b: 5, c: 3 }, 'b'));
Object.defineProperty(o, 'b', { get() { return this.a + 10; }, set(v) { this.a = v; } });
function writeB(x, v) { x.b = v; }
for (let i = 0; i < 5; i++) writeB(o, i);
print(readB(o), o.a, desc(o, 'b'));
Object.defineProperty(o, 'b', { set: undefined });
writeB(o, 100);
print(o.a);
try { (function () { 'use strict'; o.b = 1; })(); } catch (e) { print(e.name); }
Object.defineProperty(o, 'b', { value: 7, writable: true });
writeB(o, 8);
print(readB(o), desc(o, 'b'), Object.keys(o).join());

// 列挙の可否
const e = { x: 1, y: 2, z: 3 };
Object.defineProperty(e, 'y', { enumerable: false });
print(Object.keys(e).join(), JSON.stringify(e), Object.getOwnPropertyNames(e).join());
delete e.y; e.y = 4;
print(JSON.stringify(e));

// プロトタイプの差し替え
const p1 = { m() { return 'p1'; } }, p2 = { m() { return 'p2'; }, set w(v) { this.got = v; } };
function call(x) { return x.m(); }
function setW(x, v) { x.w = v; }
const q = Object.setPrototypeOf({ a: 1, b: 2 }, p1), r = Object.setPrototypeOf({ a: 3, b: 4 }, p1);
for (let i = 0; i < 5; i++) call(q);
print(call(q), call(r));
Object.setPrototypeOf(q, p2);
print(call(q), call(r), q.a, r.b, Object.getPrototypeOf(q) === p2);
setW({ a: 1, b: 2 }, 0); setW(r, 1); setW(q, 2);
print(r.w, q.w, q.got, Object.keys(q).join(), Object.keys(r).join());
Object.setPrototypeOf(q, null);
print(typeof q.m, typeof q.toString, q.a);

// 途中のプロトタイプを替える
const top1 = { v: 1 }, top2 = { v: 2 }, mid = Object.setPrototypeOf({ n: 0 }, top1), leaf = Object.create(mid);
function getV(x) { return x.v; }
function getNone(x) { return x.none; }
for (let i = 0; i < 5; i++) { getV(leaf); getNone(leaf); }
Object.setPrototypeOf(mid, top2);
print(getV(leaf), getNone(leaf));
Object.setPrototypeOf(mid, { none: 'found' });
print(getV(leaf), getNone(leaf));

// 書き込みの表: 足せていたプロパティが、後で書き込めなくなる
function M(i) { this.a = 1; if (i & 1) this.b = 2; else this.c = 3; this.d = 4; }
for (let i = 0; i < 20; i++) new M(i);
let hit = 0;
Object.defineProperty(M.prototype, 'd', { set(v) { hit += v; }, configurable: true });
for (let i = 0; i < 4; i++) print(Object.keys(new M(i)).join());
print(hit);
Object.defineProperty(M.prototype, 'd', { set(v) { hit = -v; } });
new M(0);
print(hit);

// 関数（クラスの継承）
function Base(x) { this.x = x; } Base.st = 'st';
function Sub(x) { Base.call(this, x); }
Sub.prototype = Object.create(Base.prototype, { constructor: { value: Sub, writable: true, configurable: true } });
Object.defineProperty(Sub, 'prototype', { writable: false });
Object.setPrototypeOf(Sub, Base);
const s1 = new Sub(1);
Sub.prototype = {};
print(new Sub(2).x, new Sub(3) instanceof Base, Sub.st, Sub.name, Sub.length, desc(Sub, 'length'), desc(Sub, 'prototype') === undefined);
print(Reflect.ownKeys(Sub).join());
Object.defineProperty(Sub, 'name', { value: 'Other' });
print(Sub.name, Sub.st, typeof Sub, new Sub(4).x);
function Lazy() {}
Object.setPrototypeOf(Lazy, Base);
print(new Lazy() instanceof Lazy, Lazy.prototype.constructor === Lazy, Lazy.st);
function Lazy2() {}
Object.defineProperty(Lazy2, 'prototype', { writable: false });
print(new Lazy2() instanceof Lazy2, Lazy2.prototype.constructor === Lazy2);

// 仮引数のない関数の arguments
function noParams() { arguments[0] = 'w'; arguments.length = 1; return [arguments[0], arguments.length, arguments.callee === noParams, Object.prototype.toString.call(arguments)].join(); }
print(noParams(1, 2));
function viaEval() { return eval('arguments[1]'); }
print(viaEval(1, 2));
function inner() { return (() => arguments[0])(); }
print(inner(5));

// 凍結したもの
const f = Object.freeze(Object.setPrototypeOf({ a: 1 }, p1));
f.a = 2; f.z = 1;
print(f.a, f.z, call(f), Reflect.setPrototypeOf(f, p2));
