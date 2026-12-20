// 添字のような文字列（計算で作ったもの）も、同じ文字列のキーとして見つかる
const m = new Map([['42', 1]]);
console.log(m.has(String(42)), m.has('4' + '2'), m.has(`${42}`));
const s = new Set(); s.add(String(123));
console.log(s.has('123'), new Set(['7']).has(String(7)));
console.log(String(42) === '42', ['10', '9'].sort().join());
