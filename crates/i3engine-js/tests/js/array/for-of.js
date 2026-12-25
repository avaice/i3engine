// 組み込みの反復子の速い道と、そうでないとき
function list(x, n = 10) { const r = []; for (const v of x) { r.push(v); if (r.length >= n) break; } return r.join(); }
const a = [1, 2, 3];
console.log(list(a), list([1, , 3]), list([]), list("a😀b"), list(new Uint8Array([7, 8])), list(a.entries()), list(a.keys()));

// 途中で伸び縮みする
const g = [1, 2];
for (const v of g) if (g.length < 6) g.push(v * 10);
console.log(g.join());
const s = [1, 2, 3, 4];
const seen = [];
for (const v of s) { seen.push(v); s.pop(); }
console.log(seen.join());

// 終わった反復子は伸びても進まない
const e = [1];
const it = e[Symbol.iterator]();
console.log(list(it), (e.push(2), list(it)));

// 穴はプロトタイプの getter を 1 回だけ呼ぶ
let calls = 0;
Object.defineProperty(Array.prototype, 1, { get() { calls++; throw new Error("hole"); }, configurable: true });
try { list([1, , 3]); } catch (x) { console.log(x.message, calls); }
delete Array.prototype[1];

// 配列でない物の反復子
let reads = 0;
const like = { get length() { reads++; return 2; }, 0: "x", 1: "y", [Symbol.iterator]: Array.prototype[Symbol.iterator] };
console.log(list(like), reads);

// next を差し替える
const proto = Object.getPrototypeOf([][Symbol.iterator]());
const next = proto.next;
let n = 0;
proto.next = function () { n++; return next.call(this); };
console.log(list(a), n);
proto.next = next;
const own = a[Symbol.iterator]();
own.next = () => ({ done: true });
console.log(list(own) === "", list(a));
