// html5lib-tests の tokenizer を回す

use super::json::{self, Json};
use crate::atom::{Atom, Atoms};
use crate::tokenizer::{DoctypeToken, Sink, State, Switch, Tag, Tokenizer};

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Doctype(Option<String>, Option<String>, Option<String>, bool),
    Start(String, Vec<(String, String)>, bool),
    End(String),
    Comment(String),
    Chars(String),
    Pi(String, String),
}

struct Recorder {
    atoms: Atoms,
    tokens: Vec<Token>,
}

impl Recorder {
    fn chars(&mut self, s: &str) {
        if let Some(Token::Chars(last)) = self.tokens.last_mut() {
            last.push_str(s);
        } else {
            self.tokens.push(Token::Chars(s.to_string()));
        }
    }
}

impl Sink for Recorder {
    fn atoms(&mut self) -> &mut Atoms {
        &mut self.atoms
    }

    fn text(&mut self, s: &str) {
        self.chars(s);
    }

    fn nul(&mut self) {
        self.chars("\0");
    }

    fn start_tag(&mut self, tag: Tag) -> Switch {
        let mut attrs: Vec<(String, String)> =
            tag.attrs.iter().map(|a| (self.atoms.name(a.name).to_string(), tag.value(a).to_string())).collect();
        attrs.sort();
        self.tokens.push(Token::Start(self.atoms.name(tag.name).to_string(), attrs, tag.self_closing));
        Switch::None
    }

    fn end_tag(&mut self, name: Atom) {
        self.tokens.push(Token::End(self.atoms.name(name).to_string()));
    }

    fn comment(&mut self, data: &str) {
        self.tokens.push(Token::Comment(data.to_string()));
    }

    fn pi(&mut self, target: &str, data: &str) {
        self.tokens.push(Token::Pi(target.to_string(), data.to_string()));
    }

    fn doctype(&mut self, d: DoctypeToken) {
        let s = |v: Option<&str>| v.map(str::to_string);
        self.tokens.push(Token::Doctype(s(d.name), s(d.public_id), s(d.system_id), !d.force_quirks));
    }

    fn eof(&mut self) {}

    fn in_foreign(&self) -> bool {
        false
    }
}

// 1 回で渡したときと、1 文字ずつ渡したときの両方を返す
fn run(input: &str, state: State, last_start: &str) -> (Vec<Token>, Vec<Token>) {
    let go = |split: bool| {
        let mut sink = Recorder { atoms: Atoms::new(), tokens: Vec::new() };
        let last = sink.atoms.intern(last_start.as_bytes());
        let mut t = Tokenizer::new();
        t.set_state(state, last);
        if split {
            for c in input.chars() {
                t.feed(c.encode_utf8(&mut [0; 4]), &mut sink);
            }
        } else {
            t.feed(input, &mut sink);
        }
        t.finish(&mut sink);
        sink.tokens
    };
    (go(false), go(true))
}

fn text(v: &Json, double: bool) -> Option<String> {
    let units = v.units()?;
    if double { String::from_utf16(&json::unescape(units)).ok() } else { String::from_utf16(units).ok() }
}

// 期待するトークン列。UTF-8 にできない文字（単独のサロゲート）を含むなら None
fn expected(output: &Json, double: bool) -> Option<Vec<Token>> {
    let mut out: Vec<Token> = Vec::new();
    for t in output.arr() {
        let t = t.arr();
        let opt = |v: &Json| if *v == Json::Null { Some(None) } else { text(v, double).map(Some) };
        let token = match t[0].string()?.as_str() {
            "DOCTYPE" => Token::Doctype(opt(&t[1])?, opt(&t[2])?, opt(&t[3])?, t[4] == Json::Bool(true)),
            "StartTag" => {
                let mut attrs = Vec::new();
                if let Json::Obj(items) = &t[2] {
                    for (k, v) in items {
                        attrs.push((k.clone(), text(v, double)?));
                    }
                }
                attrs.sort();
                Token::Start(text(&t[1], double)?, attrs, t.get(3) == Some(&Json::Bool(true)))
            }
            "EndTag" => Token::End(text(&t[1], double)?),
            "Comment" => Token::Comment(text(&t[1], double)?),
            "Character" => {
                let s = text(&t[1], double)?;
                if let Some(Token::Chars(last)) = out.last_mut() {
                    last.push_str(&s);
                    continue;
                }
                Token::Chars(s)
            }
            "ProcessingInstruction" => Token::Pi(text(&t[1], double)?, text(&t[2], double)?),
            other => panic!("unknown token {other}"),
        };
        out.push(token);
    }
    Some(out)
}

