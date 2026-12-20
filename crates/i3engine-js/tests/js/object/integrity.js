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
function tn(f) { try { log(f()); } catch (e) { console.log(e.name); } }

var o = { a: 1, b: { c: 2 } };
log(Object.isExtensible(o), Object.isFrozen(o), Object.isSealed(o));
log(Object.freeze(o) === o);
log(Object.isExtensible(o), Object.isFrozen(o), Object.isSealed(o));
o.a = 5; o.z = 1; delete o.a; o.b.c = 3;
log(o);
tn(function () { "use strict"; o.a = 5; });
tn(function () { "use strict"; o.z = 1; });
tn(function () { "use strict"; delete o.a; });
log(Object.getOwnPropertyDescriptor(o, "a"));
var s = Object.seal({ a: 1 });
s.a = 2; s.b = 3; delete s.a;
log(s, Object.isSealed(s), Object.isFrozen(s), Object.isExtensible(s));
var pe = Object.preventExtensions({ a: 1 });
pe.b = 2; delete pe.a;
log(pe, Object.isExtensible(pe), Object.isSealed(pe), Object.isFrozen(pe));
log(Object.isFrozen(Object.preventExtensions({})), Object.isSealed(Object.preventExtensions({})));
log(Object.freeze(1), Object.seal("s"), Object.preventExtensions(null), Object.isFrozen(1), Object.isSealed(undefined), Object.isExtensible(1));
var fa = Object.freeze([1, 2, 3]);
tn(function () { "use strict"; fa[0] = 9; });
tn(function () { "use strict"; fa.length = 0; });
log(fa, Object.isFrozen(fa));
var sa = Object.seal([1, 2]);
sa[0] = 7; log(sa, Object.isFrozen(sa), Object.isSealed(sa));
var acc = { get g() { return 1; } };
Object.freeze(acc); log(Object.isFrozen(acc), acc.g);
var fo = Object.freeze({ f: 1 });
t(function () { return Object.defineProperty(fo, "f", { value: 2 }); });
t(function () { return Object.defineProperty(fo, "f", { value: 1 }) === fo; });
t(function () { return Object.freeze(Object.freeze({ k: 1 })).k; });
var sy = Symbol("q"), so = {}; so[sy] = 1; Object.freeze(so);
log(Object.isFrozen(so), Object.getOwnPropertyDescriptor(so, sy).writable);
