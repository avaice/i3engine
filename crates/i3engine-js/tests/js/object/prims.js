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
log(ts.call(1), ts.call("s"), ts.call(true), ts.call(Symbol("x")));
log(ts.call(new Object("s")), ts.call(new Object(1)), ts.call(new Object(true)));
log(typeof Object.prototype.valueOf.call(1), "ab".hasOwnProperty("1"), "ab".hasOwnProperty("2"));
var pd = Object.getOwnPropertyDescriptor(Object.prototype, "__proto__");
log(pd.get.call(1) === pd.get.call(2), pd.set.call(1, {}));
log(Object.prototype.isPrototypeOf.call(Object.prototype, 1));
log(Object.keys("ab"), Object.entries("ab"));
var s = Object("abc");
log(Object.getOwnPropertyNames(s), Object.getOwnPropertyDescriptor(s, 0));
log(Object.groupBy("aab", function (c) { return c; }));
