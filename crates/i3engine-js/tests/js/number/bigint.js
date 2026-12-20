const a = 123456789012345678901234567890n, b = 987654321098765432109876543210n;
console.log(a + b, a - b, a * b, b / a, b % a, -a, ~a, a ** 5n, (-a) / 7n, (-a) % 7n);
console.log(a & b, a | b, a ^ b, (-a) & b, (-a) | (-b), (-a) ^ b, a << 70n, a >> 3n, (-a) >> 3n, 1n << 100n, -5n >> 1n);
console.log(a < b, a > b, a == 123456789012345678901234567890n, 1n < 1.5, 2n > 1.5, 1n == 1, 2n ** 64n == 2 ** 64, 5n < "6", 0n == "", 9007199254740993n > 9007199254740992);
console.log(BigInt(10), BigInt("0xff"), BigInt(" 12 "), BigInt(true), BigInt(2 ** 53), BigInt.asIntN(8, 255n), BigInt.asIntN(64, 2n ** 63n), BigInt.asUintN(8, -1n), BigInt.asUintN(64, -1n), BigInt.asIntN(3, 25n));
console.log((255n).toString(16), (-255n).toString(2), (2n ** 200n).toString(36), (1234567890123n).toLocaleString(), typeof 1n, 0x10n, 1_000n, Number(2n ** 62n), 0n === -0n);
try { BigInt(1.5) } catch (e) { console.log(e.name + ": " + e.message) }
try { BigInt("x") } catch (e) { console.log(e.name + ": " + e.message) }
try { BigInt(undefined) } catch (e) { console.log(e.name + ": " + e.message) }
try { 1n / 0n } catch (e) { console.log(e.name + ": " + e.message) }
try { 1n + 1 } catch (e) { console.log(e.name + ": " + e.message) }
try { 2n ** -1n } catch (e) { console.log(e.name + ": " + e.message) }
try { 1n >>> 1n } catch (e) { console.log(e.name + ": " + e.message) }
try { new BigInt(1) } catch (e) { console.log(e.name + ": " + e.message) }
let f = 1n; for (let i = 1n; i <= 50n; i++) f *= i;
console.log(f, f / (10n ** 40n), f.toString().length);
console.log((10n ** 50n) / (10n ** 25n + 3n), (10n ** 50n) % (10n ** 25n + 3n), (7n ** 200n) / (7n ** 150n) == 7n ** 50n);
let x = 0n; for (let i = 0; i < 1000; i++) x = x * 3n + BigInt(i); console.log(x % 1000000007n, x.toString(16).length);
console.log(BigInt(Number.MAX_SAFE_INTEGER) + 2n, -(2n ** 63n), (-(2n ** 63n)) - 1n, 5n - 5n, -0n);
