function L() { console.log(Array.prototype.map.call(arguments, function (x) { return "" + x }).join(" | ")) }
var al = { length: 3, 0: "a", 1: "b", 2: "c" };
L(Array.prototype.join.call(al, "+"), Array.prototype.map.call(al, x => x + x), Array.prototype.slice.call(al, 1), Array.prototype.indexOf.call(al, "c"));
L(Array.prototype.push.call(al, "d"), al.length, al[3], Array.prototype.pop.call(al), al.length, 3 in al);
L(Array.prototype.reverse.call(al) === al, al[0], al[2], Array.prototype.shift.call(al), al.length, al[0], 2 in al);
L(Array.prototype.unshift.call(al, "z"), al.length, al[0], al[1], al[2]);
var sp = { length: 5, 0: 1, 3: 4 };
L(Array.prototype.filter.call(sp, x => true), Array.prototype.includes.call(sp, undefined), Array.prototype.concat.call(sp).length);
L(Array.prototype.splice.call({ length: 3, 0: "a", 1: "b", 2: "c" }, 1, 1), Array.prototype.sort.call({ length: 3, 0: 3, 1: 1, 2: 2 })[0]);
L(Array.prototype.fill.call({ length: 2 }, 7)[1], Array.prototype.every.call("abc", x => x < "d"), Array.prototype.map.call("abc", x => x + 1));
L(Array.prototype.at.call({ length: 2, 1: "q" }, -1), Array.prototype.lastIndexOf.call({ length: 3, 0: 1, 2: 1 }, 1), Array.prototype.copyWithin.call({ length: 3, 0: 1 }, 1, 0)[1]);
L(Array.prototype.concat.call({ a: 1 }, 2).length, typeof Array.prototype.concat.call({}, 2)[0], Array.prototype.join.call({ length: 2 }));
var spread = { length: 2, 0: "x", 1: "y", [Symbol.isConcatSpreadable]: true };
L([0].concat(spread), [0].concat(spread, [1]).length);
var arr2 = [1, 2]; arr2[Symbol.isConcatSpreadable] = false; L([0].concat(arr2).length);
// species
class MyArr extends Array { sum() { return this.reduce((a, b) => a + b, 0) } }
var m = MyArr.from([1, 2, 3]);
L(m instanceof MyArr, m.length, m.sum(), m.map(x => x * 2) instanceof MyArr, m.filter(x => x > 1).sum(), m.slice(1) instanceof MyArr, m.concat([4]) instanceof MyArr, m.splice(0, 1) instanceof MyArr, m.flat() instanceof MyArr);
L(MyArr.of(5, 6).sum(), new MyArr(3).length, new MyArr(1, 2).length, Array.isArray(m), m.constructor === MyArr, m.toSorted() instanceof MyArr, m.with(0, 1) instanceof MyArr);
class Plain extends Array { static get [Symbol.species]() { return Array } }
var p = new Plain(1, 2, 3);
L(p instanceof Plain, p.map(x => x) instanceof Plain, p.map(x => x).constructor === Array, p.slice().constructor === Array);
class Weird extends Array { static get [Symbol.species]() { return undefined } }
L(new Weird(1, 2).map(x => x).constructor === Array);
var calls = [];
class Log extends Array { constructor(n) { super(n); calls.push(n) } }
var lg = new Log(2); lg[0] = 1; lg[1] = 2; calls.length = 0; lg.map(x => x); lg.filter(x => x); lg.slice(1); lg.splice(0, 1); lg.concat([]);
L(calls);
var viaCtor = [1, 2, 3]; viaCtor.constructor = { [Symbol.species]: function (n) { return { length: 0, made: n } } };
var r = viaCtor.map(x => x * 2); L(r.made, r[0], r[2], r.length);
try { var bad = [1]; bad.constructor = { [Symbol.species]: 5 }; bad.map(x => x) } catch (e) { L(e.name, e.message) }
function C() { } L(Array[Symbol.species] === Array, Array.from.call(C, [1, 2]).length, typeof Array.of.call(C, 1));
L(Array.from({ length: 2, 0: "a", 1: "b" }, function (v, i) { return v + i + this.s }, { s: "!" }), Array.from(new MyArr(2)).constructor === Array);
function* gen() { yield 1; yield 2; yield 3 }
L(Array.from(gen()), Array.from(gen(), x => x * 2), Array.from([1, 2].values()), Array.from({ [Symbol.iterator]: function* () { yield "k" } }));
try { Array.from(null) } catch (e) { L(e.name) }
try { Array.from([1], 5) } catch (e) { L(e.name, e.message) }
// sort
var rec = []; for (var i = 0; i < 40; i++) rec.push({ k: i % 4, i: i });
rec.sort((a, b) => a.k - b.k); var okStable = true; for (var i = 1; i < rec.length; i++) if (rec[i - 1].k == rec[i].k && rec[i - 1].i > rec[i].i) okStable = false;
L(okStable, rec[0].i, rec[10].i, rec[39].k);
var nums = []; for (var i = 0; i < 200; i++) nums.push((i * 7919) % 211); nums.sort((a, b) => a - b);
var ok = true; for (var i = 1; i < nums.length; i++) if (nums[i - 1] > nums[i]) ok = false; L(ok, nums[0], nums[199]);
L([10, 9, 1, undefined, "b", "a", null].sort(), [3, 2, 1].sort(() => 0), [1, 2, 3].sort((a, b) => b - a), ["é", "z", "a"].sort(), [true, false].sort());
L([5, 1, 4].sort((a, b) => a < b ? -1 : 1), [2, 1].sort((a, b) => NaN));
try { [1, 2, 3].sort(() => { throw new Error("boom") }) } catch (e) { L(e.message) }
var ts = [3, 1, 2]; var sorted = ts.toSorted(); L(ts, sorted, ts.toReversed(), ts);
// cycles
var cyc = [1, 2]; cyc.push(cyc); L(cyc.join(), cyc.toString(), [[1, [2, cyc]], 3].join(";"));
L([{ toLocaleString() { return "x" } }, { toLocaleString() { return "y" } }].toLocaleString(), [null, undefined].toLocaleString());
// length semantics
var le = [1, 2, 3]; le.length = 1; le.push(5); L(le, le.length); le[10] = 1; L(le.length); le.length = 0; L(le.length, le[10]);
L(new Array(4294967295).length); try { new Array(4294967296) } catch (e) { L(e.name, e.message) }
var lenobj = { length: "2", 0: "a", 1: "b" }; L(Array.prototype.join.call(lenobj), Array.prototype.slice.call({ length: -1 }).length, Array.prototype.slice.call({ length: 2 ** 53 + 5, 0: 1 }, 0, 1));
