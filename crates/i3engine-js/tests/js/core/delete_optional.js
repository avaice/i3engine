let s, q = { a: { b: 1 } };
console.log(delete s?.a, delete s?.[1], delete s?.a.b, delete s?.[1]?.[2], delete (s?.a));
console.log(delete q.z?.[1], delete q?.a?.b, JSON.stringify(q));
let n = 0;
delete s?.[n++];
console.log(n);
