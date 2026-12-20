function make(n) { let c = 0; return () => { c += n; return c } }
let total = 0;
for (let i = 0; i < 300000; i++) { const f = make(i); f(); total += f() & 1023 }
const o = {};
for (let i = 0; i < 200000; i++) { o["k" + (i % 1000)] = i }
let str = "";
for (let i = 0; i < 100000; i++) { str += "ab" }
console.log(total, str.length);
