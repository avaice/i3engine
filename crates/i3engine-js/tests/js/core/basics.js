function f(a, b) { return a * b }
console.log(f(6, 7));
let x = 0; for (let i = 0; i < 10; i++) { x += i } console.log(x);
const fs = []; for (let i = 0; i < 3; i++) fs.push; console.log(typeof fs);
class A { constructor(x) { this.x = x } get dbl() { return this.x * 2 } static s() { return "S" } }
class B extends A { constructor() { super(5); this.y = 1 } m() { return super.dbl + this.y } }
console.log(new B().m(), A.s(), B.s());
function* g() { let v = yield 1; yield v * 2; return 9 }
const it = g(); console.log(it.next().value, it.next(21).value, it.next().value, it.next().done);
async function af() { const v = await Promise.resolve(5); return v + 1 }
af().then(v => console.log("async", v)); console.log("sync");
const [a1, , b1 = 3, ...r1] = [1, 2, undefined, 4, 5];
const { p, q: { z }, ...rest } = { p: 1, q: { z: 2 }, m: 3, n: 4 };
console.log(a1, b1, r1.length, p, z, rest.m + rest.n);
try { null.x } catch (e) { console.log(e instanceof TypeError, e.message) }
class C { #p = 3; static #s = 4; get p() { return this.#p } static s() { return C.#s } #m() { return 5 } m() { return this.#m() } }
console.log(new C().p, C.s(), new C().m());
const fact = function fa(n) { return n <= 1 ? 1 : n * fa(n - 1) }; console.log(fact(10), fact.name, fact.length);
