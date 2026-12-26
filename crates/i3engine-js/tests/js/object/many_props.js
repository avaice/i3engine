// プロパティの多いオブジェクト。名前で足しても、添字の書き方で足しても、結果は同じ
let src = 'let o = {}; ';
for (let i = 0; i < 1100; i++) src += `o.p${i} = ${i}; `;
let o = new Function(src + 'return o')();
console.log(Object.keys(o).length, o.p0, o.p127, o.p128, o.p1019, o.p1020, o.p1099, o.p1100);
delete o.p500;
o.p500 = 'again';
console.log(Object.keys(o).length, Object.keys(o).at(-1), o.p500);
let k = {};
for (let i = 0; i < 300; i++) k['p' + i] = i;
console.log(Object.keys(k).length, k.p0, k.p299, 'p300' in k);
// setter の中で、添字の書き方で足す
let box = { set items(n) { this.map = {}; for (let i = 0; i < n; i++) this.map['k' + i] = i; } };
box.items = 400;
console.log(Object.keys(box.map).length, box.map.k0, box.map.k399);
// 同じ順に何度も作る
let make = new Function(src + 'return o');
let list = [];
for (let i = 0; i < 8; i++) list.push(make());
console.log(list.every(x => Object.keys(x).length === 1100 && x.p0 === 0 && x.p700 === 700));
