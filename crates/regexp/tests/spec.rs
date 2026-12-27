use regexp::{Regex, Scratch};

fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

const U: &str = "<undef>";

/// 照合してキャプチャ文字列を返す。未参加は "<undef>"
fn m(pat: &str, flags: &str, input: &str) -> Option<Vec<String>> {
    m_at(pat, flags, input, 0)
}

fn m_at(pat: &str, flags: &str, input: &str, start: usize) -> Option<Vec<String>> {
    let re = Regex::new(&u(pat), flags).unwrap_or_else(|e| panic!("/{}/{} compile: {}", pat, flags, e));
    let inp = u(input);
    let mut caps = vec![None; re.capture_count()];
    let mut sc = Scratch::new();
    let found = re.exec(&inp, start, &mut caps, &mut sc);
    // Latin1 のまま渡しても、同じ結果になる
    if let Ok(narrow) = inp.iter().map(|&c| u8::try_from(c)).collect::<Result<Vec<u8>, _>>() {
        let mut same = vec![None; caps.len()];
        assert_eq!(re.exec(&narrow, start, &mut same, &mut sc), found, "/{pat}/{flags} on Latin1 {input:?}");
        if found {
            assert_eq!(same, caps, "/{pat}/{flags} on Latin1 {input:?}");
        }
    }
    if !found {
        return None;
    }
    Some(
        caps.iter()
            .map(|c| match c {
                Some((a, b)) => String::from_utf16_lossy(&inp[*a..*b]),
                None => U.to_string(),
            })
            .collect(),
    )
}

#[track_caller]
fn ok(pat: &str, flags: &str, input: &str, exp: &[&str]) {
    let got = m(pat, flags, input);
    let exp: Vec<String> = exp.iter().map(|s| s.to_string()).collect();
    assert_eq!(got, Some(exp), "/{}/{} on {:?}", pat, flags, input);
}

#[track_caller]
fn no(pat: &str, flags: &str, input: &str) {
    assert_eq!(m(pat, flags, input), None, "/{}/{} on {:?} should fail", pat, flags, input);
}

#[track_caller]
fn bad(pat: &str, flags: &str) {
    assert!(Regex::new(&u(pat), flags).is_err(), "/{}/{} should be a syntax error", pat, flags);
}

#[track_caller]
fn good(pat: &str, flags: &str) {
    if let Err(e) = Regex::new(&u(pat), flags) {
        panic!("/{}/{} should compile: {}", pat, flags, e);
    }
}

#[test]
fn compiles() {
    good("(?:a|b)+", "");
    good("[\\p{L}--[a-z]]", "v");
}

#[track_caller]
fn span(pat: &str, flags: &str, input: &str, start: usize) -> Option<(usize, usize)> {
    let re = Regex::new(&u(pat), flags).unwrap();
    let inp = u(input);
    let mut caps = vec![None; re.capture_count()];
    let mut sc = Scratch::new();
    if re.exec(&inp, start, &mut caps, &mut sc) { caps[0] } else { None }
}

fn span16(pat: &str, flags: &str, inp: &[u16]) -> Option<(usize, usize)> {
    let re = Regex::new(&u(pat), flags).unwrap();
    let mut caps = vec![None; re.capture_count()];
    let mut sc = Scratch::new();
    if re.exec(inp, 0, &mut caps, &mut sc) { caps[0] } else { None }
}

#[test]
fn literals_and_alternation() {
    ok("abc", "", "xxabcxx", &["abc"]);
    no("abc", "", "abd");
    ok("a|ab", "", "abc", &["a"]);
    ok("ab|cd|ef", "", "xxef", &["ef"]);
    ok("", "", "abc", &[""]);
    ok("a||b", "", "b", &[""]);
    ok("(a|ab)(c|bcd)(d*)", "", "abcd", &["abcd", "a", "bcd", ""]);
    no("a.c", "", "a\u{2028}c");
    ok("a.c", "", "abc", &["abc"]);
    ok("a.c", "s", "a\nc", &["a\nc"]);
    no("a.c", "", "a\u{1F600}c");
    ok("a.c", "u", "a\u{1F600}c", &["a\u{1F600}c"]);
    ok("a..c", "", "a\u{1F600}c", &["a\u{1F600}c"]);
}

