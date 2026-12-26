// 右が小さな整数の定数の演算
const show = (v) => (Object.is(v, -0) ? "-0" : typeof v === "bigint" ? v + "n" : JSON.stringify(v) ?? String(v));
const ops = [
  (x) => x + 1, (x) => x - 1, (x) => x * 3, (x) => x * 0, (x) => x / 2, (x) => x / 0, (x) => x % 3, (x) => x % 0,
  (x) => x & 6, (x) => x | 0, (x) => x ^ 5, (x) => x << 1, (x) => x << 33, (x) => x >> 1, (x) => x >>> 0, (x) => x >>> 1,
  (x) => x < 1, (x) => x <= 1, (x) => x > 1, (x) => x >= 1, (x) => x === 0, (x) => x !== 0, (x) => x === 1,
  (x) => (x === 1 ? "a" : "b"), (x) => (x < 1 ? "a" : "b"), (x) => (x >= 1 ? "a" : "b"),
  (x) => { x += 1; return x; }, (x) => { x -= 1; return x; }, (x) => { x++; return x; }, (x) => { x--; return x; },
  (x) => { const o = { x }; o.x += 1; return o.x; }, (x) => (x * 0.5) * 2, (x) => (x * 0.5) - 1,
  (x) => x + 1073741823, (x) => x - 1073741824, (x) => x * 1073741823, (x) => x + 1073741824, (x) => x - 2147483648,
  (x) => -x, (x) => ~x,
];
const values = [
  0, -0, 1, 5, -7, 0.5, -0.5, 1.5, 1073741823, -1073741824, 2147483647, 4294967295, 1e300, NaN, Infinity, -Infinity,
  "", "3", "x", null, undefined, true, 10n, [], [4], {}, { valueOf() { return 2; } }, Symbol.iterator,
];
for (const f of ops) {
  console.log(String(f), values.map((v) => {
    try {
      return show(f(v));
    } catch (e) {
      return e.constructor.name;
    }
  }).join());
}
