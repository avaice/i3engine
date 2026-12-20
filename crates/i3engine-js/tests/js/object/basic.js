function show(v) {
  if (typeof v === "string") return "\"" + v + "\"";
  if (typeof v === "function") return "fn";
  if (typeof v === "symbol") return "sym";
  if (v === null || typeof v !== "object") return "" + v;
  var r = "", first = true;
  if (v instanceof Array) {
    for (var i = 0; i < v.length; i++) r += (i ? "," : "") + show(v[i]);
    return "[" + r + "]";
  }
  for (var k in v) { r += (first ? "" : ",") + k + ":" + show(v[k]); first = false; }
  return "{" + r + "}";
}
function log() { var s = ""; for (var i = 0; i < arguments.length; i++) s += (i ? " " : "") + show(arguments[i]); console.log(s); }
function t(f) { try { log(f()); } catch (e) { console.log(e.name + ": " + e.message); } }

var o = { b: 2, a: 1, 10: "x", 2: "y" };
log(Object.keys(o));
log(Object.values(o));
log(Object.entries(o));
log(Object.keys([5, , 7]));
log(Object.values("abc"));
log(Object.entries([1, 2]));
var arr = [1, 2, 3]; arr.extra = "e";
log(Object.keys(arr), Object.values(arr));
var inh = Object.create({ p: 1 }); inh.q = 2;
log(Object.keys(inh));
var hid = {}; Object.defineProperty(hid, "h", { value: 1 }); hid.v = 2;
log(Object.keys(hid), Object.getOwnPropertyNames(hid));
var withGetter = { get g() { return 7; }, n: 1 };
log(Object.values(withGetter), Object.entries(withGetter));
var big = {}; for (var i = 0; i < 100; i++) big["k" + i] = i;
log(Object.keys(big).length, Object.values(big)[99]);
delete big.k5; log(Object.keys(big).length, Object.keys(big)[5]);
log(Object.assign({ a: 1 }, { b: 2 }, null, undefined, { a: 3 }));
log(Object.assign({}, "ab", [9]));
t(function () { return Object.assign(Object.freeze({ a: 1 }), { a: 2 }); });
t(function () { return Object.assign(null, {}); });
log(Object.fromEntries([["a", 1], ["b", 2]]));
log(Object.fromEntries(Object.entries({ x: 1, y: 2 })));
t(function () { return Object.fromEntries([1]); });
t(function () { return Object.fromEntries(); });
log(Object.is(NaN, NaN), Object.is(0, -0), Object.is("a", "a"), Object.is({}, {}));
log(Object.hasOwn({ a: 1 }, "a"), Object.hasOwn({ a: 1 }, "toString"), Object.hasOwn([1], 0), Object.hasOwn("ab", "length"));
t(function () { return Object.hasOwn(null, "a"); });
var proto = { hi: 1 };
var c = Object.create(proto, { x: { value: 5, enumerable: true } });
log(c.hi, c.x, Object.getPrototypeOf(c) === proto, Object.getPrototypeOf(Object.create(null)));
t(function () { return Object.create(1); });
t(function () { return Object.create(); });
log(Object.getPrototypeOf(1) === Object.getPrototypeOf(2), Object.getPrototypeOf([]) === Array.prototype);
t(function () { return Object.getPrototypeOf(null); });
var s = {}; log(Object.setPrototypeOf(s, proto) === s, s.hi, Object.setPrototypeOf(1, null));
t(function () { return Object.setPrototypeOf({}, 1); });
t(function () { return Object.setPrototypeOf(undefined, {}); });
t(function () { var a = {}, b = Object.create(a); return Object.setPrototypeOf(a, b); });
t(function () { return Object.setPrototypeOf(Object.preventExtensions({}), {}); });
t(function () { return Object.setPrototypeOf(Object.prototype, {}); });
log(typeof new Object(1), typeof Object("s"), typeof Object(null), Object.length, Object.name);
var oo = {}; log(Object(oo) === oo);