#[test]
fn quantifiers() {
    ok("a*", "", "aaa", &["aaa"]);
    ok("a*?", "", "aaa", &[""]);
    ok("a+?", "", "aaa", &["a"]);
    ok("a{2}", "", "aaa", &["aa"]);
    ok("a{2,}", "", "aaaa", &["aaaa"]);
    ok("a{2,3}", "", "aaaa", &["aaa"]);
    ok("a{2,3}?", "", "aaaa", &["aa"]);
    no("a{2}", "", "a");
    ok("(ab)*", "", "ababab", &["ababab", "ab"]);
    ok("(ab)+?c", "", "ababc", &["ababc", "ab"]);
    ok("(?:ab){2}", "", "ababab", &["abab"]);
    ok("(a+)+b", "", "aaab", &["aaab", "aaa"]);
    ok("(a*)*", "", "b", &["", "<undef>"]);
    ok("(a*)+", "", "b", &["", ""]);
    ok("(z)((a+)?(b+)?(c))*", "", "zaacbbbcac", &["zaacbbbcac", "z", "ac", "a", "<undef>", "c"]);
    ok("(a*)?", "", "b", &["", "<undef>"]);
    ok("(a|)+", "", "aab", &["aa", "a"]);
    ok("(?:a?)*?b", "", "aab", &["aab"]);
    ok(".*foo", "", "xxfooyyfoozz", &["xxfooyyfoo"]);
    ok(".*?foo", "", "xxfooyyfoozz", &["xxfoo"]);
    ok("x{0}y", "", "xy", &["y"]);
    ok("(a){0}b", "", "ab", &["b", "<undef>"]);
    ok("a{,3}", "", "a{,3}", &["a{,3}"]);
    ok("x{1", "", "x{1", &["x{1"]);
    bad("a{1,2}{3}", "");
}

#[test]
fn quantifier_loops_complex_body() {
    ok("(?:ab|c){2,3}", "", "abcabab", &["abcab"]);
    ok("(?:ab|c){2,3}?", "", "abcabab", &["abc"]);
    ok("(a|b)*c", "", "ababc", &["ababc", "b"]);
    ok("(?:(a)|b)*", "", "ab", &["ab", "<undef>"]);
    ok("(?:(a)|(b))+", "", "ab", &["ab", "<undef>", "b"]);
    ok("(a?){3}", "", "a", &["a", ""]);
    ok("(?:a*){2,}b", "", "aaab", &["aaab"]);
    ok("(a*){2}", "", "aa", &["aa", ""]);
    ok("(?:){5}", "", "x", &[""]);
    ok("(?:a|){2}b", "", "ab", &["ab"]);
    ok("((a)|(b)){2}", "", "ab", &["ab", "b", "<undef>", "b"]);
    ok("^(?:a{2}){2,}$", "", "aaaaaa", &["aaaaaa"]);
}

#[test]
fn classes() {
    ok("[abc]+", "", "xxcabx", &["cab"]);
    ok("[^abc]+", "", "abxyzc", &["xyz"]);
    ok("[a-c]+", "", "xxabcdd", &["abc"]);
    ok("[a-]+", "", "a-a", &["a-a"]);
    ok("[-a]+", "", "a-a", &["a-a"]);
    no("[]a]", "", "a");
    no("[]a]", "", "a]");
    no("[]", "", "a");
    ok("[^]", "", "\n", &["\n"]);
    ok("[\\d]+", "", "a123", &["123"]);
    ok("[\\D]+", "", "12ab34", &["ab"]);
    ok("[\\w-]+", "", "ab-cd e", &["ab-cd"]);
    ok("[\\s]+", "", "a \t\u{a0}\u{feff}b", &[" \t\u{a0}\u{feff}"]);
    ok("[\\b]", "", "\u{8}", &["\u{8}"]);
    ok("[\\-]", "", "-", &["-"]);
    ok("[\\]]", "", "]", &["]"]);
    ok("[a\\]b]+", "", "a]b", &["a]b"]);
    ok("[\\u0041-\\u0043]+", "", "ABCD", &["ABC"]);
    ok("[\\x41-\\x43]+", "", "ABCD", &["ABC"]);
    ok("\\w+", "", "héllo_1", &["h"]);
    ok("\\s+", "", "a\u{2003}\u{3000}b", &["\u{2003}\u{3000}"]);
    ok("\\S+", "", "  ab  ", &["ab"]);
    ok("\\d+", "", "x٣٤12", &["12"]);
    ok("[\\d-x]+", "", "1-x", &["1-x"]); // Annex B
    bad("[\\d-x]", "u");
    bad("[b-a]", "");
    ok("[\\u{61}]", "u", "a", &["a"]);
    ok("[\u{1F600}-\u{1F64F}]", "u", "x\u{1F610}", &["\u{1F610}"]);
}

