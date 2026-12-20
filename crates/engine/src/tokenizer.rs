// トークナイザ（WHATWG HTML 13.2.5）。入力をどこで区切って渡しても同じ結果になる

use alloc::string::String;
use alloc::vec::Vec;

use crate::atom::{Atom, Atoms};
use crate::dom::MAX_ATTRS;
use crate::entities_gen as ent;

/// 属性。値は `Tag::values` の中の範囲
#[derive(Clone, Copy)]
pub(crate) struct AttrToken {
    pub name: Atom,
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Tag<'a> {
    pub name: Atom,
    pub self_closing: bool,
    pub attrs: &'a [AttrToken],
    pub values: &'a str,
}

impl<'a> Tag<'a> {
    pub fn value(&self, a: &AttrToken) -> &'a str {
        self.values.get(a.start as usize..a.start as usize + a.len as usize).unwrap_or("")
    }

    pub fn attr(&self, name: Atom) -> Option<&'a str> {
        self.attrs.iter().find(|a| a.name == name).map(|a| self.value(a))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DoctypeToken<'a> {
    pub name: Option<&'a str>,
    pub public_id: Option<&'a str>,
    pub system_id: Option<&'a str>,
    pub force_quirks: bool,
}

/// 開始タグを受け取った側が、続きの読み方を指定する
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    None,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
}

/// トークンの受け取り手
pub(crate) trait Sink {
    fn atoms(&mut self) -> &mut Atoms;
    /// 文字。NUL は含まない
    fn text(&mut self, s: &str);
    /// データ状態と CDATA の中に現れた NUL
    fn nul(&mut self);
    fn start_tag(&mut self, tag: Tag) -> Switch;
    fn end_tag(&mut self, name: Atom);
    fn comment(&mut self, data: &str);
    fn pi(&mut self, target: &str, data: &str);
    fn doctype(&mut self, d: DoctypeToken);
    fn eof(&mut self);
    /// いま見ている要素が HTML 以外（SVG / MathML）か。CDATA を認めるかどうかに使う
    fn in_foreign(&self) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    TagOpen,
    EndTagOpen,
    TagName,
    // RCDATA / RAWTEXT の「<」。戻り先は raw に持つ
    RawLt,
    // RCDATA / RAWTEXT / スクリプトの「</」と、その後の名前
    RawEndTagOpen,
    RawEndTagName,
    ScriptLt,
    ScriptEscapeStart,
    ScriptEscapeStartDash,
    ScriptEscaped,
    ScriptEscapedDash,
    ScriptEscapedDashDash,
    ScriptEscapedLt,
    ScriptDoubleEscapeStart,
    ScriptDoubleEscaped,
    ScriptDoubleEscapedDash,
    ScriptDoubleEscapedDashDash,
    ScriptDoubleEscapedLt,
    ScriptDoubleEscapeEnd,
    BeforeAttrName,
    AttrName,
    AfterAttrName,
    BeforeAttrValue,
    AttrValueDq,
    AttrValueSq,
    AttrValueUnq,
    AfterAttrValueQuoted,
    SelfClosing,
    BogusComment,
    MarkupDecl,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLt,
    CommentLtBang,
    CommentLtBangDash,
    CommentLtBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    DoctypeKeyword, // PUBLIC / SYSTEM を照合している途中
    AfterDoctypePublicKeyword,
    BeforeDoctypePublicId,
    DoctypePublicIdDq,
    DoctypePublicIdSq,
    AfterDoctypePublicId,
    BetweenDoctypeIds,
    AfterDoctypeSystemKeyword,
    BeforeDoctypeSystemId,
    DoctypeSystemIdDq,
    DoctypeSystemIdSq,
    AfterDoctypeSystemId,
    BogusDoctype,
    Cdata,
    CdataBracket,
    CdataEnd,
    PiOpen,
    PiTarget,
    AfterPiTarget,
    PiData,
    PiQuestion,
    CharRef,
    NamedCharRef,
    NumericCharRef,
    HexStart,
    Hex,
    Dec,
}

// 作業用バッファ 1 本の上限。位置を u32 で持つため
const MAX_SCRATCH: usize = 1 << 30;

const fn stops(list: &[u8]) -> [bool; 256] {
    let mut t = [false; 256];
    let mut i = 0;
    while i < list.len() {
        t[list[i] as usize] = true;
        i += 1;
    }
    t
}

// 各状態で、まとめて読み飛ばせないバイト
static DATA_STOP: [bool; 256] = stops(b"<&\0\r");
static RAWTEXT_STOP: [bool; 256] = stops(b"<\0\r");
static PLAINTEXT_STOP: [bool; 256] = stops(b"\0\r");
static SCRIPT_ESCAPED_STOP: [bool; 256] = stops(b"<-\0\r");
static ATTR_DQ_STOP: [bool; 256] = stops(b"\"&\0\r");
static ATTR_SQ_STOP: [bool; 256] = stops(b"'&\0\r");
static ATTR_UNQ_STOP: [bool; 256] = stops(b"\t\n\x0c\r &>\0");
static COMMENT_STOP: [bool; 256] = stops(b"<-\0\r");
static BOGUS_COMMENT_STOP: [bool; 256] = stops(b">\0\r");
static CDATA_STOP: [bool; 256] = stops(b"]\0\r");
static PI_STOP: [bool; 256] = stops(b"?>\r");
static DOCTYPE_DQ_STOP: [bool; 256] = stops(b"\">\0\r");
static DOCTYPE_SQ_STOP: [bool; 256] = stops(b"'>\0\r");
static BOGUS_DOCTYPE_STOP: [bool; 256] = stops(b">");

// 名前のバイトの分類。0: そのまま / 1: 名前の終わり / 2: 大文字 / 3: NUL
const fn name_classes(ends: &[u8]) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < ends.len() {
        t[ends[i] as usize] = 1;
        i += 1;
    }
    let mut c = b'A';
    while c <= b'Z' {
        t[c as usize] = 2;
        c += 1;
    }
    t[0] = 3;
    t
}

static TAG_NAME_CLASS: [u8; 256] = name_classes(b"\t\n\x0c\r />");
static ATTR_NAME_CLASS: [u8; 256] = name_classes(b"\t\n\x0c\r />=");

#[inline(always)]
fn scan(b: &[u8], mut i: usize, stop: &[bool; 256]) -> usize {
    while i < b.len() && !stop[b[i] as usize] {
        i += 1;
    }
    i
}

const LO: u64 = 0x0101_0101_0101_0101;
const HI: u64 = 0x8080_8080_8080_8080;

const fn splat(c: u8) -> u64 {
    LO * c as u64
}

// 4 種類のバイトのどれかが最初に現れる位置を探す。8 バイトずつまとめて調べる
// （SSE のない環境でも使えるように、整数演算だけで書く）。
// テキストは短い並びが多いので、はじめの 16 バイトは 1 バイトずつ見る
#[inline(always)]
fn scan4(b: &[u8], i: usize, needles: [u64; 4], stop: &[bool; 256]) -> usize {
    scan4n::<16>(b, i, needles, stop)
}

