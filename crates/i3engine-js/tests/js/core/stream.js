// 大きな関数は文を 1 つずつ読みながらコンパイルする。巻き上げと try の中の宣言が同じに動くこと
(function (g) {
  "use strict";
  var early = typeof later + "," + typeof hoisted + "," + hoisted();
  console.log(early);
  try {
    var a = 1, later = function () { return a + b; };
    let b = 2;
    const c = 3;
    class K { v() { return a + b + c + tail; } }
    function inTry() { return new K().v(); }
    console.log(later(), inTry(), typeof K);
    try {
      let b = 10;
      var deep = function () { return b + c; };
      throw new Error("inner");
    } catch (e) {
      console.log("caught", e.message, deep());
    } finally {
      console.log("finally 1");
    }
    g.keep = function () { return [a, b, c, tail]; };
  } catch (e) {
    console.log("unexpected", e);
  }
  function hoisted() { return "h" + (typeof tail); }
  var tail = 4;
  console.log(g.keep().join(), typeof b, typeof inTry);
  try {
    null.x;
  } catch ({ message }) {
    console.log(typeof message);
  }
  var r = (function () {
    for (var i = 0; i < 3; i++) {
      try {
        if (i == 1) continue;
        if (i == 2) return "ret" + i;
      } finally {
        console.log("finally loop", i);
      }
    }
  })();
  console.log(r);
  try {
    try {
      throw 1;
    } finally {
      console.log("finally 2");
    }
  } catch (e) {
    console.log("outer", e);
  }
})(this);

function ret() {
  try {
    return "try";
  } finally {
    console.log("finally 3");
  }
}
console.log(ret());

function sloppy() {
  try {
    function f() { return 1; }
  } catch (e) {}
  return typeof f;
}
console.log(sloppy());

function* gen() {
  try {
    yield 1;
    yield 2;
  } finally {
    console.log("gen done");
  }
}
console.log([...gen()].join());

async function as() {
  try {
    await null;
    throw new Error("x");
  } catch (e) {
    return e.message;
  }
}
as().then(v => console.log("async", v));