#[test]
fn anchors_and_boundaries() {
    ok("^abc", "", "abc", &["abc"]);
    no("^abc", "", "xabc");
    no("^b", "", "a\nb");
    ok("^b", "m", "a\nb", &["b"]);
    ok("a$", "m", "a\nb", &["a"]);
    no("a$", "", "a\nb");
    ok("a$", "", "ba", &["a"]);
    ok("\\bfoo\\b", "", "a foo b", &["foo"]);
    no("\\bfoo\\b", "", "afoob");
    ok("\\Boo\\B", "", "foob", &["oo"]);
    ok("\\b", "", "a", &[""]);
    no("\\b", "", " ");
    ok("^$", "", "", &[""]);
    ok("^\\s*$", "", "  \t", &["  \t"]);
    ok("(?:^|,)a", "", "x,a", &[",a"]);
    ok("^a|^b", "", "b", &["b"]);
    ok("(^a)", "m", "x\na", &["a", "a"]);
}

#[test]
fn groups_and_backrefs() {
    ok("(a)(b)?\\1", "", "aa", &["aa", "a", "<undef>"]);
    ok("(a)\\1", "", "aa", &["aa", "a"]);
    ok("\\1(a)", "", "a", &["a", "a"]);
    ok("(a\\1)", "", "aa", &["a", "a"]);
    ok("(?<x>a)\\k<x>", "", "aa", &["aa", "a"]);
    ok("\\k<x>(?<x>a)", "", "a", &["a", "a"]);
    ok("(?<a>.)(?<b>.)\\k<b>\\k<a>", "", "abba", &["abba", "a", "b"]);
    ok("(a)|b\\1", "", "b", &["b", "<undef>"]);
    ok("(?:(a)|b)\\1", "", "b", &["b", "<undef>"]);
    ok("(\\w+) \\1", "", "hello hello", &["hello hello", "hello"]);
    ok("(a)\\1", "i", "aA", &["aA", "a"]);
    ok("(.)\\1", "", "abccd", &["cc", "c"]);
    // Annex B: 存在しない後方参照は 8 進
    ok("\\1", "", "\u{1}", &["\u{1}"]);
    ok("(a)\\2", "", "a\u{2}", &["a\u{2}", "a"]);
    ok("\\8", "", "8", &["8"]);
    ok("\\0", "", "\u{0}", &["\u{0}"]);
    ok("\\101", "", "A", &["A"]);
    ok("\\1010", "", "A0", &["A0"]);
    ok("\\377", "", "\u{ff}", &["\u{ff}"]);
    ok("\\400", "", " 0", &[" 0"]);
    bad("\\1", "u");
    bad("(a)\\2", "u");
    bad("\\00", "u");
    ok("(?<n>a)", "", "a", &["a", "a"]);
    bad("(?<n>a)(?<n>b)", "");
    bad("\\k<n>(?<m>a)", "");
    bad("(?<1a>x)", "");
    ok("(?<$_é>a)", "", "a", &["a", "a"]);
    ok("(?<\\u0061b>x)\\k<ab>", "", "xx", &["xx", "x"]);
    ok("\\k<a>", "", "k<a>", &["k<a>"]); // 名前つきグループが無ければ \k は恒等
    bad("\\k<a>", "u");
    bad("(?<a", "");
}

