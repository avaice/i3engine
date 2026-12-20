// Object / Symbol / Array の組み込みが入ってから動く
const m = new Map([[-0, 4]]);
console.log(Object.is([...m.keys()][0], 0), Map.prototype[Symbol.iterator] === Map.prototype.entries);
console.log(Object.prototype.toString.call(new Map()), Object.prototype.toString.call(new Set()), Object.prototype.toString.call(new WeakMap()));
console.log(Object.prototype.toString.call(new WeakSet()), Object.prototype.toString.call(new WeakRef({})), Object.prototype.toString.call(new FinalizationRegistry(() => 0)));
console.log(Object.prototype.toString.call(new Map().keys()), Object.prototype.toString.call(new Set().values()));
console.log(Map[Symbol.species] === Map, Set[Symbol.species] === Set, Map.prototype.constructor === Map);
console.log(Set.prototype.keys === Set.prototype.values, Set.prototype[Symbol.iterator] === Set.prototype.values);
const it = new Map().keys(); console.log(it[Symbol.iterator]() === it);
const d = Object.getOwnPropertyDescriptor(Map.prototype, 'size');
console.log(typeof d.get, d.set, d.get.name, d.enumerable, d.configurable);
try { d.get.call({}) } catch (e) { console.log(e.message) }
try { Map.prototype.keys.call(new Set()) } catch (e) { console.log(e.message) }
console.log([...new Set([3, 1, 3, 2])].join(), Array.from(new Map([[1, 2]])).join('|'));

// 反復子が閉じられる
let closed = 0; const iter = { [Symbol.iterator]() { return { next() { return { value: 5, done: false } }, return() { closed++; return {} } } } };
try { new Map(iter) } catch (e) { console.log(e.message) } console.log(closed);
