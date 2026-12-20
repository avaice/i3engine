const d = new Date(Date.UTC(2026, 11, 10, 13, 5, 9, 45));
console.log(d.toISOString(), d.getTime(), d.getUTCDay(), d.toString(), d.toUTCString(), d.toDateString(), d.toTimeString());
console.log(d.toLocaleString(), d.toLocaleDateString(), d.toLocaleTimeString(), d.getFullYear(), d.getMonth(), d.getDate(), d.getHours(), d.getMinutes(), d.getSeconds(), d.getMilliseconds(), d.getTimezoneOffset());
console.log(Date.parse("2026-12-10"), Date.parse("2026-12-10T10:00:00+09:00"), Date.parse("2026-12-10T10:00:00.5Z"), Date.parse("Thu, 10 Dec 2026 13:05:09 GMT"), Date.parse(d.toString()), Date.parse("Dec 10, 2026 10:00 PM"), Date.parse("12/10/2026"), Date.parse("nope"), Date.parse("2026-13-01"), Date.parse("2026"), Date.parse("+010000-01-01T00:00:00Z"));
const e = new Date(2024, 0, 31); e.setMonth(1);
console.log(e.toISOString(), new Date(NaN).getTime(), new Date(NaN) + "", new Date(8.64e15 + 1).getTime(), new Date(8.64e15).toISOString());
e.setFullYear(2020, 1, 29); e.setHours(25, 61, 61, 1001);
console.log(e.toISOString(), e.getYear(), JSON.stringify({ e }), new Date(-1).toISOString(), new Date(Date.UTC(-1, 0)).toISOString(), new Date(253402300800000).toISOString());
console.log(+new Date(5), new Date(0) + 1, new Date(5) - 1, typeof Date(), new Date(new Date(77)).getTime(), new Date("2020-01-01T00:00:00Z").getTime(), new Date(99, 0).getFullYear(), new Date(2020, 11, 31, 23, 59, 59, 999).getTime());
console.log(Date.UTC(2000, 0), Date.UTC(2000), Date.now() === 0 || typeof Date.now() === "number", new Date(0).setUTCDate(40), new Date(1e12).setMilliseconds(5), new Date(1e12).setSeconds(61), new Date(NaN).setDate(1));
try { new Date(NaN).toISOString() } catch (x) { console.log(x.name + ": " + x.message) }
try { Date.prototype.getTime.call({}) } catch (x) { console.log(x.name + ": " + x.message) }
console.log(new Date(NaN).toJSON(), new Date(0).toJSON(), new Date(0).toGMTString === new Date(0).toUTCString);
const iso = d.toISOString(); console.log(new Date(iso).toISOString() === iso, new Date(Date.parse(iso)).getTime() === d.getTime());
