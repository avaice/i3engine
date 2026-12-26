// 辞書になった関数の、まだ作っていない prototype
function Dict() {}
Dict.a = 1; Dict.b = 2;
delete Dict.a;
console.log(new Dict() instanceof Dict, Dict.prototype === Dict.prototype, Reflect.construct(Object, [], Dict) instanceof Dict);
