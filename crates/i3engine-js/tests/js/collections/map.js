function j(a){let s='';for(let i=0;i<a.length;i++){s+=(i?',':'')+a[i]}return s}
const m = new Map([[1,'a'],['x',2],[NaN,3],[-0,4]]);
console.log(m.size, m.get(1), m.get('x'), m.get(NaN), m.get(0), m.get(+0), m.has('y'));
console.log(m.set('x', 9) === m, m.delete(1), m.delete(1), m.size);
const r = []; for (const [k, v] of m) r[r.length] = k + '=' + v; console.log(j(r));
const o1 = {}, o2 = {};
const om = new Map(); om.set(o1, 'one').set(o2, 'two');
console.log(om.get(o1), om.get(o2), om.get({}), om.has(o1));
const sm = new Map(); sm.set('ab' + 'c', 1); console.log(sm.get('abc'), sm.get('a' + 'bc'), sm.has('ABC'));
const nm = new Map(); nm.set(1.5, 'f'); nm.set(2 ** 40, 'big'); nm.set(10n, 'bi');
console.log(nm.get(1.5), nm.get(3 / 2), nm.get(2 ** 40), nm.get(10n), nm.get(10));
const big = new Map(); for (let i = 0; i < 5000; i++) big.set('k' + i, i);
let sum = 0; for (let i = 0; i < 5000; i += 7) sum += big.get('k' + i); console.log(big.size, sum);
for (let i = 0; i < 4990; i++) big.delete('k' + i);
console.log(big.size, big.get('k4995'), big.get('k10'));
big.clear(); console.log(big.size, big.get('k4995'));
let cnt = 0; new Map([[1, 2], [3, 4]]).forEach(function (v, k, mm) { cnt += v * k + (mm.size) + this.z }, { z: 100 }); console.log(cnt);
const g = Map.groupBy([1, 2, 3, 4, 5, 6], x => x % 3);
console.log(g.size, j(g.get(0)), j(g.get(1)), j(g.get(2)));
console.log(Map.length, Map.name, Map.prototype.get.length, Map.prototype.set.length, Map.groupBy.length);
class MyMap extends Map { hi() { return 'hi' + this.size } }
const mm = new MyMap([[1, 1]]); console.log(mm.hi(), mm instanceof Map, mm.get(1));
