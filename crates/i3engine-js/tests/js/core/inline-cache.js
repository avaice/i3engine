// 読み取りの表に載った後で、形やプロトタイプが変わっても正しい値を返す
function read(o) { return o.v; }
const make = [i => ({ a: 1, v: i }), i => ({ b: 1, v: i }), i => ({ c: 1, v: i }), i => ({ d: 1, v: i })];
let sum = 0;
for (let i = 0; i < 40; i++) sum += read(make[i % 4](i));
console.log(sum);

const p = { v: "proto" };
const objs = [Object.create(p), Object.assign(Object.create(p), { x: 1 }), Object.assign(Object.create(p), { y: 1 })];
const all = () => objs.map(read).join();
for (let i = 0; i < 5; i++) all();
console.log(all());
p.v = "changed";
console.log(all());
objs[1].v = "own";
console.log(all());
delete p.v;
console.log(all());
Object.defineProperty(p, "v", { get() { return "getter" + ("x" in this); }, configurable: true });
for (let i = 0; i < 3; i++) all();
console.log(all());

// 配列の length とほかの物の length
function len(o) { return o.length; }
const a = [1, 2, 3];
const lens = () => [a, "abcd", { length: 5 }, new Uint8Array(6), function (x, y) {}].map(len).join();
for (let i = 0; i < 4; i++) lens();
console.log(lens());
a.push(4);
console.log(lens());
a.length = 1;
console.log(lens());
Object.freeze(a);
console.log(lens());

// 文字列のメソッド
function up(s) { return s.toUpperCase(); }
for (let i = 0; i < 4; i++) up("a");
const original = String.prototype.toUpperCase;
String.prototype.toUpperCase = function () { return "replaced " + typeof this; };
console.log(up("a"));
Object.defineProperty(String.prototype, "toUpperCase", { get() { return () => "getter " + this; }, configurable: true });
console.log(up("a"));
delete String.prototype.toUpperCase;
try { up("a"); } catch (e) { console.log(e.message); }
String.prototype.toUpperCase = original;
console.log(up("a"), up({ toUpperCase: () => "own" }));

// 比較と分岐
function cmp(x, y) {
  let r = "";
  r += x < y ? 1 : 0; r += x <= y ? 1 : 0; r += x > y ? 1 : 0; r += x >= y ? 1 : 0;
  r += x == y ? 1 : 0; r += x != y ? 1 : 0; r += x === y ? 1 : 0; r += x !== y ? 1 : 0;
  r += x < y || x === y ? 1 : 0; r += (x < y) + 0;
  return r;
}
for (const [x, y] of [[1, 2], [2, 1], [1, 1], [0.5, 1.5], [NaN, 1], [1, NaN], [0, -0], ["a", "b"], ["2", 10], [null, 0], [1n, 2]]) console.log(cmp(x, y));

// 演算の境目
function arith(x, y) { return [x - y, x * y, x / y, x % y, x & y, x | y, x ^ y, x << y, x >> y, x >>> y, x ** y].map(v => Object.is(v, -0) ? "-0" : v).join(); }
for (const [x, y] of [[7, 2], [-7, 2], [0, -3], [-4, 4], [1073741823, -1073741824], [-1, 0], [5.5, 2], [-5.5, 2], [1e300, 7], ["6", 4]]) console.log(arith(x, y));
