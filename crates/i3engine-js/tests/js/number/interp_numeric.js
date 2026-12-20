// Smi boundaries, unsigned overflow and shift-count masking.
function bits(x, n) { console.log(~x, x >>> n); }
bits(-1073741824, 0);
bits(1073741823, 32);
bits(-1, 1);
bits(-1, 2);
bits(-1, -1);
bits(1.25, 1);
function compare(a, b) {
    console.log(a == b, a != b, a < b, a <= b, a > b, a >= b);
}
compare(5, 5);
compare(-1, 0);
compare(-0, 0);
compare(0.5, 1);
compare(1, 0.5);
compare(-Infinity, Infinity);
compare(NaN, 0);
compare(0.5, NaN);
compare("10", "2");
compare(1n, 1);
let log = "";
function box(s) { return { valueOf() { log += s; return 1; } }; }
compare(box("a"), box("b"));
console.log(log);
