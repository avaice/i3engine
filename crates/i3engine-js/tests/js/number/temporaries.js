// 計算の途中の小数の置き場所を使い回しても、変数やほかの値は変わらない
let a = 0.5, b = 0.25;
let c = a * b + a / b - (a + b) * (a - b);
let x = a * b;
const y = x + x * x, z = x;
x += a * b;
x -= y * a;
console.log(a, b, c, x, y, z);
const list = [];
for (let i = 0; i < 3; i++) {
  let t = i * 0.5;
  list.push(t * t + 0.1, t);
  t += t * 0.5;
  list.push(t);
}
console.log(list.join());
const o = { valueOf() { return 0.5; } };
console.log(0.1 + 0.2 + "x", a * b * o + o * b, a * b + 0.5 ** 2, 1.5 * 2 + 0.5 * 1);
function* g() { const v = a * b + (yield) * (b * b); yield v; }
const it = g();
it.next();
console.log(it.next(3).value, a, b);
// 要素の数を見込んで作る配列
console.log([1, , 2, ...[3, 4], ,].length, [,].length, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10].concat([1.5]).join(), JSON.stringify([[], [[1]], [..."ab"]]));
