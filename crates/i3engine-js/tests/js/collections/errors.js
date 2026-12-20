function t(f) { try { f() } catch (e) { console.log(e.constructor.name + ': ' + e.message) } }
t(() => Map()); t(() => Set()); t(() => WeakMap()); t(() => WeakSet()); t(() => WeakRef({})); t(() => FinalizationRegistry(() => 0));
t(() => Map.prototype.get.call({}, 1)); t(() => Map.prototype.get.call(1, 1)); t(() => Set.prototype.add.call(undefined, 1));
t(() => new Map([1])); t(() => new Map([[1, 2], 'x']));
t(() => new Map().forEach()); t(() => new Set().forEach(1));
t(() => new WeakMap().set(1, 1)); t(() => new WeakSet().add('x')); t(() => new WeakRef(1));
t(() => new WeakMap().get.call(WeakMap.prototype, {}));
t(() => new FinalizationRegistry(1)); t(() => { const f = new FinalizationRegistry(() => 0); const o = {}; f.register(o, o) });
t(() => new FinalizationRegistry(() => 0).register(1, 1)); t(() => new FinalizationRegistry(() => 0).unregister(1));
t(() => Map.groupBy([], 1));
