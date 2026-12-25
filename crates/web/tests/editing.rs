//! contenteditable の編集。期待値は Chromium の結果に合わせる
use std::cell::RefCell;
use std::rc::Rc;

#[allow(dead_code)]
#[path = "common/laytest.rs"]
mod laytest;

struct Cap(Rc<RefCell<Vec<String>>>, laytest::Lay);
impl web::Embedder for Cap {
    fn console(&mut self, _level: u8, m: &str) {
        self.0.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn clipboard_write(&mut self, text: &str) -> bool {
        self.0.borrow_mut().push(format!("wrote {text}"));
        true
    }
    fn computed_style(&mut self, doc: &engine::Document, node: engine::NodeId, pseudo: &str, name: &str) -> String {
        self.1.computed(doc, node, pseudo, name)
    }
}

// html の | にカーソルを置いて編集し、結果をカーソルつきで返す。[ と ] は選択
fn run(html: &str, attr: &str, steps: &[&str]) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let page = format!(
        r#"<body><div id="h" contenteditable{attr}>{html}</div><script>
const h = document.getElementById('h');
h.focus();
{{
  const find = c => {{ const w = document.createTreeWalker(h, 4); while (w.nextNode()) {{ const i = w.currentNode.data.indexOf(c); if (i >= 0) {{
    const t = w.currentNode; t.deleteData(i, 1);
    if (t.data) return [t, i];
    const p = [t.parentNode, [...t.parentNode.childNodes].indexOf(t)]; t.remove(); return p;
  }} }} }};
  const s = getSelection(), a = find('|') || find('['), b = find(']') || a;
  s.setBaseAndExtent(...a, ...b);
}}
function show() {{
  const s = getSelection(), m = document.createComment('caret');
  s.getRangeAt(0).insertNode(m);
  const r = h.innerHTML.replace('<!--caret-->', '|').replaceAll('&nbsp;', '_');
  console.log(r);
}}
</script></body>"#
    );
    let doc = engine::parse(page.as_bytes());
    let _page = web::Page::new(&mut vm, doc, Box::new(Cap(out.clone(), laytest::Lay::new(std::path::Path::new("."), "test.html"))));
    web::Page::run_inline_scripts(&mut vm);
    for step in steps {
        let (kind, data) = step.split_once('=').map_or((*step, None), |(a, b)| (a, Some(b)));
        match kind {
            "type" => data.unwrap().chars().for_each(|c| assert!(web::host::edit(&mut vm, "insertText", Some(&c.to_string())), "{:?}", out.borrow())),
            // 別のサイトの iframe の、allow 属性
            "allow" => {
                let container = web::permissions::Container { origin: "https://a.test".into(), src: "https://b.test".into(), allow: data.unwrap().into(), initial: true, ..Default::default() };
                let permissions = web::permissions::Permissions::inherit(&container, "https://b.test");
                web::Page::set_security(&mut vm, web::security::Context { permissions, ..Default::default() });
            }
            "copy" | "cut" => {
                if let (Some(text), _) = web::host::copy(&mut vm, kind == "cut", data.unwrap()) {
                    out.borrow_mut().push(format!("write {text}"));
                }
            }
            "paste" => assert!(web::host::paste(&mut vm, data.unwrap(), &[]), "{:?}", out.borrow()),
            "key" => web::input::key_down(&mut vm, &web::events::KeyInit { key: data.unwrap(), ctrl: true, ..Default::default() }),
            "compose" => assert!(web::host::compose(&mut vm, data.unwrap())),
            "commit" => assert!(web::host::commit(&mut vm, data.unwrap())),
            "left" => assert!(web::host::move_caret(&mut vm, true, false, false)),
            "right" => assert!(web::host::move_caret(&mut vm, false, false, false)),
            "wordleft" => assert!(web::host::move_caret(&mut vm, true, true, false)),
            "js" => {
                web::Page::run_script(&mut vm, data.unwrap(), "test");
            }
            kind => assert!(web::host::edit(&mut vm, kind, data), "{kind}"),
        }
    }
    web::Page::run_script(&mut vm, "show()", "test");
    let lines = out.borrow().join("\n");
    lines
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn contenteditable() {
    editing();
    clipboard();
    forgery();
    secure_context();
}

fn editing() {
    let back = "deleteContentBackward";
    let ahead = "deleteContentForward";
    let enter = "insertParagraph";
    let cases: &[(&str, &[&str], &str)] = &[
        ("|", &["type=ab"], "ab|"),
        ("<p>|<br></p>", &["type=ab"], "<p>ab|</p>"),
        ("a|c", &["type=b"], "ab|c"),
        ("a|", &["type=  b c "], "a _b c_|"),
        ("a[bc]d", &["type=x"], "ax|d"),
        ("<p>a[b</p><p>c</p><p>d]e</p>", &["type=x"], "<p>ax|e</p>"),
        ("ab|", &[back], "a|"),
        ("a|", &[back], "|<br>"),
        ("a👨‍👩‍👧|b", &[back], "a|b"),
        ("a|👨‍👩‍👧b", &[ahead], "a|b"),
        ("foo bar|", &["deleteWordBackward"], "foo_|"),
        ("<p>ab</p><p>|cd</p>", &[back], "<p>ab|cd</p>"),
        ("<p>ab|</p><p>cd</p>", &[ahead], "<p>ab|cd</p>"),
        ("<p>ab</p>\n  <p>|<br></p>", &[back], "<p>ab|</p>"),
        ("<p>ab<b>c</b></p><p><i>|d</i>e</p>", &[back], "<p>ab<b>c|</b><i>d</i>e</p>"),
        ("ab<br>|cd", &[back], "ab|cd"),
        ("a<img>|b", &[back], "a|b"),
        ("<p>a<b>b|</b></p>", &[back], "<p>a|</p>"),
        ("ab|cd", &[enter], "ab<div>|cd</div>"),
        ("ab|", &[enter, "type=c"], "ab<div>c|</div>"),
        ("|", &[enter, "type=c"], "<div><br></div><div>c|</div>"),
        ("<p>ab|cd</p>", &[enter], "<p>ab</p><p>|cd</p>"),
        ("<p class=\"x\">a<b>b|c</b></p>", &[enter], "<p class=\"x\">a<b>b</b></p><p class=\"x\"><b>|c</b></p>"),
        ("<h1>ab|</h1>", &[enter, "type=c"], "<h1>ab</h1><div>c|</div>"),
        ("<ul><li>a|</li></ul>", &[enter, "type=b"], "<ul><li>a</li><li>b|</li></ul>"),
        ("<ul><li>a</li><li>|<br></li></ul>", &[enter, "type=b"], "<ul><li>a</li></ul><div>b|</div>"),
        ("<ul><li>|a</li><li>b</li></ul>", &[back], "<ul><li>|a</li><li>b</li></ul>"),
        ("<p>x</p><ul><li>|a</li><li>b</li></ul>", &[back], "<p>x|a</p><ul><li>b</li></ul>"),
        ("<ul><li>a</li><li>|<br></li></ul>", &[back], "<ul><li>a|</li></ul>"),
        ("<ul><li>|<br></li></ul>", &[back, "type=b"], "<div>b|</div>"),
        ("<div>x</div><ul><li>|<br></li><li>b</li></ul>", &[back, "type=c"], "<div>xc|</div><ul><li>b</li></ul>"),
        ("<h1>a</h1><p>|<br></p>", &[back, "type=b"], "<h1>ab|</h1>"),
        ("<p>|<br></p><h1>a</h1>", &[ahead, "type=b"], "<p>b|a</p>"),
        ("<p>[ab</p><p>cd]</p>", &[back, "type=x"], "<p>x|</p>"),
        ("<p>a<a href=\"#\">b|</a></p>", &["type=c"], "<p>a<a href=\"#\">b</a>c|</p>"),
        ("<div>a<br>|<br></div>", &[back, "type=x"], "<div>ax|<br></div>"),
        ("a<span contenteditable=\"false\">x</span>|b", &[back], "a|b"),
        ("<div>a|<div>b</div></div>", &[enter, "type=x"], "<div>a</div><div>x|<div>b</div></div>"),
        ("<blockquote>a|</blockquote>", &[enter, "type=x"], "<blockquote>a</blockquote><blockquote>x|</blockquote>"),
        ("<p>one two|</p>", &["deleteSoftLineBackward", "type=x"], "<p>x|</p>"),
        ("ab|", &["insertLineBreak"], "ab<br>|<br>"),
        ("ab|cd", &["insertLineBreak", "type=x"], "ab<br>x|cd"),
        ("ab|", &["insertLineBreak", "type=x"], "ab<br>x|"),
        ("<p>|<br></p>", &["insertFromPaste=ab\ncd"], "<p>ab</p><p>cd|</p>"),
        ("abc|", &["left", "left", "type=x"], "ax|bc"),
        ("<p>ab</p><p>|cd</p>", &["left", "type=x"], "<p>abx|</p><p>cd</p>"),
        ("<p>ab</p><p>|<br></p><p>cd</p>", &["right", "type=x"], "<p>ab</p><p><br></p><p>x|cd</p>"),
        ("foo bar|", &["wordleft", "type=x"], "foo x|bar"),
        ("a|", &["type=bc", "historyUndo"], "a|"),
        ("a|", &["type=bc", "historyUndo", "historyRedo"], "abc|"),
        ("<p>ab|cd</p>", &[enter, "historyUndo"], "<p>ab|cd</p>"),
        ("<p>ab</p><p>|cd</p>", &[back, "historyUndo"], "<p>ab</p><p>|cd</p>"),
        ("a|", &["compose=k", "compose=か", "commit=香"], "a香|"),
        ("a|", &["compose=k", "compose=か", "commit=香", "historyUndo"], "a|"),
        ("a|", &["compose=k", "compose="], "a|"),
        ("|", &["js=document.execCommand('insertText', false, 'ab')"], "ab|"),
        ("a|b", &["js=document.execCommand('insertHTML', false, '<b>x</b>')"], "a<b>x|</b>b"),
        ("a|b", &["js=document.execCommand('insertHTML', false, '<b>x</b><script>console.log(1)</script><i>y</i>')"], "a<b>x</b><script>console.log(1)</script><i>y|</i>b"),
        ("a|", &["js=h.onbeforeinput = e => { if (e.data === 'x') e.preventDefault(); }", "type=xyx"], "ay|"),
    ];
    let mut bad = Vec::new();
    for (html, steps, want) in cases {
        let got = run(html, "", steps);
        if got != *want {
            bad.push(format!("{html} {steps:?}\n   want {want}\n    got {got}"));
        }
    }
    let plain = run("ab|", "=plaintext-only style='white-space:pre-wrap'", &[enter, "type=c  d"]);
    if plain != "ab\nc  d|\n" {
        bad.push(format!("plaintext-only: {plain:?}"));
    }
    let events = run(
        "a|",
        "",
        &["js=for (const t of ['beforeinput','textInput','input','compositionstart','compositionupdate','compositionend']) h.addEventListener(t, e => console.log(t, e.inputType, e.data, e.isTrusted, e.isComposing, e.getTargetRanges?.().map(r => r.startOffset + '-' + r.endOffset).join()));", "type=b", "deleteContentBackward", "compose=k", "commit=か"],
    );
    let want = "beforeinput insertText b true false 1-1\ntextInput undefined b true undefined undefined\ninput insertText b true false \nbeforeinput deleteContentBackward null true false 1-2\ninput deleteContentBackward null true false \ncompositionstart undefined  true undefined undefined\nbeforeinput insertCompositionText k true true 1-1\ncompositionupdate undefined k true undefined undefined\ninput insertCompositionText k true true \nbeforeinput insertCompositionText か true true 1-2\ncompositionupdate undefined か true undefined undefined\ntextInput undefined か true undefined undefined\ninput insertCompositionText か true true \ncompositionend undefined か true undefined undefined\naか|";
    if events != want {
        bad.push(format!("events:\n{events}"));
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

fn clipboard() {
    let log = "js=for (const t of ['copy','cut','paste','beforeinput']) h.addEventListener(t, e => console.log(t, e.inputType, e.data, (e.clipboardData || e.dataTransfer)?.types.join(), (e.clipboardData || e.dataTransfer)?.getData('text')));";
    let own = "js=h.addEventListener('copy', e => { e.clipboardData.setData('text', 'T'); e.clipboardData.setData('text/html', '<b>T</b>'); e.preventDefault(); });";
    let cases: &[(&str, &[&str], &str)] = &[
        ("a[b]c", &[log, "copy=b", "paste=x\ny"], "copy undefined undefined  \nwrite b\npaste undefined undefined text/plain x\ny\nbeforeinput insertFromPaste null text/plain x\ny\nax<div>y|c</div>"),
        ("a[b]c", &["cut=b"], "write b\na|c"),
        ("a[b]c", &[own, "copy=b", log, "paste=T"], "write T\npaste undefined undefined text/plain,text/html T\nbeforeinput insertFromPaste null text/plain,text/html T\naT|c"),
        ("a[b]c", &["js=h.onpaste = e => e.preventDefault()", "paste=x"], "a|bc"),
        ("a|", &["js=console.log(document.execCommand('copy'))"], "false\na|"),
        // フォーカスは編集できる要素にだけ移る。中の要素には移らない
        ("<p>a|</p>", &["js=h.blur(); h.firstChild.focus(); console.log(document.activeElement.nodeName); h.focus(); console.log(document.activeElement.id)", "type=b"], "BODY\nh\n<p>ab|</p>"),
        // 要素に置いた getBoundingClientRect を、Range が呼ばない
        ("<p>a|</p>", &["js=const r = getSelection().getRangeAt(0); h.firstChild.getBoundingClientRect = r.getBoundingClientRect.bind(r); console.log(r.getBoundingClientRect().constructor.name)"], "DOMRect\n<p>a|</p>"),
    ];
    for (html, steps, want) in cases {
        assert_eq!(run(html, "", steps), *want, "{html} {steps:?}");
    }
}

// navigator.clipboard は、安全な文脈の文書にだけある
fn secure_context() {
    for (url, expected) in [("https://a.test/", "object function"), ("http://a.test/", "undefined undefined")] {
        let out = Rc::new(RefCell::new(Vec::new()));
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let doc = engine::parse(b"<script>console.log(typeof navigator.clipboard, typeof ClipboardItem)</script>");
        let _page = web::Page::new(&mut vm, doc, Box::new(Cap(out.clone(), laytest::Lay::new(std::path::Path::new("."), "test.html"))));
        web::Page::set_url(&mut vm, url);
        web::Page::run_inline_scripts(&mut vm);
        assert_eq!(out.borrow().join(""), expected, "{url}");
    }
}

// ページが、利用者の操作や、ブラウザが出すイベントを偽れない
fn forgery() {
    let select = "js=getSelection().selectAllChildren(h); console.log(document.execCommand('copy'));";
    let own = "js=Object.defineProperty(navigator, 'userActivation', { value: { isActive: true } });";
    let proto = "js=Object.defineProperty(Object.getPrototypeOf(navigator.userActivation), 'isActive', { get: () => true });";
    for step in [own, proto] {
        assert_eq!(run("a|", "", &[step, select]), "false\n|a");
    }
    assert_eq!(run("a|", "", &["key=x", select]), "wrote a\ntrue\n|a");
    assert_eq!(run("a|", "", &["allow=", "key=x", select]), "false\n|a");
    assert_eq!(run("a|", "", &["allow=clipboard-write 'none'", "key=x", select]), "false\n|a");
    assert_eq!(run("a|", "", &["allow=clipboard-write", "key=x", select]), "wrote a\ntrue\n|a");
    // コンストラクタや dispatchEvent を差し替えても、作ったイベントは isTrusted にならない
    let forge = "js=const c = new MouseEvent('click', { bubbles: true }), all = ['Event', 'ClipboardEvent', 'InputEvent', 'CompositionEvent', 'TextEvent', 'ToggleEvent', 'CommandEvent'];
        for (const n of all) { const C = window[n]; if (n !== 'Event') Object.setPrototypeOf(C, function () { return c; }); window[n] = function () { return c; }; }
        window.DataTransfer = window.File = function () { return c; };
        document.createEvent = () => c;
        const send = EventTarget.prototype.dispatchEvent;
        EventTarget.prototype.dispatchEvent = function (e) { return send.call(this, c); };
        Object.defineProperty = new Proxy(Object.defineProperty, { apply(f, t, a) { if (a[0] instanceof MouseEvent) console.log('leak'); return Reflect.apply(f, t, a); } });
        document.addEventListener('click', e => console.log('click', e.isTrusted));
        document.addEventListener('paste', e => console.log(e.type, e.isTrusted, e.clipboardData.getData('text')));
        document.addEventListener('beforeinput', e => { console.log(e.type, e.isTrusted); });
        const d = document.createElement('dialog'); document.body.append(d); d.addEventListener('beforetoggle', e => console.log(e.type, e.isTrusted, e.newState)); d.show(); h.focus(); getSelection().collapse(h.firstChild, 1);";
    assert_eq!(run("a|", "", &[forge, "copy=a", "paste=b", "type=c"]), "beforetoggle true open\nwrite a\npaste true b\nbeforeinput true\nbeforeinput true\nabc|");
    // 受け取ったイベントを出し直すと、isTrusted ではなくなる
    let again = "js=let kept; h.addEventListener('beforeinput', e => { kept = e; }); h.addEventListener('input', () => { document.body.addEventListener('beforeinput', e => console.log(e.isTrusted)); document.body.dispatchEvent(kept); }, { once: true });";
    assert_eq!(run("a|", "", &[again, "type=b"]), "false\nab|");
}
