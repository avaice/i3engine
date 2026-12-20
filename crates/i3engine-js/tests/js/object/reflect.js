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
log(Reflect.apply(function (a, b) { return this.x + a + b; }, { x: 1 }, [2, 3]));
t(function () { return Reflect.apply(1, null, []); });
t(function () { return Reflect.apply(function () {}, null); });
class A { constructor(v) { this.v = v; this.nt = new.target === B; } }
class B {}
var r = Reflect.construct(A, [5], B);
log(r.v, r.nt, Object.getPrototypeOf(r) === B.prototype);
log(Reflect.construct(A, [1]) instanceof A);
t(function () { return Reflect.construct(A, [], 1); });
var o = {};
log(Reflect.defineProperty(o, "a", { value: 1 }), Reflect.defineProperty(o, "a", { value: 2 }), o.a);
log(Reflect.defineProperty(Object.freeze({}), "x", { value: 1 }));
t(function () { return Reflect.defineProperty(1, "x", {}); });
log(Reflect.deleteProperty(o, "a"), Reflect.deleteProperty({ b: 1 }, "b"), Reflect.deleteProperty(o, "zz"));
var g = { get x() { return this.y; }, y: 1 };
log(Reflect.get(g, "x"), Reflect.get(g, "x", { y: 99 }), Reflect.get(g, "nope"), Reflect.get([7, 8], 1));
t(function () { return Reflect.get(1, "x"); });
log(Reflect.getOwnPropertyDescriptor({ q: 1 }, "q"), Reflect.getOwnPropertyDescriptor({}, "q"));
t(function () { return Reflect.getOwnPropertyDescriptor(null, "q"); });
log(Reflect.getPrototypeOf([]) === Array.prototype, Reflect.getPrototypeOf(Object.create(null)));
t(function () { return Reflect.getPrototypeOf(1); });
log(Reflect.has({ a: 1 }, "a"), Reflect.has({}, "toString"), Reflect.has([1], 0), Reflect.has([1], 1));
log(Reflect.isExtensible({}), Reflect.isExtensible(Object.preventExtensions({})));
var sy = Symbol("k");
var ok = { b: 1, 2: 1, a: 1, 1: 1 }; ok[sy] = 1;
var ks = Reflect.ownKeys(ok);
log(ks.length, ks[0], ks[1], ks[2], ks[3], ks[4] === sy);
log(Reflect.ownKeys([1, 2]));
log(Reflect.preventExtensions(o), Reflect.isExtensible(o));
var tgt = {}, recv = {};
log(Reflect.set(tgt, "a", 1), tgt.a, Reflect.set(tgt, "b", 2, recv), recv.b, tgt.b);
log(Reflect.set(Object.freeze({ f: 1 }), "f", 2));
var st = { set s(v) { this.got = v; } }, rc = {};
log(Reflect.set(st, "s", 5, rc), rc.got, st.got);
log(Reflect.set({}, "x", 1, 5));
log(Reflect.setPrototypeOf({}, null), Reflect.setPrototypeOf(Object.preventExtensions({}), {}), Reflect.setPrototypeOf(Object.prototype, {}));
t(function () { return Reflect.setPrototypeOf({}, 1); });
t(function () { return Reflect.setPrototypeOf(1, {}); });
log(Reflect.setPrototypeOf(Object.preventExtensions({}), Object.prototype));
log(Object.prototype.toString.call(Reflect), Reflect[Symbol.toStringTag], Reflect.apply.length, Reflect.construct.length, Reflect.set.length, Reflect.get.length);
