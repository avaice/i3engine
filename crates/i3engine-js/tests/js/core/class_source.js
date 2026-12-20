class A { constructor() { this.x = 1; } m() {} }
console.log(String(A));
class B extends A {}
console.log(String(B));
const C = class { constructor(a) { this.a = a; } };
console.log(String(C));
console.log(String(new C(2).constructor === C));
console.log(String(A.prototype.m));
