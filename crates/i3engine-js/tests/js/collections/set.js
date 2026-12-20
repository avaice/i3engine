function j(a){let s='';for(let i=0;i<a.length;i++){s+=(i?',':'')+a[i]}return s}
const s = new Set([1, 2, 2, 3, 'a', 'a', NaN, NaN, 0, -0]);
console.log(s.size, j([...s]));
console.log(s.add(7) === s, s.has(7), s.has(NaN), s.has(-0), s.delete(2), s.delete(2), s.size);
const e = [...s.entries()][0]; console.log(e[0], e[1], e.length);
let t = ''; new Set(['p', 'q']).forEach(function (v, k, ss) { t += v + k + ss.size + this.x + ';' }, { x: 1 }); console.log(t);
const big = new Set(); for (let i = 0; i < 3000; i++) big.add(i * 3);
let c = 0; for (let i = 0; i < 9000; i++) if (big.has(i)) c++; console.log(big.size, c);
for (let i = 0; i < 3000; i += 2) big.delete(i * 3); console.log(big.size, big.has(3), big.has(6));
big.clear(); console.log(big.size, big.has(3));
const st = new Set(); st.add('a' + 1); console.log(st.has('a1'), st.has('a' + '1'));
