console.log(JSON.stringify({ a: 1, b: [1, 2, { c: "x\néあ" }], d: undefined, e: null, f: () => 1, g: NaN, h: -0, i: new Date(0) }));
console.log(JSON.stringify([1, [2, [3]], {}, []], null, 2));
console.log(JSON.stringify({ a: 1, b: { c: 2 } }, null, "--"), JSON.stringify([undefined, function () { }]));
console.log(JSON.stringify({ a: 1, b: 2, c: { a: 5, z: 1 } }, ["a", "c"]), JSON.stringify({ a: 1, b: 2 }, (k, v) => typeof v === "number" ? v * 2 : v));
console.log(JSON.stringify("a\"b\ud800 "), JSON.stringify(undefined), JSON.stringify(null), JSON.stringify({ toJSON() { return 5 } }), JSON.stringify(new Number(3)));
try { const o = {}; o.self = o; JSON.stringify(o) } catch (e) { console.log(e.message) }
try { const o = { a: { b: [] } }; o.a.b[0] = o; JSON.stringify(o) } catch (e) { console.log(e.message) }
try { JSON.stringify({ x: 1n }) } catch (e) { console.log(e.name + ": " + e.message) }
const v = JSON.parse('{"a":[1,2.5,-0,1e3,"s\\u0041\\n"],"b":{"c":null,"d":true},"a":9,"1":2}');
console.log(v, JSON.parse(' [1 , 2] '), JSON.parse('"x"'), JSON.parse("1e2"), JSON.parse("-5"), 1 / JSON.parse("-0"));
console.log(JSON.parse('{"a":1,"b":[1,2]}', function (k, v) { return typeof v === "number" ? v + 1 : v }));
console.log(JSON.parse('{"a":1,"b":2}', (k, v) => k === "a" ? undefined : v));
for (const t of ['', '{', '[1,]', '{"a":}', 'tru', '[1 2]', '{"a" 1}', '"abc', '01', '1 2', "{'a':1}", '"\t"']) { try { JSON.parse(t) } catch (e) { console.log(e.name + ": " + e.message) } }
const round = { n: [1, { m: "é" }], s: "あ\u0000", t: true };
console.log(JSON.stringify(JSON.parse(JSON.stringify(round))) === JSON.stringify(round), JSON.stringify(JSON.parse('{"__proto__":1}')));
const big = []; for (let i = 0; i < 200; i++) big[i] = { id: i, name: "n" + i, tags: [i, i + 1] };
const text = JSON.stringify(big); const back = JSON.parse(text);
console.log(text.length, back.length, back[199].tags[1], JSON.stringify(back) === text);
