console.log([1, , 3], { a: { b: { c: { d: 1 } } } }, "s", ["s"], 5n, function f() { }, class A { }, class B extends Array { }, new Date(86400000), [undefined, null]);
console.log({ "a-b": 1, 2: 3, get x() { return 1 }, set y(v) { } }, [[1, [2, [3, [4]]]]], -0, [-0, 0], {}, [], [[]], [{}]);
class P { constructor() { this.x = 1 } } console.log(new P(), new Number(3), new Boolean(true));
const circ = { name: "c" }; circ.self = circ; console.log(circ);
console.log("%s is %d years %i %f %j %o %%", "Bob", 42, 3.9, "2.5", { a: 1 }, [1], "extra", { x: 1 });
console.log("a", 1, "b", { c: 2 }, "%s");
console.table([{ a: 1, b: "x" }, { a: 2 }]);
console.table([1, 2]);
console.group("G"); console.log("in"); console.group(); console.log("deeper\nline2"); console.groupEnd(); console.groupEnd(); console.log("out");
console.assert(true, "no"); console.assert(false, "yes", 1);
console.count(); console.count("x"); console.count(); console.countReset(); console.count();
console.time("t"); console.timeEnd("t");
console.dir({ a: 1 }); console.info("info"); console.debug("debug");
console.log(encodeURIComponent("a b&é/?"), decodeURIComponent("%E3%81%82%20"), encodeURI("http://x/a b?c=d#e"), decodeURI("%41%23"), escape("a b é あ"), unescape("%u3042%20%E9"));
try { decodeURIComponent("%") } catch (e) { console.log(e.name + ": " + e.message) }
try { encodeURIComponent("\ud800") } catch (e) { console.log(e.name + ": " + e.message) }
queueMicrotask(() => console.log("micro")); console.log("sync");
