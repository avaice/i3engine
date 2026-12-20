//! Kingy のブラウザエンジン。いまは HTML の構文解析と DOM だけ
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod atom;
#[rustfmt::skip]
mod atoms_gen;
pub mod css;
mod dom;
mod dump;
mod effect;
#[rustfmt::skip]
mod entities_gen;
mod parser;
mod tokenizer;
mod xml;
mod tree;

#[cfg(test)]
mod tests;

pub use atom::{Atom, Atoms};
pub use atoms_gen::atom as names;
pub use dom::{XLINK_NS, XML_NS, XMLNS_NS, Attr, Changes, DocInfo, DomError, AttrNamespace, Children, Descendants, Doctype, Document, ElementState, Namespace, NodeId, NodeKind, QuirksMode, ImagePick};
pub use effect::{Effect, EffectFrame};
pub use parser::{Parser, parse, parse_scripting};
pub use xml::parse_xml;

/// ベンチ用。木を作らず、トークンに分けるところだけを通す
#[doc(hidden)]
pub fn bench_tokenize(input: &str) -> usize {
    use tokenizer::{DoctypeToken, Sink, Switch, Tag};

    struct Count(Atoms, usize);
    impl Sink for Count {
        fn atoms(&mut self) -> &mut Atoms {
            &mut self.0
        }
        fn text(&mut self, _: &str) {
            self.1 += 1;
        }
        fn nul(&mut self) {}
        fn start_tag(&mut self, tag: Tag) -> Switch {
            self.1 += 1;
            match tag.name {
                names::SCRIPT => Switch::ScriptData,
                names::STYLE => Switch::Rawtext,
                names::TITLE | names::TEXTAREA => Switch::Rcdata,
                _ => Switch::None,
            }
        }
        fn end_tag(&mut self, _: Atom) {
            self.1 += 1;
        }
        fn comment(&mut self, _: &str) {}
        fn pi(&mut self, _: &str, _: &str) {}
        fn doctype(&mut self, _: DoctypeToken) {}
        fn eof(&mut self) {}
        fn in_foreign(&self) -> bool {
            false
        }
    }
    let mut sink = Count(Atoms::new(), 0);
    let mut t = tokenizer::Tokenizer::new();
    t.feed(input, &mut sink);
    t.finish(&mut sink);
    sink.1
}
