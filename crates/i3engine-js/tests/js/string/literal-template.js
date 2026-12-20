function show(s) {
    var text = "";
    for (var i = 0; i < s.length; ++i) text += (i ? "," : "") + s.charCodeAt(i);
    console.log(text);
}
var cases = [
    ["abc-abc", "abc", "xyz"],
    ["hello%20world%20!", "%20", "+"],
    ["ab/ab", "/", "é"],
    ["ab/ab", "ab", "東京🦊"],
    ["東中東", "東", "x"],
    ["東中東", "東", "🇯🇵"],
    ["\uD800x\uD801x", "x", "\uDD01"],
    ["🦊", "", "¤"],
    ["a-a", "a", ""],
    ["no match", "z", "é"],
    ["a[a]a", "[a]", "<$&>"],
    ["ab-ab", "ab", "$& $$ $1 $<x> $' $" + String.fromCharCode(96)],
    ["abc-abc", "b", "東$&é"],
    ["abc-abc", "b", "$"],
];
for (var i=0;i<cases.length;++i) {
    var c=cases[i];
    show(c[0].replace(c[1], c[2]));
    show(c[0].replaceAll(c[1], c[2]));
}
var n=0;
var object={toString:function(){++n;return "é";}};
show("aaaa".replaceAll("a",object));
show("aaaa".replace("z",object));
console.log(n);
show("x x".replaceAll("x",function(match,pos,input){return String(pos)+":"+input.length;}));
show("first%20second%20third".replace(/%20/g,"+"));
show("é-é".replaceAll(/é/g,"$&x"));
try {"xx".replaceAll("x",function(){throw new RangeError("x");});} catch(e) {console.log(e.name);}
try {String.prototype.replace.call(null,"a","b");} catch(e) {console.log(e.name);}
try {"a".replaceAll(/a/,"b");} catch(e) {console.log(e.name);}
