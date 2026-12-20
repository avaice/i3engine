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
// split の極端な場合
p("abc".split("", 2)); p("abc".split(/(?:)/, 0)); p("a,b,".split(",")); p(",".split(",")); p("ab".split(/a*?/));
p("ab".split(/a*/)); p("A<B>bold</B>and<CODE>coded</CODE>".split(/<(\/)?([^<>]+)>/));
p("a😀".split("")); p("abc".split("b", -1)); p("test".split(/(?:)/, 2));
// g と lastIndex
var g = /a/g; var s = "aXa"; var out = [];
while ((m = g.exec(s)) !== null) out[out.length] = m.index + ":" + g.lastIndex;
p(out);
var e = /(?:)/g; p("abc".replace(e, "-")); p("😀".replace(/(?:)/gu, "-").length);
var g2 = /a/g; g2.lastIndex = 1; p("aaa".replace(g2, "b")); p(g2.lastIndex);
var g3 = /a/g; g3.lastIndex = 2; p("aaa".search(g3)); p(g3.lastIndex);
var y = /a/y; p("aaa".replace(y, "b")); p("baa".replace(y, "b"));
p("xyz".match(/(?<a>x)(?<b>q)?/).groups.b);
p(/(?<year>\d+)/.exec("a12").groups.year);
p("2020-01".replace(/(?<y>\d+)-(?<m>\d+)/, "$<m>/$<y>"));
p("abc".replace(/(?<y>b)/, "$<z>|$<y"));
// サロゲート
p("😀".length); p([..."😀a"].length); p("😀".codePointAt(0)); p("😀".codePointAt(1)); p("😀".at(0).length);
p("😀".match(/./gu).length); p("😀".match(/./g).length); p(/\ud83d/.test("😀")); p(/\ud83d/u.test("😀"));
p("a😀".padStart(5, "😀").length);
// 大きな Latin1 の文字列
var big = "abc,".repeat(5000); p(big.split(",").length); p(big.replace(/b/g, "XY").length);
p(big.replaceAll("c", "").length); p(big.toUpperCase().length); p(big.indexOf("c,", 19990));
var cnt = 0; var rg = /c/g; while (rg.test(big)) cnt++; p(cnt);
// 繰り返しのコンパイル
for (var i = 0; i < 1000; i++) { new RegExp("a" + (i % 3)); /x/.test("x"); }
p(/a1/.test("a1"));
