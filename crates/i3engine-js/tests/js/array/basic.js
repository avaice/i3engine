function L() { console.log(Array.prototype.map.call(arguments, function (x) { return "" + x }).join(" | ")) }
var a = [1, 2, 3, 4, 5];
L(a.map(x => x * 2), a.filter(x => x % 2), a.slice(1, -1), a.slice(-2), a.slice(9), a.indexOf(3), a.indexOf(9), a.includes(5));
L(a.push(6, 7), a.length, a.pop(), a.shift(), a.join("-"), a.unshift(0, 0), a);
L(a.splice(1, 2, "x", "y", "z"), a, a.length);
L(a.splice(-2), a, a.splice(1, 0, "q"), a);
L([3, 1, 2, 10, 20].sort(), [3, 1, 2, 10, 20].sort((x, y) => x - y), ["b", "a", "C"].sort());
L([1, [2, [3, [4]]]].flat(), [1, [2, [3, [4]]]].flat(Infinity), [1, 2].flatMap(x => [x, x * 10]));
L([1, 2, 3].concat([4, 5], 6, [[7]]), [].concat(), [1].concat([]));
L([1, 2, 3].reduce((p, c) => p + c), [1, 2, 3].reduce((p, c) => p + c, 10), [1, 2, 3].reduceRight((p, c) => p + "" + c));
L([1, 2, 3].at(-1), [1, 2, 3].at(5), [1, 2, 3].with(1, 9), [3, 2, 1].toSorted(), [1, 2, 3].toReversed(), [1, 2, 3, 4].toSpliced(1, 2, "a"));
L([1, 2, 3, 4, 5].copyWithin(0, 3), [1, 2, 3].reverse(), [1, 2, 3].fill(0, 1), [1, 2, 3, 2].lastIndexOf(2), [1, 2, 3, 2].lastIndexOf(2, -2));
L([1, 2, 3].find(x => x > 1), [1, 2, 3].findIndex(x => x > 1), [1, 2, 3].findLast(x => x < 3), [1, 2, 3].findLastIndex(x => x > 5));
L([1, 2, 3].every(x => x > 0), [1, 2, 3].some(x => x > 2), [].every(x => false), [].some(x => true));
var s = 0; [1, 2, 3].forEach(function (x, i, arr) { s += x * i + arr.length + this.k }, { k: 100 }); L(s);
L([NaN].includes(NaN), [NaN].indexOf(NaN), [0].includes(-0), [-0].indexOf(0), ["a"].indexOf("a"), [1, 2, 3].indexOf(3, -1), [1, 2, 3].indexOf(1, -1));
L(Array.from([1, 2, 3], x => x * 2), Array.from({ length: 3 }, (v, i) => i * i), Array.of(7, 8), Array.of(), Array.isArray([]), Array.isArray({}), Array.isArray(null));
L(new Array(3).length, new Array(1, 2).length, Array(3, 4), Array("3").length, [, ].length);
L([1, 2, 3].toString(), [1, [2, 3]].toString(), [null, undefined, 1].join(), [].join(), [1, 2].join(undefined), [1, 2].join(null));
L(a.length = 2, a, [1, 2, 3, 4].length = 0);
var big = []; for (var i = 0; i < 1000; i++) big.push(i);
L(big.length, big.slice(990).join(), big.indexOf(777), big.filter(x => x % 100 == 0), big.reduce((p, c) => p + c), big.map(x => x + 1)[999]);
var q = []; for (var i = 0; i < 10; i++) q.push(i); while (q.length > 5) q.shift(); L(q, q.length);
try { [].reduce((a, b) => a) } catch (e) { L(e.name, e.message) }
try { [1].map(3) } catch (e) { L(e.name, e.message) }
try { [1].forEach() } catch (e) { L(e.name, e.message) }
try { new Array(-1) } catch (e) { L(e.name, e.message) }
try { [].length = 1.5 } catch (e) { L(e.name, e.message) }
try { Array.prototype.push.call(null) } catch (e) { L(e.name, e.message) }
try { [2, 1].sort(5) } catch (e) { L(e.name, e.message) }
try { [1].with(5, 0) } catch (e) { L(e.name) }
