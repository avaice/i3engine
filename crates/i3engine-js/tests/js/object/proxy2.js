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
// revocable
var rv = Proxy.revocable({ a: 1 }, {});
log(rv.proxy.a, typeof rv.revoke, Object.keys(rv));
log(rv.revoke());
t(function () { return rv.proxy.a; });
t(function () { rv.proxy.a = 1; });
t(function () { return "a" in rv.proxy; });
t(function () { return delete rv.proxy.a; });
t(function () { return Object.keys(rv.proxy); });
t(function () { return Object.getPrototypeOf(rv.proxy); });
t(function () { return Object.isExtensible(rv.proxy); });
t(function () { return Object.prototype.toString.call(rv.proxy); });
log(typeof rv.proxy, rv.revoke());
var rf = Proxy.revocable(function () { return 1; }, {});
log(rf.proxy()); rf.revoke();
t(function () { return rf.proxy(); });
log(typeof rf.proxy);
t(function () { return Proxy.revocable(1, {}); });
// invariants
function inv(target, handler) { return new Proxy(target, handler); }
var frozen = Object.freeze({ k: 1 });
t(function () { return inv(frozen, { get: function () { return 2; } }).k; });
t(function () { return inv(frozen, { get: function () { return 1; } }).k; });
var nc = {}; Object.defineProperty(nc, "acc", { set: function () {}, configurable: false });
t(function () { return inv(nc, { get: function () { return 5; } }).acc; });
t(function () { return inv(frozen, { set: function () { return true; } }).k = 9; });
t(function () { return inv(frozen, { set: function () { return true; } }).k = 1; });
t(function () { return Reflect.set(inv({}, { set: function () { return false; } }), "k", 9); });
t(function () { return inv(frozen, { has: function () { return false; } }), "k" in inv(frozen, { has: function () { return false; } }); });
t(function () { return "x" in inv(Object.preventExtensions({ x: 1 }), { has: function () { return false; } }); });
t(function () { return delete inv(frozen, { deleteProperty: function () { return true; } }).k; });
t(function () { return delete inv(Object.preventExtensions({ x: 1 }), { deleteProperty: function () { return true; } }).x; });
t(function () { return Reflect.deleteProperty(inv({ x: 1 }, { deleteProperty: function () { return false; } }), "x"); });
t(function () { return Object.keys(inv({}, { ownKeys: function () { return [1]; } })); });
t(function () { return Object.keys(inv({}, { ownKeys: function () { return ["a", "a"]; } })); });
t(function () { return Object.keys(inv({}, { ownKeys: function () { return 1; } })); });
t(function () { return Reflect.ownKeys(inv(frozen, { ownKeys: function () { return []; } })); });
t(function () { return Reflect.ownKeys(inv(Object.preventExtensions({ x: 1 }), { ownKeys: function () { return ["x", "y"]; } })); });
t(function () { return Reflect.ownKeys(inv({}, { ownKeys: function () { return ["b", "a", "c"]; } })); });
t(function () { return Object.getPrototypeOf(inv({}, { getPrototypeOf: function () { return 1; } })); });
t(function () { return Object.getPrototypeOf(inv(Object.preventExtensions({}), { getPrototypeOf: function () { return null; } })); });
t(function () { return Object.getPrototypeOf(inv({}, { getPrototypeOf: function () { return null; } })); });
t(function () { return Object.setPrototypeOf(inv({}, { setPrototypeOf: function () { return false; } }), null); });
t(function () { return Reflect.setPrototypeOf(inv({}, { setPrototypeOf: function () { return false; } }), null); });
t(function () { return Reflect.setPrototypeOf(inv(Object.preventExtensions({}), { setPrototypeOf: function () { return true; } }), null); });
t(function () { return Object.isExtensible(inv({}, { isExtensible: function () { return false; } })); });
t(function () { return Object.preventExtensions(inv({}, { preventExtensions: function () { return true; } })); });
t(function () { return Object.preventExtensions(inv({}, { preventExtensions: function () { return false; } })); });
t(function () { return Reflect.preventExtensions(inv({}, { preventExtensions: function () { return false; } })); });
t(function () { return Object.getOwnPropertyDescriptor(inv({}, { getOwnPropertyDescriptor: function () { return 1; } }), "x"); });
t(function () { return Object.getOwnPropertyDescriptor(inv(frozen, { getOwnPropertyDescriptor: function () { return undefined; } }), "k"); });
t(function () { return Object.getOwnPropertyDescriptor(inv({}, { getOwnPropertyDescriptor: function () { return { value: 1, configurable: false }; } }), "x"); });
t(function () { return Object.getOwnPropertyDescriptor(inv({}, { getOwnPropertyDescriptor: function () { return { value: 1, configurable: true }; } }), "x"); });
t(function () { return Object.getOwnPropertyDescriptor(inv({ x: 1 }, { getOwnPropertyDescriptor: function () { return undefined; } }), "x"); });
t(function () { return Reflect.defineProperty(inv({}, { defineProperty: function () { return false; } }), "x", {}); });
t(function () { return Object.defineProperty(inv({}, { defineProperty: function () { return false; } }), "x", {}); });
t(function () { return Reflect.defineProperty(inv({}, { defineProperty: function () { return true; } }), "x", { configurable: false, value: 1 }); });
t(function () { return Reflect.defineProperty(inv(Object.preventExtensions({}), { defineProperty: function () { return true; } }), "x", { value: 1 }); });
t(function () { return Reflect.defineProperty(inv({}, { defineProperty: function () { return true; } }), "x", { configurable: true, value: 1 }); });
// handler changes, trap args
var seen = [];
var pp = new Proxy({}, { get: function (t, k, r) { seen[seen.length] = (r === pp) + ":" + k; return 1; } });
pp.a; pp[1]; Object.create(pp).b;
log(seen);
var h = {}; var dyn = new Proxy({ v: 1 }, h);
log(dyn.v); h.get = function () { return "late"; }; log(dyn.v); h.get = null; log(dyn.v);
h.get = 5; t(function () { return dyn.v; });
