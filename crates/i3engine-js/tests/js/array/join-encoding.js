function show(s) {
    var a = [];
    for (var i = 0; i < s.length; ++i) a.push(s.charCodeAt(i));
    console.log(a.join(','));
}
show([1, "é", null, undefined, , "竹", "\uD800", "😀", -1073741824, 9].join("•"));
show([1, "é", "ÿ", , 2].join());
show(["é", , "x"].join(""));
show([].join({toString:function(){console.log("empty sep"); return "!"}}));
show([7].join({toString:function(){console.log("single sep"); return "!"}}));
var x = ["a"]; x.push(x); x.push("z"); show(x.join("/"));
var calls = [];
var o = {get length(){ calls.push("len"); return 3; },
 get 0(){calls.push("get 0");return {toString:function(){calls.push("str 0");return "あ"}};},
 get 1(){calls.push("get 1");return undefined;},
 get 2(){calls.push("get 2");return "ÿ";}};
show(Array.prototype.join.call(o,{toString:function(){calls.push("sep");return "*"}}));
console.log(calls.join(","));
try { ["a",Symbol()].join("a"); } catch(e) { console.log(e.name); }
try { Array.prototype.join.call({length:1,get 0(){throw 7;}}); } catch(e) { console.log(e); }
var d = ["a","b","c"]; show(d.join({toString:function(){d[0]="改";d.length=1;return "-";}}));
var t = new Int32Array([-2147483648, -1073741824,0, 1073741823,2147483647]);
show(t.join());
show(t.join('•'));
show([{ toLocaleString:function(){return "あ";}},null,"é"].toLocaleString());
var numberLocale = Number.prototype.toLocaleString;
Number.prototype.toLocaleString = function() { return "数" + this; };
show(new Int16Array([-15, 0, 255]).toLocaleString());
Number.prototype.toLocaleString = numberLocale;
