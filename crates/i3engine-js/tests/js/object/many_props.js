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