// NEAR バイトまでは表を引いて 1 バイトずつ、その先は 8 バイトずつ調べる
#[inline(always)]
fn scan4n<const NEAR: usize>(b: &[u8], mut i: usize, needles: [u64; 4], stop: &[bool; 256]) -> usize {
    let near = (i + NEAR).min(b.len());
    while i < near {
        if stop[b[i] as usize] {
            return i;
        }
        i += 1;
    }
    while let Some(chunk) = b.get(i..i + 8) {
        let w = u64::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
        // x の中の 0 のバイトの最上位ビットが立つ（最初の 0 より上の桁は当てにならないが、使うのは最下位だけ）
        let zero = |x: u64| x.wrapping_sub(LO) & !x & HI;
        let m = zero(w ^ needles[0]) | zero(w ^ needles[1]) | zero(w ^ needles[2]) | zero(w ^ needles[3]);
        if m != 0 {
            return i + (m.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    scan(b, i, stop)
}

// 名前の終わりを探す。小文字が続くあいだは 8 バイトまとめて調べ（長さで分岐しない）、残りは表で調べる
#[inline(always)]
fn scan_name(b: &[u8], mut i: usize, class: &[u8; 256]) -> usize {
    if let Some(c) = b.get(i..i + 8) {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        // 0x5B 未満のバイト（区切り・数字・大文字・NUL など）の最上位ビットが立つ
        let below = !(((w & !HI) + splat(0x80 - 0x5B)) | w) & HI;
        i += (below.trailing_zeros() / 8) as usize;
    }
    while i < b.len() && class[b[i] as usize] == 0 {
        i += 1;
    }
    i
}

const DATA_NEEDLES: [u64; 4] = [splat(b'<'), splat(b'&'), 0, splat(b'\r')];
const RAWTEXT_NEEDLES: [u64; 4] = [splat(b'<'), splat(b'<'), 0, splat(b'\r')];
const ATTR_DQ_NEEDLES: [u64; 4] = [splat(b'"'), splat(b'&'), 0, splat(b'\r')];
const ATTR_SQ_NEEDLES: [u64; 4] = [splat(b'\''), splat(b'&'), 0, splat(b'\r')];
const COMMENT_NEEDLES: [u64; 4] = [splat(b'<'), splat(b'-'), 0, splat(b'\r')];

#[inline]
fn is_ws(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\x0c' | b' ')
}

fn ascii(b: &[u8]) -> &str {
    core::str::from_utf8(b).unwrap_or("")
}

// 数値文字参照の 0x80〜0x9F の読み替え
static C1: [u16; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D,
    0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D,
    0x017E, 0x0178,
];

// 文字参照の名前の表で、lo..hi（先頭 k バイトが共通）のうち k バイト目が c のものの範囲を返す
fn narrow(lo: usize, hi: usize, k: usize, c: u8) -> (usize, usize) {
    let key = |i: usize| -> i32 {
        let (s, e) = (ent::OFFSETS[i] as usize, ent::OFFSETS[i + 1] as usize);
        if e - s > k { ent::NAMES[s + k] as i32 } else { -1 }
    };
    // 候補が 1 つまで絞れたら、同じ位置を二度調べずに決められる。
    if hi == lo + 1 {
        return if key(lo) == c as i32 { (lo, hi) } else { (lo, lo) };
    }
    let bound = |target: i32| -> usize {
        let (mut a, mut z) = (lo, hi);
        while a < z {
            let m = (a + z) / 2;
            if key(m) < target { a = m + 1 } else { z = m }
        }
        a
    };
    (bound(c as i32), bound(c as i32 + 1))
}

pub(crate) struct Tokenizer {
    state: State,
    return_state: State, // 文字参照から戻る先
    raw: State,          // 「</」が終了タグでなかったときに戻る先
    skip_lf: bool,       // CR の直後。次が LF なら捨てる

    // 作りかけのタグ
    is_end: bool,
    self_closing: bool,
    tag_name: Atom,
    name_buf: Vec<u8>,
    attrs: Vec<AttrToken>,
    values: String,
    has_attr: bool,   // 作りかけの属性がある
    attr_named: bool, // その名前が確定した
    attr_dup: bool,   // 同じ名前が既にある（捨てる）
    attr_atom: Atom,
    attr_start: usize,
    attr_name: Vec<u8>,
    seen: Vec<u32>, // アトムごとに「最後に現れたタグの通し番号」。属性の重複を調べる
    serial: u32,
    last_start: Atom,

    temp: Vec<u8>,   // 一時バッファ（ASCII だけが入る）
    comment: String, // コメントと、処理命令のデータ
    doctype_name: Vec<u8>,
    public_id: Vec<u8>,
    system_id: Vec<u8>,
    has_name: bool,
    has_public: bool,
    has_system: bool,
    force_quirks: bool,
    keyword: u8, // 照合中のキーワード
    code: u32,   // 数値文字参照の値
    ent_lo: u16, // 名前付き文字参照の候補の範囲
    ent_hi: u16,
    ent_match: u16, // 最後に完全一致した項目と、その長さ（0 なら一致なし）
    ent_match_len: u8,
}

static COMMON_REFS: [(&[u8], char); 6] =
    [(b"lt;", '<'), (b"gt;", '>'), (b"amp;", '&'), (b"quot;", '"'), (b"nbsp;", '\u{A0}'), (b"apos;", '\'')];

const KEYWORDS: [&[u8]; 5] = [b"--", b"doctype", b"[CDATA[", b"public", b"system"];

impl Tokenizer {
    pub(crate) fn new() -> Tokenizer {
        Tokenizer {
            state: State::Data,
            return_state: State::Data,
            raw: State::Rcdata,
            skip_lf: false,
            is_end: false,
            self_closing: false,
            tag_name: Atom::EMPTY,
            name_buf: Vec::new(),
            attrs: Vec::new(),
            values: String::new(),
            has_attr: false,
            attr_named: false,
            attr_dup: false,
            attr_atom: Atom::EMPTY,
            attr_start: 0,
            attr_name: Vec::new(),
            seen: Vec::new(),
            serial: 0,
            last_start: Atom::EMPTY,
            temp: Vec::new(),
            comment: String::new(),
            doctype_name: Vec::new(),
            public_id: Vec::new(),
            system_id: Vec::new(),
            has_name: false,
            has_public: false,
            has_system: false,
            force_quirks: false,
            keyword: 0,
            code: 0,
            ent_lo: 0,
            ent_hi: 0,
            ent_match: 0,
            ent_match_len: 0,
        }
    }

    pub(crate) fn set_state(&mut self, state: State, last_start: Atom) {
        self.state = state;
        self.last_start = last_start;
    }

    fn new_tag(&mut self, end: bool) {
        self.is_end = end;
        self.self_closing = false;
        self.name_buf.clear();
        self.attrs.clear();
        self.values.clear();
        self.has_attr = false;
        self.serial = self.serial.wrapping_add(1);
        if self.serial == 0 {
            self.seen.clear();
            self.serial = 1;
        }
    }

    fn start_attr<S: Sink>(&mut self, sink: &mut S) {
        self.finish_attr(sink);
        self.has_attr = true;
        self.attr_named = false;
        self.attr_dup = false;
        self.attr_name.clear();
        self.attr_start = self.values.len();
    }

    // 属性名が確定した。同じタグの中で重複していないか調べる
    #[inline]
    fn name_attr(&mut self, a: Atom) {
        let i = a.0 as usize;
        if i >= self.seen.len() {
            self.seen.resize(i + 1, 0);
        }
        self.attr_dup = self.seen[i] == self.serial;
        self.seen[i] = self.serial;
        self.attr_atom = a;
        self.attr_named = true;
    }

    fn finish_attr<S: Sink>(&mut self, sink: &mut S) {
        if !self.has_attr {
            return;
        }
        self.has_attr = false;
        if !self.attr_named {
            let a = sink.atoms().intern(&self.attr_name);
            self.name_attr(a);
        }
        if self.attr_dup || self.is_end || self.attrs.len() >= MAX_ATTRS {
            self.values.truncate(self.attr_start);
        } else {
            self.attrs.push(AttrToken {
                name: self.attr_atom,
                start: self.attr_start as u32,
                len: (self.values.len() - self.attr_start) as u32,
            });
        }
    }

    // input を渡したときは、属性の値がその中の位置で入っている
    fn emit_tag<S: Sink>(&mut self, sink: &mut S, input: Option<&str>) {
        self.finish_attr(sink);
        self.state = State::Data;
        if self.is_end {
            sink.end_tag(self.tag_name);
        } else {
            self.last_start = self.tag_name;
            let tag = Tag {
                name: self.tag_name,
                self_closing: self.self_closing,
                attrs: &self.attrs,
                values: input.unwrap_or(&self.values),
            };
            match sink.start_tag(tag) {
                Switch::None => {}
                Switch::Rcdata => self.state = State::Rcdata,
                Switch::Rawtext => self.state = State::Rawtext,
                Switch::ScriptData => self.state = State::ScriptData,
                Switch::Plaintext => self.state = State::Plaintext,
            }
        }
        self.attrs.clear();
        self.values.clear();
    }

    fn emit_comment<S: Sink>(&mut self, sink: &mut S) {
        sink.comment(&self.comment);
        self.comment.clear();
    }

    fn emit_pi<S: Sink>(&mut self, sink: &mut S) {
        sink.pi(ascii(&self.temp), &self.comment);
        self.comment.clear();
    }

    fn new_doctype(&mut self) {
        self.doctype_name.clear();
        self.public_id.clear();
        self.system_id.clear();
        self.has_name = false;
        self.has_public = false;
        self.has_system = false;
        self.force_quirks = false;
    }

    fn emit_doctype<S: Sink>(&mut self, sink: &mut S) {
        fn s(has: bool, b: &[u8]) -> Option<&str> {
            if has { Some(core::str::from_utf8(b).unwrap_or("")) } else { None }
        }
        sink.doctype(DoctypeToken {
            name: s(self.has_name, &self.doctype_name),
            public_id: s(self.has_public, &self.public_id),
            system_id: s(self.has_system, &self.system_id),
            force_quirks: self.force_quirks,
        });
    }

    #[inline]
    fn push_value(&mut self, s: &str) {
        if self.values.len() + s.len() <= MAX_SCRATCH {
            self.values.push_str(s);
        }
    }

    #[inline]
    fn push_comment(&mut self, s: &str) {
        if self.comment.len() + s.len() <= MAX_SCRATCH {
            self.comment.push_str(s);
        }
    }

    // 一時バッファを「?」つきのコメントにする（処理命令になれなかったとき）
    fn temp_to_comment(&mut self) {
        self.comment.clear();
        self.comment.push('?');
        self.comment.push_str(ascii(&self.temp));
    }

    fn in_attr(&self) -> bool {
        matches!(self.return_state, State::AttrValueDq | State::AttrValueSq | State::AttrValueUnq)
    }

    // 文字参照にならなかった「&」と、その後に読んだ文字をそのまま流す
    fn flush_charref<S: Sink>(&mut self, sink: &mut S) {
        if self.in_attr() {
            self.values.push('&');
            self.values.push_str(ascii(&self.temp));
        } else {
            sink.text("&");
            if !self.temp.is_empty() {
                sink.text(ascii(&self.temp));
            }
        }
    }

    fn emit_char<S: Sink>(&mut self, sink: &mut S, c: char) {
        if self.in_attr() {
            self.values.push(c);
        } else {
            sink.text(c.encode_utf8(&mut [0; 4]));
        }
    }

    // 名前付き文字参照の照合を終える。next は名前の次に来る文字（まだ読んでいない）
    fn finish_named<S: Sink>(&mut self, sink: &mut S, next: Option<u8>) {
        self.state = self.return_state;
        let mlen = self.ent_match_len as usize;
        if mlen == 0 || mlen > self.temp.len() {
            return self.flush_charref(sink);
        }
        let follow = if mlen < self.temp.len() { Some(self.temp[mlen]) } else { next };
        if self.in_attr()
            && self.temp[mlen - 1] != b';'
            && matches!(follow, Some(c) if c == b'=' || c.is_ascii_alphanumeric())
        {
            return self.flush_charref(sink);
        }
        let i = self.ent_match as usize;
        self.emit_char(sink, char::from_u32(ent::FIRST[i]).unwrap_or('\u{FFFD}'));
        if ent::SECOND[i] != 0 {
            self.emit_char(sink, char::from_u32(ent::SECOND[i] as u32).unwrap_or('\u{FFFD}'));
        }
        if mlen < self.temp.len() {
            // 一致より先まで読んだ分は、ただの文字として流す
            if self.in_attr() {
                self.values.push_str(ascii(&self.temp[mlen..]));
            } else {
                sink.text(ascii(&self.temp[mlen..]));
            }
        }
    }

    fn finish_numeric<S: Sink>(&mut self, sink: &mut S) {
        self.state = self.return_state;
        let c = match self.code {
            0 => '\u{FFFD}',
            0x80..=0x9F => char::from_u32(C1[(self.code - 0x80) as usize] as u32).unwrap_or('\u{FFFD}'),
            code => char::from_u32(code).unwrap_or('\u{FFFD}'), // 範囲外とサロゲートは U+FFFD
        };
        self.emit_char(sink, c);
    }

    // 「</」の後の名前が、直前の開始タグと同じか
    fn appropriate<S: Sink>(&self, sink: &mut S) -> bool {
        let name = sink.atoms().name(self.last_start).as_bytes();
        !name.is_empty()
            && name.len() == self.temp.len()
            && name.iter().zip(&self.temp).all(|(a, b)| *a == b.to_ascii_lowercase())
    }

    pub(crate) fn feed<S: Sink>(&mut self, input: &str, sink: &mut S) {
        let b = input.as_bytes();
        let n = b.len();
        let mut pos = 0usize;

        // 次の 1 バイトを読む。CR は LF として扱い、直後の LF を捨てる印をつける
        macro_rules! getc {
            () => {{
                if pos >= n {
                    return;
                }
                let c = b[pos];
                pos += 1;
                if c == b'\r' {
                    self.skip_lf = true;
                    b'\n'
                } else {
                    c
                }
            }};
        }
        macro_rules! reconsume {
            ($state:expr) => {{
                pos -= 1;
                self.state = $state;
            }};
        }
        macro_rules! text {
            ($a:expr, $b:expr) => {
                if let Some(s) = input.get($a..$b) {
                    sink.text(s);
                }
            };
        }

        'outer: loop {
            if self.skip_lf {
                if pos >= n {
                    return;
                }
                self.skip_lf = false;
                if b[pos] == b'\n' {
                    pos += 1;
                }
            }
            match self.state {
                State::Data | State::Rcdata => {
                    let end = scan4(b, pos, DATA_NEEDLES, &DATA_STOP);
                    if end > pos {
                        text!(pos, end);
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    let rcdata = self.state == State::Rcdata;
                    match c {
                        b'<' if rcdata => {
                            self.raw = State::Rcdata;
                            self.state = State::RawLt;
                        }
                        b'<' => {
                            self.state = State::TagOpen;
                            // よくある形（小文字の名前が、この入力の中で終わる）は、状態を回さずにここで読む
                            if pos + 1 < n {
                                if b[pos].is_ascii_lowercase() {
                                    let p = scan_name(b, pos + 1, &TAG_NAME_CLASS);
                                    if p < n && TAG_NAME_CLASS[b[p] as usize] == 1 && b[p] != b'\r' {
                                        self.new_tag(false);
                                        self.tag_name = sink.atoms().intern_at(b, pos, p);
                                        pos = p + 1;
                                        match b[p] {
                                            b'>' => self.emit_tag(sink, None),
                                            b'/' => self.state = State::SelfClosing,
                                            _ => self.state = State::BeforeAttrName,
                                        }
                                    }
                                } else if b[pos] == b'/' && b[pos + 1].is_ascii_lowercase() {
                                    let p = scan_name(b, pos + 2, &TAG_NAME_CLASS);
                                    if p < n && b[p] == b'>' {
                                        let name = sink.atoms().intern_at(b, pos + 1, p);
                                        pos = p + 1;
                                        self.state = State::Data;
                                        sink.end_tag(name);
                                    }
                                }
                            }
                        }
                        b'&' => {
                            self.return_state = self.state;
                            self.state = State::CharRef;
                        }
                        b'\r' => {
                            sink.text("\n");
                            self.skip_lf = true;
                        }
                        _ if rcdata => sink.text("\u{FFFD}"),
                        _ => sink.nul(),
                    }
                }
                State::Rawtext | State::ScriptData => {
                    let end = scan4(b, pos, RAWTEXT_NEEDLES, &RAWTEXT_STOP);
                    if end > pos {
                        text!(pos, end);
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    match c {
                        b'<' if self.state == State::Rawtext => {
                            self.raw = State::Rawtext;
                            self.state = State::RawLt;
                        }
                        b'<' => self.state = State::ScriptLt,
                        b'\r' => {
                            sink.text("\n");
                            self.skip_lf = true;
                        }
                        _ => sink.text("\u{FFFD}"),
                    }
                }
                State::Plaintext => {
                    let end = scan(b, pos, &PLAINTEXT_STOP);
                    if end > pos {
                        text!(pos, end);
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    if b[pos] == b'\r' {
                        sink.text("\n");
                        self.skip_lf = true;
                    } else {
                        sink.text("\u{FFFD}");
                    }
                    pos += 1;
                }
                State::TagOpen => {
                    let c = getc!();
                    match c {
                        b'!' => {
                            self.temp.clear();
                            self.state = State::MarkupDecl;
                        }
                        b'/' => self.state = State::EndTagOpen,
                        b'?' => {
                            self.temp.clear();
                            self.state = State::PiOpen;
                        }
                        _ if c.is_ascii_alphabetic() => {
                            self.new_tag(false);
                            reconsume!(State::TagName);
                        }
                        _ => {
                            sink.text("<");
                            reconsume!(State::Data);
                        }
                    }
                }
                State::EndTagOpen => {
                    let c = getc!();
                    match c {
                        b'>' => self.state = State::Data,
                        _ if c.is_ascii_alphabetic() => {
                            self.new_tag(true);
                            reconsume!(State::TagName);
                        }
                        _ => {
                            self.comment.clear();
                            reconsume!(State::BogusComment);
                        }
                    }
                }
                State::TagName => {
                    let start = pos;
                    while pos < n && TAG_NAME_CLASS[b[pos] as usize] == 0 {
                        pos += 1;
                    }
                    if pos >= n {
                        self.name_buf.extend_from_slice(&b[start..pos]);
                        return;
                    }
                    match TAG_NAME_CLASS[b[pos] as usize] {
                        1 => {
                            // 名前の終わり。小文字だけで 1 回の入力に収まっていれば、写さずに番号にする
                            self.tag_name = if self.name_buf.is_empty() {
                                sink.atoms().intern_at(b, start, pos)
                            } else {
                                self.name_buf.extend_from_slice(&b[start..pos]);
                                sink.atoms().intern(&self.name_buf)
                            };
                            let c = getc!();
                            match c {
                                b'/' => self.state = State::SelfClosing,
                                b'>' => self.emit_tag(sink, None),
                                _ => self.state = State::BeforeAttrName,
                            }
                        }
                        2 => {
                            self.name_buf.extend_from_slice(&b[start..pos]);
                            self.name_buf.push(b[pos] | 0x20);
                            pos += 1;
                        }
                        _ => {
                            self.name_buf.extend_from_slice(&b[start..pos]);
                            self.name_buf.extend_from_slice("\u{FFFD}".as_bytes());
                            pos += 1;
                        }
                    }
                }
                State::RawLt => {
                    let c = getc!();
                    if c == b'/' {
                        self.temp.clear();
                        self.state = State::RawEndTagOpen;
                    } else {
                        sink.text("<");
                        reconsume!(self.raw);
                    }
                }
                State::RawEndTagOpen => {
                    let c = getc!();
                    if c.is_ascii_alphabetic() {
                        reconsume!(State::RawEndTagName);
                    } else {
                        sink.text("</");
                        reconsume!(self.raw);
                    }
                }
                State::RawEndTagName => {
                    let c = getc!();
                    if c.is_ascii_alphabetic() {
                        if self.temp.len() < 64 {
                            self.temp.push(c);
                            continue;
                        }
                        // 長すぎる名前は、どの開始タグとも一致しない
                    } else if matches!(c, b'\t' | b'\n' | b'\x0c' | b' ' | b'/' | b'>') && self.appropriate(sink) {
                        self.new_tag(true);
                        self.tag_name = self.last_start;
                        match c {
                            b'/' => self.state = State::SelfClosing,
                            b'>' => self.emit_tag(sink, None),
                            _ => self.state = State::BeforeAttrName,
                        }
                        continue;
                    }
                    sink.text("</");
                    sink.text(ascii(&self.temp));
                    reconsume!(self.raw);
                }
                State::ScriptLt => {
                    let c = getc!();
                    match c {
                        b'/' => {
                            self.temp.clear();
                            self.raw = State::ScriptData;
                            self.state = State::RawEndTagOpen;
                        }
                        b'!' => {
                            sink.text("<!");
                            self.state = State::ScriptEscapeStart;
                        }
                        _ => {
                            sink.text("<");
                            reconsume!(State::ScriptData);
                        }
                    }
                }
                State::ScriptEscapeStart => {
                    let c = getc!();
                    if c == b'-' {
                        sink.text("-");
                        self.state = State::ScriptEscapeStartDash;
                    } else {
                        reconsume!(State::ScriptData);
                    }
                }
                State::ScriptEscapeStartDash => {
                    let c = getc!();
                    if c == b'-' {
                        sink.text("-");
                        self.state = State::ScriptEscapedDashDash;
                    } else {
                        reconsume!(State::ScriptData);
                    }
                }
                State::ScriptEscaped | State::ScriptDoubleEscaped => {
                    let end = scan4(b, pos, COMMENT_NEEDLES, &SCRIPT_ESCAPED_STOP);
                    if end > pos {
                        text!(pos, end);
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    let double = self.state == State::ScriptDoubleEscaped;
                    match c {
                        b'-' => {
                            sink.text("-");
                            self.state = if double { State::ScriptDoubleEscapedDash } else { State::ScriptEscapedDash };
                        }
                        b'<' if double => {
                            sink.text("<");
                            self.state = State::ScriptDoubleEscapedLt;
                        }
                        b'<' => self.state = State::ScriptEscapedLt,
                        b'\r' => {
                            sink.text("\n");
                            self.skip_lf = true;
                        }
                        _ => sink.text("\u{FFFD}"),
                    }
                }
                State::ScriptEscapedDash | State::ScriptEscapedDashDash => {
                    let c = getc!();
                    match c {
                        b'-' => {
                            sink.text("-");
                            self.state = State::ScriptEscapedDashDash;
                        }
                        b'<' => self.state = State::ScriptEscapedLt,
                        b'>' if self.state == State::ScriptEscapedDashDash => {
                            sink.text(">");
                            self.state = State::ScriptData;
                        }
                        // それ以外（NUL を含む）は、エスケープ中の状態で読み直せば同じ結果になる
                        _ => reconsume!(State::ScriptEscaped),
                    }
                }
                State::ScriptEscapedLt => {
                    let c = getc!();
                    if c == b'/' {
                        self.temp.clear();
                        self.raw = State::ScriptEscaped;
                        self.state = State::RawEndTagOpen;
                    } else if c.is_ascii_alphabetic() {
                        self.temp.clear();
                        sink.text("<");
                        reconsume!(State::ScriptDoubleEscapeStart);
                    } else {
                        sink.text("<");
                        reconsume!(State::ScriptEscaped);
                    }
                }
                State::ScriptDoubleEscapeStart | State::ScriptDoubleEscapeEnd => {
                    let c = getc!();
                    let start = self.state == State::ScriptDoubleEscapeStart;
                    if matches!(c, b'\t' | b'\n' | b'\x0c' | b' ' | b'/' | b'>') {
                        let script = self.temp == b"script";
                        self.state = if script == start { State::ScriptDoubleEscaped } else { State::ScriptEscaped };
                        // 読んだ文字そのものを流す（CR は LF になっている）
                        sink.text(match c {
                            b'\t' => "\t",
                            b'\n' => "\n",
                            b'\x0c' => "\x0c",
                            b' ' => " ",
                            b'/' => "/",
                            _ => ">",
                        });
                    } else if c.is_ascii_alphabetic() {
                        if self.temp.len() < 8 {
                            self.temp.push(c | 0x20);
                        }
                        text!(pos - 1, pos);
                    } else if start {
                        reconsume!(State::ScriptEscaped);
                    } else {
                        reconsume!(State::ScriptDoubleEscaped);
                    }
                }
                State::ScriptDoubleEscapedDash | State::ScriptDoubleEscapedDashDash => {
                    let c = getc!();
                    match c {
                        b'-' => {
                            sink.text("-");
                            self.state = State::ScriptDoubleEscapedDashDash;
                        }
                        b'<' => {
                            sink.text("<");
                            self.state = State::ScriptDoubleEscapedLt;
                        }
                        b'>' if self.state == State::ScriptDoubleEscapedDashDash => {
                            sink.text(">");
                            self.state = State::ScriptData;
                        }
                        _ => reconsume!(State::ScriptDoubleEscaped),
                    }
                }
                State::ScriptDoubleEscapedLt => {
                    let c = getc!();
                    if c == b'/' {
                        self.temp.clear();
                        sink.text("/");
                        self.state = State::ScriptDoubleEscapeEnd;
                    } else {
                        reconsume!(State::ScriptDoubleEscaped);
                    }
                }
                State::BeforeAttrName => {
                    // よくある形（名前="値" で、値に & も改行コードの直しも要らない）が続くあいだは、ここでまとめて読む。
                    // タグの属性がすべてこの形なら、値は写さずに入力の中の位置で持つ
                    if self.has_attr {
                        self.finish_attr(sink);
                    }
                    let in_input = self.attrs.is_empty() && self.values.is_empty() && n <= u32::MAX as usize;
                    loop {
                        let mut p = pos;
                        while p < n && is_ws(b[p]) {
                            p += 1;
                        }
                        let name_start = p;
                        p = scan_name(b, p, &ATTR_NAME_CLASS);
                        if p == name_start || p + 1 >= n || b[p] != b'=' || b[p + 1] != b'"' {
                            break;
                        }
                        let value_start = p + 2;
                        let value_end = scan4n::<0>(b, value_start, ATTR_DQ_NEEDLES, &ATTR_DQ_STOP);
                        if value_end >= n || b[value_end] != b'"' {
                            break;
                        }
                        let a = sink.atoms().intern_at(b, name_start, p);
                        self.name_attr(a);
                        if !(self.attr_dup || self.is_end || self.attrs.len() >= MAX_ATTRS) {
                            if in_input {
                                self.attrs.push(AttrToken {
                                    name: a,
                                    start: value_start as u32,
                                    len: (value_end - value_start) as u32,
                                });
                            } else if let Some(v) = input.get(value_start..value_end) {
                                let start = self.values.len();
                                self.push_value(v);
                                self.attrs.push(AttrToken {
                                    name: a,
                                    start: start as u32,
                                    len: (self.values.len() - start) as u32,
                                });
                            }
                        }
                        pos = value_end + 1;
                        if pos < n && b[pos] == b'>' {
                            pos += 1;
                            self.emit_tag(sink, if in_input { Some(input) } else { None });
                            continue 'outer;
                        }
                        if !(pos < n && is_ws(b[pos])) {
                            self.state = State::AfterAttrValueQuoted;
                            break;
                        }
                    }
                    if in_input {
                        // 残りは 1 文字ずつ読む。ここまでの値を作業用バッファへ移す
                        for a in &mut self.attrs {
                            let v = input.get(a.start as usize..(a.start + a.len) as usize).unwrap_or("");
                            a.start = self.values.len() as u32;
                            self.values.push_str(v);
                        }
                    }
                    if self.state != State::BeforeAttrName {
                        continue;
                    }
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => {}
                        b'/' | b'>' => reconsume!(State::AfterAttrName),
                        b'=' => {
                            self.start_attr(sink);
                            self.attr_name.push(b'=');
                            self.state = State::AttrName;
                        }
                        _ => {
                            self.start_attr(sink);
                            reconsume!(State::AttrName);
                        }
                    }
                }
                State::AttrName => {
                    let start = pos;
                    while pos < n && ATTR_NAME_CLASS[b[pos] as usize] == 0 {
                        pos += 1;
                    }
                    if pos >= n {
                        self.attr_name.extend_from_slice(&b[start..pos]);
                        return;
                    }
                    match ATTR_NAME_CLASS[b[pos] as usize] {
                        1 => {
                            let a = if self.attr_name.is_empty() {
                                sink.atoms().intern_at(b, start, pos)
                            } else {
                                self.attr_name.extend_from_slice(&b[start..pos]);
                                sink.atoms().intern(&self.attr_name)
                            };
                            self.name_attr(a);
                            if b[pos] == b'=' {
                                pos += 1;
                                self.state = State::BeforeAttrValue;
                            } else {
                                self.state = State::AfterAttrName;
                            }
                        }
                        2 => {
                            self.attr_name.extend_from_slice(&b[start..pos]);
                            self.attr_name.push(b[pos] | 0x20);
                            pos += 1;
                        }
                        _ => {
                            self.attr_name.extend_from_slice(&b[start..pos]);
                            self.attr_name.extend_from_slice("\u{FFFD}".as_bytes());
                            pos += 1;
                        }
                    }
                }
                State::AfterAttrName => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => {}
                        b'/' => self.state = State::SelfClosing,
                        b'=' => self.state = State::BeforeAttrValue,
                        b'>' => self.emit_tag(sink, None),
                        _ => {
                            self.start_attr(sink);
                            reconsume!(State::AttrName);
                        }
                    }
                }
                State::BeforeAttrValue => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => {}
                        b'"' => self.state = State::AttrValueDq,
                        b'\'' => self.state = State::AttrValueSq,
                        b'>' => self.emit_tag(sink, None),
                        _ => reconsume!(State::AttrValueUnq),
                    }
                }
                State::AttrValueDq | State::AttrValueSq => {
                    let dq = self.state == State::AttrValueDq;
                    let end = if dq {
                        scan4(b, pos, ATTR_DQ_NEEDLES, &ATTR_DQ_STOP)
                    } else {
                        scan4(b, pos, ATTR_SQ_NEEDLES, &ATTR_SQ_STOP)
                    };
                    if end > pos {
                        if let Some(s) = input.get(pos..end) {
                            self.push_value(s);
                        }
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    match c {
                        b'&' => {
                            self.return_state = self.state;
                            self.state = State::CharRef;
                        }
                        b'\r' => {
                            self.push_value("\n");
                            self.skip_lf = true;
                        }
                        0 => self.push_value("\u{FFFD}"),
                        _ => self.state = State::AfterAttrValueQuoted,
                    }
                }
                State::AttrValueUnq => {
                    let end = scan(b, pos, &ATTR_UNQ_STOP);
                    if end > pos {
                        if let Some(s) = input.get(pos..end) {
                            self.push_value(s);
                        }
                        pos = end;
                    }
                    let c = getc!();
                    match c {
                        b'&' => {
                            self.return_state = State::AttrValueUnq;
                            self.state = State::CharRef;
                        }
                        b'>' => self.emit_tag(sink, None),
                        0 => self.push_value("\u{FFFD}"),
                        _ => self.state = State::BeforeAttrName,
                    }
                }
                State::AfterAttrValueQuoted => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => self.state = State::BeforeAttrName,
                        b'/' => self.state = State::SelfClosing,
                        b'>' => self.emit_tag(sink, None),
                        _ => reconsume!(State::BeforeAttrName),
                    }
                }
                State::SelfClosing => {
                    let c = getc!();
                    if c == b'>' {
                        self.self_closing = true;
                        self.emit_tag(sink, None);
                    } else {
                        reconsume!(State::BeforeAttrName);
                    }
                }
                State::BogusComment => {
                    let end = scan(b, pos, &BOGUS_COMMENT_STOP);
                    if end > pos {
                        if let Some(s) = input.get(pos..end) {
                            self.push_comment(s);
                        }
                        pos = end;
                    }
                    let c = getc!();
                    match c {
                        b'>' => {
                            self.state = State::Data;
                            self.emit_comment(sink);
                        }
                        0 => self.push_comment("\u{FFFD}"),
                        _ => self.push_comment("\n"),
                    }
                }
                State::MarkupDecl => {
                    // 「--」「DOCTYPE」「[CDATA[」のどれかを 1 文字ずつ照合する。読んだ分は temp に取っておく
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    let k = self.temp.len();
                    if k == 0 {
                        self.keyword = match c {
                            b'-' => 0,
                            b'd' | b'D' => 1,
                            b'[' => 2,
                            _ => 255,
                        };
                    }
                    let word = KEYWORDS.get(self.keyword as usize).copied().unwrap_or(b"");
                    let matched =
                        k < word.len() && (c == word[k] || (self.keyword == 1 && c.to_ascii_lowercase() == word[k]));
                    if !matched {
                        self.comment.clear();
                        self.comment.push_str(ascii(&self.temp));
                        self.state = State::BogusComment;
                        continue;
                    }
                    pos += 1;
                    self.temp.push(c);
                    if k + 1 == word.len() {
                        self.comment.clear();
                        match self.keyword {
                            0 => self.state = State::CommentStart,
                            1 => self.state = State::Doctype,
                            _ if sink.in_foreign() => self.state = State::Cdata,
                            _ => {
                                self.comment.push_str("[CDATA[");
                                self.state = State::BogusComment;
                            }
                        }
                    }
                }
                State::CommentStart => {
                    let c = getc!();
                    match c {
                        b'-' => self.state = State::CommentStartDash,
                        b'>' => {
                            self.state = State::Data;
                            self.emit_comment(sink);
                        }
                        _ => reconsume!(State::Comment),
                    }
                }
                State::CommentStartDash => {
                    let c = getc!();
                    match c {
                        b'-' => self.state = State::CommentEnd,
                        b'>' => {
                            self.state = State::Data;
                            self.emit_comment(sink);
                        }
                        _ => {
                            self.comment.push('-');
                            reconsume!(State::Comment);
                        }
                    }
                }
                State::Comment => {
                    let end = scan4(b, pos, COMMENT_NEEDLES, &COMMENT_STOP);
                    if end > pos {
                        if let Some(s) = input.get(pos..end) {
                            self.push_comment(s);
                        }
                        pos = end;
                    }
                    let c = getc!();
                    match c {
                        b'<' => {
                            self.push_comment("<");
                            self.state = State::CommentLt;
                        }
                        b'-' => self.state = State::CommentEndDash,
                        0 => self.push_comment("\u{FFFD}"),
                        _ => self.push_comment("\n"),
                    }
                }
                State::CommentLt => {
                    let c = getc!();
                    match c {
                        b'!' => {
                            self.push_comment("!");
                            self.state = State::CommentLtBang;
                        }
                        b'<' => self.push_comment("<"),
                        _ => reconsume!(State::Comment),
                    }
                }
                State::CommentLtBang => {
                    let c = getc!();
                    if c == b'-' {
                        self.state = State::CommentLtBangDash;
                    } else {
                        reconsume!(State::Comment);
                    }
                }
                State::CommentLtBangDash => {
                    let c = getc!();
                    if c == b'-' {
                        self.state = State::CommentLtBangDashDash;
                    } else {
                        reconsume!(State::CommentEndDash);
                    }
                }
                State::CommentLtBangDashDash => {
                    let _ = getc!();
                    reconsume!(State::CommentEnd);
                }
                State::CommentEndDash => {
                    let c = getc!();
                    if c == b'-' {
                        self.state = State::CommentEnd;
                    } else {
                        self.push_comment("-");
                        reconsume!(State::Comment);
                    }
                }
                State::CommentEnd => {
                    let c = getc!();
                    match c {
                        b'>' => {
                            self.state = State::Data;
                            self.emit_comment(sink);
                        }
                        b'!' => self.state = State::CommentEndBang,
                        b'-' => self.push_comment("-"),
                        _ => {
                            self.push_comment("--");
                            reconsume!(State::Comment);
                        }
                    }
                }
                State::CommentEndBang => {
                    let c = getc!();
                    match c {
                        b'-' => {
                            self.push_comment("--!");
                            self.state = State::CommentEndDash;
                        }
                        b'>' => {
                            self.state = State::Data;
                            self.emit_comment(sink);
                        }
                        _ => {
                            self.push_comment("--!");
                            reconsume!(State::Comment);
                        }
                    }
                }
                State::Doctype => {
                    let c = getc!();
                    if is_ws(c) {
                        self.state = State::BeforeDoctypeName;
                    } else {
                        reconsume!(State::BeforeDoctypeName);
                    }
                }
                State::BeforeDoctypeName => {
                    let c = getc!();
                    if is_ws(c) {
                        continue;
                    }
                    self.new_doctype();
                    match c {
                        b'>' => {
                            self.force_quirks = true;
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        _ => {
                            self.has_name = true;
                            reconsume!(State::DoctypeName);
                        }
                    }
                }
                State::DoctypeName => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => self.state = State::AfterDoctypeName,
                        b'>' => {
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        0 => self.doctype_name.extend_from_slice("\u{FFFD}".as_bytes()),
                        _ if self.doctype_name.len() < MAX_SCRATCH => self.doctype_name.push(c.to_ascii_lowercase()),
                        _ => {}
                    }
                }
                State::AfterDoctypeName => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => {}
                        b'>' => {
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        b'p' | b'P' | b's' | b'S' => {
                            self.keyword = if c | 0x20 == b'p' { 3 } else { 4 };
                            self.code = 1; // 照合できた文字数
                            self.state = State::DoctypeKeyword;
                        }
                        _ => {
                            self.force_quirks = true;
                            reconsume!(State::BogusDoctype);
                        }
                    }
                }
                State::DoctypeKeyword => {
                    if pos >= n {
                        return;
                    }
                    let word = KEYWORDS[if self.keyword == 3 { 3 } else { 4 }];
                    let k = self.code as usize;
                    if k < word.len() && b[pos].to_ascii_lowercase() == word[k] {
                        pos += 1;
                        self.code += 1;
                        if k + 1 == word.len() {
                            self.state = if self.keyword == 3 {
                                State::AfterDoctypePublicKeyword
                            } else {
                                State::AfterDoctypeSystemKeyword
                            };
                        }
                    } else {
                        self.force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                }
                State::AfterDoctypePublicKeyword | State::BeforeDoctypePublicId => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => self.state = State::BeforeDoctypePublicId,
                        b'"' | b'\'' => {
                            self.has_public = true;
                            self.public_id.clear();
                            self.state = if c == b'"' { State::DoctypePublicIdDq } else { State::DoctypePublicIdSq };
                        }
                        b'>' => {
                            self.force_quirks = true;
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        _ => {
                            self.force_quirks = true;
                            reconsume!(State::BogusDoctype);
                        }
                    }
                }
                State::DoctypePublicIdDq
                | State::DoctypePublicIdSq
                | State::DoctypeSystemIdDq
                | State::DoctypeSystemIdSq => {
                    let dq = matches!(self.state, State::DoctypePublicIdDq | State::DoctypeSystemIdDq);
                    let public = matches!(self.state, State::DoctypePublicIdDq | State::DoctypePublicIdSq);
                    let end = scan(b, pos, if dq { &DOCTYPE_DQ_STOP } else { &DOCTYPE_SQ_STOP });
                    let id = if public { &mut self.public_id } else { &mut self.system_id };
                    if id.len() + (end - pos) <= MAX_SCRATCH {
                        id.extend_from_slice(&b[pos..end]);
                    }
                    pos = end;
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    match c {
                        b'>' => {
                            self.force_quirks = true;
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        b'\r' => {
                            id.push(b'\n');
                            self.skip_lf = true;
                        }
                        0 => id.extend_from_slice("\u{FFFD}".as_bytes()),
                        _ => {
                            self.state = if public { State::AfterDoctypePublicId } else { State::AfterDoctypeSystemId }
                        }
                    }
                }
                State::AfterDoctypePublicId | State::BetweenDoctypeIds => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => self.state = State::BetweenDoctypeIds,
                        b'>' => {
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        b'"' | b'\'' => {
                            self.has_system = true;
                            self.system_id.clear();
                            self.state = if c == b'"' { State::DoctypeSystemIdDq } else { State::DoctypeSystemIdSq };
                        }
                        _ => {
                            self.force_quirks = true;
                            reconsume!(State::BogusDoctype);
                        }
                    }
                }
                State::AfterDoctypeSystemKeyword | State::BeforeDoctypeSystemId => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => self.state = State::BeforeDoctypeSystemId,
                        b'"' | b'\'' => {
                            self.has_system = true;
                            self.system_id.clear();
                            self.state = if c == b'"' { State::DoctypeSystemIdDq } else { State::DoctypeSystemIdSq };
                        }
                        b'>' => {
                            self.force_quirks = true;
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        _ => {
                            self.force_quirks = true;
                            reconsume!(State::BogusDoctype);
                        }
                    }
                }
                State::AfterDoctypeSystemId => {
                    let c = getc!();
                    match c {
                        b'\t' | b'\n' | b'\x0c' | b' ' => {}
                        b'>' => {
                            self.state = State::Data;
                            self.emit_doctype(sink);
                        }
                        _ => reconsume!(State::BogusDoctype),
                    }
                }
                State::BogusDoctype => {
                    pos = scan(b, pos, &BOGUS_DOCTYPE_STOP);
                    if pos >= n {
                        return;
                    }
                    pos += 1;
                    self.state = State::Data;
                    self.emit_doctype(sink);
                }
                State::Cdata => {
                    let end = scan(b, pos, &CDATA_STOP);
                    if end > pos {
                        text!(pos, end);
                        pos = end;
                    }
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    pos += 1;
                    match c {
                        b']' => self.state = State::CdataBracket,
                        b'\r' => {
                            sink.text("\n");
                            self.skip_lf = true;
                        }
                        _ => sink.nul(),
                    }
                }
                State::CdataBracket => {
                    let c = getc!();
                    if c == b']' {
                        self.state = State::CdataEnd;
                    } else {
                        sink.text("]");
                        reconsume!(State::Cdata);
                    }
                }
                State::CdataEnd => {
                    let c = getc!();
                    match c {
                        b']' => sink.text("]"),
                        b'>' => self.state = State::Data,
                        _ => {
                            sink.text("]]");
                            reconsume!(State::Cdata);
                        }
                    }
                }
                State::PiOpen => {
                    let c = getc!();
                    if c.is_ascii_alphabetic() || c == b'_' {
                        reconsume!(State::PiTarget);
                    } else {
                        self.temp_to_comment();
                        reconsume!(State::BogusComment);
                    }
                }
                State::PiTarget => {
                    let c = getc!();
                    if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' {
                        if self.temp.len() < MAX_SCRATCH {
                            self.temp.push(c);
                        }
                    } else if is_ws(c) || c == b'?' || c == b'>' {
                        if self.temp.eq_ignore_ascii_case(b"xml") || self.temp.eq_ignore_ascii_case(b"xml-stylesheet") {
                            self.temp_to_comment();
                            reconsume!(State::BogusComment);
                        } else {
                            self.comment.clear();
                            reconsume!(State::AfterPiTarget);
                        }
                    } else {
                        self.temp_to_comment();
                        reconsume!(State::BogusComment);
                    }
                }
                State::AfterPiTarget => {
                    let c = getc!();
                    if !is_ws(c) {
                        reconsume!(State::PiData);
                    }
                }
                State::PiData => {
                    let end = scan(b, pos, &PI_STOP);
                    if end > pos {
                        if let Some(s) = input.get(pos..end) {
                            self.push_comment(s);
                        }
                        pos = end;
                    }
                    let c = getc!();
                    match c {
                        b'?' => self.state = State::PiQuestion,
                        b'>' => {
                            self.state = State::Data;
                            self.emit_pi(sink);
                        }
                        _ => self.push_comment("\n"),
                    }
                }
                State::PiQuestion => {
                    let c = getc!();
                    if c == b'>' {
                        self.state = State::Data;
                        self.emit_pi(sink);
                    } else {
                        self.push_comment("?");
                        reconsume!(State::PiData);
                    }
                }
                State::CharRef => {
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    self.temp.clear();
                    if c == b'#' {
                        pos += 1;
                        self.temp.push(c);
                        self.code = 0;
                        self.state = State::NumericCharRef;
                    } else if c.is_ascii_alphabetic() {
                        // よく使われるものは、表を引かずに決める（; で終わる名前は、それより長い名前の一部にならない）
                        if let Some(&(name, ch)) = COMMON_REFS.iter().find(|r| b[pos..].starts_with(r.0)) {
                            pos += name.len();
                            self.state = self.return_state;
                            self.emit_char(sink, ch);
                            continue;
                        }
                        let (lo, hi) = ent::BY_LETTER[if c < b'a' { c - b'A' } else { c - b'a' + 26 } as usize];
                        self.ent_lo = lo;
                        self.ent_hi = hi;
                        self.ent_match_len = 0;
                        pos += 1;
                        self.temp.push(c);
                        self.state = State::NamedCharRef;
                    } else {
                        // 数字で始まる名前はない
                        self.flush_charref(sink);
                        self.state = self.return_state;
                    }
                }
                State::NamedCharRef => loop {
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    let k = self.temp.len();
                    let (lo, hi) = narrow(self.ent_lo as usize, self.ent_hi as usize, k, c);
                    if lo == hi {
                        self.finish_named(sink, Some(c));
                        break;
                    }
                    pos += 1;
                    self.temp.push(c);
                    self.ent_lo = lo as u16;
                    self.ent_hi = hi as u16;
                    if (ent::OFFSETS[lo + 1] - ent::OFFSETS[lo]) as usize == k + 1 {
                        self.ent_match = lo as u16;
                        self.ent_match_len = (k + 1) as u8;
                    }
                    if c == b';' {
                        self.finish_named(sink, None);
                        break;
                    }
                },
                State::NumericCharRef => {
                    if pos >= n {
                        return;
                    }
                    let c = b[pos];
                    if c == b'x' || c == b'X' {
                        pos += 1;
                        self.temp.push(c);
                        self.state = State::HexStart;
                    } else if c.is_ascii_digit() {
                        self.state = State::Dec;
                    } else {
                        self.flush_charref(sink);
                        self.state = self.return_state;
                    }
                }
                State::HexStart => {
                    if pos >= n {
                        return;
                    }
                    if b[pos].is_ascii_hexdigit() {
                        self.state = State::Hex;
                    } else {
                        self.flush_charref(sink);
                        self.state = self.return_state;
                    }
                }
                State::Hex | State::Dec => {
                    let radix = if self.state == State::Hex { 16 } else { 10 };
                    loop {
                        if pos >= n {
                            return;
                        }
                        let Some(d) = (b[pos] as char).to_digit(radix) else { break };
                        pos += 1;
                        if self.code <= 0x10FFFF {
                            self.code = self.code * radix + d;
                        }
                    }
                    if b[pos] == b';' {
                        pos += 1;
                    }
                    self.finish_numeric(sink);
                }
            }
        }
    }

    /// 入力の終わり
    pub(crate) fn finish<S: Sink>(&mut self, sink: &mut S) {
        loop {
            match self.state {
                State::TagOpen | State::RawLt | State::ScriptLt | State::ScriptEscapedLt => sink.text("<"),
                State::EndTagOpen | State::RawEndTagOpen => sink.text("</"),
                State::RawEndTagName => {
                    sink.text("</");
                    sink.text(ascii(&self.temp));
                }
                State::MarkupDecl => {
                    self.comment.clear();
                    self.comment.push_str(ascii(&self.temp));
                    self.emit_comment(sink);
                }
                State::BogusComment
                | State::CommentStart
                | State::CommentStartDash
                | State::Comment
                | State::CommentLt
                | State::CommentLtBang
                | State::CommentLtBangDash
                | State::CommentLtBangDashDash
                | State::CommentEndDash
                | State::CommentEnd
                | State::CommentEndBang => self.emit_comment(sink),
                State::Doctype | State::BeforeDoctypeName => {
                    self.new_doctype();
                    self.force_quirks = true;
                    self.emit_doctype(sink);
                }
                State::BogusDoctype => self.emit_doctype(sink),
                State::DoctypeName
                | State::AfterDoctypeName
                | State::DoctypeKeyword
                | State::AfterDoctypePublicKeyword
                | State::BeforeDoctypePublicId
                | State::DoctypePublicIdDq
                | State::DoctypePublicIdSq
                | State::AfterDoctypePublicId
                | State::BetweenDoctypeIds
                | State::AfterDoctypeSystemKeyword
                | State::BeforeDoctypeSystemId
                | State::DoctypeSystemIdDq
                | State::DoctypeSystemIdSq
                | State::AfterDoctypeSystemId => {
                    self.force_quirks = true;
                    self.emit_doctype(sink);
                }
                State::CdataBracket => sink.text("]"),
                State::CdataEnd => sink.text("]]"),
                // 文字参照は、読めたところまでで確定してから、戻り先の状態で終わりを処理する
                State::CharRef => {
                    self.temp.clear();
                    self.flush_charref(sink);
                    self.state = self.return_state;
                    continue;
                }
                State::NumericCharRef | State::HexStart => {
                    self.flush_charref(sink);
                    self.state = self.return_state;
                    continue;
                }
                State::NamedCharRef => {
                    self.finish_named(sink, None);
                    continue;
                }
                State::Hex | State::Dec => {
                    self.finish_numeric(sink);
                    continue;
                }
                _ => {}
            }
            break;
        }
        self.state = State::Data;
        sink.eof();
    }
}
