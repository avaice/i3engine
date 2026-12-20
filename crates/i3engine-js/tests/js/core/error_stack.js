function inner() {
  return new Error("first");
}
const outer = () => inner();
const e = outer();
e.message = "changed";
console.log(e.stack);
console.log(e.stack === e.stack);
const t = (function () {
  try {
    null.x;
  } catch (err) {
    return err;
  }
})();
console.log(t.stack);
class Late extends RangeError {
  constructor() {
    super("late");
    this.name = "Late";
  }
}
console.log(new Late().stack);
const deep = (n) => (n ? deep(n - 1) : new Error("deep"));
console.log(deep(12).stack);
console.log(new Function("return new Error('made')")().stack);
e.stack = "set";
console.log(e.stack);
console.log(Object.getOwnPropertyDescriptor(Error.prototype, "stack").get.call({}));
