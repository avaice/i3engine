// 後ろから、とびとびに、長さを決めてから書く配列。並びと辞書のどちらで持っても結果は同じ
function show(a) {
  let keys = Object.keys(a);
  console.log(a.length, keys.length, keys[0], keys[keys.length - 1], a[0], a[a.length - 1]);
}
let a = [];
for (let i = 99; i >= 0; i--) a[i] = i;
show(a);
a = [];
for (let i = 4999; i >= 0; i--) a[i] = i;
show(a);
console.log(a.reduce((x, y) => x + y, 0));
a = new Array(3000);
a[2999] = 1;
a[0] = 2;
show(a);
console.log(1 in a, a[1], a.indexOf(undefined), a.findIndex(x => x === undefined));
a = new Array(100000);
for (let i = 0; i < 100000; i += 2) a[i] = i;
show(a);
a = [];
a[1000000] = 1;
a[5] = 2;
show(a);
a = [];
for (let i = 0; i < 3000; i += 1000) a[i] = i;
for (let i = 0; i < 3000; i++) a[i] = -i;
show(a);
// 属性が既定でない要素は、詰まっても残る
a = [];
Object.defineProperty(a, 7000, { value: 'x', configurable: true });
for (let i = 6999; i >= 0; i--) a[i] = i;
a[7000] = 'y';
console.log(a[7000], JSON.stringify(Object.getOwnPropertyDescriptor(a, 7000)));
// 穴はプロトタイプを見る
a = [1, , 3];
console.log(a[1], a[5]);
Array.prototype[1] = 'p';
console.log(a[1], [1, , 3][1]);
delete Array.prototype[1];
let set = [];
Object.defineProperty(Array.prototype, 1, { set(v) { set.push(v); }, configurable: true });
a[1] = 9;
console.log(set.join(), Object.hasOwn(a, 1));
delete Array.prototype[1];
a[1] = 9;
console.log(a.join());
a = [1, 2];
Object.setPrototypeOf(a, new String('abcdef'));
a[2] = 7;
console.log(a.length, a[2], a[3]);
a = [1, , 2];
Object.setPrototypeOf(a, new Proxy([], { get: (t, k) => 'proxy ' + String(k) }));
console.log(a[1]);
// length が書き込めない配列と、拡張できない配列
a = [1, , 3];
Object.defineProperty(a, 'length', { writable: false });
a[1] = 2;
a[3] = 4;
console.log(a.length, a[1], a[3]);
a = Object.preventExtensions([1, , 3]);
a[1] = 2;
a[3] = 4;
console.log(a.length, a[1], a[3]);
let o = { 0: 'a', 2: 'c' };
console.log(o[1], o[9]);
Object.setPrototypeOf(o, { 1: 'q' });
console.log(o[1], o[9]);
// 辞書になった配列、getter のある配列、プロトタイプに値のある穴を、まとめて取り出す
function args() { return arguments; }
function spread(a) {
  let list = [[...a], Array.from(a), [...new Set(a)], [...args.apply(null, a)], [...args(...a)], Reflect.apply(args, null, a)];
  console.log(list.map(x => [x.length, x[0], x[1], x[x.length - 1]].join()).join(' '));
}
a = [];
for (let i = 0; i < 60; i++) a[i * 10] = i;
spread(a);
a = [];
a[5000] = 1;
spread(a);
a = [];
Object.defineProperty(a, 0, { get() { return 'got'; }, configurable: true });
a[1] = 2;
spread(a);
Array.prototype[1] = 'p';
spread([1, , 3]);
delete Array.prototype[1];
