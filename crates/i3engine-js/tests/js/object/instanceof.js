class A {}
class B extends A {}
class C { static [Symbol.hasInstance](v) { return v === 1; } }
const bound = B.bind();
console.log(new B() instanceof A, {} instanceof A, 1 instanceof A, 1 instanceof C, new B() instanceof bound);
for (const target of [() => 1, {}, 1]) {
  try {
    ({}) instanceof target;
  } catch (e) {
    console.log(e.constructor.name);
  }
}
