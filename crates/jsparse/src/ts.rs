//! TypeScript の型の読み飛ばし。型の書かれた範囲を集め、空白に置き換えれば JavaScript になる。
//! 実行時のコードになるもの（enum、namespace、コンストラクタ引数の public など）は扱わない
use crate::lexer::{Lexer, T, Token};
use crate::parser::{Parser, R};

/// 試しに読むときの戻り先
pub(crate) struct Mark<'a> {
    lx: Lexer<'a>,
    tok: Token,
    prev_end: u32,
    erased: usize,
}

const MODIFIERS: [&str; 7] = ["public", "private", "protected", "readonly", "declare", "abstract", "override"];
const PREFIXES: [&str; 6] = ["keyof", "readonly", "unique", "infer", "asserts", "abstract"];

impl<'a> Parser<'a> {
    /// start から直前のトークンまでを消す
    pub fn erase(&mut self, start: u32) {
        self.erased.push((start, self.prev_end));
    }

    fn erase_tok(&mut self) -> R<()> {
        let start = self.tok.start;
        self.bump()?;
        self.erase(start);
        Ok(())
    }

    pub fn ts_mark(&self) -> Mark<'a> {
        Mark { lx: self.lx, tok: self.tok, prev_end: self.prev_end, erased: self.erased.len() }
    }

    pub fn ts_reset(&mut self, mark: Mark<'a>) {
        self.lx = mark.lx;
        self.tok = mark.tok;
        self.prev_end = mark.prev_end;
        self.erased.truncate(mark.erased);
    }

    /// `: T`
    pub fn ts_annotation(&mut self) -> R<()> {
        if !self.ts || self.tok.t != T::Colon {
            return Ok(());
        }
        let start = self.tok.start;
        self.bump()?;
        self.ts_type()?;
        self.erase(start);
        Ok(())
    }

    /// 束縛の後ろの `?`・`!` と `: T`
    pub fn ts_binding(&mut self) -> R<()> {
        if !self.ts {
            return Ok(());
        }
        let mark = self.tok.t;
        let next = if matches!(mark, T::Question | T::Bang) { self.peek()?.t } else { T::Eof };
        if next == T::Colon || (mark == T::Question && matches!(next, T::Comma | T::RParen)) {
            self.erase_tok()?;
        }
        self.ts_annotation()
    }

    /// `)` の後ろが `: T =>` なら、戻り値の型を消す
    pub fn ts_arrow_return(&mut self) {
        if !self.ts || self.tok.t != T::Colon {
            return;
        }
        let mark = self.ts_mark();
        let start = self.tok.start;
        if self.bump().is_ok() && self.ts_type().is_ok() && self.tok.t == T::Arrow && !self.tok.nl {
            self.erase(start);
        } else {
            self.ts_reset(mark);
        }
    }

    /// 式の後ろの `<T>(`（型引数つきの呼び出し）なら、型引数を消す
    pub fn ts_call_args(&mut self) -> bool {
        let mark = self.ts_mark();
        let start = self.tok.start;
        if self.ts_type_args().is_ok() && self.tok.t == T::LParen {
            self.erase(start);
            true
        } else {
            self.ts_reset(mark);
            false
        }
    }

    /// クラスのメンバーの前の public・readonly など
    pub fn ts_modifiers(&mut self) -> R<()> {
        while self.tok.t == T::Ident && !self.tok.esc && MODIFIERS.contains(&self.text(&self.tok)) {
            let next = self.peek()?;
            if next.nl || matches!(next.t, T::LParen | T::Eq | T::Semi | T::RBrace | T::Colon | T::Question | T::Bang | T::Lt) {
                break;
            }
            self.erase_tok()?;
        }
        Ok(())
    }

    /// クラスのメンバーの名前の後ろ: `?`・`!`、型引数、フィールドの型
    pub fn ts_member(&mut self) -> R<()> {
        if !self.ts {
            return Ok(());
        }
        if matches!(self.tok.t, T::Question | T::Bang) {
            self.erase_tok()?;
        }
        self.ts_type_params()?;
        self.ts_annotation()
    }

    /// `implements A, B`
    pub fn ts_implements(&mut self) -> R<()> {
        if !self.ts || !self.is_ident("implements") {
            return Ok(());
        }
        let start = self.tok.start;
        self.bump()?;
        self.ts_list()?;
        self.erase(start);
        Ok(())
    }

    /// `import type …` / `export type { … }` / `export type * …`（tok は type）。型だけの文なら、start から消して true
    pub fn ts_type_only_module_stmt(&mut self, start: u32, export: bool) -> R<bool> {
        if !self.is_ident("type") || self.tok.esc {
            return Ok(false);
        }
        let next = self.peek()?;
        let only = match next.t {
            T::LBrace | T::Star => true,
            // `import type X from`（`import type from "m"` は type という名前の import）
            T::Ident => !export && !self.tok_is_ident(&next, "from"),
            _ => false,
        };
        if !only {
            return Ok(false);
        }
        self.bump()?;
        match self.tok.t {
            T::LBrace => self.ts_balanced()?,
            T::Star => {
                self.bump()?;
                if self.is_ident("as") {
                    self.bump()?;
                    self.bump()?;
                }
            }
            _ => {
                self.bump()?;
                if self.tok.t == T::Comma {
                    self.bump()?;
                    if self.tok.t == T::LBrace {
                        self.ts_balanced()?;
                    } else {
                        self.bump()?;
                        self.bump()?;
                        self.bump()?;
                    }
                }
            }
        }
        if self.is_ident("from") {
            self.bump()?;
            if self.tok.t != T::Str {
                return self.unexpected();
            }
            self.bump()?;
            if self.tok.t == T::With {
                self.bump()?;
                self.ts_balanced()?;
            }
        } else if !export {
            return self.unexpected();
        }
        self.consume_semi()?;
        self.erase(start);
        Ok(true)
    }

    /// `{ type A as B, … }` の 1 つ（tok は type）。型だけなら、後ろの , まで消して true
    pub fn ts_type_specifier(&mut self) -> R<bool> {
        if !self.is_ident("type") {
            return Ok(false);
        }
        let next = self.peek()?;
        if matches!(next.t, T::Comma | T::RBrace) || self.tok_is_ident(&next, "as") {
            return Ok(false);
        }
        let start = self.tok.start;
        self.bump()?;
        self.bump()?;
        if self.is_ident("as") {
            self.bump()?;
            self.bump()?;
        }
        if self.tok.t == T::Comma {
            self.bump()?;
        }
        self.erase(start);
        Ok(true)
    }

    /// 型だけの宣言（interface・type・declare）なら、消して true。`abstract class` の abstract も消す
    pub fn ts_decl(&mut self) -> R<bool> {
        if self.tok.t != T::Ident || self.tok.esc {
            return Ok(false);
        }
        let start = self.tok.start;
        let next = self.peek()?;
        if next.nl {
            return Ok(false);
        }
        if self.is_ident("abstract") && next.t == T::Class {
            self.erase_tok()?;
            return Ok(false);
        }
        if self.is_ident("interface") && next.t == T::Ident {
            self.bump()?;
            self.bump()?;
            self.ts_type_params()?;
            if self.eat(T::Extends)? {
                self.ts_list()?;
            }
            if self.tok.t != T::LBrace {
                return self.unexpected();
            }
            self.ts_balanced()?;
        } else if self.is_ident("type") && next.t == T::Ident {
            self.bump()?;
            self.bump()?;
            self.ts_type_params()?;
            self.expect(T::Eq)?;
            self.ts_type()?;
            self.consume_semi()?;
        } else if self.is_ident("declare") && (next.t == T::Ident || next.t.is_keyword()) {
            self.bump()?;
            self.ts_declared()?;
        } else {
            return Ok(false);
        }
        self.erase(start);
        Ok(true)
    }

    /// declare の後ろ。`;` か改行、または `{ }` の終わりまで
    fn ts_declared(&mut self) -> R<()> {
        let mut depth = 0u32;
        let mut first = true;
        loop {
            match self.tok.t {
                T::Eof if depth == 0 => return Ok(()),
                T::Eof | T::TemplateHead => return self.unexpected(),
                T::Semi if depth == 0 => return self.bump(),
                _ if depth == 0 && self.tok.nl && !first => return Ok(()),
                T::LParen | T::LBracket | T::LBrace => depth += 1,
                T::RParen | T::RBracket | T::RBrace => {
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                    if depth == 0 && self.tok.t == T::RBrace {
                        self.bump()?;
                        self.eat(T::Semi)?;
                        return Ok(());
                    }
                }
                _ => {}
            }
            first = false;
            self.bump()?;
        }
    }

    fn ts_list(&mut self) -> R<()> {
        loop {
            self.ts_type()?;
            if !self.eat(T::Comma)? {
                return Ok(());
            }
        }
    }

    /// 型を 1 つ読み飛ばす
    pub fn ts_type(&mut self) -> R<()> {
        self.enter_depth()?;
        let r = self.ts_type_inner();
        self.depth -= 1;
        r
    }

    fn ts_type_inner(&mut self) -> R<()> {
        if matches!(self.tok.t, T::Pipe | T::Amp) {
            self.bump()?;
        }
        loop {
            self.ts_operand()?;
            if !matches!(self.tok.t, T::Pipe | T::Amp) {
                break;
            }
            self.bump()?;
        }
        if self.tok.t == T::Extends && !self.tok.nl {
            // A extends B ? C : D
            self.bump()?;
            self.ts_type()?;
            self.expect(T::Question)?;
            self.ts_type()?;
            self.expect(T::Colon)?;
            self.ts_type()?;
        } else if self.is_ident("is") && !self.tok.nl {
            self.bump()?;
            self.ts_type()?;
        }
        Ok(())
    }

    fn ts_operand(&mut self) -> R<()> {
        match self.tok.t {
            T::Ident => {
                if !self.tok.esc && PREFIXES.contains(&self.text(&self.tok)) {
                    let next = self.peek()?;
                    if !next.nl && matches!(next.t, T::Ident | T::LParen | T::LBracket | T::LBrace | T::Typeof | T::This | T::New | T::Str) {
                        self.bump()?;
                        return self.ts_operand();
                    }
                }
                self.bump()?;
                self.ts_name_rest()?;
            }
            T::Typeof => {
                self.bump()?;
                if !matches!(self.tok.t, T::Ident | T::This) {
                    return self.unexpected();
                }
                self.bump()?;
                self.ts_name_rest()?;
            }
            T::This | T::Void | T::Null | T::True | T::False | T::Str | T::Num | T::BigInt | T::Template | T::Const => self.bump()?,
            T::Minus => {
                self.bump()?;
                if !matches!(self.tok.t, T::Num | T::BigInt) {
                    return self.unexpected();
                }
                self.bump()?;
            }
            T::New => {
                self.bump()?;
                return self.ts_operand();
            }
            T::Lt | T::LParen => {
                // 関数の型か、括弧で囲んだ型
                let generic = self.tok.t == T::Lt;
                self.ts_type_params()?;
                if self.tok.t != T::LParen {
                    return self.unexpected();
                }
                self.ts_balanced()?;
                if self.tok.t == T::Arrow {
                    self.bump()?;
                    return self.ts_type();
                }
                if generic {
                    return self.unexpected();
                }
            }
            T::LBrace | T::LBracket => self.ts_balanced()?,
            _ => return self.unexpected(),
        }
        while self.tok.t == T::LBracket && !self.tok.nl {
            self.ts_balanced()?;
        }
        Ok(())
    }

    /// 名前の続き: `.b.c` と型引数
    fn ts_name_rest(&mut self) -> R<()> {
        while self.tok.t == T::Dot {
            self.bump()?;
            if self.tok.t != T::Ident && !self.tok.t.is_keyword() {
                return self.unexpected();
            }
            self.bump()?;
        }
        if self.tok.t == T::Lt && !self.tok.nl {
            self.ts_type_args()?;
        }
        Ok(())
    }

    /// 開き括弧から、対応する閉じ括弧まで
    fn ts_balanced(&mut self) -> R<()> {
        let mut depth = 0u32;
        loop {
            match self.tok.t {
                T::LParen | T::LBracket | T::LBrace => depth += 1,
                T::RParen | T::RBracket | T::RBrace => depth -= 1,
                T::Eof | T::TemplateHead => return self.unexpected(),
                _ => {}
            }
            self.bump()?;
            if depth == 0 {
                return Ok(());
            }
        }
    }

    /// `<A, B>`
    pub fn ts_type_args(&mut self) -> R<()> {
        self.expect(T::Lt)?;
        self.ts_list()?;
        self.ts_close()
    }

    /// 宣言の `<T extends U = V>`
    pub fn ts_type_params(&mut self) -> R<()> {
        if !self.ts || self.tok.t != T::Lt {
            return Ok(());
        }
        let start = self.tok.start;
        self.bump()?;
        loop {
            while matches!(self.tok.t, T::Const | T::In) {
                self.bump()?;
            }
            if self.tok.t != T::Ident {
                return self.unexpected();
            }
            self.bump()?;
            if self.eat(T::Extends)? {
                self.ts_type()?;
            }
            if self.eat(T::Eq)? {
                self.ts_type()?;
            }
            if !self.eat(T::Comma)? {
                break;
            }
        }
        self.ts_close()?;
        self.erase(start);
        Ok(())
    }

    /// 閉じの `>`。`>>` や `>=` は 1 文字目だけを読む
    fn ts_close(&mut self) -> R<()> {
        match self.tok.t {
            T::Gt => self.bump(),
            T::Shr | T::UShr | T::GtEq | T::ShrEq | T::UShrEq => {
                self.prev_end = self.tok.start + 1;
                self.lx.pos = self.prev_end as usize;
                self.tok = self.lx.next()?;
                Ok(())
            }
            _ => self.unexpected(),
        }
    }
}