#[test]
fn lookaround() {
    ok("a(?=b)", "", "ab", &["a"]);
    no("a(?=b)", "", "ac");
    ok("a(?!b)", "", "ac", &["a"]);
    no("a(?!b)", "", "ab");
    ok("(?<=a)b", "", "ab", &["b"]);
    no("(?<=a)b", "", "cb");
    ok("(?<!a)b", "", "cb", &["b"]);
    no("(?<!a)b", "", "ab");
    ok("(?<=\\$)\\d+(\\.\\d*)?", "", "cost $10.50", &["10.50", ".50"]);
    ok("(?<=(\\d+)(\\d+))$", "", "1053", &["", "1", "053"]);
    ok("(?<=\\1(a))b", "", "aab", &["b", "a"]);
    ok("(?<=([abc])+)d", "", "abcd", &["d", "a"]);
    ok("(?=(a+))a*b\\1", "", "baaabac", &["aba", "a"]);
    ok("(?=(a+))", "", "baaabac", &["", "aaa"]);
    ok("(.*?)a(?!(a+)b\\2c)\\2(.*)", "", "baaabaac", &["baaabaac", "ba", "<undef>", "abaac"]);
    ok("(?!(a))b", "", "b", &["b", "<undef>"]);
    ok("(?<=ab(?=c)\\wd)e", "", "abcde", &["e"]);
    ok("(?<=^abc)def", "", "abcdef", &["def"]);
    ok("(?<=a|bc)d", "", "bcd", &["d"]);
    ok("(?<!abc)\\w\\w\\w", "", "abcdef", &["abc"]);
    ok("(?=a)*a", "", "a", &["a"]); // Annex B: 先読みに量指定子
    bad("(?=a)*", "u");
    bad("(?<=a)*", "");
    ok("(?<=\\b)a", "", "a", &["a"]);
    ok("(?<=a{2})b", "", "aab", &["b"]);
    ok("(?<=a+?)b", "", "aab", &["b"]);
}

#[test]
fn case_insensitive() {
    ok("abc", "i", "xABCx", &["ABC"]);
    ok("[a-c]+", "i", "ABCabc", &["ABCabc"]);
    ok("[^a]", "i", "Ab", &["b"]);
    ok("\\u0131", "i", "\u{131}", &["\u{131}"]);
    no("i", "i", "\u{131}");
    no("\u{17f}", "i", "s"); // 非 u: ſ は s に大文字化されない (ASCII 規則)
    ok("\u{17f}", "iu", "S", &["S"]);
    ok("\u{212a}", "iu", "k", &["k"]);
    no("\u{212a}", "i", "k");
    ok("\\w", "iu", "\u{17f}", &["\u{17f}"]);
    no("\\w", "i", "\u{17f}");
    no("\\W", "iu", "S");
    no("\\W", "iu", "\u{17f}");
    ok("\u{e9}", "i", "\u{c9}", &["\u{c9}"]);
    ok("\u{3a3}", "i", "\u{3c2}", &["\u{3c2}"]); // Σ と ς
    ok("\u{3c3}", "i", "\u{3c2}", &["\u{3c2}"]);
    ok("\u{df}", "i", "\u{df}", &["\u{df}"]);
    no("\u{df}", "i", "SS");
    ok("\u{10400}", "iu", "\u{10428}", &["\u{10428}"]);
    ok("[\u{10400}]", "iu", "\u{10428}", &["\u{10428}"]);
    ok("(?<=a)B", "i", "ab", &["b"]);
    ok("\\bA\\b", "i", "a", &["a"]);
    ok("[\\u0390]", "iu", "\u{1fd3}", &["\u{1fd3}"]);
    ok("[^\\W]", "iu", "\u{17f}", &["\u{17f}"]);
    ok("\\P{Lu}", "iu", "A", &["A"]);
    no("\\P{Lu}", "iv", "A");
    ok("\\p{Lu}", "i", "p{Lu}", &["p{Lu}"]);
    ok("[\\p{Lu}]", "iu", "a", &["a"]);
}

