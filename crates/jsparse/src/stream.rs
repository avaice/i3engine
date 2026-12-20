//! 大きな関数を、文を 1 つずつ取り出しながら読む。構文木を全部は持たない。
//! 本体の直下と、そこにある try のブロックの中の文を 1 つずつ返す。

use crate::ast::*;
use crate::func::FnOpen;
use crate::lexer::T;
use crate::parser::Parser;
use crate::scope::Scope;
use crate::stmt::Prologue;
use crate::Error;
use alloc::string::String;
use alloc::vec::Vec;

pub enum Item<'a> {
    Stmt(Stmt<'a>),
    /// `try {` を読んだ。TryEnd までの文はこのブロックの中
    TryStart,
    TryEnd { handler: Option<Catch<'a>>, finalizer: Option<Vec<Stmt<'a>>> },
    /// 関数の終わり。body は Lazy
    End(Function<'a>),
}

pub struct Stream<'a> {
    p: Parser<'a>,
    open: Option<FnOpen<'a>>,
    pro: Prologue,
    /// 開いている try のブロックの、外側のスコープ
    tries: Vec<Scope>,
}

impl<'a> Stream<'a> {
    /// stub は Normal の関数（`function` から始まる）
    pub(crate) fn new(src: &'a str, stub: &Function<'_>) -> Result<Stream<'a>, Error> {
        if src.len() >= u32::MAX as usize {
            return Err(Error { message: String::from("Source too large"), span: Span::default() });
        }
        let mut p = crate::parser::reader(src, stub)?;
        p.set_stack_base();
        let open = p.function_head(stub.context.named_expr)?;
        Ok(Stream { p, open: Some(open), pro: Prologue { on: true, octal: false }, tries: Vec::new() })
    }

    pub fn next(&mut self) -> Result<Item<'a>, Error> {
        let p = &mut self.p;
        p.set_stack_base();
        let Some(open) = &self.open else { return p.unexpected() };
        match p.tok.t {
            T::Eof => p.unexpected(),
            T::RBrace => match self.tries.pop() {
                Some(saved) => {
                    p.pop_scope(saved);
                    p.bump()?;
                    let (handler, finalizer) = p.parse_try_tail()?;
                    Ok(Item::TryEnd { handler, finalizer })
                }
                None => {
                    let open = self.open.take().unwrap();
                    let mut f = p.function_close(open, Vec::new())?;
                    f.body = Body::Lazy;
                    Ok(Item::End(f))
                }
            },
            T::Try => {
                p.label_run = 0;
                p.sub_fn_ok = false;
                p.paren_pats.clear();
                p.rest_commas.clear();
                p.bump()?;
                p.expect(T::LBrace)?;
                self.tries.push(p.push_scope());
                self.pro.on = false;
                Ok(Item::TryStart)
            }
            _ => {
                let s = if self.tries.is_empty() { p.body_stmt(&mut self.pro, open.simple)? } else { p.parse_stmt(true)? };
                Ok(Item::Stmt(s))
            }
        }
    }
}
