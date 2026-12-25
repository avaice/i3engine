// 引数の変換でバッファの大きさが変わったら、アクセスの前に確かめ直す
function check(name, T, after, f) {
  const num = T === BigInt64Array ? BigInt : Number;
  for (const at of ["index", "value"]) {
    if (at === "value" && name === "load") continue;
    const buf = new ArrayBuffer(64, { maxByteLength: 64 });
    const ta = new T(buf);
    const last = ta.length - 1;
    const change = v => ({ valueOf() { after === "detach" ? buf.transfer() : buf.resize(after); return v; } });
    let r;
    try {
      r = String(f(ta, at === "index" ? change(last) : last, at === "value" ? change(num(1)) : num(1), num(0)));
    } catch (e) {
      r = e.name;
    }
    console.log(name, T.name, after, at, r);
  }
}
const ops = {
  load: (ta, i) => Atomics.load(ta, i),
  store: (ta, i, v) => Atomics.store(ta, i, v),
  add: (ta, i, v) => Atomics.add(ta, i, v),
  exchange: (ta, i, v) => Atomics.exchange(ta, i, v),
  compareExchange: (ta, i, v, z) => Atomics.compareExchange(ta, i, z, v),
};
for (const name in ops)
  for (const T of [Int8Array, Int32Array, BigInt64Array])
    for (const after of [64, 32, "detach"]) check(name, T, after, ops[name]);

// 縮んでも範囲に残る要素は読み書きできる
const buf = new ArrayBuffer(16, { maxByteLength: 16 });
const ta = new Int32Array(buf);
console.log(Atomics.add(ta, 1, { valueOf() { buf.resize(8); return 5; } }), Atomics.load(ta, 1));
