//! JavaScript（ES2023）の字句解析と構文解析。
//!
//! ```text
//! parse(src, Options)            → Program
//! parse_function(src, &Function) → 遅延パースで捨てた関数の読み直し
//! stream_function(src, &Function) → 同じ読み直しを、文を 1 つずつ取り出しながら
//! ```
//! 遅延パース（`Options::lazy`）では、関数の本体を検査したうえで捨てて `Body::Lazy` にする。
//! すべての Function と Program に、自由変数（`free`）などの解析結果が入る。
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod ast;
mod expr;
mod func;
mod lexer;
mod parser;
pub mod pulse;
mod scope;
mod stmt;
mod stream;
mod ts;
mod unicode_tables;

use alloc::string::String;
use ast::{Function, Program, Span};
pub use parser::BIG_BODY;
pub use stream::{Item, Stream};

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// モジュールとして読む（strict、import/export、トップレベル await）
    pub module: bool,
    /// 関数の本体を捨てて Body::Lazy にする
    pub lazy: bool,
}

#[derive(Clone, Debug)]
pub struct Error {
    pub message: String,
    pub span: Span,
}

pub fn parse<'a>(src: &'a str, opts: Options) -> Result<Program<'a>, Error> {
    parser::parse_program(src, opts)
}

/// 直接 eval のコードを、呼び出し元の文脈（strict・new.target・super など）で読む
pub fn parse_eval<'a>(src: &'a str, ctx: ast::Context, privates: &[&str]) -> Result<Program<'a>, Error> {
    parser::parse_eval(src, ctx, privates)
}

/// TypeScript の型を空白に置き換えて、JavaScript にする（文字の位置は変わらない）
pub fn strip_types(src: &str) -> Result<String, Error> {
    parser::strip_types(src, false)
}

/// `strip_types` のモジュール版（import・export を読む）
pub fn strip_module_types(src: &str) -> Result<String, Error> {
    parser::strip_types(src, true)
}

/// 遅延パースで Body::Lazy になった関数を、同じソースから読み直す。中の関数は再び遅延にする
pub fn parse_function<'a>(src: &'a str, stub: &Function<'_>) -> Result<Function<'a>, Error> {
    parser::parse_function(src, stub, true)
}

/// `parse_function` で、中の関数を遅延にするかを選ぶ
pub fn parse_function_with<'a>(src: &'a str, stub: &Function<'_>, lazy: bool) -> Result<Function<'a>, Error> {
    parser::parse_function(src, stub, lazy)
}

/// 大きな関数（`function` で始まる普通の関数）を、文を 1 つずつ取り出しながら読み直す
pub fn stream_function<'a>(src: &'a str, stub: &Function<'_>) -> Result<Stream<'a>, Error> {
    Stream::new(src, stub)
}
