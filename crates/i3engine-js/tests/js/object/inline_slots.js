// One property site, alternating inline and out-of-line slots, then a getter.
function read(o) { return o.x; }
function write(o, x) { o.x = x; }
const a = {x:1};
const b = {a:1,b:2,c:3,d:4,e:5,f:6,g:7,h:8,i:9,j:10,k:11,l:12,x:2};
let hits = 0;
const proto = { get x() { ++hits; return this.y; } };
const c = Object.create(proto);
c.y = 3;
for (let i = 0; i < 4; ++i) {
    write(a,i);
    write(b,10+i);
    console.log(read(a), read(a), read(b), read(b), read(c), read(c));
}
Object.defineProperty(b, "x", { get() { ++hits; return 99; }, configurable:true });
console.log(read(b), read(b), hits);
delete b.x;
console.log(read(b), read(a), read(c), hits);
