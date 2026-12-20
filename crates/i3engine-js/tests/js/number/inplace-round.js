const values = [0, -0, -0.0001, -0.005, 0.125, 1.005, 1.125, 1.335, 2.675, 9.75, 12.5, 42.25, 999.999, -999.999, 1e-7, Number.MIN_VALUE, 1e20, 1e21, Number.MAX_VALUE, 1.25e-20, NaN, Infinity, -Infinity];
for (const x of values) {
    console.log([x.toFixed(0), x.toFixed(2), x.toFixed(100), x.toExponential(3), x.toPrecision(3), x.toPrecision(17)].join("|"));
}
console.log((new Number(-1.125)).toFixed({valueOf: function () { console.log("coerce"); return 2.9; }}));
console.log((5.5).toFixed(undefined), (5.5).toFixed(-0));
console.log((42.25).toExponential(), (42.25).toPrecision());
for (const x of [-1, 101, Infinity]) {
    for (const f of [Number.prototype.toFixed, Number.prototype.toExponential, Number.prototype.toPrecision]) {
        try { console.log(f.call(1.25, x)); } catch (e) { console.log(e.name); }
    }
}
try { Number.prototype.toFixed.call("x", 2); } catch (e) { console.log(e.name); }