#[test]
fn escapes() {
    ok("\\n\\r\\t\\f\\v", "", "\n\r\t\u{c}\u{b}", &["\n\r\t\u{c}\u{b}"]);
    ok("\\cJ", "", "\n", &["\n"]);
    ok("\\cj", "", "\n", &["\n"]);
    ok("\\c", "", "\\c", &["\\c"]);
    ok("\\c1", "", "\\c1", &["\\c1"]);
    ok("[\\c1]", "", "\u{11}", &["\u{11}"]);
    ok("[\\c_]+", "", "\u{1f}", &["\u{1f}"]);
    ok("[\\c]", "", "c", &["c"]);
    bad("\\c", "u");
    ok("\\x41", "", "A", &["A"]);
    ok("\\xZ", "", "xZ", &["xZ"]);
    bad("\\xZ", "u");
    ok("\\u0041", "", "A", &["A"]);
    ok("\\uZ", "", "uZ", &["uZ"]);
    ok("\\u{41}", "", "u".repeat(41).as_str(), &["u".repeat(41).as_str()]);
    ok("\\u{41}", "u", "A", &["A"]);
    ok("\\u{1F600}", "u", "\u{1F600}", &["\u{1F600}"]);
    ok("\\ud83d\\ude00", "u", "\u{1F600}", &["\u{1F600}"]);
    ok("\\ud83d\\ude00", "", "\u{1F600}", &["\u{1F600}"]);
    bad("\\u{110000}", "u");
    ok("\\/", "", "/", &["/"]);
    ok("\\-", "", "-", &["-"]);
    bad("\\-", "u");
    ok("[\\-]", "u", "-", &["-"]);
    ok("\\a", "", "a", &["a"]);
    bad("\\a", "u");
    ok("a{", "", "a{", &["a{"]);
    bad("a{", "u");
    ok("}", "", "}", &["}"]);
    bad("}", "u");
    ok("]", "", "]", &["]"]);
    bad("]", "u");
    bad("(", "");
    bad(")", "");
    bad("[", "");
    bad("*", "");
    bad("a**", "");
    bad("+a", "");
    bad("?", "");
    bad("{1}", "");
    bad("a{2,1}", "");
    bad("\\", "");
    bad("(?", "");
    bad("(?x)", "");
    ok("{", "", "{", &["{"]);
    ok("x{1}{", "", "x{", &["x{"]);
}

#[test]
fn flags_validation() {
    assert!(Regex::new(&u("a"), "gg").is_err());
    assert!(Regex::new(&u("a"), "x").is_err());
    assert!(Regex::new(&u("a"), "uv").is_err());
    assert!(Regex::new(&u("a"), "dgimsvy").is_ok());
    assert!(Regex::new(&u("a"), "dgimsuy").is_ok());
    let r = Regex::new(&u("a"), "gi").unwrap();
    assert!(r.flags().global && r.flags().ignore_case && !r.flags().sticky);
    assert_eq!(r.flags().to_string(), "gi");
}

#[test]
fn sticky_and_start() {
    assert_eq!(span("a", "y", "ba", 0), None);
    assert_eq!(span("a", "y", "ba", 1), Some((1, 2)));
    assert_eq!(span("a", "", "ba", 0), Some((1, 2)));
    assert_eq!(span("a", "", "ba", 2), None);
    assert_eq!(span("^a", "y", "ab", 0), Some((0, 1)));
    assert_eq!(span("^a", "", "ab", 1), None);
    assert_eq!(span("^a", "m", "b\na", 1), Some((2, 3)));
    assert_eq!(span("", "", "ab", 2), Some((2, 2)));
    assert_eq!(span("", "", "ab", 3), None);
    assert_eq!(span("\\d+", "g", "a12b345", 3), Some((4, 7)));
    assert_eq!(span("b|", "y", "ab", 0), Some((0, 0)));
}

