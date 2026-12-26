//! 指定の時間がたったら移動する（<meta http-equiv=refresh> と Refresh ヘッダー）
use alloc::string::String;
use alloc::vec::Vec;
use engine::{NodeId, names};
use i3engine_js::Vm;

use crate::page;
use crate::security::Sandbox;
use crate::url::Url;

#[derive(Default)]
pub(crate) struct State {
    /// 移ると決まった（最初の 1 つだけが効く）
    set: bool,
    /// まだ移っていない行き先と、待つ時間（ms）
    to: Option<(String, f64)>,
    /// 移る時刻。load イベントが終わるまでは決まらない
    due: Option<f64>,
    /// ほかの文書へ移ろうとしている。その間は移らない
    away: bool,
}

fn skip(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

/// content 属性か Refresh ヘッダーの値から、待つ秒数と行き先
fn parse(input: &str) -> Option<(f64, Option<&str>)> {
    let input = skip(input);
    let digits = input.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 && !input.starts_with('.') {
        return None;
    }
    let time = if digits == 0 { 0.0 } else { input[..digits].parse().ok()? };
    let rest = input.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !rest.is_empty() && !rest.starts_with(|c: char| c == ';' || c == ',' || c.is_ascii_whitespace()) {
        return None;
    }
    let rest = skip(rest);
    let whole = skip(rest.strip_prefix([';', ',']).unwrap_or(rest));
    if whole.is_empty() {
        return Some((time, None));
    }
    let value = match whole.get(..3).filter(|head| head.eq_ignore_ascii_case("url")) {
        Some(_) => skip(&whole[3..]).strip_prefix('=').map_or(whole, skip),
        None => whole,
    };
    let url = match value.chars().next() {
        Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or(""),
        _ => value,
    };
    Some((time, Some(url)))
}

/// input のとおりに移ることにする。前に決まっていれば何もしない。own は文書の URL、base は行き先の基準
fn declare(vm: &mut Vm, input: &str, own: Option<&Url>, base: Option<&Url>) {
    if page(vm).refresh.set {
        return;
    }
    let Some((seconds, to)) = parse(input) else { return };
    let url = match to {
        Some(to) => Url::parse(to, base),
        None => own.cloned(),
    };
    let Some(url) = url.filter(|url| url.scheme != "javascript") else { return };
    let blocked = page(vm).security.sandbox.blocks(Sandbox::SCRIPTS);
    let p = page(vm);
    p.refresh.set = true;
    if !blocked {
        p.refresh.to = Some((url.href(), seconds * 1000.0));
        if crate::events::loaded(vm) {
            loaded(vm);
        }
    }
}

/// load イベントが終わった。ここから待つ
pub(crate) fn loaded(vm: &mut Vm) {
    let p = page(vm);
    if let Some((_, wait)) = p.refresh.to {
        p.refresh.due = Some(p.embedder.now() + wait);
    }
}

/// ほかの文書への移動が始まった。文書が替わらずに終わる（ダウンロードなど）まで、待っているものを止めておく
pub(crate) fn leave(vm: &mut Vm) {
    page(vm).refresh.away = true;
}

/// url へ移ると、文書が替わるか（mailto: などでは替わらない）
pub(crate) fn leaves(url: &Url) -> bool {
    matches!(&*url.scheme, "http" | "https" | "file" | "about" | "blob" | "data")
}

fn own(vm: &Vm) -> Option<Url> {
    Url::parse(&page(vm).url, None)
}

fn base(vm: &Vm) -> Option<Url> {
    crate::reflect::with_base(vm, |base| base.cloned())
}

fn content(doc: &engine::Document, n: NodeId) -> Option<String> {
    let refresh = doc.is_html(n, names::META) && doc.attr(n, names::HTTP_EQUIV).is_some_and(|v| v.eq_ignore_ascii_case("refresh"));
    doc.attr(n, names::CONTENT).filter(|content| refresh && !content.is_empty()).map(String::from)
}

/// 文書のスクリプトを動かし始める前に、文書にある meta を見る。後ろに書いてある <base> は効かない
pub(crate) fn start(vm: &mut Vm) {
    let doc = &page(vm).doc;
    let mut based = false;
    let mut list = Vec::new();
    for n in doc.descendants(doc.root()) {
        based |= doc.is_html(n, names::BASE) && doc.attr(n, names::HREF).is_some();
        list.extend(content(doc, n).map(|content| (content, based)));
    }
    if list.is_empty() {
        return;
    }
    let (own, base) = (own(vm), base(vm)); // 長いことがあるので、1 回だけ読む
    for (content, based) in list {
        declare(vm, &content, own.as_ref(), if based { base.as_ref() } else { own.as_ref() });
    }
}

/// 文書に meta が入った（nodes とその子孫）
pub(crate) fn inserted(vm: &mut Vm, nodes: &[NodeId]) {
    if page(vm).refresh.set {
        return;
    }
    let doc = &page(vm).doc;
    let list: Vec<String> = nodes.iter().flat_map(|&n| core::iter::once(n).chain(doc.descendants(n))).filter_map(|n| content(doc, n)).collect();
    // Shadow DOM の中のものは効かない
    if list.is_empty() || !core::iter::successors(nodes.first().copied(), |&n| doc.parent(n)).any(|n| n == doc.root()) {
        return;
    }
    let (own, base) = (own(vm), base(vm));
    for content in list {
        declare(vm, &content, own.as_ref(), base.as_ref());
    }
}

pub(crate) fn deadline(vm: &Vm) -> f64 {
    let refresh = &page(vm).refresh;
    refresh.due.filter(|_| !refresh.away).unwrap_or(f64::INFINITY)
}

/// 時刻が来ていれば移る。今の履歴の項目は置き換える
pub(crate) fn run(vm: &mut Vm) {
    let p = page(vm);
    if p.refresh.away || !p.refresh.due.is_some_and(|due| due <= p.embedder.now()) {
        return;
    }
    p.refresh.due = None;
    let Some((url, _)) = p.refresh.to.take() else { return };
    let url = vm.new_str(&url);
    vm.roots.push(url);
    crate::location::call_prelude(vm, "refresh", &[url]);
    vm.roots.pop();
}

impl crate::Page {
    /// 応答の Refresh ヘッダーの値（set_url と set_security の後、読み込み前に呼ぶ）
    pub fn set_refresh(vm: &mut Vm, header: &str) {
        let own = own(vm);
        declare(vm, header, own.as_ref(), own.as_ref());
    }

    /// 利用者がほかの文書へ移り始めた。待っている refresh を止めておく（ページが頼んだ移動では、頼んだときに止まる）
    pub fn hold_refresh(vm: &mut Vm) {
        leave(vm);
    }

    /// 頼まれた移動が、文書を替えずに終わった（ダウンロードなど）。止めていた refresh を続ける。時刻が過ぎていれば、すぐに移る
    pub fn resume_refresh(vm: &mut Vm) {
        page(vm).refresh.away = false;
    }

    /// 利用者が読み込みを中止した。待っている refresh をやめる。読み終わる前なら、後の meta も効かない
    pub fn cancel_refresh(vm: &mut Vm) {
        let set = page(vm).refresh.set || !crate::events::loaded(vm);
        page(vm).refresh = State { set, ..State::default() };
    }
}

#[cfg(test)]
mod tests {
    // WPT の attr-meta-http-equiv-refresh/parsing.html から
    #[test]
    fn parse() {
        for input in ["", "1url=foo", "1x;url=foo", "; foo", ",foo", "foo", "+1; url=foo", "-1", "-0.1; url=foo", "1e0; url=foo", "10e-1; url=foo"] {
            assert_eq!(super::parse(input), None, "{input}");
        }
        for input in ["1", "1 ", "1\t", "1;", "1,", " 1.9 ; "] {
            assert_eq!(super::parse(input), Some((1.0, None)), "{input}");
        }
        for (input, url) in [
            ("1; url=foo", "foo"),
            ("1\u{c}url=foo", "foo"),
            ("1 x;url=foo", "x;url=foo"),
            ("1;;url=foo", ";url=foo"),
            ("  1  ,  URL  =  foo", "foo"),
            ("  1  ;  foo", "foo"),
            ("1; url=\"foo\"bar", "foo"),
            ("1; url='foo'bar", "foo"),
            ("1; url=\"foo'bar", "foo'bar"),
            ("1; url foo", "url foo"),
            ("1; urlfoo", "urlfoo"),
            ("1; urfoo", "urfoo"),
            ("1; \"foo\"bar", "foo"),
            ("1.9..5.; url=foo", "foo"),
            ("1; url=", ""),
            ("1; あ", "あ"),
        ] {
            assert_eq!(super::parse(input), Some((1.0, Some(url))), "{input}");
        }
        assert_eq!(super::parse(".9; url=foo"), Some((0.0, Some("foo"))));
    }
}
