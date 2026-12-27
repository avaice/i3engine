// with の引数の変換でバッファが伸びても、結果の長さは変わらず、その外には書かない
const near = [];
for (let i = 0; i < 64; i++) near.push(new Uint8Array(8));
let dirty = 0;
let lengths = new Set();
for (let index = 8; index < 4096; index++) {
  const buffer = new ArrayBuffer(8, { maxByteLength: 8192 });
  const result = new Uint8Array(buffer).with(index, { valueOf() { buffer.resize(8192); return 65; } });
  lengths.add(result.length);
  if (near.some(a => a.some(x => x))) dirty++;
}
console.log([...lengths].join(), dirty);
console.log(new Uint8Array([1, 2, 3]).toReversed().join(), new Uint16Array([1, 2, 3]).toReversed().join(), new Float64Array([1.5, 2]).toReversed().join());
