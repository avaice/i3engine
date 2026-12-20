// 解析器の入口。UTF-8 のバイト列を、届いた順に受け取る

use crate::dom::Document;
use crate::tokenizer::Tokenizer;
use crate::tree::TreeBuilder;

/// HTML の解析器。`feed` を何度か呼んでから `finish` する。
/// 入力をどこで区切って渡しても、できあがる文書は同じ
pub struct Parser {
    tokenizer: Tokenizer,
    tree: TreeBuilder,
    carry: [u8; 4], // 前回の入力の末尾で切れていた UTF-8 の文字
    carry_len: usize,
    at_start: bool,
}

impl Parser {
    pub fn new() -> Parser {
        let mut tree = TreeBuilder::new();
        tree.declarative = true;
        Parser { tokenizer: Tokenizer::new(), tree, carry: [0; 4], carry_len: 0, at_start: true }
    }

    /// 宣言的 Shadow DOM（`<template shadowrootmode>`）を受け付けるか（既定は受け付ける）
    pub fn set_declarative(&mut self, on: bool) {
        self.tree.declarative = on;
    }

    /// スクリプトが動くか（既定は動かない）。動くなら `<noscript>` の中は文字として読む
    pub fn set_scripting(&mut self, on: bool) {
        self.tree.doc.scripting = on;
    }

    /// ノード数の上限を変える（既定は 1600 万）。達したら残りの入力は捨てる
    pub fn set_max_nodes(&mut self, max: usize) {
        self.tree.max_nodes = max;
    }

    /// 入力の続きを渡す。不正なバイトは U+FFFD にする
    pub fn feed(&mut self, mut bytes: &[u8]) {
        // 大きな入力なら、要りそうな領域を先に取る。小さな入力では数えない（Vec の伸び方に任せても変わらない）
        if bytes.len() >= 1 << 16 {
            self.tree.doc.reserve(count_lt(bytes), bytes.len());
        }
        // 前回の末尾で切れていた文字を、続きのバイトで完成させる
        while self.carry_len > 0 && !bytes.is_empty() {
            let mut buf = self.carry;
            buf[self.carry_len] = bytes[0];
            let n = self.carry_len + 1;
            match core::str::from_utf8(&buf[..n]) {
                Ok(s) => {
                    self.carry_len = 0;
                    bytes = &bytes[1..];
                    self.feed_str(s);
                }
                Err(e) if e.error_len().is_none() => {
                    self.carry = buf;
                    self.carry_len = n;
                    bytes = &bytes[1..];
                }
                Err(_) => {
                    // 続きのバイトではなかった。切れていた分を U+FFFD にして、このバイトは読み直す
                    self.carry_len = 0;
                    self.feed_str("\u{FFFD}");
                }
            }
        }
        // 正しい UTF-8 のあいだはまとめて渡す（検証は 1 回の走査で済む）
        loop {
            let e = match core::str::from_utf8(bytes) {
                Ok(s) => return self.feed_str(s),
                Err(e) => e,
            };
            let (valid, rest) = bytes.split_at(e.valid_up_to());
            if let Ok(s) = core::str::from_utf8(valid) {
                self.feed_str(s);
            }
            match e.error_len() {
                Some(n) => {
                    self.feed_str("\u{FFFD}");
                    bytes = &rest[n..];
                }
                None => {
                    // 入力の末尾で文字が切れている。続きを待つ
                    self.carry[..rest.len()].copy_from_slice(rest);
                    self.carry_len = rest.len();
                    return;
                }
            }
        }
    }

    fn feed_str(&mut self, mut s: &str) {
        if self.at_start {
            if s.is_empty() {
                return;
            }
            self.at_start = false;
            s = s.strip_prefix('\u{FEFF}').unwrap_or(s); // BOM
        }
        self.tokenizer.feed(s, &mut self.tree);
    }

    /// 入力の終わり。できあがった文書を返す
    pub fn finish(mut self) -> Document {
        if self.carry_len > 0 {
            self.carry_len = 0;
            self.feed_str("\u{FFFD}");
        }
        self.tokenizer.finish(&mut self.tree);
        self.tree.finish()
    }
}

// 「<」の数を数える。8 バイトずつまとめて調べる
fn count_lt(bytes: &[u8]) -> usize {
    const LOW7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
    const LT: u64 = 0x3C3C_3C3C_3C3C_3C3C;
    let (chunks, rest) = bytes.as_chunks::<8>();
    let mut n = 0;
    for c in chunks {
        let x = u64::from_le_bytes(*c) ^ LT;
        // x の中の 0 のバイトだけ、最上位ビットが立つ
        n += (!(((x & LOW7) + LOW7) | x | LOW7)).count_ones() as usize;
    }
    n + rest.iter().filter(|&&b| b == b'<').count()
}

impl Default for Parser {
    fn default() -> Parser {
        Parser::new()
    }
}

/// 全体が手元にある入力を解析する
pub fn parse(bytes: &[u8]) -> Document {
    parse_with(bytes, false)
}

/// スクリプトが動く文書として解析する
pub fn parse_scripting(bytes: &[u8]) -> Document {
    parse_with(bytes, true)
}

fn parse_with(bytes: &[u8], scripting: bool) -> Document {
    let mut parser = Parser::new();
    parser.set_scripting(scripting);
    parser.feed(bytes);
    parser.finish()
}