#[test]
fn unicode_mode() {
    ok("^.$", "u", "\u{1F600}", &["\u{1F600}"]);
    no("^.$", "", "\u{1F600}");
    ok("^..$", "", "\u{1F600}", &["\u{1F600}"]);
    assert_eq!(span16("\\ud83d", "", &[0xD83D, 0xDE00]), Some((0, 1)));
    no("\\ud83d", "u", "\u{1F600}");
    no("\\ude00", "u", "\u{1F600}");
    ok("^[^x]$", "u", "\u{1F600}", &["\u{1F600}"]);
    no("^[^x]$", "", "\u{1F600}");
    ok("\u{1F600}+", "u", "\u{1F600}\u{1F600}", &["\u{1F600}\u{1F600}"]);
    ok("(?<=\u{1F600})a", "u", "\u{1F600}a", &["a"]);
    ok("(?<=.)a", "u", "\u{1F600}a", &["a"]);
    ok("(?<=^.)a", "u", "\u{1F600}a", &["a"]);
    ok(".*", "u", "a\u{1F600}b", &["a\u{1F600}b"]);
    ok(".*?b", "u", "a\u{1F600}b", &["a\u{1F600}b"]);
    ok("[\u{1F600}]", "u", "\u{1F600}", &["\u{1F600}"]);
    ok("\\u{1F600}{2}", "u", "\u{1F600}\u{1F600}", &["\u{1F600}\u{1F600}"]);
    // 対の途中からは始まらない
    assert_eq!(span("\\ude00", "", "\u{1F600}", 0), Some((1, 2)));
    assert_eq!(span(".", "u", "\u{1F600}", 1), Some((0, 2)));
    assert_eq!(span("$", "u", "\u{1F600}", 0), Some((2, 2)));
    ok("\\u{1d306}", "u", "\u{1d306}", &["\u{1d306}"]);
    ok("(?:\u{1F600}|a)+", "u", "a\u{1F600}a", &["a\u{1F600}a"]);
    ok("(.)\\1", "u", "\u{1F600}\u{1F600}", &["\u{1F600}\u{1F600}", "\u{1F600}"]);
}

#[test]
fn property_escapes() {
    ok("\\p{L}+", "u", "12héllo_", &["héllo"]);
    ok("\\P{L}+", "u", "ab12cd", &["12"]);
    ok("\\p{Lu}", "u", "aB", &["B"]);
    ok("\\p{Uppercase_Letter}", "u", "aB", &["B"]);
    ok("\\p{General_Category=Lu}", "u", "aB", &["B"]);
    ok("\\p{gc=Lu}", "u", "aB", &["B"]);
    ok("\\p{Nd}+", "u", "a\u{663}\u{664}1", &["\u{663}\u{664}1"]);
    ok("\\p{Script=Greek}+", "u", "abc\u{3b1}\u{3b2}", &["\u{3b1}\u{3b2}"]);
    ok("\\p{sc=Grek}+", "u", "abc\u{3b1}\u{3b2}", &["\u{3b1}\u{3b2}"]);
    ok("\\p{Script_Extensions=Latin}", "u", "\u{3b1}a", &["a"]);
    ok("\\p{scx=Hira}", "u", "a\u{3041}", &["\u{3041}"]);
    ok("\\p{Script=Han}+", "u", "ab\u{6f22}\u{5b57}", &["\u{6f22}\u{5b57}"]);
    ok("\\p{Emoji}", "u", "a\u{1F600}", &["\u{1F600}"]);
    ok("\\p{Extended_Pictographic}", "u", "a\u{1F600}", &["\u{1F600}"]);
    ok("\\p{ASCII}+", "u", "\u{e9}ab", &["ab"]);
    ok("\\p{Any}", "u", "x", &["x"]);
    ok("\\p{Assigned}", "u", "x", &["x"]);
    no("\\p{Assigned}", "u", "\u{378}");
    ok("\\p{Cn}", "u", "\u{378}", &["\u{378}"]);
    ok("\\p{ID_Start}+", "u", "1ab", &["ab"]);
    ok("\\p{White_Space}", "u", "a b", &[" "]);
    ok("\\p{Alphabetic}+", "u", "1ab2", &["ab"]);
    ok("\\p{Lowercase}", "u", "Ab", &["b"]);
    ok("\\p{LC}+", "u", "1aB2", &["aB"]);
    ok("\\p{P}+", "u", "a!?b", &["!?"]);
    ok("[\\p{L}\\p{N}]+", "u", "-a1-", &["a1"]);
    ok("[^\\p{L}]+", "u", "ab12cd", &["12"]);
    ok("\\p{Sc}", "u", "a$", &["$"]);
    ok("\\p{Hex_Digit}+", "u", "xyzdeadbeef", &["deadbeef"]);
    ok("\\p{Zs}", "u", "a\u{a0}", &["\u{a0}"]);
    assert_eq!(span16("\\p{Cs}", "u", &[0x61, 0xD800]), Some((1, 2)));
    bad("\\p{Foo}", "u");
    bad("\\p{lu}", "u");
    bad("\\p{Script=Foo}", "u");
    bad("\\p", "u");
    bad("\\p{L", "u");
    bad("\\p{Script}", "u");
    bad("\\p{Lu=Lu}", "u");
    ok("\\p{L}", "", "p{L}", &["p{L}"]);
    ok("\\P{L}", "", "P{L}", &["P{L}"]);
}

