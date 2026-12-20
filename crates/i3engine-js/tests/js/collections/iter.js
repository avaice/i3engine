function j(a){let s='';for(let i=0;i<a.length;i++){s+=(i?',':'')+a[i]}return s}
// 反復中の追加・削除
const q = new Set([1, 2, 3]); const out = [];
for (const v of q) { out[out.length] = v; if (v < 10) { q.delete(v); q.add(v + 10); } }
console.log(j(out));
const m = new Map([['a', 1], ['b', 2], ['c', 3]]); const o2 = [];
for (const [k] of m) { o2[o2.length] = k; if (k === 'a') { m.delete('b'); m.set('d', 4); } }
console.log(j(o2));
// 表の作り直し（縮む・伸びる）に追従
const big = new Map(); for (let i = 0; i < 1000; i++) big.set(i, i);
const it = big.keys(); it.next(); it.next();
for (let i = 0; i < 990; i++) big.delete(i);
console.log(big.size, it.next().value, it.next().value);
for (let i = 1000; i < 3000; i++) big.set(i, i);
let seen = 0, last; for (let r = it.next(); !r.done; r = it.next()) { seen++; last = r.value } console.log(seen, last);
// clear の後
const m2 = new Map([[1, 1], [2, 2]]); const i2 = m2.entries(); i2.next(); m2.clear(); m2.set(9, 9);
const x = i2.next(); console.log(x.value[0], x.done, i2.next().done);
// 終わった反復子は終わったまま
const s3 = new Set([1]); const i3 = s3.values(); i3.next(); console.log(i3.next().done); s3.add(2); console.log(i3.next().done);
// forEach 中の変更
const s4 = new Set([1, 2, 3]); let n = 0; s4.forEach(v => { n++; if (v === 1) { s4.delete(2); s4.add(4) } }); console.log(n);
const m5 = new Map([[1, 1]]); n = 0; m5.forEach((v, k) => { n++; if (k < 50) m5.set(k + 1, 1) }); console.log(n);
