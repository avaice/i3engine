// 差分テスト用ケース生成 (bun / node)。JS エンジンの RegExp を基準にして examples/diff.rs で突き合わせる。
//   bun tools/gen_diff.js 100000 1 > /tmp/cases.tsv && cargo run --release --example diff < /tmp/cases.tsv
// 各行: パターン(UTF-16 を 4 桁 hex) TAB フラグ TAB 入力(hex) TAB lastIndex TAB 結果
// 結果: ERR / - (不一致) / "s-e,s-e,u,..." (u は未定義)
const N = +process.argv[2] || 1000;
let seed = +process.argv[3] || 1;
function rnd() {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
  return seed / 4294967296;
}
const ri = (n) => Math.floor(rnd() * n);
const pick = (a) => a[ri(a.length)];

const lits = ["a", "b", "c", "A", "B", "_", " ", "1", "\\n", "é", "\\u212a", "k", "s", "\\u017f", "\\x41", "-", "\\.", "\\/", "😀", "\\u{1F600}", "\\u00e9", "É", "Σ", "σ", "ς", "\\c", "\\cA", "\\0", "\\01", "{", "}", "]", "\\8", "{1", "\\u{41}", "\\p{L}", "\\k", "\\_", "\\x4", "\\u12"];
function atom(d, st) {
  const r = ri(24);
  if (r < 9) return pick(lits);
  if (r === 9) return ".";
  if (r === 10) return pick(["\\d", "\\w", "\\s", "\\D", "\\W", "\\S"]);
  if (r === 11) return cls();
  if (r === 12) return pick(["\\b", "\\B", "^", "$"]);
  if (r === 13 && d > 0) { st.groups++; return "(" + alt(d - 1, st) + ")"; }
  if (r === 14 && d > 0) return "(?:" + alt(d - 1, st) + ")";
  if (r === 15 && d > 0) return pick(["(?=", "(?!", "(?<=", "(?<!"]) + alt(d - 1, st) + ")";
  if (r === 16 && st.groups > 0) return "\\" + (1 + ri(st.groups + 1));
  if (r === 17 && d > 0) { st.groups++; st.named = true; return "(?<n" + st.groups + ">" + alt(d - 1, st) + ")"; }
  if (r === 18 && st.named) return "\\k<n" + (1 + ri(st.groups)) + ">";
  if (r === 19) return pick(["\\p{L}", "\\p{Lu}", "\\P{L}", "\\p{Script=Greek}", "\\p{N}", "[\\p{L}--[a-z]]", "\\p{ASCII}", "\\p{Emoji}"]);
  return pick(lits);
}
function cls() {
  const parts = [];
  const n = 1 + ri(3);
  for (let i = 0; i < n; i++) parts.push(pick(["a", "b", "c", "a-c", "A-Z", "0-9", "\\d", "\\w", "\\s", "_", "-", "\\-", "é", "a-é", "\\u212a", "😀", "\\b", "\\]", "\\u{1F600}-\\u{1F64F}", "ſ", "\\W", "x-z", "\\c1", "\\cA", "\\0", "\\8", "[", "\\q{ab|c}", "[a-c]", "--", "&&", "\\p{L}", "\\x41", "\\u0041-\\u0043", "\\d-a", "a-\\d"]));
  return "[" + (ri(3) === 0 ? "^" : "") + parts.join("") + "]";
}
function quant(a) {
  const r = ri(14);
  if (r > 5) return a;
  const q = ["*", "+", "?", "{1,2}", "{2,}", "{0,1}", "{2}"][ri(7)];
  return a + q + (ri(3) === 0 ? "?" : "");
}
function seq(d, st) {
  const n = ri(4);
  let s = "";
  for (let i = 0; i < n; i++) s += quant(atom(d, st));
  return s;
}
function alt(d, st) {
  let s = seq(d, st);
  while (ri(4) === 0) s += "|" + seq(d, st);
  return s;
}
const chars = ["a", "b", "c", "A", "B", "_", " ", "1", "\n", "é", "É", "K", "k", "s", "S", "ſ", "😀", "😁", "-", "\ud83d", "\ude00", "σ", "ς", "Σ", "α", " "];
function input() {
  const n = ri(10);
  let s = "";
  for (let i = 0; i < n; i++) s += pick(chars);
  return s;
}
function vop(d) {
  if (d > 0 && ri(4) === 0) return "[" + (ri(4) === 0 ? "^" : "") + vexpr(d - 1) + "]";
  return pick(["a", "b", "c", "\\w", "\\d", "\\p{L}", "\\p{ASCII}", "[a-c]", "\\q{ab|c|}", "\\q{a|bc}", "\\q{abc|ab|a}", "é", "É", "\\u212a", "k", "\\s", "\\p{Lu}", "\\q{😀|x}", "\\W"]);
}
function vexpr(d) {
  const r = ri(3);
  if (r === 0) return vop(d) + "&&" + vop(d) + (ri(3) === 0 ? "&&" + vop(d) : "");
  if (r === 1) return vop(d) + "--" + vop(d) + (ri(3) === 0 ? "--" + vop(d) : "");
  let s = "";
  const n = 1 + ri(3);
  for (let i = 0; i < n; i++) s += ri(5) === 0 ? pick(["a-c", "x-z", "A-Z", "0-9"]) : vop(d);
  return s;
}
const hex = (s) => { let o = ""; for (let i = 0; i < s.length; i++) o += s.charCodeAt(i).toString(16).padStart(4, "0"); return o; };
const lines = [];
for (let i = 0; i < N; i++) {
  const st = { groups: 0, named: false };
  const p0 = alt(+process.argv[4] || 3, st);
  let f = "d";
  let p = p0;
  for (const c of "gimsuy") if (ri(4) === 0) f += c;
  if (ri(5) === 0) {
    const body = "[" + (ri(4) === 0 ? "^" : "") + vexpr(2) + "]";
    p = ri(2) ? body : body + "+";
    f = f.replace("u", "") + "v";
  }
  if (f.includes("u") && ri(3) === 0) f = f.replace("u", "v");
  for (let k = 0; k < 3; k++) {
    const s = input();
    const li = ri(s.length + 1);
    let res;
    try {
      const re = new RegExp(p, f);
      re.lastIndex = li;
      const m = re.exec(s);
      if (!m) res = "-";
      else res = m.indices.map((x) => (x ? x[0] + "-" + x[1] : "u")).join(",");
    } catch (e) {
      res = "ERR";
    }
    lines.push([hex(p), f, hex(s), li, res].join("\t"));
    if (res === "ERR") break;
  }
}
console.log(lines.join("\n"));
