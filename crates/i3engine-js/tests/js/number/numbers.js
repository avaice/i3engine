const xs = [0, 1, -1, 0.1, 1.5, 2.5, 1.005, 123.456, 1e21, 1e-7, 5e-324, 99.995, -0.0000001, 0.3, 1 / 3];
for (const x of xs) {
  let o = "" + x;
  for (const f of [0, 2, 10]) o += " | " + x.toFixed(f);
  for (const f of [0, 3]) o += " | " + x.toExponential(f);
  o += " | " + x.toExponential();
  for (const p of [1, 3, 21]) o += " | " + x.toPrecision(p);
  for (const r of [2, 16, 36]) o += " | " + x.toString(r);
  console.log(o);
}
console.log(1e21, -1e21, 123456789012345680000, 1e-6, 1e-7, 1.5e300, -0, 0.000001, 0.1 + 0.2, 100, 1e100);
console.log(parseInt("0x1f"), parseInt("  -42abc"), parseInt("101", 2), parseInt("z", 36), parseInt(""), parseInt("12", 1), parseInt("-0"), parseInt("0x"), parseInt("12", 37), parseInt(" 0b11"));
console.log(parseFloat("3.14abc"), parseFloat(".5"), parseFloat("-.5e2x"), parseFloat("Infinityx"), parseFloat("e5"), parseFloat("1e"), parseFloat("  1_0"), parseFloat("-0"));
console.log(Number("12px"), Number(""), Number(" 0x10 "), Number("1e3"), new Number(5) + 1, typeof new Number(5), typeof Number("5"), Number(null), Number(undefined), Number(true));
console.log(Number.MAX_SAFE_INTEGER, Number.EPSILON, Number.MIN_VALUE, Number.MAX_VALUE, Number.isInteger(5.0), Number.isInteger(5.5), Number.isSafeInteger(2 ** 53), Number.isNaN("a"), isNaN("a"), Number.isFinite("5"), isFinite("5"));
console.log((1234567.891).toLocaleString(), (0.0004).toLocaleString(), (1e21).toLocaleString(), (-1234.5678).toLocaleString());
console.log(Boolean(0), Boolean("a"), new Boolean(false).valueOf(), true.toString(), typeof new Boolean(true), Boolean([]));
try { (1).toFixed(101) } catch (e) { console.log(e.name + ": " + e.message) }
try { (1).toPrecision(0) } catch (e) { console.log(e.name + ": " + e.message) }
try { (1).toString(1) } catch (e) { console.log(e.name + ": " + e.message) }
try { Number.prototype.toString.call("x") } catch (e) { console.log(e.name + ": " + e.message) }
console.log(Math.round(-0.5), Math.round(2.5), Math.round(-2.5), Math.max(), Math.min(1, 2, -0), Math.hypot(3, 4), Math.sign(-3), Math.cbrt(27));
console.log(Math.clz32(1), Math.imul(0xffffffff, 5), Math.fround(5.5), Math.fround(5.05), Math.trunc(-4.7), Math.atan2(1, 1), Math.abs(-7.5), Math.floor(-1.5), Math.ceil(-1.5));
console.log(Math.sqrt(2), Math.pow(2, 10), Math.exp(1), Math.log(10), Math.log2(8), Math.log10(1000), Math.sin(0), Math.cos(0), Math.PI, Math.E);
console.log(Math.max(1, NaN), Math.min(-0, 0), Math.max(-0, 0), Math.expm1(0), Math.sinh(0), Math.asinh(0));
let ok = true; for (let i = 0; i < 100; i++) { const r = Math.random(); if (!(r >= 0 && r < 1)) ok = false }
console.log(ok, Math.random() !== Math.random());
