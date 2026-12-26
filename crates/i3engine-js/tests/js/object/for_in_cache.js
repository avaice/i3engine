const keys = (o) => { const r = []; for (const k in o) r.push(k); return r.join(','); };
const twice = (o) => keys(o) + ' ' + keys(o);

// 同じ形
const mk = () => ({ b: 1, a: 2, 4294967296: 3 });
console.log(twice(mk()), keys(mk()));

// プロトタイプへの追加、削除、列挙の可否の変更
class A { m() {} }
const a = new A(); a.x = 1; a.y = 2;
console.log(twice(a));
A.prototype.p = 1;
console.log(twice(a));
delete A.prototype.p;
console.log(twice(a));
const base = {}, mid = Object.create(base), o = Object.create(mid);
o.k = 1;
console.log(twice(o));
base.z = 1;
console.log(twice(o));
Object.defineProperty(base, 'z', { enumerable: false });
console.log(twice(o));
mid[0] = 1;
console.log(twice(o));

// 要素、属性、プロトタイプの付け替え
const e = mk();
console.log(twice(e));
e[1] = 1;
console.log(twice(e), keys(mk()));
const h = mk();
Object.defineProperty(h, 'a', { enumerable: false });
console.log(twice(h), keys(mk()));
const s = mk();
Object.setPrototypeOf(s, { q: 1 });
console.log(twice(s), keys(mk()));

// 回している間の削除と追加
const seen = [];
for (let n = 0; n < 2; n++) {
  const d = mk();
  for (const k in d) { seen.push(k); delete d.a; d.c = 1; }
}
console.log(seen.join());
// 消したキーがプロトタイプに残っている
const d = Object.create({ a: 1 }); d.b = 1; d.a = 1;
for (const k in d) { console.log(k); delete d.a; }

// 入れ子と、途中の GC に相当する大量の確保
let n = 0;
for (const i in mk()) for (const j in mk()) { const t = []; for (let q = 0; q < 3000; q++) t.push({ q }); n += t.length; }
console.log(n);

// Proxy、配列、文字列、arguments、関数
const log = [];
const px = new Proxy(mk(), { ownKeys(t) { log.push('ownKeys'); return Reflect.ownKeys(t); } });
console.log(twice(px), log.length);
console.log(keys(Object.create(px)));
const arr = [];
console.log(JSON.stringify(twice(arr))); arr.push(1); arr.w = 1;
console.log(twice(arr), twice('ab'));
(function () { console.log(twice(arguments)); })(1, 2);
function f() {} f.s = 1;
console.log(twice(f), twice(Object.create(null)).length);
// Object.prototype への追加
console.log(twice(mk()));
Object.prototype.g = 1;
console.log(twice(mk()));
delete Object.prototype.g;
console.log(twice(mk()));