#[test]
fn unicode_sets() {
    ok("[\\w--\\d]+", "v", "12ab34", &["ab"]);
    ok("[\\p{L}&&\\p{ASCII}]+", "v", "\u{e9}ab", &["ab"]);
    ok("[[a-z]--[aeiou]]+", "v", "aebcdi", &["bcd"]);
    ok("[\\q{abc|d}x]", "v", "abc", &["abc"]);
    ok("[\\q{abc|d}x]", "v", "xabc", &["x"]);
    ok("[\\q{abc|ab}]", "v", "abc", &["abc"]);
    ok("[\\q{}]", "v", "a", &[""]);
    ok("^[\\q{a|bc}--\\q{a}]$", "v", "bc", &["bc"]);
    no("^[\\q{a|bc}--\\q{a}]$", "v", "a");
    ok("[a-c[x-z]]+", "v", "abxyd", &["abxy"]);
    ok("[^[a-c]]", "v", "ab-", &["-"]);
    ok("[\\p{L}--[a-z]]", "v", "ab\u{e9}", &["\u{e9}"]);
    ok("[a&&a]", "v", "a", &["a"]);
    bad("[a&&b--c]", "v");
    bad("[(]", "v");
    bad("[a-z&&b]", "v");
    bad("[^\\q{ab}]", "v");
    bad("[a&&&b]", "v");
    bad("[&&]", "v");
    ok("[\\&]", "v", "&", &["&"]);
    bad("[a-z--b]", "v");
    ok("[\\p{Lu}]", "vi", "a", &["a"]);
    no("[^\\p{Lu}]", "vi", "a");
    bad("[[a]", "v");
}

#[test]
fn empty_loops_and_reset() {
    ok("(?:a*)*b", "", "aab", &["aab"]);
    ok("(a*)*", "", "aa", &["aa", "aa"]);
    ok("(?:a|b*)*c", "", "abbc", &["abbc"]);
    ok("(a?)*?b", "", "aab", &["aab", "a"]);
    ok("(?:(a)|b)*?c", "", "abc", &["abc", "<undef>"]);
    ok("(a|(b))*", "", "ba", &["ba", "a", "<undef>"]);
    ok("(?:\\b|a)*", "", "a", &["a"]);
    ok("(?:(?=a)|b)*c", "", "bbc", &["bbc"]);
    ok("(\\2a|(b))*", "", "bba", &["bba", "a", "<undef>"]);
    ok("(?:a{0,2})*?b", "", "aaab", &["aaab"]);
    ok("(?:^|a)+", "", "aa", &["aa"]);
    ok("(a*)+?b", "", "aab", &["aab", "aa"]);
    ok("(a*)*b", "", "b", &["b", "<undef>"]);
    ok("(a*){2,}b", "", "b", &["b", ""]);
    ok("(?:(a)?){2}", "", "a", &["a", "<undef>"]);
}

