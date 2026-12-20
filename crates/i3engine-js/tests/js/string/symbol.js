var s = Symbol("foo");
console.log(s.toString(), s.description, typeof s);
console.log(Symbol().description === undefined, Symbol("").description === "");
console.log(Symbol.for("k") === Symbol.for("k"), Symbol.for("k") === Symbol("k"));
console.log(Symbol.keyFor(Symbol.for("k")), Symbol.keyFor(Symbol("k")) === undefined);
try { Symbol.keyFor("x"); } catch (e) { console.log(e.message); }
try { new Symbol(); } catch (e) { console.log(e.message); }
try { "" + s; } catch (e) { console.log(e.message); }
console.log(Symbol.iterator.toString(), Symbol.asyncIterator.description);
console.log(String(Symbol.hasInstance), Symbol.prototype[Symbol.toStringTag]);
console.log(Symbol.for("__proto__").description);
var o = {}; o[s] = 1; console.log(o[s], o[Symbol("foo")]);
console.log([Symbol.match, Symbol.matchAll, Symbol.replace, Symbol.search, Symbol.split, Symbol.species, Symbol.toPrimitive, Symbol.unscopables, Symbol.isConcatSpreadable].length);
