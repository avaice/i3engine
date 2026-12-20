function show(a) {
  if (a === null) return "null";
  if (a === undefined) return "undefined";
  if (typeof a === "string") return '"' + a + '"';
  if (typeof a === "object") {
    var r = "[";
    for (var i = 0; i < a.length; i++) { if (i) r += ","; r += show(a[i]); }
    return r + "]";
  }
  return String(a);
}
function p(x) { console.log(show(x)); }
var m = /(\d+)-(\d+)/.exec("ab 12-34 cd");
p(m); p(m.index); p(m.input); p(m.groups);
m = /(?<y>\d{4})-(?<m>\d\d)/.exec("on 2024-05-06");
p(m.groups.y); p(m.groups.m); p(m.index);
m = /a(b)?/d.exec("xa"); p(m.indices[0]); p(m.indices[1]);
var g = /o/g; p(g.test("foo")); p(g.lastIndex); p(g.test("foo")); p(g.lastIndex); p(g.test("foo")); p(g.lastIndex);
var y = /a/y; p(y.test("ba")); y.lastIndex = 1; p(y.test("ba")); p(y.lastIndex);
p(/(?<=\$)\d+/.exec("cost $42")[0]); p(/(?<!\$)\b\d+/.exec("cost $42 7")[0]);
p("a1b22c333".match(/\d+/g)); p("abc".match(/x/g)); p("abc".match(/b/).index);
p("aaa".replace(/a/g, "b")); p("aaa".replace(/a/, "b"));
p("John Smith".replace(/(\w+)\s(\w+)/, "$2, $1")); p("abc".replace(/(?<x>b)/, "[$<x>]"));
p("abc".replace(/b/, "$0$1$&")); p("abc".replace(/(b)/, "$01$10$2"));
p("a1b2".replace(/\d/g, function (d, i) { return "<" + d + i + ">"; }));
p("abc".replace(/(?<n>b)/, function () { return typeof arguments[arguments.length - 1]; }));
p("a, b ,c".split(/\s*,\s*/)); p("abc".split(/(b)/)); p("abc".split(/(?:)/)); p("abc".split(/b/, 1));
p("😀a".split(/(?:)/u).length); p("😀a".split(/(?:)/).length); p("".split(/x/)); p("".split(/(?:)/));
p("test".search(/s/)); p("test".search(/z/));
var it = "a1b2".matchAll(/\d/g); var r = it.next(); p(r.value[0]); p(r.value.index); p(it.next().value[0]); p(it.next().done);
var cnt = 0; for (var mm of "xaxax".matchAll(/a/g)) cnt++; p(cnt);
try { "a".matchAll(/a/); } catch (e) { p(e.message); }
try { "a".replaceAll(/a/, ""); } catch (e) { p(e.message); }
p("aXbx".replaceAll(/x/gi, "-"));
p(/a/gi.flags); p(/a/.source); p(new RegExp("/").source); p(new RegExp("").source); p(String(/a\/b/gm));
p(new RegExp("a+", "g").global); p(new RegExp(/x/g, "i").flags);
var re = /x/; p(RegExp(re) === re); p(new RegExp(re) === re);
try { new RegExp("("); } catch (e) { p(e.name + ": " + e.message); }
try { new RegExp("a", "gg"); } catch (e) { p(e.message); }
p(/\u{1F600}/u.test("😀")); p(/^.$/.test("😀")); p(/^.$/u.test("😀")); p(/./s.test("\n"));
p(/a/i.test("A")); p(/^b/m.test("a\nb")); p(/(a)|(b)/.exec("b"));
var e1 = /a/g; e1.lastIndex = 5; p(e1.exec("aaa")); p(e1.lastIndex);
var lit = []; for (var i = 0; i < 2; i++) lit[i] = /q/g; p(lit[0] === lit[1]);
class R2 extends RegExp { exec(s) { return null; } }
p(new R2("a").test("a")); p("a".replace(new R2("a"), "b"));