#[test]
fn practical_patterns() {
    ok("[a-z0-9._%+-]+@[a-z0-9.-]+\\.[a-z]{2,}", "i", "mail: Foo.Bar@Example.COM!", &["Foo.Bar@Example.COM"]);
    ok(
        "^(https?):\\/\\/([^\\/?#:]+)(?::(\\d+))?([^?#]*)(?:\\?([^#]*))?(?:#(.*))?$",
        "",
        "https://example.com:8080/a/b?x=1#top",
        &["https://example.com:8080/a/b?x=1#top", "https", "example.com", "8080", "/a/b", "x=1", "top"],
    );
    ok("\\s+", "", "a  b", &["  "]);
    ok("^\\s+|\\s+$", "g", "  a  ", &["  "]);
    ok("(\\d{4})-(\\d{2})-(\\d{2})", "", "on 2024-03-09.", &["2024-03-09", "2024", "03", "09"]);
    ok("#([0-9a-f]{3}){1,2}\\b", "i", "color #FFaa00;", &["#FFaa00", "a00"]);
    ok("^(?:[a-z]+\\.)*[a-z]+$", "", "a.b.c", &["a.b.c"]);
    ok("\"(?:[^\"\\\\]|\\\\.)*\"", "", "x \"a\\\"b\" y", &["\"a\\\"b\""]);
    ok("<(\\w+)[^>]*>(.*?)<\\/\\1>", "", "<b class=x>hi</b>", &["<b class=x>hi</b>", "b", "hi"]);
    ok("/\\*[\\s\\S]*?\\*/", "", "a /* x\ny */ b", &["/* x\ny */"]);
}

#[test]
fn api_details() {
    let re = Regex::new(&u("(?<y>\\d+)-(?<m>\\d+)"), "").unwrap();
    assert_eq!(re.capture_count(), 3);
    let names = re.group_names();
    assert_eq!(names.len(), 2);
    assert_eq!(names[0], (u("y"), 1));
    assert_eq!(names[1], (u("m"), 2));
    // caps が短くてもよい
    let mut caps = vec![None; 1];
    let mut sc = Scratch::new();
    assert!(re.exec(&u("12-34"), 0, &mut caps, &mut sc));
    assert_eq!(caps[0], Some((0, 5)));
    // Scratch の使い回し
    for _ in 0..3 {
        let mut caps = vec![None; 3];
        assert!(re.exec(&u("x 1-2"), 0, &mut caps, &mut sc));
        assert_eq!(caps[2], Some((4, 5)));
    }
}

#[test]
fn long_inputs_do_not_overflow() {
    let s = "a".repeat(200_000);
    ok("(?:a|b)*$", "", &s, &[&s]);
    ok("(a)*$", "", &s, &[&s, "a"]);
    ok("^(?:a+)+$", "", &s, &[&s]);
    no("^(?:a|b)*c", "", &s);
}

#[test]
fn unicode_sets_static_strings_rule() {
    good("[^\\q{a}]", "v");
    good("[^\\q{ab|c}&&x]", "v");
    bad("[^\\q{ab|c}--\\q{ab}]", "v");
    good("[^x--\\q{ab}]", "v");
    bad("[^\\q{ab|c}]", "v");
    bad("[^\\q{}]", "v");
    bad("[^x\\q{ab}]", "v");
    ok("[\\q{ab|c}&&\\q{c|d}]", "v", "dc", &["c"]);
}

#[test]
fn extra_caps_and_mid_pair_start() {
    let re = Regex::new(&u("(a)"), "").unwrap();
    let mut caps = vec![Some((9, 9)); 4];
    let mut sc = Scratch::new();
    assert!(re.exec(&u("a"), 0, &mut caps, &mut sc));
    assert_eq!(caps, vec![Some((0, 1)), Some((0, 1)), None, None]);
    // u モードで対の途中を指す start は対の先頭に戻る
    assert_eq!(span("\\S", "u", "\u{1F600}", 1), Some((0, 2)));
    assert_eq!(span("\\S", "", "\u{1F600}", 1), Some((1, 2)));
}

#[test]
fn latin1_inputs() {
    ok("caf(é)", "", "un café", &["café", "é"]);
    ok("É\\b|É$", "i", "café", &["é"]);
    ok("Ÿ", "i", "ÿ", &["ÿ"]);
    ok("\\u017f\\u212a", "iu", "sk", &["sk"]);
    no("\\u017f", "i", "s");
    ok("(ÿ+)-\\1$", "", "ÿÿ-ÿÿ", &["ÿÿ-ÿÿ", "ÿÿ"]);
    ok("(?<=\\1(é))x", "", "ééx", &["x", "é"]);
    ok("[^\\x00-\\x7f]+", "", "abc\u{a0}ß", &["\u{a0}ß"]);
    no("[\\u0100-\\uffff]", "", "é");
    no("あ", "", "B0");
}
