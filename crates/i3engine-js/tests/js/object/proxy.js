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
var logs = [];
function L(s) { logs[logs.length] = s; }
var target = { a: 1, b: 2 };
var p = new Proxy(target, {
  get: function (t, k, r) { L("get " + (typeof k === "symbol" ? "sym" : k)); return Reflect.get(t, k, r); },
  set: function (t, k, v, r) { L("set " + k); return Reflect.set(t, k, v, r); },
  has: function (t, k) { L("has " + k); return k in t; },
  deleteProperty: function (t, k) { L("delete " + k); return delete t[k]; },
  ownKeys: function (t) { L("ownKeys"); return Reflect.ownKeys(t); },
  getOwnPropertyDescriptor: function (t, k) { L("gopd " + k); return Reflect.getOwnPropertyDescriptor(t, k); },
  defineProperty: function (t, k, d) { L("define " + k); return Reflect.defineProperty(t, k, d); },
  getPrototypeOf: function (t) { L("getProto"); return Reflect.getPrototypeOf(t); },
  setPrototypeOf: function (t, v) { L("setProto"); return Reflect.setPrototypeOf(t, v); },
  isExtensible: function (t) { L("isExt"); return Reflect.isExtensible(t); },
  preventExtensions: function (t) { L("prevent"); return Reflect.preventExtensions(t); }
});
function flush() { log(logs); logs = []; }
log(p.a, p.zz); flush();
p.c = 3; flush();
log(target.c, "a" in p, "zz" in p); flush();
log(delete p.c, target.c); flush();
log(Object.keys(p)); flush();
log(Object.getOwnPropertyNames(p)); flush();
log(Object.getPrototypeOf(p) === Object.prototype); flush();
Object.setPrototypeOf(p, null); flush();
Object.setPrototypeOf(p, Object.prototype);
logs = [];
log(Object.isExtensible(p)); flush();
log(p.hasOwnProperty("a")); flush();
Object.defineProperty(p, "d", { value: 4, configurable: true }); flush();
log(Object.getOwnPropertyDescriptor(p, "d")); flush();
log(Object.entries(p)); flush();
log(Object.assign({}, p)); flush();
Object.preventExtensions(p); flush();
log(Object.isExtensible(p), Object.isFrozen(p)); flush();
var plain = new Proxy({ x: 1 }, {});
plain.y = 2; log(plain.x, plain.y, "y" in plain, Object.keys(plain), delete plain.x, Object.keys(plain));
var fn = new Proxy(function (a, b) { return a + b; }, {
  apply: function (t, th, args) { return "apply:" + t(args[0], args[1]) + ":" + args.length; },
  construct: function (t, args, nt) { return { made: args[0], same: nt === fn }; }
});
log(fn(1, 2), typeof fn, new fn(7).made, new fn(7).same);
var fn2 = new Proxy(function (a) { return a * 2; }, {});
log(fn2(4), typeof fn2, fn2.length, fn2.call(null, 5));
class K { constructor(v) { this.v = v; } }
var PK = new Proxy(K, {});
log(new PK(3).v, new PK(3) instanceof K);
var PK2 = new Proxy(K, { construct: function (t, a) { return Reflect.construct(t, [a[0] * 10]); } });
log(new PK2(3).v);
t(function () { return new Proxy({}, { construct: function () { return 1; } }) && new (new Proxy(function () {}, { construct: function () { return 1; } }))(); });
t(function () { return Reflect.construct(new Proxy({}, {}), []); });
t(function () { return typeof new Proxy([], {}); });
t(function () { return Proxy(); });
t(function () { return new Proxy(1, {}); });
t(function () { return new Proxy({}, 1); });
t(function () { return new Proxy({}, { get: 1 }).x; });
log(Object.prototype.toString.call(new Proxy([], {})), Object.prototype.toString.call(new Proxy(function () {}, {})), Object.prototype.toString.call(new Proxy({}, {})));
log(new Proxy([1, 2, 3], {}) instanceof Array);
var inh = Object.create(new Proxy({}, { get: function (t, k, r) { return "inherited " + k; }, has: function (t, k) { return k === "magic"; } }));
log(inh.foo, "magic" in inh, "other" in inh);
log(Proxy.length, Proxy.name, Proxy.prototype);
