class P { constructor(x, y) { this.x = x; this.y = y } len() { return this.x * this.x + this.y * this.y } }
let s = 0;
for (let i = 0; i < 3000000; i++) { const p = new P(i, i + 1); s += p.len() % 7; }
console.log(s);
