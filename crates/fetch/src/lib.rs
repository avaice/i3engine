//! Kingy のブラウザがページを取りに行くための層。URL、HTTP/1.1、展開、文字コードの変換。
//! 通信はしない。送るバイト列を作り、届いたバイト列を受け取って結果を返すだけ
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod data_url;
pub mod encoding;
#[rustfmt::skip]
mod encoding_gen;
pub mod http;
pub mod deflate;
pub mod inflate;
pub mod loader;
pub mod url;

pub use loader::{BodyMode, Event, Head, LoadError, Loader, Step};
pub use url::Url;
