// 機械語での数の計算。32 ビット版は x87 で計算する
function ints(x) { return [x | 0, x >>> 0, ~x, x << 1, x >> 1, x ^ 1.5, 2.5 & x].join(); }
for (const x of [0.5, -0.5, -1.5, 2147483647.5, 2147483648, -2147483649.9, 4294967295, 4294967296.5, 2 ** 53 * 3, 2 ** 63, -(2 ** 63), 2 ** 80 + 2 ** 40, 1e300, NaN, Infinity, -Infinity])
  console.log(String(x), ints(x));
function calc(a, b) { return [a + b, a - b, a * b, a / b, -a].map(v => Object.is(v, -0) ? "-0" : v).join(); }
for (const [a, b] of [[0, -1], [-0, 0], [0.1, 0.2], [1073741823, 1], [-1073741824, 1], [-1073741824, -1], [2147483647, 2147483647], [1e308, 1e308], [5e-324, 2], [NaN, 1], [1.5, -1.5], [9007199254740991, 2]])
  console.log(calc(a, b), calc(b, a));
function order(a, b) { return [a < b, a <= b, a > b, a >= b, a === b, a == b].map(Number).join(""); }
for (const [a, b] of [[1, 1.5], [1.5, 1], [1.5, 1.5], [NaN, 1], [1.5, NaN], [-0, 0.5], [Infinity, 1e308]])
  console.log(order(a, b), order(b, a));
function step(x) { const a = x; let b = x, c = x; b++; c--; return [b, c, -a].join(); }
for (const x of [1073741823, -1073741824, 0.5, -1, 2 ** 53, NaN]) console.log(step(x));
