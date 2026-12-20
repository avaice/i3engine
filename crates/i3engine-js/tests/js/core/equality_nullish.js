var u; var n = null;
console.log(undefined == null, void 0 == null, null == undefined, u == null, u == n, n == u, u != null, null == null, u == undefined);
console.log(true == false, true == true, null == false, undefined == 0, null == 0, undefined == "", null == "null");
function h(a){ return a == null; }
function h4(a){ if (a == null) return 1; return 2; }
console.log(h(), h(null), h(0), h(""), h4(), h4(false));
