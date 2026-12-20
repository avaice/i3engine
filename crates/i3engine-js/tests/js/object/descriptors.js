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

var o = {};
Object.defineProperty(o, "a", { value: 1 });
log(Object.getOwnPropertyDescriptor(o, "a"));
Object.defineProperty(o, "b", { get: function () { return 2; }, enumerable: true, configurable: true });
var d = Object.getOwnPropertyDescriptor(o, "b");
log(typeof d.get, d.set, d.enumerable, d.configurable, "writable" in d);
log(Object.getOwnPropertyDescriptor({ x: 1 }, "x"));
log(Object.getOwnPropertyDescriptor({}, "x"));
log(Object.getOwnPropertyDescriptor([1], "length"));
log(Object.getOwnPropertyDescriptor("abc", 1));
log(Object.getOwnPropertyDescriptor(function f(a, b) {}, "length"));
t(function () { o.a = 5; return o.a; });
t(function () { return Object.defineProperty(o, "a", { value: 2 }); });
t(function () { return Object.defineProperty(o, "a", { value: 1 }) === o; });
t(function () { return Object.defineProperty(o, "a", { get: function () {} }); });
t(function () { return Object.defineProperty(1, "a", {}); });
t(function () { return Object.defineProperty({}, "a", 1); });
t(function () { return Object.defineProperty({}, "a", { get: 1 }); });
t(function () { return Object.defineProperty({}, "a", { set: "x" }); });
t(function () { return Object.defineProperty({}, "a", { get: function () {}, value: 1 }); });
t(function () { return Object.defineProperty(Object.preventExtensions({}), "a", { value: 1 }); });
var p = Object.defineProperties({}, { x: { value: 1, enumerable: true }, y: { value: 2 } });
log(p, Object.getOwnPropertyNames(p));
t(function () { return Object.defineProperties({}, { x: 1 }); });
t(function () { return Object.defineProperties(1, {}); });
var q = { a: 1, get b() { return 2; } };
var ds = Object.getOwnPropertyDescriptors(q);
log(Object.keys(ds), ds.a, typeof ds.b.get);
var arr = [1, 2];
log(Object.getOwnPropertyNames(arr));
log(Object.getOwnPropertyNames("ab"));
log(Object.getOwnPropertyNames({ b: 1, 1: 1, a: 1 }));
var sy = Symbol("s"), sy2 = Symbol("t");
var so = { a: 1 }; so[sy] = 2; so[sy2] = 3;
var syms = Object.getOwnPropertySymbols(so);
log(syms.length, syms[0] === sy, syms[1] === sy2, Object.keys(so), Object.getOwnPropertyNames(so));
log(Object.getOwnPropertySymbols({}).length);
var ae = [];
Object.defineProperty(ae, 0, { value: 1, enumerable: false, configurable: true, writable: true });
log(ae.length, Object.keys(ae), Object.getOwnPropertyNames(ae));
var acc = {}; Object.defineProperty(acc, "v", { get: function () { return this.w; }, set: function (x) { this.w = x * 2; }, configurable: true });
acc.v = 4; log(acc.v);
Object.defineProperty(acc, "v", { value: 9 }); log(acc.v, Object.getOwnPropertyDescriptor(acc, "v"));
