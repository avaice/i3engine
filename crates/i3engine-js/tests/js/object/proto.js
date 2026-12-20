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
var ts = Object.prototype.toString;
log(ts.call([]), ts.call(function () {}), ts.call(new Error("x")), ts.call(new TypeError("x")));
(function () { log(ts.call(arguments)); })();
log(ts.call(new (class A {})()));
var tagged = { [Symbol.toStringTag]: "Custom" };
log(ts.call(tagged));
log(ts.call({ [Symbol.toStringTag]: 5 }));
class T { get [Symbol.toStringTag]() { return "TT"; } }
log(ts.call(new T()));
log({}.toString(), {}.toLocaleString(), ({ toString: function () { return "ts"; } }).toLocaleString());
t(function () { return Object.prototype.toLocaleString.call(null); });
var ob = { v: 1 };
t(function () { return Object.prototype.valueOf.call(undefined); });
var base = { a: 1 }, kid = Object.create(base); kid.own = 1;
t(function () { return Object.prototype.hasOwnProperty.call(null, "a"); });
log(kid.propertyIsEnumerable("own"), kid.propertyIsEnumerable("a"), [1].propertyIsEnumerable("length"), [1].propertyIsEnumerable(0));
var o = {};
log(o.__proto__ === Object.prototype, Object.create(null).__proto__);
o.__proto__ = base; log(o.a, Object.getPrototypeOf(o) === base);
o.__proto__ = 5; log(Object.getPrototypeOf(o) === base);
o.__proto__ = null; log(Object.getPrototypeOf(o));
var lit = { __proto__: base, z: 1 }; log(lit.a, Object.keys(lit));
var pd = Object.getOwnPropertyDescriptor(Object.prototype, "__proto__");
log(typeof pd.get, typeof pd.set, pd.enumerable, pd.configurable);
t(function () { return pd.get.call(null); });
t(function () { return pd.set.call(undefined, {}); });
t(function () { var a = {}, b = Object.create(a); a.__proto__ = b; });
var m = {};
m.__defineGetter__("g", function () { return 42; });
m.__defineSetter__("g", function (v) { this._g = v; });
m.g = 9; log(m.g, m._g, Object.keys(m));
log(typeof m.__lookupGetter__("g"), typeof m.__lookupSetter__("g"), m.__lookupGetter__("nope"), Object.create(m).__lookupGetter__("g") === m.__lookupGetter__("g"));
t(function () { return {}.__defineGetter__("x", 1); });
t(function () { return {}.__defineSetter__("x", null); });
t(function () { return Object.freeze({}).__defineGetter__("x", function () {}); });
var g = Object.groupBy([1, 2, 3, 4, 5], function (x) { return x % 2 ? "odd" : "even"; });
log(g, Object.getPrototypeOf(g));
var g2 = Object.groupBy(["a", "a", "b"], function (c, i) { return c + i; });
log(g2);
t(function () { return Object.groupBy([1], 1); });
t(function () { return Object.groupBy(null, function () {}); });
log(Object.groupBy([], function () {}));
function* gen() { yield 1; yield 2; yield 3; }
log(Object.groupBy(gen(), function (x) { return x > 1; }));

// 同じ関数式から作った別の関数の prototype（遅延で作る）を IC が読み違えない
function mkProto() { function F() {} F.prototype.x = 1; F.prototype.toString = function () { return "F"; }; return F; }
var P1 = mkProto(), P2 = mkProto();
log(new P1().x, new P2().x, P1.prototype === P2.prototype, String(new P2()));
