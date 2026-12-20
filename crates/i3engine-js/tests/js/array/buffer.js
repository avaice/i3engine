function L() { console.log(Array.prototype.map.call(arguments, function (x) { return "" + x }).join(" | ")) }
var b = new ArrayBuffer(16);
L(b.byteLength, new ArrayBuffer().byteLength, ArrayBuffer.isView(b), ArrayBuffer.isView(new Uint8Array(1)), ArrayBuffer.isView(new DataView(b)), ArrayBuffer.isView([]), b instanceof ArrayBuffer);
var u = new Uint8Array(b); for (var i = 0; i < 16; i++) u[i] = i;
var s = b.slice(4, 8); L(s.byteLength, new Uint8Array(s), b.slice(-2).byteLength, b.slice(10, 2).byteLength, b.slice().byteLength, new Uint8Array(b.slice(14)));
s[0] = 1; L(new Uint8Array(s)[0], u[4]);
new Uint8Array(s)[0] = 77; L(u[4]);
try { new ArrayBuffer(-1) } catch (e) { L(e.name, e.message) }
try { ArrayBuffer(1) } catch (e) { L(e.name, e.message) }
try { ArrayBuffer.prototype.slice.call({}) } catch (e) { L(e.name) }
class MyBuf extends ArrayBuffer { }
var mb = new MyBuf(4); L(mb instanceof MyBuf, mb.slice(1) instanceof MyBuf, mb.byteLength);
var v = new DataView(b, 2, 8);
L(v.byteLength, v.byteOffset, v.buffer === b, v.getUint8(0), v.getInt8(0), v.getUint16(0), v.getUint16(0, true), v.getInt32(0), v.getUint32(0, true), v.getUint32(0));
v.setInt16(0, -2); v.setUint16(2, 0x1234, true); v.setInt8(4, 200); v.setUint8(5, 300);
L(u[2], u[3], u[4], u[5], u[6], u[7], v.getInt16(0), v.getInt8(4), v.getUint8(4), v.getUint8(5));
v.setFloat32(0, 1.5); L(v.getFloat32(0), v.getFloat32(0, true), u[2], u[3]);
v.setFloat64(0, 3.141592653589793, true); L(v.getFloat64(0, true), v.getFloat64(0), v.getFloat32(0, true));
v.setUint32(0, 0xdeadbeef); L(v.getUint32(0), v.getInt32(0), v.getUint32(0, true), u[2], u[5]);
v.setInt32(4, -1, true); L(v.getUint32(4, true), v.getUint16(4), v.getInt16(6));
v.setBigInt64(0, -5n); L(v.getBigInt64(0), v.getBigInt64(0, true) < 0n, u[2], u[9]);
v.setBigUint64(0, 7n, true); L(v.getBigUint64(0, true), v.getBigInt64(0, true), u[2]);
try { v.getInt32(6) } catch (e) { L(e.name, e.message) }
try { v.setInt8(8, 1) } catch (e) { L(e.name, e.message) }
try { v.getInt8(-1) } catch (e) { L(e.name, e.message) }
try { v.setBigInt64(0, 1) } catch (e) { L(e.name, e.message) }
try { new DataView({}) } catch (e) { L(e.name, e.message) }
try { new DataView(b, 17) } catch (e) { L(e.name, e.message) }
try { new DataView(b, 8, 9) } catch (e) { L(e.name, e.message) }
try { DataView(b) } catch (e) { L(e.name, e.message) }
try { DataView.prototype.getInt8.call({}, 0) } catch (e) { L(e.name) }
L(new DataView(b).byteLength, new DataView(b, 4).byteLength, v.getInt8.length, v.setInt8.length, v.getInt8.name, v.setFloat64.name);
var shared = new Uint8Array(b, 8, 4); var other = new Uint16Array(b, 8, 2); shared[0] = 1; shared[1] = 2; L(other[0], other.length, shared.buffer === other.buffer);
