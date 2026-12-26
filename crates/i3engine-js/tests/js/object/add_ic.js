// 代入でプロパティを足すときも、後から足したプロトタイプの setter、書き込めないプロパティ、Proxy を見る
const repeat = (n, f) => { let r; for (let i = 0; i < n; i++) r = f(i); return r; };

let hit = 0;
const counter = { set(v) { hit++; }, configurable: true };
function F() { this.a = 1; this.b = 1; this.c = 1; this.d = 1; this.e = 1; this.f = 1; this.g = 1; }
repeat(50, () => new F());
Object.defineProperty(F.prototype, "a", counter);
Object.defineProperty(F.prototype, "g", counter);
console.log(Object.keys(new F()).join(), hit);

// オブジェクトの中に収まらない分
function fill(o) { o.p = 1; o.q = 2; o.r = 3; o.s = 4; o.t = 5; o.u = 6; o.v = 7; o.w = 8; o.x = 9; return o; }
console.log(JSON.stringify(repeat(50, () => fill({}))));
Object.defineProperty(Object.prototype, "w", counter);
console.log(Object.keys(fill({})).join(), hit);
// リテラルは setter を見ない
console.log(JSON.stringify(repeat(5, (i) => ({ get a() { return 1; }, b: 2, c: 3, d: 4, e: 5, w: 6, b: 9, ["i" + i]: 1 }))));
delete Object.prototype.w;

function H() { this.h = 1; }
repeat(9, () => new H());
Object.setPrototypeOf(H.prototype, { set h(v) { console.log("set", v); } });
new H();

let traps = 0;
function K() { this.k = 1; }
K.prototype = new Proxy({}, { set(t, k, v, r) { traps++; return Reflect.set(t, k, v, r); } });
repeat(9, () => new K());
console.log(traps);

// setter が自分でプロパティを作る
let sets = 0;
function L() { this.l = 1; }
L.prototype = {
  set l(v) { sets++; Object.defineProperty(this, "l", { value: v, writable: true, configurable: true, enumerable: true }); },
};
repeat(9, () => new L());
console.log(sets);

function M() { this.m = 1; }
repeat(9, () => new M());
M.prototype.m = 2;
console.log(Object.keys(repeat(9, () => new M())).join());
Object.freeze(M.prototype);
console.log(Object.keys(new M()).length);

// フィールドと派生クラス
class A { y = 1; z = 2; constructor() { this.k = 1; } }
class B extends A { m = 1; n = 2; #q = 3; constructor() { super(); this.l = 1; this.j = 1; this.h = 1; } q() { return this.#q; } }
repeat(4, () => console.log(JSON.stringify(new B()), new B().q(), JSON.stringify(new A())));

// prototype を入れ替えたあとの new
function P() { this.p = 1; }
repeat(9, () => new P());
const old = P.prototype;
P.prototype = { q: 2 };
console.log(new P().q, new P() instanceof P, Object.getPrototypeOf(new P()) === old);
P.prototype = 1;
console.log(Object.getPrototypeOf(new P()) === Object.prototype);

function* gen(a = 1) { yield a; }
gen.prototype.foo = 3;
const g = gen();
console.log(g.foo, [...g].join(), Object.getPrototypeOf(g) === gen.prototype);
gen.prototype = 1;
console.log(Object.getPrototypeOf(gen()) === Object.getPrototypeOf(Object.getPrototypeOf(g)));
async function* agen() { yield 1; }
console.log(Object.getPrototypeOf(agen()) === agen.prototype);
agen().next().then((x) => console.log(x.value, x.done));

// 辞書になっているプロトタイプの、プロトタイプを入れ替える
function D() { this.d = 1; }
delete Object.assign(D.prototype, { t: 1 }).t;
Object.setPrototypeOf(D.prototype, { set e(v) {} });
repeat(9, () => new D());
Object.setPrototypeOf(D.prototype, { set d(v) { console.log("set", v); } });
new D();
