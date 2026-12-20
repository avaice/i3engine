function show(a) {
  if (a === null) return "null";
  if (typeof a === "string") return '"' + a + '"';
  if (typeof a === "object") {
    var r = "[";
    for (var i = 0; i < a.length; i++) { if (i) r += ","; r += show(a[i]); }
    return r + "]";
  }
  return String(a);
}
function p(x) { console.log(show(x)); }
p("abc".at(-1)); p("abc".at(5)); p("abc".charAt(1)); p("abc".charCodeAt(1)); p("abc".charCodeAt(9));
p("a😀b".codePointAt(1)); p("a😀b".length);
p(String.fromCharCode(72, 105)); p(String.fromCodePoint(0x1f600).length); p(String.fromCodePoint(65, 66));
try { String.fromCodePoint(-1); } catch (e) { p(e.message); }
p(String.raw`a\n${1}b`);
p("abc".concat("d", 1)); p("abcabc".indexOf("c")); p("abcabc".indexOf("c", 3)); p("abcabc".lastIndexOf("b"));
p("abcabc".lastIndexOf("b", 3)); p("abc".indexOf("")); p("abc".indexOf("", 10));
p("abc".includes("bc")); p("abc".startsWith("ab")); p("abc".endsWith("bc")); p("abc".endsWith("a", 1));
try { "a".includes(/a/); } catch (e) { p(e.message); }
p("abcdef".slice(1, -1)); p("abcdef".slice(-2)); p("abcdef".substring(4, 1)); p("abcdef".substr(-3, 2));
p("  x y \n".trim() + "|"); p("  x ".trimStart() + "|"); p("  x ".trimEnd() + "|");
p("5".padStart(3, "0")); p("5".padEnd(4, "ab")); p("ab".repeat(3)); p("x".repeat(0));
try { "x".repeat(-1); } catch (e) { p(e.name + ": " + e.message); }
p("ÀBc".toLowerCase()); p("àbc".toUpperCase()); p("straße".toUpperCase()); p("ÿ".toUpperCase());
p("ΑΣ".toLowerCase()); p("İ".toLowerCase().length);
p("a-b-c".split("-")); p("abc".split("")); p("abc".split()); p("".split("")); p("".split("x"));
p("a-b-c".split("-", 2)); p("-a-".split("-")); p("abc".split("abc"));
p("a,b".replace(",", "$&$&")); p("abc".replace("b", "[$`|$'|$$]")); p("aXbX".replaceAll("X", "-"));
p("abc".replaceAll("", "-")); p("abc".replace("b", function (m, i, s) { return m + i + s; }));
p("x".localeCompare("y")); p("a".localeCompare("A")); p("a".localeCompare("a"));
p("a\ud800".isWellFormed()); p("a\ud800".toWellFormed() === "a�"); p("abc".normalize());
try { "a".normalize("x"); } catch (e) { p(e.name); }
p(new String("abc").length); p(typeof new String("a")); p(typeof String(1)); p(String(Symbol("q")));
p("abc".toString()); p(new String("z").valueOf());
var r = []; for (var c of "a😀b") r[r.length] = c; p(r.length);
p("abc"[1]);