#[test]
fn html5lib_tokenizer() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata/tokenizer");
    let Ok(entries) = std::fs::read_dir(dir) else {
        {
            use std::io::Write;
            // 通ったテストの出力は隠されるので、直接書く
            let _ = writeln!(std::io::stderr(), "skipped: no test data (run tools/fetch-testdata.sh)");
        }
        return;
    };
    let mut files: Vec<_> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "test")).collect();
    files.sort();
    let (mut pass, mut fail, mut skip) = (0, 0, 0);
    let mut shown = 0;
    for path in files {
        let doc = json::parse(&std::fs::read_to_string(&path).unwrap());
        let Some(tests) = doc.get("tests") else { continue }; // xmlViolation.test は対象外
        let (mut file_pass, mut file_fail) = (0, 0);
        for t in tests.arr() {
            let double = t.get("doubleEscaped") == Some(&Json::Bool(true));
            let (Some(input), Some(want)) =
                (text(t.get("input").unwrap(), double), expected(t.get("output").unwrap(), double))
            else {
                skip += 1;
                continue;
            };
            let last_start = t.get("lastStartTag").and_then(Json::string).unwrap_or_default();
            let states: Vec<String> = match t.get("initialStates") {
                Some(s) => s.arr().iter().filter_map(Json::string).collect(),
                None => vec!["Data state".to_string()],
            };
            for name in states {
                let state = match name.as_str() {
                    "Data state" => State::Data,
                    "PLAINTEXT state" => State::Plaintext,
                    "RCDATA state" => State::Rcdata,
                    "RAWTEXT state" => State::Rawtext,
                    "Script data state" => State::ScriptData,
                    "CDATA section state" => State::Cdata,
                    other => panic!("unknown state {other}"),
                };
                let (whole, split) = run(&input, state, &last_start);
                if whole == want && split == want {
                    file_pass += 1;
                } else {
                    file_fail += 1;
                    if shown < 20 {
                        shown += 1;
                        eprintln!(
                            "FAIL {} [{}] {:?}\n  input: {:?}\n  want:  {:?}\n  got:   {:?}\n  split: {}",
                            path.file_name().unwrap().to_string_lossy(),
                            name,
                            t.get("description").and_then(Json::string),
                            input,
                            want,
                            whole,
                            if split == whole { "same".to_string() } else { format!("{split:?}") },
                        );
                    }
                }
            }
        }
        eprintln!("{:32} pass {:5} fail {:3}", path.file_name().unwrap().to_string_lossy(), file_pass, file_fail);
        pass += file_pass;
        fail += file_fail;
    }
    eprintln!("tokenizer: pass {pass} fail {fail} skipped {skip} (lone surrogates)");
    assert_eq!(fail, 0);
}

#[test]
fn named_reference_with_unique_prefix() {
    let html = "<p>&CounterClockwiseContourIntegral; &CounterClockwiseContourIntegralX; &euro; 東京";
    let mut parser = crate::Parser::new();
    for byte in html.as_bytes().chunks(1) {
        parser.feed(byte);
    }
    let dump = parser.finish().dump();
    assert!(dump.contains("∳ &CounterClockwiseContourIntegralX; € 東京"));
    assert_eq!(dump, crate::parse(html.as_bytes()).dump());
}
