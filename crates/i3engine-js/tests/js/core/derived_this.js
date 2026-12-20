function t(name, f) { try { console.log(name, f()); } catch (e) { console.log(name, "THROW", String(e)); } }
class A { constructor() { this.a = 1; } }
t("var before super", () => { class B extends A { constructor(x) { var f = 3 % 2; super(); this[f] = 1; } } return new B()[1]; });
t("arrow uses this", () => { class B extends A { constructor() { super(); this.f = () => this.a; } } return new B().f(); });
t("arrow before super", () => { class B extends A { constructor() { var g = () => this.a; super(); this.r = g(); } } return new B().r; });
t("nested arrow", () => { class B extends A { constructor() { super(); this.f = () => () => this.a; } } return new B().f()(); });
t("try", () => { class B extends A { constructor() { super(); try { this.x = 1; } catch (e) {} finally { this.y = 2; } } } return new B().y; });
t("many locals", () => { class B extends A { constructor(a, b, c, e) { var f = 1; super(); let m = 2; for (const k of [1, 2]) { this[k] = () => this.a + m + k; } a = this[1](); this.r = a; } } return new B().r; });
t("base is function", () => { function F() { this.q = 5; } class B extends F { constructor() { super(); this.z = this.q; } } return new B().z; });
t("base returns obj", () => { function F() { return { q: 6 }; } class B extends F { constructor() { super(); this.z = this.q; } } return new B().z; });
t("2 levels", () => { class M extends A { constructor() { super(); this.m = 1; } } class B extends M { constructor(a,b,c,e) { var f = 1; super(); this.z = this.m + this.a; } } return new B().z; });
t("extends member", () => { var g = {}; g.oo = class { constructor() { this.q = 7; } }; g.Q = class extends g.oo { constructor(a) { var f = 2; super(); this.z = this.q; } }; return new g.Q().z; });
t("this in cond", () => { class B extends A { constructor(a) { super(); if (a = this.a) this.z = a, this.w = new A(this); this.k = this.z; } } return new B().k; });
t("arg default", () => { class B extends A { constructor(a = 1) { super(); this.z = a; } } return new B().z; });
t("destructure", () => { class B extends A { constructor({ a }) { super(); this.z = a; } } return new B({ a: 4 }).z; });
t("super in call arg", () => { class B extends A { constructor() { var q = [super(), this.a]; this.z = q[1]; } } return new B().z; });
t("eval-ish closure var", () => { class B extends A { constructor(a) { var f = 5; super(); this.g = function () { return f; }; this.h = () => f + this.a; } } return new B().h(); });
t("default derived", () => { class M extends A {} class B extends M { constructor() { super(); this.z = this.a; } } return new B().z; });
t("Reflect.construct", () => { class B extends A { constructor() { super(); this.z = 2; } } return Reflect.construct(B, []).z; });
t("call via create", () => { class B extends A { constructor() { super(); this.z = 3; } static create() { return new B(); } } return B.create().z; });
