function L() { console.log(Array.prototype.map.call(arguments, function (x) { return "" + x }).join(" | ")) }
var u = new Uint8Array(4); u[0] = 257; u[1] = -1; u[2] = 1.9; u[3] = "7"; u[5] = 9;
L(u, u.length, u[5], u[-1], 5 in u, 3 in u, u.byteLength, u.byteOffset, u.buffer.byteLength);
L(new Uint8ClampedArray([300, -5, 1.5, 2.5, 0.5, NaN, 254.5, 255.5]));
L(new Int8Array([127, 128, 255, -129, 1e10]), new Uint16Array([65536, -1, 70000]), new Int16Array([40000, -40000, 32768]));
L(new Int32Array([2147483648, -2147483649, 4294967295, 1.5e9]), new Uint32Array([-1, 4294967296, 4294967297, -4294967295]));
var f = new Float32Array([1.1, 2, 16777217, NaN, Infinity, -0]); L(f[0], f[1], f[2], f[3], f[4], 1 / f[5]);
var d = new Float64Array([0.1, 1e300, -0]); L(d, 1 / d[2], d.byteLength);
var big = new BigInt64Array(2); big[0] = 5n; big[1] = -1n; L(big[0], big[1], big.length, big.byteLength, new BigUint64Array([3n])[0]);
try { big[0] = 1 } catch (e) { L(e.name, e.message) }
try { new Uint8Array(1)[0] = 1n } catch (e) { L(e.name, e.message) }
try { new Uint8Array(new BigInt64Array(0)) } catch (e) { L(e.name, e.message) }
try { new BigInt64Array(new Uint8Array(1)) } catch (e) { L(e.name) }
// 構築
L(new Uint8Array().length, new Uint8Array(3).length, new Uint8Array([1, 2, 3]).length, new Uint8Array({ length: 2, 0: 5, 1: 6 }), new Uint8Array({ [Symbol.iterator]: function* () { yield 1; yield 2 } }), new Uint16Array(new Uint8Array([255, 1])));
var buf = new ArrayBuffer(8); var a = new Uint8Array(buf, 2, 4); L(a.length, a.byteOffset, a.buffer === buf, new Uint32Array(buf, 4).length, new Uint8Array(buf, 8).length, new Uint16Array(buf).length);
try { new Uint8Array(-1) } catch (e) { L(e.name, e.message) }
try { new Int32Array(buf, 1) } catch (e) { L(e.name, e.message) }
try { new Int32Array(new ArrayBuffer(7)) } catch (e) { L(e.name, e.message) }
try { new Uint8Array(buf, 9) } catch (e) { L(e.name, e.message) }
try { new Uint8Array(buf, 4, 5) } catch (e) { L(e.name, e.message) }
try { Uint8Array(2) } catch (e) { L(e.name, e.message) }
L(Uint8Array.BYTES_PER_ELEMENT, Float64Array.BYTES_PER_ELEMENT, Int16Array.prototype.BYTES_PER_ELEMENT, Uint8Array.name, Uint8Array.length, typeof Uint8Array.from, Uint8Array.from === Int8Array.from);
L(Uint8Array.from([1, 2, 3]), Uint8Array.from([1, 2], x => x * 2), Uint8Array.from({ length: 2, 0: "1", 1: "2" }), Uint8Array.of(4, 5), Float32Array.from({ length: 2, 0: 1.5 }));
L(u instanceof Uint8Array, typeof TypedArray);
// 添字
var t = new Uint8Array(3); t["1"] = 5; t["01"] = 6; t.foo = 1; L(t, t["01"], t.foo, t[1.5], t["-0"], t[NaN], "1" in t, "1.5" in t, 3 in t);
// メソッド
var s = new Uint8Array([5, 1, 4, 2, 3]);
L(s.slice(1, 3), s.slice(-2), s.subarray(1, 3), s.subarray(-2).length, s.subarray(1).byteOffset, s.indexOf(4), s.indexOf(9), s.lastIndexOf(2), s.includes(3), s.includes(300), s.join("|"), s.at(-1), s.at(9));
var sub = s.subarray(1, 4); sub[0] = 99; L(s, sub.buffer === s.buffer, sub.length);
L(s.map(x => x * 100), s.filter(x => x > 3), s.reduce((p, c) => p + c), s.reduceRight((p, c) => p + "" + c), s.every(x => x > 0), s.some(x => x > 98), s.find(x => x > 4), s.findIndex(x => x > 4), s.findLast(x => x < 3), s.findLastIndex(x => x < 3));
var cnt = []; s.forEach((x, i, arr) => cnt.push(i + ":" + (arr === s))); L(cnt);
L(s.slice().sort(), s.toSorted(), s.toReversed(), s.with(0, 7), s, [...s.keys()], [...s.entries()][1], Array.from(s.values()), s[Symbol.iterator] === s.values);
L(new Float64Array([3, -1, NaN, 0, -0, 2, Infinity]).sort(), new Int8Array([3, -1, 2]).sort((a, b) => b - a), new Float32Array([1, 2]).reverse(), new Uint8Array([1, 2, 3]).fill(9, 1), new Int16Array([1, 2, 3, 4, 5]).copyWithin(0, 3));
var st = new Uint8Array(6); st.set([1, 2, 3], 2); st.set(new Uint8Array([9, 9]), 0); st.set(new Int8Array([-1]), 5); L(st, st.set([], 6));
try { st.set([1], 6) } catch (e) { L(e.name, e.message) }
try { st.set([1], -1) } catch (e) { L(e.name, e.message) }
try { new Uint8Array(2).set(new Uint8Array(3)) } catch (e) { L(e.name, e.message) }
var ov = new Uint8Array([1, 2, 3, 4, 5]); ov.set(ov.subarray(0, 3), 2); L(ov); var ov2 = new Uint8Array([1, 2, 3, 4]); ov2.set(new Uint8Array(ov2.buffer, 0, 2), 1); L(ov2);
var i16 = new Int16Array(new Uint8Array([1, 2, 3, 4]).buffer); L(i16, i16.byteLength);
try { Uint8Array.prototype.fill.call([], 1) } catch (e) { L(e.name, e.message) }
try { new Uint8Array([1]).map(5) } catch (e) { L(e.name, e.message) }
try { [].reduce.call(new Uint8Array(0), (a, b) => a) } catch (e) { L(e.name) }
try { new Uint8Array(0).reduce((a, b) => a) } catch (e) { L(e.name, e.message) }
class Bytes extends Uint8Array { first() { return this[0] } }
var by = new Bytes([7, 8, 9]); L(by.first(), by instanceof Bytes, by.slice(1) instanceof Bytes, by.map(x => x) instanceof Bytes, by.subarray(1).first(), by.filter(x => x > 7).length, Bytes.from([1]) instanceof Bytes, Bytes.of(2).first());
L(Array.prototype.map.call(new Uint8Array([1, 2]), x => x + 1), Array.prototype.slice.call(new Uint8Array([1, 2, 3]), 1), Array.prototype.join.call(new Float32Array([0.5, 2]), "~"), Array.isArray(new Uint8Array(1)));
var total = 0; for (var x of new Uint16Array([1, 2, 3])) total += x; L(total);
var big8 = new Uint8Array(30000); for (var i = 0; i < big8.length; i++) big8[i] = i * 7; var sm = 0; for (var i = 0; i < big8.length; i++) sm += big8[i]; L(sm, big8.slice(29990, 29993), big8.subarray(5, 8), big8.indexOf(255, 1000));
