// ネイティブの関数をはさむ再帰も、スタックがあふれる前に RangeError になる
const o = { get x() { return this.x; } };
const cases = {
  getter: () => o.x,
  apply: () => { const f = function () { return Reflect.apply(f, null, []); }; f(); },
  sort: () => { const f = () => [2, 1].sort(f); f(); },
  toString: () => { const t = { toString() { return `${[t]}`; } }; String(t); },
  construct: () => { class C { constructor() { Reflect.construct(C, []); } } new C(); },
};
for (const name in cases) {
  try { cases[name](); console.log(name, 'none'); } catch (e) { console.log(name, e instanceof RangeError); }
}
