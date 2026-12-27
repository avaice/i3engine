// 小さな HTML と CSS での位置の確認
use engine::css::{Env, Origin, States, StyleSheets};
use layout::{DisplayList, FontMetrics, FontSpec, Item, Layouter, Measure, Rect, Viewport};

/// 半角は字の大きさの半分、全角は字の大きさ。行の高さは字の大きさと同じ
struct Fixed;

impl Measure for Fixed {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        let px = f.px as i32;
        FontMetrics { ascent: px * 48, descent: px * 16, line_gap: 0 }
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        f.px as i32 * if (c as u32) < 0x2E80 { 32 } else { 64 }
    }
}

const BASE: &str = "html, body { margin: 0; padding: 0 } body { font-size: 16px; line-height: 16px }";

// scale は倍率（%）
fn lay_at(html: &str, css: &str, width: i32, scale: i32) -> DisplayList {
    let doc = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    sheets.add(css, Origin::Author, None);
    let env = Env { width: (width * 100 / scale) as u32, height: 600, scale: (64 * scale / 100) as u32, ..Env::default() };
    let styles = sheets.compute(&doc, &env, &States::default());
    let dl = layout::layout(&doc, &styles, Viewport { width, height: 600 * scale / 100, scale: 64 * scale / 100 }, &mut Fixed);
    check(&dl);
    dl
}

fn lay(html: &str, css: &str) -> DisplayList {
    lay_at(html, css, 800, 100)
}

// どの結果でも成り立つこと
fn check(dl: &DisplayList) {
    let mut depth = 0i32;
    for e in &dl.entries {
        assert!(e.top <= e.bottom, "{e:?}");
        match e.item {
            Item::Text { start, len, .. } | Item::TextShadow { start, len, .. } => {
                assert!(dl.text.get(start as usize..(start + len) as usize).is_some(), "{e:?}");
            }
            Item::Rect { rect, .. } | Item::Underline { rect, .. } | Item::Image { rect, .. } | Item::Mask { rect, .. } => {
                assert!(rect.w >= 0 && rect.h >= 0)
            }
            Item::RRect { shape, .. } | Item::RBorder { shape, .. } => assert!((shape as usize) < dl.shapes.len()),
            Item::Gradient { rect, gradient } => assert!(rect.w >= 0 && rect.h >= 0 && (gradient as usize) < dl.gradients.len()),
            Item::Repeat { rect, .. } => assert!(rect.w >= 0 && rect.h >= 0),
            Item::Backdrop { rect, shape, .. } => assert!(rect.w >= 0 && (shape as usize) < dl.shapes.len()),
            Item::BoxShadow { shadow, .. } => assert!((shadow as usize) < dl.shadows.len()),
            Item::PushOpacity { .. } | Item::PushText { .. } => depth += 1,
            Item::PushRound { shape, .. } => {
                assert!((shape as usize) < dl.shapes.len());
                depth += 1
            }
            Item::PushClip { .. } => depth += 1,
            Item::ImageSize { image } => assert!((image as usize) < dl.images.len()),
            Item::Masked { start, len, .. } => assert!(dl.text.get(start as usize..(start + len) as usize).is_some()),
            Item::Field { .. } | Item::MaskLayer { .. } => {}
            Item::PopClip => {
                depth -= 1;
                assert!(depth >= 0);
            }
            Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => panic!("印が結果に残っている"),
        }
    }
    assert_eq!(depth, 0);
}

/// 色が一致する長方形
fn rects(dl: &DisplayList, color: u32) -> Vec<Rect> {
    dl.entries
        .iter()
        .filter_map(|e| match e.item {
            Item::Rect { rect, color: c } if c == color => Some(rect),
            _ => None,
        })
        .collect()
}

fn rect(dl: &DisplayList, color: u32) -> Rect {
    let r = rects(dl, color);
    assert_eq!(r.len(), 1, "{color:08x}: {r:?}");
    r[0]
}

/// s を含む文字の（左端, 基線）
fn texts(dl: &DisplayList, s: &str) -> Vec<(i32, i32)> {
    dl.entries
        .iter()
        .filter_map(|e| match e.item {
            Item::Text { x, y, start, len, .. } if dl.text[start as usize..(start + len) as usize].contains(s) => Some((x, y)),
            _ => None,
        })
        .collect()
}

fn text(dl: &DisplayList, s: &str) -> (i32, i32) {
    let t = texts(dl, s);
    assert_eq!(t.len(), 1, "{s}: {t:?}");
    t[0]
}

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_8000;
const BLUE: u32 = 0xFF00_00FF;

fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

#[test]
fn block_box_model() {
    let dl = lay(
        "<div id=a></div>",
        "#a { margin: 10px 20px; padding: 5px; border: 2px solid blue; background: red; height: 30px }",
    );
    assert_eq!(rect(&dl, RED), r(20, 10, 760, 44));
    let b = rects(&dl, BLUE);
    assert_eq!(b, [r(20, 10, 760, 2), r(778, 10, 2, 44), r(20, 52, 760, 2), r(20, 10, 2, 44)]);
    assert_eq!(dl.height, 64);
    assert_eq!(dl.width, 800);
}

#[test]
fn width_and_box_sizing() {
    let dl = lay(
        "<div id=a></div><div id=b></div><div id=c></div>",
        "div { height: 10px; padding: 0 10px } #a { width: 100px; background: red }
         #b { width: 100px; box-sizing: border-box; background: green }
         #c { width: 50%; max-width: 300px; min-width: 100px; background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 120, 10));
    assert_eq!(rect(&dl, GREEN), r(0, 10, 100, 10));
    assert_eq!(rect(&dl, BLUE), r(0, 20, 320, 10));
}

#[test]
fn auto_margins_center() {
    let dl = lay(
        "<div id=a></div><div id=b></div>",
        "div { height: 10px; width: 200px } #a { margin: 0 auto; background: red } #b { margin-left: auto; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(300, 0, 200, 10));
    assert_eq!(rect(&dl, GREEN), r(600, 10, 200, 10));
}

#[test]
fn margins_collapse_between_siblings() {
    let dl = lay(
        "<div id=a></div><div id=b></div><div id=e></div><div id=c></div>",
        "div { height: 10px } #a { margin-bottom: 20px; background: red } #b { margin-top: 30px; margin-bottom: 5px; background: green }
         #e { height: 0; margin: 40px 0 } #c { margin-top: 10px; background: blue }",
    );
    assert_eq!(rect(&dl, RED).y, 0);
    assert_eq!(rect(&dl, GREEN).y, 40);
    // 空の箱の余白は前後とまとめて相殺する
    assert_eq!(rect(&dl, BLUE).y, 90);
}

#[test]
fn margins_collapse_through_parent() {
    let dl = lay(
        "<div id=p><div id=c></div></div><div id=n></div>",
        "#p { background: red; margin-top: 5px } #c { height: 10px; margin: 15px 0 25px; background: green } #n { height: 10px; background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 15, 800, 10));
    assert_eq!(rect(&dl, GREEN), r(0, 15, 800, 10));
    assert_eq!(rect(&dl, BLUE).y, 50);
    // 枠や内側の余白があれば相殺しない
    let dl = lay(
        "<div id=p><div id=c></div></div>",
        "#p { background: red; padding-top: 1px } #c { height: 10px; margin: 15px 0; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 26));
    assert_eq!(rect(&dl, GREEN).y, 16);
}

#[test]
fn text_wraps_at_spaces() {
    let dl = lay("<div id=a>aaaa bbbb cccc dddd</div>", "#a { width: 100px }");
    assert_eq!(text(&dl, "aaaa bbbb"), (0, 12));
    assert_eq!(text(&dl, "cccc dddd"), (0, 28));
    assert_eq!(dl.height, 32);
    // 空白をまとめる
    let dl = lay("<div>  a \n  b  </div>", "");
    assert_eq!(text(&dl, "a b"), (0, 12));
    assert_eq!(dl.text.trim_end(), "a b");
}

#[test]
fn cjk_wraps_between_characters() {
    // 幅 80px に全角 5 字。句点は行頭に置かない
    let dl = lay("<div id=a>あいうえお。かきく</div>", "#a { width: 80px }");
    assert_eq!(text(&dl, "あいうえ"), (0, 12));
    assert_eq!(text(&dl, "お。かきく"), (0, 28));
}

#[test]
fn long_word_overflows_or_breaks() {
    let dl = lay("<div id=a>aaaaaaaaaaaaaaaaaaaa</div>", "#a { width: 80px }");
    assert_eq!(texts(&dl, "a").len(), 1);
    let dl = lay("<div id=a>aaaaaaaaaaaaaaaaaaaa</div>", "#a { width: 80px; overflow-wrap: break-word }");
    assert_eq!(texts(&dl, "a").len(), 2);
    assert_eq!(dl.height, 32);
}

#[test]
fn white_space_modes() {
    let dl = lay("<pre>a  b\n  c</pre>", "pre { margin: 0; font-size: 16px }");
    assert_eq!(text(&dl, "a  b"), (0, 12));
    assert_eq!(text(&dl, "  c"), (0, 28));
    let dl = lay("<div id=a>aaaa bbbb cccc</div>", "#a { width: 50px; white-space: nowrap }");
    assert_eq!(dl.height, 16);
    let dl = lay("<div>a<br>b<br><br>c</div>", "");
    assert_eq!(text(&dl, "c"), (0, 60));
}

#[test]
fn text_align_and_line_height() {
    let dl = lay(
        "<div id=a>ab</div><div id=b>ab</div>",
        "div { line-height: 30px } #a { text-align: center } #b { text-align: right }",
    );
    // 行の高さ 30 の中央に、高さ 16 の字
    assert_eq!(texts(&dl, "ab"), [(392, 19), (784, 49)]);
}

#[test]
fn font_size_weight_and_family() {
    let dl = lay("<p><b>x</b><i>y</i><code>z</code><span>w</span></p>", "p { margin: 0 } span { font-size: 32px }");
    let fonts: Vec<FontSpec> = dl
        .entries
        .iter()
        .filter_map(|e| match e.item {
            Item::Text { font, .. } => Some(font),
            _ => None,
        })
        .collect();
    assert_eq!(fonts.len(), 4);
    assert!(fonts[0].bold && !fonts[0].italic && !fonts[0].mono);
    assert!(fonts[1].italic && !fonts[1].bold);
    assert!(fonts[2].mono);
    assert_eq!(fonts[3].px, 32);
    // 大きい字に合わせて行が高くなり、基線がそろう
    let ys: Vec<i32> = "xyzw".chars().map(|c| text(&dl, &c.to_string()).1).collect();
    assert!(ys.iter().all(|&y| y == ys[0]), "{ys:?}");
}

#[test]
fn hidpi_scales_everything() {
    let dl = lay_at("<div id=a>ab</div>", "#a { margin: 10px; background: red }", 800, 200);
    assert_eq!(rect(&dl, RED), r(20, 20, 760, 32));
    assert_eq!(text(&dl, "ab"), (20, 44));
    match dl.entries.iter().find_map(|e| if let Item::Text { font, .. } = e.item { Some(font) } else { None }) {
        Some(f) => assert_eq!(f.px, 32),
        None => panic!(),
    }
}

#[test]
fn one_and_a_half_scales_everything() {
    let dl = lay_at("<div id=a>ab</div>", "#a { margin: 10px; background: red }", 900, 150);
    assert_eq!(rect(&dl, RED), r(15, 15, 870, 24));
    match dl.entries.iter().find_map(|e| if let Item::Text { font, .. } = e.item { Some(font) } else { None }) {
        Some(f) => assert_eq!(f.px, 24),
        None => panic!(),
    }
}

#[test]
fn display_none_and_visibility() {
    let dl = lay("<div id=a>x</div><div id=b>y</div><div id=c>z</div>", "#a { display: none } #b { visibility: hidden; background: red }");
    assert!(texts(&dl, "x").is_empty() && !dl.text.contains('x'));
    // 見えないが、場所は取る
    assert!(texts(&dl, "y").is_empty());
    assert!(rects(&dl, RED).is_empty());
    assert_eq!(text(&dl, "z"), (0, 28));
}

#[test]
fn inline_background_and_decoration() {
    let dl = lay("<p>ab <span id=s>cd</span> <u>ef</u></p>", "p { margin: 0 } #s { background: red; padding: 0 4px }");
    assert_eq!(rect(&dl, RED), r(24, 0, 24, 16));
    assert_eq!(text(&dl, "cd"), (28, 12));
    // 下線
    let under: Vec<Rect> = dl.entries.iter().filter_map(|e| if let Item::Underline { rect, .. } = e.item { Some(rect) } else { None }).collect();
    assert_eq!(under.len(), 1);
    assert_eq!((under[0].x, under[0].w), (56, 16));
}

#[test]
fn links_are_collected_in_document_order() {
    let dl = lay(
        "<p><a href=/one>aaaa bbbb</a> x <a href=/two>cc</a></p><a id=b href=/three>block</a>",
        "p { margin: 0; width: 64px } #b { display: block }",
    );
    let hrefs: Vec<&str> = dl.links.iter().map(|l| l.href.as_str()).collect();
    assert_eq!(hrefs, ["/one", "/two", "/three"]);
    // 行をまたぐリンクは 2 つの長方形
    assert_eq!(dl.links[0].rects, [r(0, 0, 32, 16), r(0, 16, 32, 16)]);
    assert_eq!(dl.links[1].rects, [r(0, 32, 16, 16)]);
    assert_eq!(dl.links[2].rects, [r(0, 48, 40, 16)]);
}

#[test]
fn inline_block_and_vertical_align() {
    let dl = lay(
        "<div>a<span id=b>bb</span>c</div>",
        "#b { display: inline-block; width: 50px; height: 40px; background: red }",
    );
    // 行内の箱は、中の最後の行の基線で外の字にそろう
    assert_eq!(rect(&dl, RED), r(8, 0, 50, 40));
    assert_eq!(text(&dl, "a").1, text(&dl, "bb").1);
    assert_eq!(text(&dl, "c").0, 58);
    let dl = lay("<div>x<sup>2</sup></div>", "sup { font-size: 8px }");
    assert!(text(&dl, "2").1 < text(&dl, "x").1);
}

#[test]
fn lists_have_markers() {
    let dl = lay("<ol><li>a<li>b</ol><ul><li>c</ul>", "ol, ul { margin: 0 }");
    assert_eq!(text(&dl, "a"), (40, 12));
    let m = text(&dl, "2.");
    assert_eq!(m.1, 28);
    assert!(m.0 < 40 && m.0 >= 16);
    assert_eq!(text(&dl, "c"), (40, 44));
    // 黒丸は角丸の四角で描く
    let dots: Vec<Rect> = dl.entries.iter().filter_map(|e| if let Item::RRect { rect, color: 0xFF00_0000, .. } = e.item { Some(rect) } else { None }).collect();
    assert!(dots.len() == 1 && dots[0].x < 40 && dots[0].y >= 32 && dots[0].y + dots[0].h <= 48, "{dots:?}");
}

#[test]
fn generated_content() {
    let dl = lay("<p class=q title=T>x</p>", "p { margin: 0 } .q::before { content: '[' attr(title) } .q::after { content: ']'; color: red }");
    assert_eq!(dl.text, "[Tx]");
    assert_eq!(text(&dl, "]"), (24, 12));
}

#[test]
fn hr_and_images() {
    let dl = lay("<hr><img width=100 height=50 alt=pic><img alt=only><img alt='\"\"'>", "hr { margin: 8px 0 }");
    // 横線は上下 1px の枠線
    let line = dl.entries.iter().find_map(|e| if let Item::RBorder { rect, .. } = e.item { Some(rect) } else { None });
    assert_eq!(line, Some(r(0, 8, 800, 2)));
    // 大きさのある画像は場所だけ取る。ない画像は alt の字（記号だけなら出さない）
    assert!(texts(&dl, "pic").is_empty());
    assert_eq!(dl.text, "only");
    // 画像の下端が基線になり、その下に字の下がる分が付く
    assert_eq!(text(&dl, "only"), (100, 68));
    assert_eq!(dl.height, 18 + 54);
    // CSS の幅に合わせて、縦横の比を保つ
    let dl = lay("<div id=w><img id=i width=400 height=200></div>", "#w { width: 100px } #i { max-width: 100%; height: auto; display: block; border: 1px solid red }");
    assert_eq!(rects(&dl, RED)[0], r(0, 0, 102, 1));
    assert_eq!(dl.height, 52);
}

#[test]
fn overflow_hidden_clips() {
    let dl = lay("<div id=a><div id=b></div></div>", "#a { height: 20px; overflow: hidden; margin: 5px } #b { height: 100px; background: red }");
    let clip = dl.entries.iter().find_map(|e| if let Item::PushClip { rect } = e.item { Some(rect) } else { None });
    assert_eq!(clip, Some(r(5, 5, 790, 20)));
    assert_eq!(dl.height, 30);
}

#[test]
fn table_columns_from_content() {
    let dl = lay(
        "<table><tr><td id=a>aaaa</td><td id=b>bb</td></tr><tr><td id=c colspan=2>c</td></tr></table>",
        "table { border-spacing: 0 } td { padding: 0 } #a { background: red } #b { background: green } #c { background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 32, 16));
    assert_eq!(rect(&dl, GREEN), r(32, 0, 16, 16));
    assert_eq!(rect(&dl, BLUE), r(0, 16, 48, 16));
    // 幅の指定があれば、余りを列に配る
    let dl = lay(
        "<table><tr><td id=a>aa</td><td id=b>bb</td></tr></table>",
        "table { border-spacing: 2px; width: 106px } td { padding: 0 } #a { background: red } #b { background: green }",
    );
    assert_eq!(rect(&dl, RED), r(2, 2, 50, 16));
    assert_eq!(rect(&dl, GREEN), r(54, 2, 50, 16));
    assert_eq!(dl.height, 20);
}

#[test]
fn tables_without_cells_ignore_rows_and_columns() {
    let css = "div { display: table; min-width: 50px; height: 50px; background: red } p { margin: 0; display: table-row; height: 100px } i { display: table-column; width: 100px }";
    assert_eq!(rect(&lay("<div><p></p></div>", css), RED), r(0, 0, 50, 50));
    assert_eq!(rect(&lay("<div><i></i><i></i></div>", css), RED), r(0, 0, 50, 50));
    assert_eq!(rect(&lay("<div><i></i><i></i><p></p></div>", css), RED), r(0, 0, 200, 100));
}

#[test]
fn table_rows_and_spans() {
    let dl = lay(
        "<table><tr><td id=a rowspan=2>a</td><td id=b>b<br>b</td></tr><tr><td id=c>c</td></tr></table>",
        "table { border-spacing: 0 } td { padding: 0; vertical-align: top } #a { background: red } #b { background: green } #c { background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 8, 48));
    assert_eq!(rect(&dl, GREEN), r(8, 0, 8, 32));
    assert_eq!(rect(&dl, BLUE), r(8, 32, 8, 16));
    // 狭ければ、折り返せる列が縮む
    let dl = lay(
        "<div id=w><table><tr><td id=a>aaaa aaaa aaaa</td><td id=b>bb</td></tr></table></div>",
        "#w { width: 80px } table { border-spacing: 0 } td { padding: 0 } #a { background: red } #b { background: green }",
    );
    assert_eq!(rect(&dl, GREEN).x + rect(&dl, GREEN).w, 80);
    assert_eq!(rect(&dl, RED).h, 48);
}

// slot に割り当てた文字列は、間に割り当てのない要素があっても 1 回だけ並べる
#[test]
fn combined_text_joins_slotted_text_nodes() {
    let mut doc = engine::parse(format!("<!doctype html><x-a id=h>{}</x-a>", "1<i slot=none></i>".repeat(4)).as_bytes());
    let host = doc.element_by_id(doc.root(), "h").unwrap();
    let root = doc.attach_shadow(host).unwrap();
    let inner = doc.parse_fragment(host, "<slot></slot>");
    doc.append_child(root, inner);
    let slot = doc.first_child(root).unwrap();
    let texts: Vec<_> = doc.children(host).filter(|&n| doc.kind(n) == engine::NodeKind::Text).collect();
    doc.set_assigned(slot, &texts);
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    sheets.add("x-a { display: block; writing-mode: vertical-rl; text-combine-upright: all }", Origin::Author, None);
    let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let dl = layout::layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fixed);
    assert_eq!(dl.text, "1111");
}

#[test]
fn flex_row() {
    let css = "#f { display: flex; width: 300px } #f div { height: 10px } #a { background: red } #b { background: green } #c { background: blue }";
    let html = "<div id=f><div id=a>aa</div><div id=b>b</div><div id=c></div></div>";
    let dl = lay(html, css);
    assert_eq!(rect(&dl, RED), r(0, 0, 16, 10));
    assert_eq!(rect(&dl, GREEN), r(16, 0, 8, 10));
    let dl = lay(html, &format!("{css} #f div {{ flex: 1 }}"));
    assert_eq!(rect(&dl, RED), r(0, 0, 100, 10));
    assert_eq!(rect(&dl, BLUE), r(200, 0, 100, 10));
    let dl = lay(html, &format!("{css} #f {{ justify-content: space-between }} #c {{ width: 20px }}"));
    assert_eq!(rect(&dl, GREEN).x, 144);
    assert_eq!(rect(&dl, BLUE).x, 280);
    let dl = lay(html, &format!("{css} #f {{ gap: 10px; flex-direction: row-reverse }} #c {{ width: 20px; order: -1 }}"));
    assert_eq!(rect(&dl, BLUE).x, 280);
    assert_eq!(rect(&dl, RED).x, 254);
    let dl = lay(html, &format!("{css} #b {{ margin-left: auto }}"));
    assert_eq!(rect(&dl, GREEN).x, 292);
}

#[test]
fn flex_shrink_wrap_and_align() {
    let css = "#f { display: flex; width: 100px } #a { background: red } #b { background: green }";
    let html = "<div id=f><div id=a></div><div id=b></div></div>";
    let dl = lay(html, &format!("{css} #f div {{ width: 80px; height: 10px }}"));
    assert_eq!(rect(&dl, RED).w, 50);
    assert_eq!(rect(&dl, GREEN), r(50, 0, 50, 10));
    let dl = lay(html, &format!("{css} #f {{ flex-wrap: wrap }} #f div {{ width: 80px; height: 10px }}"));
    assert_eq!(rect(&dl, GREEN), r(0, 10, 80, 10));
    // 高さのない子は、行の高さまで伸びる
    let dl = lay(html, &format!("{css} #a {{ width: 10px; height: 40px }} #b {{ width: 10px }}"));
    assert_eq!(rect(&dl, GREEN), r(10, 0, 10, 40));
    let dl = lay(html, &format!("{css} #f {{ align-items: center }} #a {{ width: 10px; height: 40px }} #b {{ width: 10px; height: 10px }}"));
    assert_eq!(rect(&dl, GREEN), r(10, 15, 10, 10));
}

#[test]
fn flex_column() {
    let dl = lay(
        "<div id=f><div id=a></div><div id=b></div></div>",
        "#f { display: flex; flex-direction: column; height: 100px; width: 200px } #a { height: 10px; background: red }
         #b { flex: 1; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 200, 10));
    assert_eq!(rect(&dl, GREEN), r(0, 10, 200, 90));
}

#[test]
fn positioned_boxes() {
    let dl = lay(
        "<div id=p><div id=a></div><div id=b></div>x</div>",
        "#p { position: relative; margin: 10px; height: 100px } #a { position: absolute; right: 5px; bottom: 5px; width: 20px; height: 20px; background: red }
         #b { position: relative; left: 7px; top: 3px; height: 10px; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(765, 85, 20, 20));
    assert_eq!(rect(&dl, GREEN), r(17, 13, 780, 10));
    // 流れから外れた箱は場所を取らず、ずらした箱は元の場所を取る
    assert_eq!(text(&dl, "x"), (10, 32));
    let dl = lay("<div id=a></div>", "#a { position: fixed; left: 10px; right: 10px; top: 0; height: 5px; background: red }");
    assert_eq!(rect(&dl, RED), r(10, 0, 780, 5));
}

#[test]
fn floats_shorten_lines() {
    let dl = lay(
        "<div id=w><div id=f></div>aaaa bbbb cccc dddd</div><div id=n></div>",
        "#w { width: 100px } #f { float: left; width: 40px; height: 20px; background: red } #n { clear: both; height: 5px; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 40, 20));
    assert_eq!(text(&dl, "aaaa"), (40, 12));
    assert_eq!(text(&dl, "bbbb"), (40, 28));
    assert_eq!(text(&dl, "cccc dddd"), (0, 44));
    assert_eq!(rect(&dl, GREEN).y, 48);
    let dl = lay("<div id=f></div>", "#f { float: right; width: 40px; height: 20px; background: red }");
    assert_eq!(rect(&dl, RED), r(760, 0, 40, 20));
}

#[test]
fn grid_columns() {
    let dl = lay(
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
        "#g { display: grid; grid-template-columns: 100px 1fr; gap: 10px; width: 310px } #g div { height: 10px }
         #a { background: red } #b { background: green } #c { background: blue; grid-column: 1 / -1 }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 100, 10));
    assert_eq!(rect(&dl, GREEN), r(110, 0, 200, 10));
    assert_eq!(rect(&dl, BLUE), r(0, 20, 310, 10));
}

#[test]
fn grid_item_with_min_width_zero_does_not_widen_its_column() {
    let dl = lay(
        "<div id=g><div id=a><p></p></div><div id=b></div></div>",
        "#g { display: grid; grid-template-columns: 1fr 1fr; width: 100px } #g div { height: 10px; min-width: 0 } p { width: 80px; height: 1px }
         #a { background: red } #b { background: blue }",
    );
    assert_eq!(rect(&dl, RED).w, 50);
    assert_eq!(rect(&dl, BLUE), r(50, 0, 50, 10));
}

#[test]
fn spanning_grid_item_grows_the_row_without_a_limit() {
    // 1 行目の上限は中身の 8px。残りは中身のない 2 行目が受ける
    let dl = lay(
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
        "#g { position: relative; display: grid; grid-template: auto auto / 50px 50px } #a { grid-row: 1 / 3; height: 40px }
         #b { grid-column: 2; height: 8px } #c { position: absolute; inset: 0; grid-area: 2 / 2 / 3 / 3; background: blue }",
    );
    assert_eq!(rect(&dl, BLUE), r(50, 8, 50, 32));
}

#[test]
fn flex_item_keeps_the_width_its_height_and_ratio_give() {
    let dl = lay("<div id=f><div id=a></div><p></p></div>", "#f { display: flex; width: 300px } #a { background: red; height: 75px; aspect-ratio: 1 } p { width: 400px }");
    assert_eq!(rect(&dl, RED), r(0, 0, 75, 75));
}

#[test]
fn percentage_columns_fit_in_one_row() {
    // 幅の合計は 100%。画素に丸めても、最後の段は下に落ちない
    for css in ["p { float: left }", "#f { display: flex; flex-wrap: wrap } p { flex: none }"] {
        for width in [1001, 1000, 767, 375] {
            let css = format!("#f {{ width: {width}px }} p {{ width: 33.3333%; height: 10px; margin: 0 }} #c {{ background: red }} {css}");
            assert_eq!(rect(&lay("<div id=f><p></p><p></p><p id=c></p></div>", &css), RED).y, 0, "{css}");
        }
    }
}

#[test]
fn flex_item_stretches_down_to_the_line() {
    let dl = lay("<div id=f><div id=a><p></p></div></div>", "#f { display: flex; height: 20px } #a { background: red; overflow: hidden } p { width: 9px; height: 80px; margin: 0 }");
    assert_eq!(rect(&dl, RED).h, 20);
}

#[test]
fn subgrid_shares_the_tracks_of_its_parent() {
    let dl = lay(
        "<div id=g><div class=s><i style='width:60px;background:red'></i><b></b></div><div class=s><i style='width:20px'></i><b style='background:blue'></b></div></div>",
        "#g { display: grid; grid-template-columns: auto 1fr; column-gap: 10px; width: 300px }
         .s { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid; padding: 0 5px } i, b { height: 10px }",
    );
    assert_eq!(rect(&dl, RED), r(5, 0, 60, 10));
    assert_eq!(rect(&dl, BLUE), r(75, 10, 220, 10));
}

#[test]
fn float_goes_below_the_line_it_does_not_fit_in() {
    let dl = lay("<p><b></b><i></i></p>", "p { width: 100px; margin: 0 } b { display: inline-block; width: 60px; height: 16px } i { float: right; width: 50px; height: 10px; background: red }");
    assert_eq!(rect(&dl, RED).x, 50);
    assert!(rect(&dl, RED).y >= 16);
}

#[test]
fn first_letter_is_its_own_box() {
    let css = "p::first-letter { float: left; color: red; font-size: 32px } p { font-size: 16px }";
    let dl = lay("<p><em> “Once</em> upon</p>", css);
    let texts: Vec<_> = dl.entries.iter().filter_map(|e| if let Item::Text { start, len, color, .. } = e.item { Some((&dl.text[start as usize..(start + len) as usize], color)) } else { None }).collect();
    assert_eq!(texts[0], ("“O", RED));
    assert_eq!(texts[1].0, "nce");
    assert_ne!(texts[1].1, RED);
    // 画像のあとの字や、入力欄の中の字には付けない
    let dl = lay("<p><img width=4 height=4>a</p><input value=b>", "::first-letter { color: red }");
    assert!(!dl.entries.iter().any(|e| matches!(e.item, Item::Text { color: RED, .. })));
}

#[test]
fn root_background_becomes_page_background() {
    let dl = lay("<body>x", "body { background: #102030 }");
    assert_eq!(dl.background, 0xFF10_2030);
    assert!(rects(&dl, 0xFF10_2030).is_empty());
    assert_eq!(lay("x", "").background, 0xFFFF_FFFF);
}

#[test]
fn entries_are_in_paint_order() {
    let dl = lay("<div id=a>x</div>", "#a { background: red; border: 1px solid blue }");
    let kinds: Vec<u8> = dl
        .entries
        .iter()
        .map(|e| match e.item {
            Item::Rect { color: RED, .. } => 0,
            Item::Rect { .. } => 1,
            Item::Text { .. } => 2,
            _ => 3,
        })
        .collect();
    assert_eq!(kinds, [0, 1, 1, 1, 1, 2]);
    // 文字の縦の範囲は行の上端から下端
    let e = dl.entries.last().unwrap();
    assert_eq!((e.top, e.bottom), (1, 17));
}

#[test]
fn images_are_listed_once() {
    let dl = lay("<img src=a.png width=10 height=20><img src=b.png width=5 height=5><img src=a.png width=30 height=30><img src=c.png>", "");
    // 大きさの分からない画像も、読みに行けるように場所は入れる
    assert_eq!(dl.images, ["a.png", "b.png", "c.png"]);
    let imgs: Vec<(Rect, u32)> = dl
        .entries
        .iter()
        .filter_map(|e| if let Item::Image { rect, image, .. } = e.item { Some((rect, image)) } else { None })
        .collect();
    assert_eq!(imgs, [(r(0, 10, 10, 20), 0), (r(10, 25, 5, 5), 1), (r(15, 0, 30, 30), 0)]);
}

#[test]
fn image_rendering_reaches_the_items() {
    let css = "div { width: 20px; height: 20px; background-image: url(a.png); background-size: 20px 20px }
               .p { image-rendering: pixelated } .c { image-rendering: crisp-edges }";
    let html = "<img src=a.png width=9 height=9><span class=p><img src=a.png width=9 height=9></span>\
                <img class=c src=a.png width=9 height=9><div class=p></div><div></div>";
    let dl = lay(html, css);
    // ブロックの背景は行内画像より先に描く。継承は画像の種類ごとに確かめる。
    let flags = |width| dl.entries.iter().filter_map(|e| match e.item {
        Item::Image { rect, pixelated, .. } if rect.w == width => Some(pixelated),
        _ => None,
    }).collect::<Vec<_>>();
    assert_eq!(flags(9), [false, true, true]);
    assert_eq!(flags(20), [true, false]);
}

/// 画像の大きさを答える
struct WithImages;

impl Measure for WithImages {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        Fixed.metrics(f)
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        Fixed.advance(f, c)
    }

    fn image_size(&mut self, src: &str) -> Option<(u32, u32)> {
        match src {
            "a.png" => Some((100, 50)),
            "big.png" => Some((1000, 400)),
            _ => None,
        }
    }
}

fn images(html: &str, css: &str, scale: i32) -> (DisplayList, Vec<(Rect, String)>) {
    let doc = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    sheets.add(css, Origin::Author, None);
    let env = Env { width: 800 / scale as u32, height: 600, scale: 64 * scale as u32, ..Env::default() };
    let styles = sheets.compute(&doc, &env, &States::default());
    let dl = layout::layout(&doc, &styles, Viewport { width: 800, height: 600 * scale, scale: 64 * scale }, &mut WithImages);
    check(&dl);
    let list = dl
        .entries
        .iter()
        .filter_map(|e| if let Item::Image { rect, image, .. } = e.item { Some((rect, dl.images[image as usize].clone())) } else { None })
        .collect();
    (dl, list)
}

#[test]
fn image_size_from_the_image_itself() {
    let css = "img { display: block }";
    // 指定がなければ画像そのものの大きさ。片方だけの指定は、縦横の比で他方を決める
    let (dl, im) = images("<img src=a.png><img src=a.png width=50><img src=a.png height=100><img src=a.png width=30 height=40>", css, 1);
    let rects: Vec<Rect> = im.iter().map(|i| i.0).collect();
    assert_eq!(rects, [r(0, 0, 100, 50), r(0, 50, 50, 25), r(0, 75, 200, 100), r(0, 175, 30, 40)]);
    assert_eq!(dl.images, ["a.png"]);
    assert_eq!(dl.height, 215);
    // 倍率が 2 なら、画素では 2 倍
    let (_, im) = images("<img src=a.png>", css, 2);
    assert_eq!(im[0].0, r(0, 0, 200, 100));
    // 読めていない画像: 大きさが決まれば場所を取り、決まらなければ alt の字
    let (dl, im) = images("<img src=x.png width=20 height=10 alt=sized><img src=y.png alt=unknown>", "", 1);
    assert_eq!(im, [(r(0, 2, 20, 10), "x.png".to_string())]);
    assert_eq!(dl.text, "unknown");
    assert_eq!(dl.images, ["x.png", "y.png"]);
}

#[test]
fn image_size_from_css() {
    // CSS の指定が属性より先。max-width は比を保って縮める
    let (_, im) = images(
        "<div id=w><img id=a src=a.png width=10 height=10><img src=big.png><img id=c src=big.png width=500 height=200><img id=d src=y.png></div>",
        "img { display: block; max-width: 100% } #w { width: 200px } #a { width: 60px; height: auto } #c { height: auto } #d { width: 50%; aspect-ratio: 2 / 1 }",
        1,
    );
    let rects: Vec<Rect> = im.iter().map(|i| i.0).collect();
    assert_eq!(rects[1], r(0, rects[0].h, 200, 80));
    assert_eq!(rects[2], r(0, rects[0].h + 80, 200, 80));
    assert_eq!(rects[3], r(0, rects[0].h + 160, 100, 50));
    assert_eq!(rects[0].w, 60);
    // 中身に合わせる箱は、画像の幅になる
    let (dl, im) = images("<span id=s><img src=a.png></span>", "#s { display: inline-block; background: red }", 1);
    assert_eq!(im[0].0, r(0, 0, 100, 50));
    assert_eq!(rect(&dl, RED).w, 100);
}

#[test]
fn image_source_candidates() {
    let (dl, _) = images(
        "<img srcset='a.png 1x, b.png 2x'><picture><source srcset='big.png 2x'><img></picture><img src=' a.png ' srcset=z.png><img>",
        "",
        1,
    );
    assert_eq!(dl.images, ["a.png", "big.png"]);
    assert!(dl.entries.iter().filter(|e| matches!(e.item, Item::Image { .. })).count() == 3);
}

#[test]
fn second_layout_replaces_alt_with_the_image() {
    // 2 回目のレイアウトで画像が読めていれば、alt の字が画像に変わる
    let html = "<p><img src=a.png alt=first></p>";
    let pending = lay(html, "");
    assert_eq!(pending.text, "first");
    assert!(pending.entries.iter().any(|e| matches!(e.item, Item::ImageSize { image: 0 }) && e.top < e.bottom));
    let (dl, im) = images(html, "", 1);
    assert_eq!((dl.text.as_str(), im.len()), ("", 1));
    assert!(!dl.entries.iter().any(|e| matches!(e.item, Item::ImageSize { .. })));
}

#[test]
fn block_pseudo_elements() {
    // 幅を取っておくための見えない ::before（高さ 0）は、行を増やさない
    let dl = lay(
        "<div id=f><span id=t title=Issues>Issues</span></div>",
        "#f { display: flex; height: 32px; align-items: center } #t { overflow: hidden }
         #t::before { content: attr(title); display: block; height: 0; visibility: hidden; font-weight: bold }",
    );
    assert_eq!(text(&dl, "Issues"), (0, 20));
    // clearfix: 回り込みの下まで親が伸びる
    let dl = lay(
        "<div id=p><div id=l></div></div><div id=n></div>",
        "#p { background: red } #p::after { content: ''; display: table; clear: both } #l { float: left; width: 10px; height: 30px }
         #n { height: 5px; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 30));
    assert_eq!(rect(&dl, GREEN).y, 30);
    // 文字のあるブロックの ::before は 1 行を取る
    let dl = lay("<div id=a>x</div>", "#a::before { content: 'Note'; display: block; background: green }");
    assert_eq!(rect(&dl, GREEN), r(0, 0, 800, 16));
    assert_eq!(text(&dl, "x"), (0, 28));
    // 行内の ::before は、中身に合わせる幅に数える
    let dl = lay("<span id=s>ab</span>", "#s { display: inline-block; background: red } #s::before { content: 'xy ' }");
    assert_eq!(rect(&dl, RED), r(0, 0, 40, 16));
    assert_eq!(dl.height, 16);
}

#[test]
fn grid_shrinks_to_the_sum_of_its_columns() {
    // 中身に合わせる格子の幅は、列の幅の合計
    let dl = lay(
        "<span id=g><span id=a>aa</span><span id=b>bbbb</span><span id=c>c</span></span>",
        "#g { display: inline-grid; grid-template-columns: min-content minmax(0, auto) 20px; gap: 4px; background: red }
         #b { background: green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 16 + 4 + 32 + 4 + 20, 16));
    assert_eq!(rect(&dl, GREEN), r(20, 0, 32, 16));
    assert_eq!(text(&dl, "bbbb"), (20, 12));
}

#[test]
fn flex_stretch_lays_out_the_item_again() {
    // 伸ばした子は、中身も伸びた高さで並べ直す（縦の flex の子が余りを分け合う）
    let dl = lay(
        "<div id=f><div id=a></div><div id=b><div id=c></div><div id=d>x</div></div></div><a href=/z>z</a>",
        "#f { display: flex; width: 200px } #a { width: 50px; height: 100px; background: red }
         #b { display: flex; flex-direction: column; width: 50px } #c { flex: 1; background: green } #d { background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 50, 100));
    assert_eq!(rect(&dl, GREEN), r(50, 0, 50, 84));
    assert_eq!(rect(&dl, BLUE), r(50, 84, 50, 16));
    assert_eq!(text(&dl, "x"), (50, 96));
    // 並べ直しても、文字とリンクは 1 回ぶんだけ残る
    assert_eq!(dl.text.matches('x').count(), 1);
    assert_eq!(dl.links.len(), 1);
    let dl = lay(
        "<div id=f><div id=a></div><a id=b href=/one>one</a></div>",
        "#f { display: flex } #a { width: 50px; height: 100px } #b { background: green }",
    );
    assert_eq!(rect(&dl, GREEN), r(50, 0, 24, 100));
    assert_eq!(dl.links.len(), 1);
    assert_eq!(dl.links[0].rects, [r(50, 0, 24, 16)]);
    assert_eq!(dl.text, "one");
}

#[test]
fn percentage_heights() {
    // 包含ブロックの高さが決まっていれば、割合が効く
    let dl = lay(
        "<!doctype html><div id=p><div id=a></div><div id=b><div id=c></div></div></div><div id=q><div id=d>x</div></div>",
        "#p { height: 200px } #a { height: 25%; background: red } #b { height: 50% } #c { height: 50%; min-height: 60%; background: green }
         #q #d { height: 50%; background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 50));
    assert_eq!(rect(&dl, GREEN), r(0, 50, 800, 60));
    // 決まっていなければ auto
    assert_eq!(rect(&dl, BLUE), r(0, 200, 800, 16));
    // html と body の 100% は画面の高さ。はみ出した中身までがページの高さ
    let dl = lay("<div id=a></div><div id=b></div>", "html, body { height: 100% } #a { height: 100%; background: red } #b { height: 300px }");
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 600));
    assert_eq!(dl.height, 900);
    // 割合の高さでも、overflow があれば箱の大きさで切り抜く（中でスクロールする）
    let dl = lay("<div id=a><div id=b></div></div>", "html, body { height: 100% } #a { height: 100%; overflow: auto; background: red } #b { height: 900px }");
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 600));
    assert_eq!(dl.height, 600);
}

#[test]
fn z_index_reorders_positioned_boxes() {
    // 描く順: 負の z-index、ふつうの流れ、正の z-index を値の順に
    let dl = lay(
        "<div id=a></div><div id=b></div><div id=c></div><div id=d></div>",
        "div { height: 10px } #a { position: relative; z-index: 5; background: red } #b { position: relative; z-index: 2; background: green }
         #c { background: blue } #d { position: absolute; top: 0; z-index: -1; background: #111 }",
    );
    let colors: Vec<u32> = dl.entries.iter().filter_map(|e| if let Item::Rect { color, .. } = e.item { Some(color) } else { None }).collect();
    assert_eq!(colors, [0xFF11_1111, BLUE, GREEN, RED]);
    // 場所は変わらない
    assert_eq!(rect(&dl, RED), r(0, 0, 800, 10));
    assert_eq!(rect(&dl, BLUE), r(0, 20, 800, 10));
    // 入れ子は外側の箱ごと動く。切り抜きの中の箱も、切り抜きと一緒に動く
    let dl = lay(
        "<div id=a><div id=b></div></div><div id=o><div id=e></div></div><div id=c></div>",
        "div { height: 10px } #a { position: relative; z-index: 1; background: red } #b { position: relative; z-index: 9; background: green }
         #o { overflow: hidden } #e { position: relative; z-index: 3; background: #111 } #c { background: blue }",
    );
    let colors: Vec<u32> = dl.entries.iter().filter_map(|e| if let Item::Rect { color, .. } = e.item { Some(color) } else { None }).collect();
    assert_eq!(colors, [BLUE, RED, GREEN, 0xFF11_1111]);
    // z-index のある箱の中の負の z-index は、その箱の背景のすぐ後に描く（中身の下に敷く背景）
    let dl = lay(
        "<div id=m><div id=bg></div><div id=c></div></div><div id=d></div>",
        "div { height: 10px } #m { position: relative; z-index: 5; background: red } #bg { position: absolute; top: 0; width: 100%; z-index: -1; background: #111 }
         #c { background: blue } #d { background: green }",
    );
    let colors: Vec<u32> = dl.entries.iter().filter_map(|e| if let Item::Rect { color, .. } = e.item { Some(color) } else { None }).collect();
    assert_eq!(colors, [GREEN, RED, 0xFF11_1111, BLUE]);
    assert_eq!(rect(&dl, 0xFF11_1111), r(0, 0, 800, 10));
}

/// 描く項目を、種類と場所の並びにする
fn items(dl: &DisplayList) -> Vec<String> {
    dl.entries
        .iter()
        .filter_map(|e| Some(match e.item {
            Item::ImageSize { .. } | Item::Field { .. } | Item::TextShadow { .. } => return None,
            Item::Rect { rect, color } | Item::Underline { rect, color, .. } => format!("rect {:06x} {},{} {}x{}", color & 0xFF_FFFF, rect.x, rect.y, rect.w, rect.h),
            Item::Image { rect, image, .. } => format!("image {} {},{} {}x{}", dl.images[image as usize], rect.x, rect.y, rect.w, rect.h),
            Item::Mask { rect, image, color } => {
                format!("mask {} {:06x} {},{} {}x{}", dl.images[image as usize], color & 0xFF_FFFF, rect.x, rect.y, rect.w, rect.h)
            }
            Item::Text { x, y, .. } => format!("text {x},{y}"),
            Item::Gradient { rect, gradient } => {
                let g = &dl.gradients[gradient as usize];
                format!("gradient {:?} {:?} {},{} {}x{}", g.shape, g.stops, rect.x, rect.y, rect.w, rect.h)
            }
            Item::PushClip { rect } => format!("clip {},{} {}x{}", rect.x, rect.y, rect.w, rect.h),
            Item::RRect { rect, shape, .. } => format!("rrect {:?} {},{} {}x{}", dl.shapes[shape as usize].radii, rect.x, rect.y, rect.w, rect.h),
            Item::RBorder { rect, shape, .. } => format!("rborder {:?} {},{} {}x{}", dl.shapes[shape as usize].radii, rect.x, rect.y, rect.w, rect.h),
            Item::BoxShadow { rect, shadow } => {
                let s = dl.shadows[shadow as usize];
                format!("shadow {:08x} {},{} blur {} spread {} {} {},{} {}x{}", s.color, s.dx / 16, s.dy / 16, s.blur / 16, s.spread / 16, if s.inset { "inset" } else { "outer" }, rect.x, rect.y, rect.w, rect.h)
            }
            Item::PushOpacity { rect, alpha, .. } => format!("fade {alpha} {},{} {}x{}", rect.x, rect.y, rect.w, rect.h),
            Item::PushRound { rect, shape } => format!("round {:?} {},{} {}x{}", dl.shapes[shape as usize].radii, rect.x, rect.y, rect.w, rect.h),
            Item::PushText { rect, n } => format!("glyphs {n} {},{} {}x{}", rect.x, rect.y, rect.w, rect.h),
            Item::Backdrop { rect, .. } => format!("backdrop {},{} {}x{}", rect.x, rect.y, rect.w, rect.h),
            Item::Repeat { rect, step, count } => format!("repeat {step:?} {count:?} {},{} {}x{}", rect.x, rect.y, rect.w, rect.h),
            Item::PopClip => "pop".to_string(),
            Item::Masked { rect, start, len, even, layers } => {
                format!("masked {:?}{} {layers} {},{} {}x{}", &dl.text[start as usize..(start + len) as usize], if even { " evenodd" } else { "" }, rect.x, rect.y, rect.w, rect.h)
            }
            Item::MaskLayer { len, op } => format!("layer {len} op {op}"),
            Item::Layer { .. } | Item::Pos { .. } | Item::Part { .. } | Item::Body => panic!("印が結果に残っている"),
        }))
        .collect()
}

#[test]
fn gradients() {
    // 線形: 向きと長さ（CSS Images 3 §3.1）。to right の線は箱の幅、45deg は |W sin| + |H cos|
    let css = "div { width: 100px; height: 50px } #a { background: linear-gradient(to right, red, blue) }
               #b { background: linear-gradient(red 20%, 40%, blue) } #c { background: radial-gradient(closest-side, red, blue) }
               #d { background: repeating-linear-gradient(red 10px, blue 10px) }
               #e { background: linear-gradient(red, blue) 0 0 / 30px 30px }";
    let dl = lay("<div id=a></div><div id=b></div><div id=c></div><div id=d></div><div id=e></div>", css);
    let it = items(&dl);
    assert_eq!(it[0], "gradient Linear { x: 0, y: 1600, dx: 6400, dy: 0 } [(0, 4294901760), (65536, 4278190335)] 0,0 100x50");
    // 中間点は、前後の停止点の間に曲線の停止点を足す（40% は 20%〜100% の 1/4: 半分の色は 40% にある）
    assert!(it[1].starts_with("gradient Linear { x: 3200, y: 0, dx: 0, dy: 3200 } [(13107, 4294901760), (19660,"), "{}", it[1]);
    assert!(it[1].contains("(26214, 4286513279)"), "{}", it[1]);
    assert!(it[1].ends_with("(65536, 4278190335)] 0,50 100x50"), "{}", it[1]);
    assert_eq!(it[2], "gradient Radial { x: 3200, y: 1600, rx: 3200, ry: 1600 } [(0, 4294901760), (65536, 4278190335)] 0,100 100x50");
    assert!(it[3].contains("[(0, 4286513279)]"), "the repeating period is 0: one averaged color {}", it[3]);
    // 背景の大きさで並べる（切り抜きの中に 4 x 2 枚）
    assert_eq!(it.iter().filter(|s| s.starts_with("gradient") && s.ends_with("30x30")).count(), 8);
}

#[test]
fn many_tiles() {
    // 並べる範囲の全体を、画像の出る範囲とする
    let css = "#a { height: 400px; background: url(a.png) 0 0 / 10px 10px }";
    let dl = lay("<div id=a></div>", css);
    let tile = dl.entries.iter().position(|e| matches!(e.item, Item::Image { .. })).unwrap();
    assert_eq!((dl.entries[tile].top, dl.entries[tile].bottom), (0, 10));
    assert_eq!(dl.image_range(tile), (0, 400));
    assert_eq!(dl.image_range(tile - 1), (0, 400));

    // 段の切れ目をまたいでも、並べる項目のすぐ後に、並べる画像が来る
    let dl = lay("<div id=m><div id=a></div></div>", &format!("{css} #m {{ columns: 2; column-gap: 0; width: 200px }}"));
    let repeats: Vec<usize> = (0..dl.entries.len()).filter(|&i| matches!(dl.entries[i].item, Item::Repeat { .. })).collect();
    assert_eq!(repeats.len(), 2);
    for at in repeats {
        assert!(matches!(dl.entries[at - 1].item, Item::PushClip { .. }));
        assert!(matches!(dl.entries[at + 1].item, Item::Image { .. }));
        assert!(matches!(dl.entries[at + 2].item, Item::PopClip));
    }
}

#[test]
fn mask_images() {
    // Wikipedia のアイコンの書き方。背景を箱いっぱいに塗る代わりに、マスクの形に塗る
    let css = "#i { display: block; width: 30px; height: 40px; color: red; background-color: currentColor;
               mask-image: url(icon.svg); mask-size: calc(max(1.25em, 20px)); mask-repeat: no-repeat; mask-position: center }";
    let dl = lay("<span id=i></span>", css);
    assert_eq!(items(&dl), ["mask icon.svg ff0000 5,10 20x20"]);
    assert_eq!(dl.images, ["icon.svg"]);
    // -webkit- つきでも同じ。倍率 2 では画素が 2 倍
    let dl = lay_at("<span id=i></span>", &css.replace("mask-", "-webkit-mask-"), 800, 200);
    assert_eq!(items(&dl), ["mask icon.svg ff0000 10,20 40x40"]);
    // 大きさが画像しだいなら、読めるまでは何も塗らない（場所は伝える）
    let css = "#i { width: 30px; height: 40px; background: red; mask-image: url(a.png); mask-repeat: no-repeat }";
    let dl = lay("<div id=i></div>", css);
    assert!(items(&dl).is_empty());
    assert_eq!(dl.images, ["a.png"]);
    // 読めたら画像の大きさで。箱からはみ出す分は切る
    let (dl, _) = images("<div id=i></div>", css, 1);
    assert_eq!(items(&dl), ["clip 0,0 30x40", "mask a.png ff0000 0,0 100x50", "pop"]);
    // 中身があれば、箱ごと 1 つの絵にしてマスクをかける
    let (dl, _) = images("<div id=i>x</div>", css, 1);
    assert_eq!(
        items(&dl)[1..],
        ["masked \"\" 4 0,0 30x40", "layer 3 op 0", "clip 0,0 30x40", "image a.png 0,0 100x50", "pop", "rect ff0000 0,0 30x40", "text 0,12", "pop"]
    );
    // 背景色がなければ出さない。マスクがなければ今までどおり塗る
    let dl = lay("<div id=i></div>", "#i { height: 10px; mask-image: url(a.png); mask-size: 10px }");
    assert!(dl.entries.is_empty());
    let dl = lay("<div id=i></div>", "#i { width: 20px; height: 20px; background: #202122 }");
    assert_eq!(items(&dl), ["rect 202122 0,0 20x20"]);
}

#[test]
fn clip_path_and_mask_reference_the_document() {
    // 文書の clipPath・mask を指すものは、箱全体に掛けた絵を層にして切り抜く
    let html = "<svg width=0 height=0><clipPath id=c><circle cx=10 cy=10 r=10 /></clipPath><mask id=m><rect width=30 height=20 fill=white /></mask></svg><div id=i></div>";
    let dl = lay(html, "#i { width: 30px; height: 20px; background: red; clip-path: url(#c) }");
    assert!(items(&dl).iter().any(|s| s.starts_with("masked")));
    assert_eq!(dl.images.len(), 1);
    let dl = lay(html, "#i { width: 30px; height: 20px; background: red; mask: url(#m) }");
    assert!(items(&dl).iter().any(|s| s.starts_with("masked")));
    assert_eq!(dl.images.len(), 1);
    // ない id や種類が違うものは、何もしない
    let dl = lay(html, "#i { width: 30px; height: 20px; background: red; clip-path: url(#m) }");
    assert!(dl.images.is_empty());
}

#[test]
fn filter_reference_to_the_document() {
    // 文書の filter を指すものは、その文章を表示項目に持たせ、領域の分だけ絵を広げる
    let html = "<svg width=0 height=0><filter id=f><feGaussianBlur stdDeviation=2 /></filter></svg><div id=i></div>";
    let dl = lay(html, "#i { width: 100px; height: 50px; background: red; filter: url(#f) }");
    assert_eq!(dl.filters.len(), 1);
    let layout::Filter::Reference { start, len, bbox, .. } = dl.filters[0] else { panic!("not a reference") };
    assert!(dl.text[start as usize..(start + len) as usize].starts_with("f\n<svg"));
    // 既定の領域は、箱の上下左右に 10% ずつ
    assert_eq!(bbox[..2], [10.0, 5.0]);
    assert!(items(&dl)[0].starts_with("fade"));
    // ない id は、何もしない
    let dl = lay(html, "#i { width: 100px; height: 50px; background: red; filter: url(#nope) }");
    assert!(dl.filters.is_empty());
}

#[test]
fn border_image_gradient_replaces_the_border() {
    // 画像の枠は 9 つに切って描く。枠線の色は使わない
    let dl = lay("<div id=i></div>", "#i { width: 20px; height: 20px; border: 10px solid red; border-image: linear-gradient(blue, blue) 1 }");
    let list = items(&dl);
    assert!(list.iter().any(|s| s.starts_with("gradient")), "{list:?}");
    assert!(!list.iter().any(|s| s.contains("ff0000")), "{list:?}");
}

#[test]
fn absolute_in_a_stacking_context() {
    // 包含ブロックが外にあっても、間にある積み重ね文脈の中で描く
    let css = "b { position: absolute; width: 5px; height: 5px; background: blue } #a { height: 10px; background: red; opacity: 0.5 } #z { overflow: hidden; height: 4px }";
    let dl = lay("<div id=a><b></b></div>", css);
    assert_eq!(items(&dl), ["fade 128 0,0 800x10", "rect ff0000 0,0 800x10", "rect 0000ff 0,0 5x5", "pop"]);
    assert!(items(&lay("<div style='opacity: 0'><b></b></div>", css)).is_empty());
    // 包含ブロックとの間にある切り抜きは掛からない
    let dl = lay("<div id=z><p style='position: relative; z-index: 1; margin: 0'>x</p><div style='isolation: isolate'><b></b></div></div>", css);
    assert_eq!(items(&dl).last().map(String::as_str), Some("pop"));
    assert!(items(&dl).windows(2).any(|w| w[0] == "pop" && w[1].starts_with("rect 0000ff")), "{:?}", items(&dl));
}

#[test]
fn static_position_in_a_line() {
    let css = "div { font: 10px/20px monospace } b, i { position: absolute; width: 5px; height: 5px; background: blue } i { display: block }";
    let at = |html: &str| rect(&lay(html, css), 0xFF00_00FF);
    let x = rect(&lay("<div><u style='background: red'>ab</u></div>", css), RED).w;
    // もとが行内の箱なら行の中のその場所（行末の空白は数えない）、ブロックなら行の下
    assert_eq!(at("<div>ab<b></b></div>"), r(x, 0, 5, 5));
    assert_eq!(at("<div>ab <b></b></div>"), r(x, 0, 5, 5));
    assert_eq!(at("<div>ab<i></i></div>"), r(0, 20, 5, 5));
    assert_eq!(at("<div><i></i>ab</div>"), r(0, 0, 5, 5));
    assert_eq!(at("<div style='text-align: center'><b></b></div>"), r(400, 0, 5, 5));
}

#[test]
fn clip_paths() {
    // 形は SVG のパスにして、組の始まりに付ける。z-index の子も組の中
    let css = "#a { width: 100px; height: 40px; background: red; clip-path: inset(10px 20% 0 0) } b { position: absolute; z-index: 2; width: 5px; height: 5px; background: blue }";
    let dl = lay("<div id=a><b></b></div>", css);
    assert_eq!(
        items(&dl),
        ["fade 255 0,0 100x40", "masked \"M0.00 10.00H80.00V40.00H0.00V10.00Z\" 0 0,0 100x40", "rect ff0000 0,0 100x40", "rect 0000ff 0,0 5x5", "pop"]
    );
    let shape = |v: &str| items(&lay("<div id=a></div>", &format!("#a {{ width: 100px; height: 40px; background: red; clip-path: {v} }}")))[1].clone();
    assert_eq!(shape("polygon(evenodd, 0 0, 50% 100%, 100px 0)"), "masked \"M0.00 0.00L50.00 40.00L100.00 0.00Z\" evenodd 0 0,0 100x40");
    assert!(shape("circle(10px at 20px 30px)").contains("M20.00 20.00H20.00A10.00 10.00"));
    // 空の形は、全部を切り抜く
    assert_eq!(shape("inset(0 0 0 100%)"), "masked \"Z\" 0 0,0 100x40");
    // clip は、絶対配置の箱だけ
    assert_eq!(items(&lay("<div id=a></div>", "#a { height: 10px; background: red; clip: rect(0 0 0 0) }")).len(), 1);
}

#[test]
fn background_images() {
    // 背景色、背景画像、中身の順。位置と、画像そのものの大きさ
    let (dl, _) = images("<div id=a>x</div>", "#a { width: 300px; height: 100px; background: green url(a.png) no-repeat 10px 5px }", 1);
    assert_eq!(items(&dl), ["rect 008000 0,0 300x100", "image a.png 10,5 100x50", "text 0,12"]);
    // 読めていなければ出さないが、場所は伝える
    let dl = lay("<div id=a>x</div>", "#a { height: 100px; background: green url(a.png) no-repeat }");
    assert_eq!(items(&dl), ["rect 008000 0,0 800x100", "text 0,12"]);
    assert_eq!(dl.images, ["a.png"]);
    assert!(dl.entries.iter().any(|e| matches!(e.item, Item::ImageSize { image: 0 }) && (e.top, e.bottom) == (0, 100)));
    // 長さだけで決まる大きさなら、読めていなくても出す
    let dl = lay("<div id=a></div>", "#a { height: 100px; background: url(a.png) no-repeat right bottom / 40px 20px }");
    assert_eq!(items(&dl), ["image a.png 760,80 40x20"]);
    // 位置の割合は「領域 − 画像」に対するもの。内側の余白までが領域で、枠までで切る
    let css = "#a { width: 300px; height: 100px; border: 10px solid blue; background-image: url(a.png); background-repeat: no-repeat; ";
    let (dl, _) = images("<div id=a></div>", &format!("{css} background-position: center }}"), 1);
    assert!(items(&dl).contains(&"image a.png 110,35 100x50".to_string()));
    // cover は領域を覆い、contain は領域に収める
    let (dl, _) = images("<div id=a></div>", &format!("{css} background-size: cover }}"), 1);
    assert_eq!(items(&dl)[..3], ["clip 0,0 320x120", "image a.png 10,10 300x150", "pop"]);
    let (dl, _) = images("<div id=a></div>", &format!("{css} background-size: contain }}"), 1);
    assert_eq!(items(&dl)[..1], ["image a.png 10,10 200x100"]);
    let (dl, _) = images("<div id=a></div>", &format!("{css} background-size: 50% auto }}"), 1);
    assert_eq!(items(&dl)[..1], ["image a.png 10,10 150x75"]);
}

#[test]
fn background_images_repeat() {
    // 箱を埋める分だけ並べ、はみ出す分は切る
    let (dl, _) = images("<div id=a></div>", "#a { width: 250px; height: 80px; background: url(a.png) }", 1);
    let it = items(&dl);
    assert_eq!(it.len(), 8);
    assert_eq!(it[0], "clip 0,0 250x80");
    assert_eq!(it[1..7], ["image a.png 0,0 100x50", "image a.png 100,0 100x50", "image a.png 200,0 100x50", "image a.png 0,50 100x50", "image a.png 100,50 100x50", "image a.png 200,50 100x50"]);
    // 横だけ。位置からさかのぼって端まで埋める
    let (dl, _) = images("<div id=a></div>", "#a { width: 250px; height: 80px; background: url(a.png) repeat-x 30px 10px }", 1);
    assert_eq!(items(&dl)[1..5], ["image a.png -70,10 100x50", "image a.png 30,10 100x50", "image a.png 130,10 100x50", "image a.png 230,10 100x50"]);
    // 枚数が多い層は、1 枚だけ置いて描く側で並べる
    let (dl, _) = images("<div id=a></div>", "#a { height: 600px; background: green url(a.png) 0 0 / 4px 4px }", 1);
    assert_eq!(items(&dl), ["rect 008000 0,0 800x600", "repeat [256, 256] [200, 150] 0,0 800x600", "image a.png 0,0 4x4"]);
    // 層は奥から順に
    let (dl, _) = images(
        "<div id=a></div>",
        "#a { height: 60px; background: url(a.png) no-repeat, linear-gradient(red, blue), url(big.png) no-repeat 0 0 / 20px 20px, green }",
        1,
    );
    assert_eq!(
        items(&dl),
        [
            "rect 008000 0,0 800x60",
            "image big.png 0,0 20x20",
            "gradient Linear { x: 25600, y: 0, dx: 0, dy: 3840 } [(0, 4294901760), (65536, 4278190335)] 0,0 800x60",
            "image a.png 0,0 100x50"
        ]
    );
    // 行内の要素の背景画像（リンクの印など）
    let (dl, _) = images("<p>ab <a id=l href=/x>cd</a></p>", "p { margin: 0 } #l { padding-right: 20px; background: url(a.png) no-repeat right center / 10px 10px }", 1);
    assert_eq!(items(&dl)[0], "image a.png 50,3 10x10");
}

#[test]
fn background_image_with_z_index_inside() {
    // 背景画像を中身の前へ入れても、z-index で動かす範囲がずれない
    let (dl, _) = images(
        "<div id=p><div id=a></div></div><div id=c></div>",
        "div { height: 10px } #p { background: url(a.png) no-repeat 0 0 / 5px 5px } #a { position: relative; z-index: 1; background: red }
         #c { background: blue }",
        1,
    );
    assert_eq!(items(&dl), ["image a.png 0,0 5x5", "rect 0000ff 0,10 800x10", "rect ff0000 0,0 800x10"]);
    // 重なりを作る箱に背景画像があっても、中の負の z-index はその後ろ・中身の前
    let (dl, _) = images(
        "<div id=m><div id=bg></div><div id=c></div></div>",
        "div { height: 10px } #m { position: relative; z-index: 2; background: url(a.png) no-repeat 0 0 / 5px 5px }
         #bg { position: absolute; top: 0; width: 100%; z-index: -1; background: red } #c { background: blue }",
        1,
    );
    assert_eq!(items(&dl), ["image a.png 0,0 5x5", "rect ff0000 0,0 800x10", "rect 0000ff 0,0 800x10"]);
}

#[test]
fn form_controls_are_links_with_empty_href() {
    let dl = lay(
        "<a href=x>a</a><form><input name=q><button>Go</button><input type=checkbox><input disabled><input type=hidden></form>",
        "",
    );
    let nodes: Vec<(&str, bool)> = dl.links.iter().map(|l| (l.href.as_str(), !l.rects.is_empty())).collect();
    assert_eq!(nodes, [("x", true), ("", true), ("", true), ("", true)]);
}

#[test]
fn user_value_is_drawn_in_the_input() {
    let mut doc = engine::parse(b"<input value=old>");
    let input = doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::INPUT)).unwrap();
    doc.set_user_value(input, "new");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    let env = Env { width: 800, height: 600, scale: 64, ..Env::default() };
    let styles = sheets.compute(&doc, &env, &States::default());
    let dl = layout::layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fixed);
    assert!(dl.text.contains("new") && !dl.text.contains("old"), "{}", dl.text);
}

fn b64_decode(s: &str) -> String {
    let v = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|&t| t == c).unwrap() as u32;
    let mut out = Vec::new();
    for c in s.trim_end_matches('=').as_bytes().chunks(4) {
        let n = c.iter().fold(0u32, |a, &b| a << 6 | v(b)) << (6 * (4 - c.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    String::from_utf8(out).unwrap()
}

// 中身の同じ svg は絵を使い回し、少しでも違えば別の絵にする
#[test]
fn inline_svgs_share_a_drawing_only_when_they_are_the_same() {
    let icons = [
        "<svg width=10 height=10><g><path d='M0 0h5'/></g><path d='M0 0h6'/></svg>",
        "<svg width=10 height=10><g><path d='M0 0h5'/><path d='M0 0h6'/></g></svg>",
        "<svg width=10 height=10><g><path d='M0 0h5'/></g><path d='M0 0h7'/></svg>",
        "<svg width=10 height=10><g><path d='M0 0h5'/></g></svg>",
        "<svg width=12 height=10><g><path d='M0 0h5'/></g><path d='M0 0h6'/></svg>",
        "<svg width=10 height=10><g><path d='M0 0h5'/></g><path d='M0 0h6' class=s /></svg>",
        "<svg width=10 height=10><g><path d='M0 0h5'/></g><path d='M0 0h6' class=h /></svg>",
        "<b><svg width=10 height=10><g><path d='M0 0h5'/></g><path d='M0 0h6'/></svg></b>",
        "<svg width=10 height=10><text>a</text></svg>",
        "<svg width=10 height=10><text>b</text></svg>",
        "<svg width=10 height=10><rect fill='url(#p)'/></svg>",
        "<svg width=10 height=10></svg>",
    ];
    let css = "svg { display: block; fill: currentColor } b { color: red } .s { stroke: blue } .h { display: none }";
    let alone: Vec<String> = icons.iter().map(|i| svg_text(&lay(i, css))).collect();
    let html: String = icons.iter().chain(&icons[..4]).chain(icons.iter().rev()).copied().collect();
    let dl = lay(&html, css);
    let drawn: Vec<String> = dl
        .entries
        .iter()
        .filter_map(|e| if let Item::Image { image, .. } = e.item { dl.images[image as usize].strip_prefix("data:image/svg+xml;base64,").map(b64_decode) } else { None })
        .collect();
    let want: Vec<String> = alone.iter().chain(&alone[..4]).chain(alone.iter().rev()).cloned().collect();
    assert_eq!(drawn, want);
    assert_eq!(dl.images.len(), icons.len());
}

#[test]
fn svg_use_with_xlink_href() {
    let html = "<svg width=10 height=10><use xlink:href='#a'></use></svg><svg style='display:none'><symbol id=a><path d='M0 0h9v9z'/></symbol></svg>";
    let text = svg_text(&lay(html, ""));
    assert!(text.contains(" xlink:href=\"#a\"") && text.contains("M0 0h9v9z"), "{text}");
}

// 画像として描く svg の文章
fn svg_text(dl: &DisplayList) -> String {
    let mut it = dl.images.iter().filter_map(|s| s.strip_prefix("data:image/svg+xml;base64,"));
    b64_decode(it.next().expect("svg image"))
}

#[test]
fn inline_svg_is_drawn_as_an_image_with_baked_style() {
    // 親の fill: currentColor と color が、svg の中の図形に届く
    let css = "i { fill: currentColor; color: #f00 } svg { display: block } .s path { stroke: blue; stroke-width: 2 }";
    let html = "<i><svg width=24 height=24 viewBox='0 0 8 8'><g><path d='M0 0h8v8z'/></g></svg></i><div class=s><svg width=10 height=10><path d='M0 0h5' fill='green'/></svg></div>";
    let dl = lay(html, css);
    let n = dl.entries.iter().filter(|e| matches!(e.item, Item::Image { .. })).count();
    assert_eq!(n, 2);
    let text = svg_text(&dl);
    assert!(text.contains("color:#ff0000;fill:currentColor"), "{text}");
    assert!(text.contains("viewBox=\"0 0 8 8\"") && text.contains("width=\"24.00\""), "{text}");
    // 属性の fill は、継承した値より強い。CSS の stroke は style 属性に焼き込む
    let second = dl.images.iter().filter_map(|s| s.strip_prefix("data:image/svg+xml;base64,")).map(b64_decode).nth(1).unwrap();
    assert!(second.contains("fill:#008000;stroke:#0000ff;stroke-width:2.000"), "{second}");
    assert!(second.contains("viewBox=\"0 0 10.00 10.00\""), "{second}");
}

#[test]
fn inline_svg_borrows_referenced_elements() {
    let html = "<svg style='display:none'><symbol id=a viewBox='0 0 4 4'><path d='M0 0h4v4z'/></symbol></svg>\
                <svg width=16 height=16><use href='#a'/></svg>";
    let dl = lay(html, "");
    let text = svg_text(&dl);
    assert!(text.contains("<defs><symbol id=\"a\"") && text.contains("<use href=\"#a\""), "{text}");
}

// border-radius: 割合と楕円の半径、角が重なるときの縮め方
#[test]
fn border_radius_shapes() {
    let dl = lay("<div></div>", "div { width: 100px; height: 40px; background: #f00; border-radius: 50% }");
    let shape = dl.entries.iter().find_map(|e| if let Item::RRect { shape, .. } = e.item { Some(dl.shapes[shape as usize]) } else { None }).unwrap();
    // 横 50px、縦 20px の楕円（1/16 px）
    assert_eq!(shape.radii, [800, 320, 800, 320, 800, 320, 800, 320]);
    let dl = lay("<div></div>", "div { width: 100px; height: 40px; background: #f00; border-radius: 100px 10px / 10px 100px }");
    let shape = dl.entries.iter().find_map(|e| if let Item::RRect { shape, .. } = e.item { Some(dl.shapes[shape as usize]) } else { None }).unwrap();
    // 左上と右下が (100, 10)、右上と左下が (10, 100): 左辺の縦は 10 + 100 > 40 なので 40/110 倍
    assert!(shape.radii[1] as i32 + shape.radii[7] as i32 <= 40 * 16);
    assert!(shape.radii[0] as i32 + shape.radii[2] as i32 <= 100 * 16);
}

// 角丸の overflow は、枠の内側の角で切り抜く
#[test]
fn border_radius_clip_uses_inner_radii() {
    let dl = lay("<div><p>x</p></div>", "div { width: 100px; height: 100px; overflow: hidden; border: 10px solid #000; border-radius: 30px }");
    let radii = dl.entries.iter().find_map(|e| if let Item::PushRound { shape, .. } = e.item { Some(dl.shapes[shape as usize].radii) } else { None }).unwrap();
    assert_eq!(radii, [320; 8]);
    assert!(dl.entries.iter().any(|e| matches!(e.item, Item::RBorder { .. })));
}

// opacity < 1 の箱は、背景から中身までを PushOpacity ... PopClip で囲む
#[test]
fn opacity_groups_the_box() {
    let dl = lay("<div><p>hi</p></div>", "div { width: 100px; height: 40px; background: #f00; opacity: .5 }");
    let it = items(&dl);
    assert!(it[0].starts_with("fade 128 "), "{it:?}");
    assert_eq!(it.last().unwrap(), "pop");
    assert!(it[1].starts_with("rect ff0000"), "{it:?}");
}

// box-shadow: 外側は背景の前、内側は背景の後ろ（枠線の前）。先頭の影がいちばん手前なので最後に描く
#[test]
fn box_shadow_order() {
    let css = "div { width: 100px; height: 40px; background: #00f; border: 2px solid #000; \
        box-shadow: 1px 2px 3px 4px #f00, inset 5px 6px #0f0, 0 0 8px rgba(0,0,0,.5) }";
    let it = items(&lay("<div></div>", css));
    assert_eq!(it[0], "shadow 80000000 0,0 blur 8 spread 0 outer 0,0 104x44", "{it:?}");
    assert_eq!(it[1], "shadow ffff0000 1,2 blur 3 spread 4 outer 0,0 104x44");
    assert!(it[2].starts_with("rect 0000ff"));
    assert_eq!(it[3], "shadow ff00ff00 5,6 blur 0 spread 0 inset 2,2 100x40");
    assert!(it[4].starts_with("rect 000000"));
    // 色がなければ currentcolor。透明な影は出さない
    let it = items(&lay("<div></div>", "div { width: 10px; height: 10px; color: #123; box-shadow: 1px 1px 0 transparent, 2px 2px }"));
    assert_eq!(it.len(), 1);
    assert!(it[0].starts_with("shadow ff112233 2,2"), "{it:?}");
}

// 表示した字から、元のテキストノードの字が引ける
#[test]
fn sources_map_text_back_to_nodes() {
    let html = "<p>a  b\n  c<b>XY</b>\t<span style='text-transform:uppercase'>de</span></p><pre>p\tq</pre>";
    let doc = engine::parse(html.as_bytes());
    let dl = lay(html, "p::before { content: '>' }");
    let mut out = String::new();
    for s in &dl.sources {
        let node = engine::NodeId::from_index(s.node as usize);
        let data: Vec<u16> = doc.text(node).encode_utf16().collect();
        let shown = &dl.text[s.out as usize..(s.out + s.len) as usize];
        let n = shown.encode_utf16().count();
        let src = String::from_utf16(&data[s.src as usize..s.src as usize + n]).unwrap();
        out.push_str(&format!("[{shown}|{src}]"));
    }
    assert_eq!(out, "[a |a ][b |b\n][c|c][XY|XY][ |\t][DE|de][p |p\t][ |\t][ |\t][ |\t][ |\t][ |\t][ q|\tq]");
}

#[test]
fn opacity_wraps_all_paint_phases() {
    let dl = lay(
        "<div><span>line</span><b></b><i></i></div>",
        "div { opacity: .5; position: relative; background: red }
         b, i { position: absolute; width: 10px; height: 10px }
         b { background: green; z-index: -1 } i { background: blue; z-index: 1 }",
    );
    let order: Vec<_> = dl.entries.iter().filter_map(|e| match e.item {
        Item::PushOpacity { .. } => Some(1),
        Item::Rect { color, .. } => Some(color),
        Item::Text { .. } => Some(2),
        Item::PopClip => Some(3),
        _ => None,
    }).collect();
    assert_eq!(order, [1, RED, GREEN, 2, BLUE, 3]);
}

#[test]
fn grid_centers_content_and_respects_insets() {
    let dl = lay(
        "<div><b></b><i></i><em></em></div>",
        "div { display:grid; position:relative; width:300px; height:160px; place-items:center }
         b,i,em { width:40px; height:20px } b { background:red }
         i { position:absolute; background:green }
         em { position:absolute; background:blue; left:10px; bottom:5px }",
    );
    assert_eq!(rect(&dl, RED), r(130, 70, 40, 20));
    assert_eq!(rect(&dl, GREEN), r(130, 70, 40, 20));
    assert_eq!(rect(&dl, BLUE), r(10, 135, 40, 20));
}

#[test]
fn grid_auto_fit_collapses_unused_gutters_on_resize() {
    let html = "<div><b></b><i></i></div>";
    let css = "div { display:grid; grid-template-columns: repeat(auto-fit,minmax(100px,1fr)); gap:10px }
               b,i { height:30px } b { background:red } i { background:green }";
    let wide = lay_at(html, css, 450, 100);
    assert_eq!(rect(&wide, RED), r(0, 0, 220, 30));
    assert_eq!(rect(&wide, GREEN), r(230, 0, 220, 30));
    let small = lay_at(html, css, 190, 100);
    assert_eq!(rect(&small, GREEN), r(0, 40, 190, 30));
    let fill = lay_at(html, &css.replace("auto-fit", "auto-fill"), 450, 100);
    assert_eq!(rect(&fill, GREEN), r(115, 0, 105, 30));
}

#[test]
fn grid_fractional_tracks_respect_minima_and_resolve_percentages() {
    let dl = lay(
        "<div><b></b><i></i><em></em></div>",
        "div { display:grid; width:300px; height:200px; grid-template-columns:minmax(180px,1fr) 1fr;
               grid-template-rows:25% 1fr; row-gap:10% }
         b { background:red } i { background:green } em { background:blue; height:50%; grid-column:1/-1 }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 180, 50));
    assert_eq!(rect(&dl, GREEN), r(180, 0, 120, 50));
    assert_eq!(rect(&dl, BLUE), r(0, 70, 300, 65));
}

#[test]
fn grid_column_flow_and_implicit_sizes() {
    let dl = lay(
        "<div><b></b><i></i><em></em></div>",
        "div { display:grid; grid-auto-flow:column; grid-template-rows:30px 40px; grid-auto-columns:80px 120px; gap:5px }
         b { background:red } i { background:green } em { background:blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 80, 30));
    assert_eq!(rect(&dl, GREEN), r(0, 35, 80, 40));
    assert_eq!(rect(&dl, BLUE), r(85, 0, 120, 30));
}

#[test]
fn grid_dense_backfills_holes_and_preserves_empty_rows() {
    let dl = lay(
        "<div><b></b><i></i><em></em></div><footer></footer>",
        "div { display:grid; grid-template-columns:repeat(3,50px); grid-template-rows:20px 20px 30px;
               grid-auto-flow:row dense; gap:5px }
         b,i { grid-column:span 2 } i { background:red } em { background:green }
         footer { height:10px; background:blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 25, 105, 20));
    assert_eq!(rect(&dl, GREEN), r(110, 0, 50, 20));
    assert_eq!(rect(&dl, BLUE), r(0, 80, 800, 10));
}

#[test]
fn grid_uses_logical_start_in_rtl() {
    let dl = lay(
        "<div><b></b><i></i></div>",
        "div { display:grid; direction:rtl; width:300px; grid-template-columns:100px 50px; gap:10px }
         b,i { width:20px; height:10px } b { background:red } i { justify-self:end; background:green }",
    );
    assert_eq!(rect(&dl, RED), r(280, 0, 20, 10));
    assert_eq!(rect(&dl, GREEN), r(140, 0, 20, 10));
}

#[test]
fn grid_stretch_preserves_image_ratio_in_auto_axis() {
    let (_, imgs) = images(
        "<div><img src=a.png><img src=a.png></div>",
        "div { display:grid; grid-template-columns:200px 200px; grid-template-rows:100px }
         img:first-child { justify-self:stretch } img:last-child { align-self:stretch }",
        1,
    );
    assert_eq!(imgs[0].0, r(0, 0, 200, 100));
    assert_eq!(imgs[1].0, r(200, 0, 200, 100));
}

#[test]
fn grid_indefinite_fr_rows_share_a_common_fraction() {
    let dl = lay(
        "<div><b></b><i></i></div><footer></footer>",
        "div { display:grid; grid-auto-rows:1fr; row-gap:10% }
         b { height:40px } i { background:red } footer { height:10px; background:green }",
    );
    assert_eq!(rect(&dl, RED), r(0, 48, 800, 40));
    assert_eq!(rect(&dl, GREEN), r(0, 80, 800, 10));
}

#[test]
fn replaced_height_uses_the_containing_block() {
    let (_, imgs) = images(
        "<div><img src=a.png></div><section><img src=a.png></section>",
        "div { height:120px } section { display:grid; grid-template-rows:80px }
         img { display:block; height:50% }",
        1,
    );
    assert_eq!(imgs[0].0, r(0, 0, 120, 60));
    assert_eq!(imgs[1].0, r(0, 120, 80, 40));
}

#[test]
fn grid_explicit_stretch_overrides_ratio_on_that_axis() {
    let dl = lay(
        "<div><b></b></div>",
        "div { display:grid; grid-template-columns:100px; grid-template-rows:50px }
         b { height:50px; aspect-ratio:1/2; justify-self:stretch; background:red }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 100, 50));
}

#[test]
fn positioned_inline_boxes() {
    // position: relative の行内の要素は、中身ごとずらす。中の絶対配置の箱は、その要素の断片を包含ブロックにする
    let css = "p { margin: 0 0 0 30px; font: 10px/20px sans-serif } #r { position: relative; top: 5px; left: 7px }
               #a { position: absolute; top: 0; left: 0; width: 4px; height: 4px; background: red }
               #s { position: relative } #b { position: absolute; right: 0; bottom: 0; width: 2px; height: 2px; background: blue }";
    let dl = lay("<p>xx<span id=r>ab<i id=a></i></span></p><p>yy<span id=s>cd</span><span id=s>e<i id=b></i></span></p>", css);
    let rects: Vec<Rect> = dl.entries.iter().filter_map(|e| if let Item::Rect { rect, .. } = e.item { Some(rect) } else { None }).collect();
    let texts: Vec<(i32, i32)> = dl.entries.iter().filter_map(|e| if let Item::Text { x, y, .. } = e.item { Some((x, y)) } else { None }).collect();
    let plain = texts[0];
    // 位置を指定した要素は、流れの中の文字のあとに描く
    let moved = texts[2];
    assert_eq!(moved.1 - plain.1, 5, "{texts:?}");
    assert!(moved.0 > plain.0 + 7, "{texts:?}");
    // 包含ブロックの左上は、ずらしたあとの span の内側の余白の左上
    assert_eq!(rects[0].x, moved.0, "{rects:?} {texts:?}");
    assert_eq!(rects[0].w, 4);
    // right: 0 と bottom: 0 は、2 つ目の span の右下
    let last = texts[texts.len() - 1];
    // 行内の箱の高さは字の高さ（行の高さ 20px の中ほど）
    let bottom = rects[1].y + rects[1].h;
    assert!(bottom > 30 && bottom < 40, "{rects:?}");
    assert!(rects[1].x + rects[1].w > last.0, "{rects:?} {texts:?}");
}

#[test]
fn background_clip_and_origin() {
    // text: 背景を文字の形で切る。span は、対の pop の後ろに続く項目の数
    let css = "#a { width: 100px; height: 20px; padding: 5px; background: linear-gradient(red, blue); background-clip: text }";
    let dl = lay("<div id=a>x</div>", css);
    let it = items(&dl);
    assert_eq!(it[0], "glyphs 1 0,0 110x30", "{:?}", dl.entries.iter().map(|e| format!("{:?}", e.item)).collect::<Vec<_>>());
    assert_eq!(it.last().unwrap(), "text 5,17");
    // padding-box と content-box: 背景色も切る
    let css = "#a { width: 100px; height: 20px; padding: 5px; border: 3px solid; background: red content-box }";
    let it = items(&lay("<div id=a></div>", css));
    assert_eq!(it[0], "rect ff0000 8,8 100x20");
    let css = "#a { width: 100px; height: 20px; padding: 5px; border: 3px solid; background: red padding-box content-box }";
    let it = items(&lay("<div id=a></div>", css));
    assert_eq!(it[0], "rect ff0000 8,8 100x20");
    let css = "#a { width: 100px; height: 20px; padding: 5px; border: 3px solid; background: red; background-clip: padding-box }";
    let it = items(&lay("<div id=a></div>", css));
    assert_eq!(it[0], "rect ff0000 3,3 110x30");
    // origin: 位置の基準
    let css = "#a { width: 100px; height: 20px; padding: 5px; border: 3px solid; background: linear-gradient(red, blue) no-repeat 0 0 / 10px 10px; background-origin: content-box }";
    let it = items(&lay("<div id=a></div>", css));
    assert!(it.iter().any(|s| s.ends_with(" 8,8 10x10")), "{it:?}");
}

#[test]
fn scrolling_boxes() {
    let doc = engine::parse(
        b"<!doctype html><header></header><main id=m><p></p><p></p><b></b></main><footer></footer><div></div><i></i>",
    );
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    sheets.add(
        "header { position: sticky; top: 0; height: 20px; background: red }
         main { height: 100px; overflow: auto; position: relative; padding: 5px }
         p { height: 150px; margin: 0 } b { position: absolute; top: 400px; width: 10px; height: 10px; background: blue }
         footer { position: fixed; bottom: 0; height: 30px; width: 100px; background: green } div { height: 2000px }
         i { position: absolute; top: 3000px; width: 1px; height: 1px }",
        Origin::Author,
        None,
    );
    let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let view = Viewport { width: 800, height: 600, scale: 64 };
    let mut l = Layouter::new();
    let dl = l.layout(&doc, &styles, view, &mut Fixed);
    assert_eq!(dl.height, 3001); // 何も描かない箱も、スクロールできる範囲に入る
    assert_eq!(rect(dl, GREEN), r(0, 570, 100, 30));
    let m = doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::MAIN)).unwrap();
    assert_eq!(l.scroller(m).unwrap().max, (0, 300));
    assert!(l.scroll_node(m, (0, 1000)));
    let dl = l.layout(&doc, &styles, view, &mut Fixed);
    assert_eq!(rect(dl, BLUE), r(5, 120, 10, 10));
    // 写しで動かしても、同じになる
    let (mut copy, mut followers) = (dl.clone(), l.followers());
    // ページのスクロールに追従する
    assert!(!l.set_scroll((0, 500)).is_empty());
    copy.shift(&followers.set_scroll((0, 200)));
    copy.shift(&followers.set_scroll((0, 500)));
    assert_eq!(format!("{:?}", copy.entries), format!("{:?}", l.list().unwrap().entries));
    let dl = l.list().unwrap();
    assert_eq!(rect(dl, RED), r(0, 500, 800, 20));
    assert_eq!(rect(dl, GREEN), r(0, 1070, 100, 30));
    assert_eq!(rect(dl, BLUE), r(5, 120, 10, 10));
    let hit = l.element_at(&doc, &styles, 5, 505).unwrap();
    assert!(doc.is_html(hit, engine::names::HEADER));
}

// 入れ子の flex でも、伸ばした高さが奥まで届く
#[test]
fn stretch_reaches_nested_flex() {
    let html = "<div class=f style='height:100px'><div class=f><div class=f><div class=f><div class=f><i></i></div></div></div></div></div>";
    let dl = lay(html, ".f { display: flex } i { width: 10px; background: #f00 }");
    assert_eq!(rect(&dl, 0xFFFF_0000).h, 100);
}

// 左右の位置が決まった箱にも max-width が効き、余りは auto の余白へ
#[test]
fn positioned_box_keeps_max_width() {
    let dl = lay("<div></div>", "div { position: absolute; left: 0; right: 0; max-width: 200px; margin: 0 auto; height: 10px; background: #f00 }");
    let r = rect(&dl, 0xFFFF_0000);
    assert_eq!((r.x, r.w), (300, 200));
}

// min-height で伸びた button も、中身を縦の中央に置く
#[test]
fn button_centers_within_min_height() {
    let dl = lay("<button><i></i></button>", "body { margin: 0 } button { min-height: 60px; padding: 0; border: 0; font-size: 0 } i { display: block; width: 10px; height: 20px; background: #f00 }");
    assert_eq!(rect(&dl, 0xFFFF_0000).y, 20);
}

#[test]
fn fieldset_legend() {
    let css = "fieldset { margin: 0; padding: 0; border: 2px solid red } legend { padding: 0; width: 30px; height: 20px; background: blue } p { margin: 0; height: 10px; background: lime }";
    let dl = lay("<fieldset> <legend></legend><p></p></fieldset>", css);
    // 枠線は legend の高さの中央。中身は legend の下から
    assert_eq!(rect(&dl, 0xFF00_00FF), r(2, 0, 30, 20));
    assert_eq!(rect(&dl, 0xFF00_FF00), r(2, 20, 796, 10));
    let (at, shape) = dl.entries.iter().find_map(|e| if let Item::RBorder { rect, shape, .. } = e.item { Some((rect, dl.shapes[shape as usize])) } else { None }).unwrap();
    assert_eq!((at, shape.gap), (r(0, 9, 800, 23), [32, 480]));
}

#[test]
fn absolute_after_text_in_table() {
    // 無名のセルの中の absolute は 1 回だけ並べる
    let dl = lay("<div style='display: table'>x<div style='position: absolute; width: 10px; height: 10px; background: red'></div></div>", "");
    assert_eq!(dl.entries.iter().filter(|e| matches!(e.item, Item::Rect { color: RED, .. })).count(), 1);
}

#[test]
fn grid_row_with_percent_image() {
    // 高さが割合の画像は、行を広げない
    let dl = lay("<div style='display: grid; width: 300px; height: 26px'><svg viewBox='0 0 100 25' style='height: 100%; background: red'></svg></div>", "");
    assert_eq!(rect(&dl, RED), r(0, 0, 104, 26));
}

#[test]
fn aspect_ratio_width_from_height() {
    let size = |style: &str| {
        let dl = lay(&format!("<main><div style='{style}; background: red'></div></main>"), "main { position: relative; width: 800px; height: 200px } div { aspect-ratio: 2/1 }");
        let r = rect(&dl, RED);
        (r.w, r.h)
    };
    // 割合の高さや上下の inset からも、幅を決める
    assert_eq!(size("position: absolute; height: 100%"), (400, 200));
    assert_eq!(size("position: absolute; height: 100%; max-height: 150px"), (300, 150));
    assert_eq!(size("position: absolute; top: 10px; bottom: 10px"), (360, 180));
    // 高さの上限と下限は、幅にも効く
    assert_eq!(size("max-height: 100px"), (200, 100));
    assert_eq!(size("min-height: 500px"), (1000, 500));
}

#[test]
fn inline_opacity_group() {
    // 行内の要素も、背景と文字をまとめて薄くする。opacity: 0 は描かない
    let items = |style: &str| {
        let dl = lay(&format!("<p>a<span style='{style}; background: red'>b<b>c</b></span>d</p>"), "p { margin: 0; font: 10px/20px sans-serif }");
        dl.entries
            .iter()
            .filter_map(|e| match e.item {
                Item::Text { start, len, .. } => Some(dl.text[start as usize..(start + len) as usize].into()),
                Item::Rect { color: RED, .. } => Some("red".into()),
                Item::PushOpacity { alpha, .. } => Some(format!("push {alpha}")),
                Item::PopClip => Some("pop".into()),
                _ => None,
            })
            .collect::<Vec<String>>()
            .join(" ")
    };
    assert_eq!(items("color: blue"), "red a b c d");
    assert_eq!(items("opacity: .5"), "a d push 128 red b c pop");
    assert_eq!(items("opacity: 0"), "a d");
    assert_eq!(items("position: relative"), "a d red b c");
}

#[test]
fn logical_sides_and_flex_in_rtl() {
    // margin-inline-start は右側。flex は右から並ぶ
    let dl = lay(
        "<div id=f><i id=a></i><i id=b></i></div>",
        "body { margin: 0 } #f { display: flex; direction: rtl; width: 200px } i { width: 30px; height: 10px; margin-inline-start: 10px }
         #a { background: red } #b { background: blue; margin-inline: var(--x, 5px 0) }",
    );
    assert_eq!(rect(&dl, RED), r(160, 0, 30, 10));
    assert_eq!(rect(&dl, BLUE), r(125, 0, 30, 10));
}

#[test]
fn pseudo_element_inside_not_is_invalid() {
    let dl = lay("<div></div>", "body { margin: 0 } div { height: 10px; background: red } div:not(p::before) { background: blue }");
    assert_eq!(rects(&dl, RED).len(), 1);
}

// multicol: 行を均等な高さの列に分ける
#[test]
fn columns_balance_lines() {
    let words = "aa ".repeat(40);
    let html = format!("<div id=m><p>{words}</p></div><div id=n></div>");
    let dl = lay(&html, "#m { columns: 3; column-gap: 20px; width: 400px } p { margin: 0 } #n { background: red; height: 4px }");
    // 3 列それぞれの幅は (400 - 40) / 3 = 120。文字は 8px で 1 行 14 字
    let xs: Vec<i32> = texts(&dl, "aa").iter().map(|t| t.0).collect();
    for x in [0, 140, 280] {
        assert!(xs.contains(&x), "{x}: {xs:?}");
    }
    assert!(xs.iter().all(|&x| x <= 280));
    // 3 列に均等: 行は全部で 40 * 3 / 14 = 9 行ほどなので、高さは 3 行ぶん
    let n = rect(&dl, RED);
    assert!((32..=64).contains(&n.y), "{n:?}");
}

// 中身のない高い箱は、段の高さで切れて、次の段に続く
#[test]
fn columns_split_tall_boxes() {
    let place = |html: &str, css: &str| {
        let dl = lay(html, &format!("#m {{ columns: 3; column-gap: 0; width: 300px; height: 100px; column-fill: auto }} p {{ margin: 0; background: red }} {css}"));
        let mut depth = Vec::new();
        let mut out = Vec::new();
        for e in &dl.entries {
            match e.item {
                Item::PushClip { rect } => depth.push(rect),
                Item::PopClip => _ = depth.pop(),
                Item::Rect { rect, color } if color == RED => {
                    let (y0, y1) = depth.iter().fold((rect.y, rect.y + rect.h), |v, c| (v.0.max(c.y), v.1.min(c.y + c.h)));
                    out.push((rect.x, y0, y1 - y0));
                }
                _ => {}
            }
        }
        out
    };
    let all = [(0, 0, 100), (100, 0, 100), (200, 0, 50)];
    assert_eq!(place("<div id=m><p></p></div>", "p { height: 250px }"), all);
    assert_eq!(place("<div id=m><p></p></div>", "p { height: 250px; float: left; width: 100px }"), all);
    // 高さの指定がなければ、同じ高さに分ける
    assert_eq!(place("<div id=m><p></p></div>", "p { height: 240px } #m { height: auto; column-fill: balance }"), [(0, 0, 80), (100, 0, 80), (200, 0, 80)]);
    // 分けない箱は、次の段へ送る
    assert_eq!(place("<div id=m><i></i><p></p></div>", "i { display: block; height: 50px } p { height: 80px; break-inside: avoid }"), [(100, 0, 80)]);
    assert_eq!(place("<div id=m><i></i><p></p></div>", "i { display: block; height: 50px } p { height: 80px; contain: size }"), [(100, 0, 80)]);
}

// 高さを決めた箱は、中の回り込みの行を避けて段に分ける
#[test]
fn columns_split_boxes_between_the_lines_of_a_float() {
    for float in ["<b>aa bb cc dd ee ff</b>", "<b><u>aa bb cc dd ee ff</u></b>", "<b class=s>aa bb cc dd ee ff</b>"] {
        let dl = lay(
            &format!("<div id=m><p>{float}</p></div>"),
            "#m { columns: 3; column-gap: 0; width: 300px; height: 40px; column-fill: auto } p { margin: 0; height: 100px } b { float: left; width: 16px } u { display: block; height: 96px } .s { contain: size; width: 80px; height: 32px; margin-top: 20px }",
        );
        for word in ["aa", "bb", "cc", "dd", "ee", "ff"] {
            let shown = dl.entries.iter().filter(|e| matches!(e.item, Item::Text { start, len, .. } if dl.text[start as usize..(start + len) as usize].contains(word))).count();
            assert_eq!(shown, 1, "{float} {word}");
        }
    }
}

// 行の位置がずれた回り込みが並ぶと、分けられる所がない。そのまま 1 つの段に置く
#[test]
fn columns_do_not_repeat_the_lines_of_two_floats() {
    let dl = lay(
        "<div id=m><p><b>aa bb cc dd ee ff</b><b id=n>gg hh ii jj kk ll</b></p></div>",
        "#m { columns: 3; column-gap: 0; width: 300px; height: 40px; column-fill: auto } p { margin: 0; height: 150px } b { float: left; width: 16px } #n { padding-top: 8px }",
    );
    for word in ["aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh", "ii", "jj", "kk", "ll"] {
        let shown = dl.entries.iter().filter(|e| matches!(e.item, Item::Text { start, len, .. } if dl.text[start as usize..(start + len) as usize].contains(word))).count();
        assert_eq!(shown, 1, "{word}");
    }
}

// 段に分かれた箱の大きさは、つないだもの
#[test]
fn unbroken_size_of_a_split_box() {
    let doc = engine::parse(b"<!doctype html><div id=m><p></p></div>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add("body { margin: 0 } #m { columns: 3; column-gap: 0; width: 300px } p { margin: 0; height: 240px }", Origin::Author, None);
    let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let mut l = Layouter::new();
    l.layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fixed);
    let p = doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::P)).unwrap();
    assert_eq!((l.frag_rects(p).len(), l.unbroken(p)), (3, Some((100, 240))));
    assert_eq!(l.unbroken(doc.parent(p).unwrap()), None);
}

// スクロールできる範囲と、スクロールしたあとの場所
#[test]
fn scrolled_boxes() {
    let run = |html: &str, css: &str| {
        let doc = engine::parse(html.as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add("body, p { margin: 0 } #s { overflow: auto; width: 100px; height: 100px } i { display: block }", Origin::Author, None);
        sheets.add(css, Origin::Author, None);
        let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
        let view = Viewport { width: 800, height: 600, scale: 64 };
        let mut l = Layouter::new();
        l.layout(&doc, &styles, view, &mut Fixed);
        let find = |tag| doc.descendants(doc.root()).find(|&n| doc.is_html(n, tag)).unwrap();
        let (s, p) = (find(engine::names::DIV), find(engine::names::P));
        l.scroll_node(s, (1000, 1000));
        l.layout(&doc, &styles, view, &mut Fixed);
        let r = l.rect(p).unwrap();
        (l.scroller(s).unwrap().max, (r.x, r.y))
    };
    // 外を基準に置く絶対配置の箱は動かない
    assert_eq!(run("<div id=s><p>a</p><i></i></div>", "p { position: absolute } i { height: 300px }"), ((0, 200), (0, 0)));
    assert_eq!(run("<div id=s><p>a</p><i></i></div>", "#s { position: relative } p { position: absolute } i { height: 300px }"), ((0, 200), (0, -200)));
    // 変換した箱は、変換したあとの場所まで
    let css = "#s { position: relative } p { position: absolute; left: 100px; width: 100px; height: 10px; transform: translateX(-100px) }";
    assert_eq!(run("<div id=s><p></p></div>", css).0, (0, 0));
    assert_eq!(run("<div id=s><p></p></div>", "p { height: 10px; transform: translate(30px, 200px) }").0, (30, 110));
    assert_eq!(run("<div id=s><p></p></div>", "p { height: 10px; transform: translate(30px, -200px) }").0, (0, 0));
    // Grid は、トラックの端まで
    let css = "#s { display: grid; grid-template: 110px 10px / 120px 20px; padding: 10px; box-sizing: border-box } p { height: 5px }";
    assert_eq!(run("<div id=s><p></p></div>", css).0, (60, 40));
    // 高さ 0 でも中身のある箱の、下の余白
    assert_eq!(run("<div id=s><p><i></i></p></div>", "p { height: 0; margin: 90px 0 } i { height: 10px }").0, (0, 80));
}

// filter を掛けた行内の要素は、中の fixed と absolute の基準になる
#[test]
fn filtered_inlines_contain_fixed_boxes() {
    let css = "i { display: block; height: 50px } span { filter: blur(0) } b { position: fixed; left: 20px; top: 5px; width: 10px; height: 10px; background: red }";
    let dl = lay("<i></i><div><span>a<b></b></span></div>", css);
    assert_eq!(rect(&dl, RED), r(20, 55, 10, 10));
    let group = dl.entries.iter().find_map(|e| if let Item::PushOpacity { rect, .. } = e.item { Some(rect) } else { None }).unwrap();
    assert!(group.x + group.w >= 30 && group.y + group.h >= 65, "{group:?}");
}

// 位置指定した箱を持つ、filter を掛けた行内の要素が多くても、すぐに並べ終わる
#[test]
fn many_filtered_inline_elements_hold_fixed_boxes() {
    let css = "span { filter: blur(0) } b { position: fixed; left: 20px; top: 5px; width: 10px; height: 10px; background: red }";
    let dl = lay(&"<span>x<b></b></span> ".repeat(20_000), css);
    let groups: Vec<Rect> = dl.entries.iter().filter_map(|e| if let Item::PushOpacity { rect, .. } = e.item { Some(rect) } else { None }).collect();
    assert_eq!(groups.len(), 20_000);
    assert!(groups.iter().all(|r| r.w >= 30));
}

// multicol の中の箱は、段に分けたあとの場所で当たる
#[test]
fn columns_hit_test() {
    let doc = engine::parse(b"<!doctype html><div id=m><p id=a>aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa</p></div>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(BASE, Origin::Author, None);
    sheets.add("#m { columns: 3; column-gap: 20px; width: 400px } p { margin: 0 }", Origin::Author, None);
    let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let view = Viewport { width: 800, height: 600, scale: 64 };
    let mut l = Layouter::new();
    l.layout(&doc, &styles, view, &mut Fixed);
    let a = doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::P)).unwrap();
    assert_eq!(l.frag_rects(a).len(), 3);
    assert_eq!(l.element_at(&doc, &styles, 290, 4), Some(a));
    assert_ne!(l.element_at(&doc, &styles, 130, 4), None);
    let r = l.rect(a).unwrap();
    assert_eq!((r.x, r.w), (0, 400));
}

// content-visibility: hidden は中身を並べず、contain-intrinsic-size の大きさになる
#[test]
fn content_visibility_hidden() {
    let html = "<div id=a><p>hello hello</p></div><div id=n></div>";
    let dl = lay(html, "#a { content-visibility: hidden; contain-intrinsic-size: auto 80px } #n { background: red; height: 4px }");
    assert_eq!(rect(&dl, RED).y, 80);
    assert!(texts(&dl, "hello").is_empty());
    let dl = lay(html, "#a { contain: size; contain-intrinsic-height: 30px } p { margin: 0 } #n { background: red; height: 4px }");
    assert_eq!(rect(&dl, RED).y, 30);
}

// 表のセルの中の割合の高さは、行の高さが決まってから解ける
#[test]
fn table_cell_percent_height() {
    let html = "<table><tr><td><div id=a></div></td><td><div style='height:60px'></div></td></tr></table>";
    let dl = lay(html, "table { border-spacing: 0 } td { padding: 0; width: 50px } #a { height: 100%; background: red }");
    assert_eq!(rect(&dl, RED).h, 60);
}

#[test]
fn column_span_all_and_avoid() {
    let html = "<div id=m><p>aa aa aa aa aa aa aa aa aa aa aa aa</p><h2 id=s>x</h2><p>bb</p></div>";
    let dl = lay(html, "#m { column-count: 2; width: 200px } p, h2 { margin: 0 } h2 { column-span: all; background: green; height: 10px }");
    let s = rect(&dl, GREEN);
    assert_eq!((s.x, s.w), (0, 200));
    let (_, by) = text(&dl, "bb");
    assert!(by > s.y, "{by} {s:?}");
}

#[test]
fn ellipsis_context_is_local_to_each_text() {
    struct Fallback;
    impl Measure for Fallback {
        fn metrics(&mut self, f: FontSpec) -> FontMetrics { Fixed.metrics(f) }
        fn advance(&mut self, f: FontSpec, c: char) -> i32 { Fixed.advance(f, c) }
        fn own_glyph(&mut self, _: FontSpec, _: char) -> bool { false }
    }
    let doc = engine::parse("<p>a…b…</p><p>c…d…末</p><p>e…f…</p>".as_bytes());
    let styles = StyleSheets::for_doc(&doc).compute(&doc, &Env::default(), &States::default());
    let dl = layout::layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fallback);
    assert_eq!(dl.text.matches("...").count(), 4);
    assert_eq!(dl.text.matches('…').count(), 2);
}

#[test]
fn justify_wrapped_lines_keep_pending_word_and_leave_last_line_unjustified() {
    let dl = lay("<div>aa bb cc dd ee ff gg hh</div>", "div { width: 72px; text-align: justify }");
    let width_order = ["aa", "bb", "cc", "dd", "ee", "ff"].map(|s| text(&dl, s).0);
    let bases = ["aa", "bb", "cc", "dd", "ee", "ff"].map(|s| text(&dl, s).1);
    assert_eq!(width_order, [0, 28, 56, 0, 28, 56]);
    assert_eq!(bases[0..3], [bases[0]; 3]);
    assert_eq!(bases[3..6], [bases[0] + 16; 3]);
    assert_eq!(text(&dl, "gg hh"), (0, bases[0] + 32));
}

#[test]
fn flex_opposite_violations() {
    let html = "<div id=f><div id=a></div><div id=b></div><div id=c></div></div>";
    let css = "#f { display:flex; width:300px } #f div { flex:1 1 50px; height:10px }
        #a { background:red } #b { background:green } #c { background:blue }";
    // 最初の配分は各100px。上下限による差の合計が正・負・ゼロのとき。
    for (min, max, a, b, c) in [(160, 80, 160, 70, 70), (120, 50, 125, 50, 125), (120, 80, 120, 80, 100)] {
        let dl = lay(html, &format!("{css} #a {{ min-width:{min}px }} #b {{ max-width:{max}px }}"));
        assert_eq!(rect(&dl, RED).w, a);
        assert_eq!(rect(&dl, GREEN).w, b);
        assert_eq!(rect(&dl, BLUE).w, c);
    }
}

// つまみは、スクロールする箱の中身より手前、その外で上に重なる箱より奥に描く
#[test]
fn thumb_over_contents() {
    let order = |css: &str, html: &str| {
        let doc = engine::parse(html.as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(BASE, Origin::Author, None);
        sheets.add(".s { width: 100px; height: 100px; overflow: auto } .c { height: 300px; background: red } .o { background: blue; height: 9px }", Origin::Author, None);
        sheets.add(css, Origin::Author, None);
        let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
        let mut l = Layouter::new();
        l.bars = true;
        let dl = l.layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fixed);
        check(dl);
        let mut out = String::new();
        let mut depth = 0;
        for e in &dl.entries {
            match e.item {
                Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } => depth += 1,
                Item::PopClip => depth -= 1,
                Item::Rect { color: RED, .. } => out.push('c'),
                Item::Rect { color: BLUE, .. } => out.push('o'),
                Item::RRect { thumb: true, .. } => {
                    assert!(depth > 0, "つまみが切り抜かれていない");
                    out.push('t');
                }
                _ => {}
            }
        }
        out
    };
    let html = "<div class=s><div class=c></div></div><div class=o></div>";
    for css in ["", ".c { position: relative }", ".c { float: left; width: 100% }", ".s { display: flex } .c { flex: 1 }", ".c { position: relative; z-index: 3 }", ".s, .c { position: relative }", ".s { float: left } .c { float: left; width: 100% }", ".c { opacity: .5 }"] {
        assert_eq!(order(css, html).replace('o', ""), "ct", "{css}");
    }
    assert_eq!(order(".c { position: relative } .o { position: relative; margin-top: -50px }", html), "cto");
    assert_eq!(order(".c { position: relative; z-index: 1 } .o { position: relative; z-index: 2; margin-top: -50px }", html), "cto");
    // 入れ子では、外のつまみが手前
    assert_eq!(order(".c { position: relative } .s .s { height: 200px }", "<div class=s><div class=s><div class=c></div></div></div>"), "ctt");
}

#[test]
fn closed_details_show_only_the_summary() {
    let dl = lay("<details>aa<p>bb</p><summary>cc</summary>dd</details>ee", "");
    for s in ["aa", "bb", "dd"] {
        assert!(texts(&dl, s).is_empty(), "{s}");
    }
    // 開閉の印は summary の中に入り、続きは summary のすぐ下に並ぶ
    assert_eq!(texts(&dl, "\u{25B6}").len(), 1);
    assert_eq!(text(&dl, "ee"), (0, text(&dl, "cc").1 + 16));
    let dl = lay("<details open><summary>cc</summary>dd</details>", "");
    assert_eq!(text(&dl, "dd"), (0, text(&dl, "cc").1 + 16));
}

#[test]
fn ruby_text_goes_above_its_base() {
    let css = "rt { font-size: 8px; line-height: 1 } body { width: 80px; line-height: 32px }";
    let dl = lay("<p>あ<ruby>漢<rp>(</rp><rt>かんじ</rt><rp>)</rp>字<rt>x</rt></ruby>う</p>", &format!("{css} p {{ margin: 0 }}"));
    // かんじ（24px）は漢（16px）より広いので、下の字を真ん中に置く
    assert_eq!(text(&dl, "かんじ").0, 16);
    assert_eq!(text(&dl, "漢").0, 20);
    assert_eq!(text(&dl, "字").0, 40);
    assert_eq!(text(&dl, "x").0, 46);
    assert_eq!(text(&dl, "う").0, 56);
    let base = text(&dl, "あ").1;
    assert_eq!((text(&dl, "漢").1, text(&dl, "う").1), (base, base));
    assert!(text(&dl, "かんじ").1 <= base - 12);
    assert!(texts(&dl, "(").is_empty());
    // 行間が狭いときは、行を広げてルビを入れる
    let dl = lay("<div>あ<ruby>漢<rt>か</rt></ruby></div>", "rt { font-size: 8px; line-height: 1 }");
    assert_eq!(text(&dl, "あ").1, text(&dl, "漢").1);
    // 句点は、手前のルビと離して行頭に送らない
    let dl = lay("<div>ああああ<ruby>漢<rt>か</rt></ruby>。</div>", css);
    assert_eq!((text(&dl, "漢").0, text(&dl, "。").0), (0, 16));
    // 狭い注釈は、字の間を空けて広げる
    let dl = lay("<ruby>漢字漢<rt>かん</rt></ruby>", css);
    assert_eq!((text(&dl, "か").0, text(&dl, "ん").0), (8, 32));
}

#[test]
fn zoom_scales_lengths_but_not_viewport_percentages() {
    let css = "body { margin: 0 } div { height: 10px } #a { zoom: 2; width: 30px; background: red } #b { zoom: 50%; width: 40px; background: blue } #c { width: 50%; background: lime }";
    let dl = lay("<div id=a><div id=b></div></div><div style='zoom: 3'><div id=c></div></div>", css);
    let size = |c: u32| rects(&dl, c).first().map(|r| (r.w, r.h));
    assert_eq!(size(0xFFFF_0000), Some((60, 20)));
    assert_eq!(size(0xFF00_00FF), Some((40, 10)));
    assert_eq!(size(0xFF00_FF00).map(|s| s.1), Some(30));
}

#[test]
fn right_to_left_text_is_reordered() {
    let css = "body { margin: 0; width: 320px }";
    let dl = lay("<div>ab אב גד cd</div>", css);
    assert_eq!((text(&dl, "ab ").0, text(&dl, "אב גד").0, text(&dl, " cd").0), (0, 24, 64));
    // 右から左の行は、右の端から並ぶ
    let dl = lay("<div dir=rtl>אב <b>cd</b> גד</div>", css);
    assert!(text(&dl, "גד").0 < text(&dl, "cd").0 || texts(&dl, " גד").iter().all(|t| t.0 < text(&dl, "cd").0));
    assert_eq!(text(&dl, "cd").0 + 16, texts(&dl, "אב ").first().map_or(0, |t| t.0));
}

#[test]
fn emoji_sequences_are_not_split() {
    let dl = lay("<div>👍🏽👩\u{200d}🚀🇯🇵</div>", "body { margin: 0 } div { width: 1px }");
    assert!(!texts(&dl, "👍🏽").is_empty() && !texts(&dl, "👩\u{200d}🚀").is_empty() && !texts(&dl, "🇯🇵").is_empty());
}

#[test]
fn empty_editing_host_has_a_line() {
    // 空の要素の下にある箱の位置で、高さを調べる
    let below = |html: &str| {
        let dl = lay(&format!("{html}<p>x</p>"), "p { margin: 0 } div { min-height: 0 }");
        text(&dl, "x").1
    };
    let none = below("<div></div>");
    assert_eq!(below("<div contenteditable></div>"), none + 16);
    assert_eq!(below("<div contenteditable> <span></span> </div>"), none + 16);
    assert_eq!(below("<div contenteditable=plaintext-only></div>"), none + 16);
    assert_eq!(below("<div contenteditable>a</div>"), none + 16);
    assert_eq!(below("<div contenteditable=false></div>"), none);
    assert_eq!(below("<div contenteditable><div></div></div>"), none);
}

/// s だけの項目の（左, 基線, 向き）
fn turned(dl: &DisplayList, s: &str) -> (i32, i32, u8) {
    let found: Vec<_> = dl
        .entries
        .iter()
        .filter_map(|e| match e.item {
            Item::Text { x, y, font, start, len, .. } if &dl.text[start as usize..(start + len) as usize] == s => Some((x, y, font.turn)),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "{s}: {found:?}");
    found[0]
}

#[test]
fn vertical_blocks_stack_from_the_block_start() {
    let css = "div { height: 100px } p { margin: 0; width: 30px; height: 20px } .a { background: red } .b { background: blue; margin-top: 7px }";
    let place = |mode: &str| {
        let dl = lay(&format!("<div style='writing-mode: {mode}; width: 200px'><p class=a></p><p class=b></p></div>"), css);
        (rect(&dl, RED), rect(&dl, BLUE))
    };
    assert_eq!(place("vertical-rl"), (r(170, 0, 30, 20), r(140, 7, 30, 20)));
    assert_eq!(place("vertical-lr"), (r(0, 0, 30, 20), r(30, 7, 30, 20)));
    // sideways-lr の行は下から上へ進む
    assert_eq!(place("sideways-lr"), (r(0, 80, 30, 20), r(30, 80, 30, 20)));
}

#[test]
fn vertical_lines_wrap_at_the_height() {
    let dl = lay("<div>漢字仮名</div>", "div { writing-mode: vertical-rl; width: 100px; height: 32px }");
    let (first, second) = (turned(&dl, "漢字"), turned(&dl, "仮名"));
    assert_eq!((first.0 - second.0, first.1), (16, second.1));
    // 自動の幅は、行の数で決まる
    let dl = lay("<div>漢字仮名</div>", "div { writing-mode: vertical-rl; float: left; height: 32px; background: red }");
    assert_eq!(rect(&dl, RED), r(0, 0, 32, 32));
}

#[test]
fn combined_text_is_one_upright_glyph() {
    let place = |css: &str| {
        let dl = lay("<div>漢<span> 12 </span>字<span>３４</span></div>", &format!("div {{ writing-mode: vertical-rl; width: 100px }} span {{ text-combine-upright: all }} {css}"));
        (turned(&dl, "12"), turned(&dl, "字"), turned(&dl, "34"))
    };
    let (a, b, c) = place("");
    assert_eq!((a.1, b.1, c.1), (16, 32, 48));
    assert!(a.0 == b.0 && a.2 == 1);
    // 中では折り返さず、前後では折り返す
    let (a, b, c) = place("div { height: 20px; overflow-wrap: anywhere }");
    assert_eq!((a.1, b.1, c.1), (0, 0, 0));
    assert_eq!((a.0 - b.0, b.0 - c.0), (16, 16));
}

// コメントなどで分かれた文字列は、1 つの枠にまとまる
#[test]
fn combined_text_joins_adjacent_text_nodes() {
    let css = "div { writing-mode: vertical-rl; float: left; background: red } span { text-combine-upright: all }";
    let dl = lay("<div><span>1<!----><!---->２</span>字</div>", css);
    assert_eq!((turned(&dl, "12").1, turned(&dl, "字").1), (0, 16));
    assert_eq!(rect(&dl, RED), r(0, 0, 16, 32));
    let from: Vec<_> = dl.sources.iter().map(|s| (s.src, s.len)).collect();
    assert_eq!(from, [(0, 1), (0, 1), (0, 3)]);
    // 間に要素があれば、まとめない
    let dl = lay("<div><span>12<b>34</b>56</span></div>", css);
    assert_eq!(rect(&dl, RED).h, 48);
}

#[test]
fn vertical_percentages_and_margins_use_the_inline_size() {
    let css = "div { writing-mode: vertical-lr; width: 300px; height: 100px } p { margin: 0; padding-left: 10%; width: 50px; height: 50%; background: red }";
    assert_eq!(rect(&lay("<div><p id=p></p></div>", css), RED), r(0, 0, 60, 50));
}

#[test]
fn absolute_boxes_shrink_to_the_room_left_by_their_insets() {
    let css = "body { width: 200px; position: relative } p { position: absolute; margin: 0; left: 120px; background: red }";
    assert_eq!(rect(&lay("<p>aaaaa aaaaa</p>", css), RED), r(120, 0, 80, 32));
    let css = "body { width: 200px; position: relative; padding: 0 50px } p { position: absolute; margin: 0; left: 0; width: 50%; height: 5px; background: red }";
    assert_eq!(rect(&lay("<p></p>", css), RED), r(0, 0, 150, 5));
}

#[test]
fn underlines_know_whether_they_skip_ink() {
    let inks = |css: &str| -> Vec<Option<bool>> {
        lay("<p>ab</p>", css)
            .entries
            .iter()
            .filter_map(|e| match e.item {
                Item::Underline { all, .. } => Some(Some(all)),
                Item::Rect { .. } => Some(None),
                _ => None,
            })
            .collect()
    };
    assert_eq!(inks("p { text-decoration: underline }"), [Some(false)]);
    assert_eq!(inks("p { text-decoration: underline; text-decoration-skip-ink: all }"), [Some(true)]);
    assert_eq!(inks("p { text-decoration: underline; text-decoration-skip-ink: none }"), [None]);
    assert_eq!(inks("p { text-decoration: line-through }"), [None]);
}

// 期待値は Chromium 159 で測ったもの
#[test]
fn justify_self_moves_blocks_in_their_container() {
    let at = |outer: &str, own: &str| {
        let css = format!("body {{ width: 40px; margin: 0 100px; {outer} }} p {{ background: red; height: 20px; margin: 0; {own} }} b {{ display: block; width: 20px }}");
        let r = rect(&lay("<p><b></b></p>", &css), RED);
        (r.x - 100, r.w)
    };
    for (outer, own, want) in [
        ("", "justify-self: center", (10, 20)),
        ("", "justify-self: flex-end", (20, 20)),
        ("", "justify-self: last baseline", (0, 20)),
        ("", "justify-self: end; margin-right: 5px", (15, 20)),
        ("", "justify-self: end; margin: 0 auto; width: 10px", (15, 10)),
        ("", "justify-self: stretch", (0, 40)),
        ("", "justify-self: center; width: 60px", (-10, 60)),
        ("", "justify-self: safe end; width: 60px", (0, 60)),
        ("", "justify-self: self-end; direction: rtl", (0, 20)),
        ("direction: rtl", "justify-self: center; width: 60px", (-10, 60)),
        ("justify-items: center", "", (10, 20)),
        ("justify-items: center", "justify-self: normal", (0, 40)),
    ] {
        assert_eq!(at(outer, own), want, "{outer} / {own}");
    }
    let css = "body { width: 40px; margin: 0; justify-items: right } span { justify-items: center } p { background: red; height: 20px; margin: 0 }";
    assert_eq!(rect(&lay("<span><p></p></span>", css), RED).w, 40);
}

#[test]
fn absolute_boxes_that_overflow_stay_in_the_containing_block() {
    let at = |own: &str| {
        let css = format!("body {{ width: 100px; height: 100px; margin: 0; position: relative }} p {{ position: absolute; background: red; width: 60px; height: 60px; margin: 10px 0 0; inset: 40px 20px 20px 40px; {own} }}");
        let r = rect(&lay("<p></p>", &css), RED);
        (r.x, r.y)
    };
    assert_eq!(at("place-self: unsafe end"), (20, 20));
    assert_eq!(at("place-self: safe end"), (40, 50));
    assert_eq!(at("place-self: start"), (40, 40));
    assert_eq!(at("place-self: end; inset: 0 60px 60px 0"), (0, 10));
}

// 行が左へ進むか積まれるページは、左へはみ出した分を送って見られる
#[test]
fn pages_reach_the_side_where_their_content_overflows() {
    let sides = |css: &str| {
        let d = engine::parse("<!doctype html><body><p></p>".as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(&format!("body, p {{ margin: 0 }} p {{ width: 900px; height: 10px }} {css}"), Origin::Author, None);
        let styles = sheets.compute(&d, &Env { width: 400, height: 300, ..Env::default() }, &States::default());
        let mut lay = Layouter::new();
        lay.layout(&d, &styles, Viewport { width: 400, height: 300, scale: 64 }, &mut Fixed);
        lay.sides()
    };
    assert_eq!(sides(""), (0, 900));
    assert_eq!(sides("body { writing-mode: vertical-lr }"), (0, 900));
    assert_eq!(sides("body { writing-mode: vertical-rl }"), (-500, 400));
    assert_eq!(sides("html { direction: rtl }"), (-500, 400));
    assert_eq!(sides("html { contain: layout } body { writing-mode: vertical-rl }"), (0, 900));
}

// 空白だけの並びに引いた線は、字を探さずに引く
#[test]
fn underlines_of_spaces_are_plain() {
    let dl = lay("<p>a<span> </span>b</p>", "p { text-decoration: underline } span { color: red }");
    let lines = |f: fn(&Item) -> bool| dl.entries.iter().filter(|e| f(&e.item)).count();
    assert_eq!(lines(|i| matches!(i, Item::Underline { .. })), 2);
    assert_eq!(lines(|i| matches!(i, Item::Rect { .. })), 1);
}

// 割合は、囲む箱の行の長さ（縦書きでは高さ）に対して解く
#[test]
fn computed_percentages_use_the_inline_size() {
    let doc = engine::parse("<!doctype html><body><div><p id=p></p></div>".as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add("div { writing-mode: vertical-lr; width: 300px; height: 100px } p { margin: 5%; padding-left: 10%; width: 50px; height: 50% }", Origin::Author, None);
    let mut styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let viewport = Viewport { width: 800, height: 600, scale: 64 };
    let mut lay = Layouter::new();
    lay.layout(&doc, &styles, viewport, &mut Fixed);
    let p = doc.descendants(doc.root()).find(|&n| doc.attr(n, engine::names::ID) == Some("p")).unwrap();
    let mut get = |name: &str| layout::computed_style(&lay, &doc, &mut styles, &sheets, viewport, p, "", name);
    assert_eq!(["padding-left", "margin-left", "margin-top", "width", "height"].map(&mut get), ["10px", "5px", "5px", "50px", "50px"]);
}

// overflow: hidden のページは、利用者がその向きに送れない
#[test]
fn hidden_overflow_locks_the_page_per_axis() {
    let locked = |css: &str| {
        let dl = lay("<body><p></p>", css);
        (dl.locked_across, dl.locked)
    };
    assert_eq!(locked(""), (false, false));
    assert_eq!(locked("body { overflow-x: hidden }"), (true, false));
    assert_eq!(locked("html { overflow: hidden }"), (true, true));
}

#[test]
fn computed_percentages_in_the_body_follow_the_principal_writing_mode() {
    let doc = engine::parse("<!doctype html><body><div></div>".as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add("body { writing-mode: vertical-rl; padding-top: 5%; margin: 10% } ", Origin::Author, None);
    let mut styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let viewport = Viewport { width: 800, height: 600, scale: 64 };
    let mut lay = Layouter::new();
    lay.layout(&doc, &styles, viewport, &mut Fixed);
    let html = doc.children(doc.root()).last().unwrap();
    let body = doc.children(html).last().unwrap();
    let mut get = |name: &str| layout::computed_style(&lay, &doc, &mut styles, &sheets, viewport, body, "", name);
    assert_eq!(["padding-top", "margin-top", "margin-right"].map(&mut get), ["30px", "60px", "60px"]);
}

// ルートの背景は、横にはみ出した所まで敷く
#[test]
fn canvas_backgrounds_reach_the_sides_of_the_page() {
    let covered = |css: &str| {
        let dl = lay("<body><p></p>", &format!("body {{ background: linear-gradient(red, blue) }} p {{ width: 900px; height: 10px; margin: 0 }} {css}"));
        dl.entries.iter().find_map(|e| if let Item::Gradient { rect, .. } | Item::Repeat { rect, .. } = e.item { Some((rect.x, rect.x + rect.w)) } else { None })
    };
    assert_eq!(covered(""), Some((0, 900)));
    assert_eq!(covered("body { writing-mode: vertical-rl }"), Some((-100, 800)));
}

#[test]
fn grid_lanes_stacks_each_item_in_the_shortest_column() {
    // a は 30px、b は 10px。c は低い方の列の、間隔を空けた下に積む
    let dl = lay(
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
        "#g { display: grid-lanes; grid-template-columns: 100px 100px; gap: 5px; fit-tolerance: 0 }
         #a { height: 30px; background: red } #b { height: 10px; background: green } #c { height: 20px; background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 100, 30));
    assert_eq!(rect(&dl, GREEN), r(105, 0, 100, 10));
    assert_eq!(rect(&dl, BLUE), r(105, 15, 100, 20));
}

#[test]
fn grid_lanes_treats_nearly_equal_columns_as_equal() {
    // 差が fit-tolerance までなら、順番どおりの列に置く
    let at = |tolerance: &str| {
        let css = format!(
            "#g {{ display: grid-lanes; grid-template-columns: 100px 100px; fit-tolerance: {tolerance} }}
             #a {{ height: 30px }} #b {{ height: 20px }} #c {{ height: 20px; background: blue }}"
        );
        rect(&lay("<div id=g><div id=a></div><div id=b></div><div id=c></div></div>", &css), BLUE)
    };
    assert_eq!(at("5px"), r(100, 20, 100, 20));
    assert_eq!(at("10px"), r(0, 30, 100, 20));
    assert_eq!(at("infinite"), r(0, 30, 100, 20));
}

#[test]
fn grid_lanes_fills_from_the_end_when_reversed() {
    let dl = lay(
        "<div id=g><div id=a></div><div id=b></div></div>",
        "#g { display: grid-lanes; grid-lanes-direction: column fill-reverse track-reverse; grid-template-columns: 50px 50px; height: 100px; width: 100px }
         #a { height: 30px; background: red } #b { height: 10px; background: green }",
    );
    assert_eq!(rect(&dl, RED), r(50, 70, 50, 30));
    assert_eq!(rect(&dl, GREEN), r(0, 90, 50, 10));
}

#[test]
fn grid_lanes_packs_later_items_into_holes() {
    // 2 列をまたぐ b の上に空いた所へ、c が入る
    let at = |pack: &str| {
        let css = format!(
            "#g {{ display: grid-lanes; grid-template-columns: 50px 50px; fit-tolerance: 0; grid-lanes-pack: {pack} }}
             #a {{ height: 30px }} #b {{ grid-column: span 2; height: 10px }} #c {{ height: 20px; background: blue }}"
        );
        rect(&lay("<div id=g><div id=a></div><div id=b></div><div id=c></div></div>", &css), BLUE)
    };
    assert_eq!(at("normal"), r(0, 40, 50, 20));
    assert_eq!(at("dense"), r(50, 0, 50, 20));
}

#[test]
fn grid_lanes_rows_shrink_to_what_they_stack() {
    let dl = lay(
        "<span id=g><span id=a></span><span id=b></span><span id=c></span></span>",
        "#g { display: inline-grid-lanes; grid-template-rows: 20px 20px; fit-tolerance: 0; background: red } #g span { height: 20px }
         #a { width: 40px } #b { width: 10px } #c { width: 15px; background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 40, 40));
    assert_eq!(rect(&dl, BLUE), r(10, 20, 15, 20));
}

#[test]
fn grid_column_grows_to_the_ratio_of_a_fixed_row() {
    // 行の高さが先に決まるので、縦横比から幅が決まる
    let dl = lay(
        "<span id=g><span id=a></span><span id=b></span></span>",
        "#g { display: inline-grid; grid-template: 80px / auto 10px } #a { aspect-ratio: 1; background: red } #b { background: blue }",
    );
    assert_eq!(rect(&dl, RED), r(0, 0, 80, 80));
    assert_eq!(rect(&dl, BLUE), r(80, 0, 10, 80));
}

// 行の数を決め直しても、全部の行にまたがる子は新しい行に収まる
#[test]
fn grid_lanes_resolves_auto_repeat_rows_under_a_spanning_item() {
    let css = "#g { display: grid-lanes; grid-template-rows: repeat(auto-fill, auto); height: 600px; width: 100px } #g div { height: 100px; width: 10px } #a { grid-row: 1 / -1; background: red } #b { background: blue }";
    let dl = lay("<div id=g><div id=a></div><div id=b></div></div>", css);
    assert_eq!((rect(&dl, RED), rect(&dl, BLUE)), (r(0, 0, 10, 100), r(10, 0, 10, 100)));
    lay("<div id=g><div id=a style='display:grid-lanes;grid-template-rows:subgrid'><i style='grid-row:300'>x</i><i>y</i></div><div id=b></div></div>", css);
}

// 子やトラックが多くても、すぐに並べ終わる
#[test]
fn grid_lanes_with_many_items_and_tracks() {
    let items = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(|i| format!("<i style='{}'></i>", f(i))).collect::<String>();
    let grid = |css: &str, items: String| {
        let started = std::time::Instant::now();
        let dl = lay(&format!("<div id=g>{items}</div>"), &format!("#g {{ display: grid-lanes; {css} }} i {{ height: 4px }}"));
        eprintln!("{css}: {:?}", started.elapsed());
        dl
    };
    grid("grid-template-columns: repeat(auto-fill, auto)", items(10_000, &|i| if i == 0 { "grid-column: span 1000".into() } else { String::new() }));
    grid("grid-template-columns: repeat(1000, auto)", items(2_000, &|i| format!("grid-column: span {}", i % 1000 + 1)));
    grid("grid-template-columns: repeat(1000, 1px)", items(10_000, &|_| "grid-column: span 500".into()));
    let dense = |i: usize| if i % 2 == 0 { "grid-column: 2".into() } else { "grid-column: span 2".into() };
    grid("grid-template-columns: 10px 10px; grid-lanes-pack: dense", items(10_000, &dense));
    grid("grid-template-columns: repeat(200, 1px); grid-lanes-pack: dense", items(10_000, &|i| if i % 2 == 0 { "grid-column: 2".into() } else { "grid-column: span 99".into() }));
    grid("grid-template-columns: repeat(1000, 1px); grid-lanes-pack: dense", items(20_000, &|_| "grid-column: span 501".into()));
    // たくさんの grid で、調べる量が積み重ならない
    let many = |css: &str, n: usize, items: String| {
        let started = std::time::Instant::now();
        lay(&format!("<div class=g>{items}</div>").repeat(n), &format!(".g {{ display: grid-lanes; {css} }} i {{ height: 4px }}"));
        eprintln!("{n} * {css}: {:?}", started.elapsed());
    };
    many("grid-template-columns: repeat(1000, auto)", 1_000, items(8, &|i| format!("grid-column: span {}", 496 + i)));
    many("grid-template-columns: repeat(1000, 1px); grid-lanes-pack: dense", 100, items(130, &|_| "grid-column: span 501".into()));
    many("grid-template-rows: repeat(1000, 1px); width: min-content; grid-lanes-pack: dense", 50, items(130, &|_| "grid-row: span 501".into()));
    // 使いきったあとに、延べ数の大きい親の行を決める
    let subs = format!("<div class=s>{}</div>", items(1000, &|i| format!("grid-row: span {}", i + 1))).repeat(40);
    let started = std::time::Instant::now();
    lay(&format!("<div id=g>{subs}</div>"), "#g { display: grid; grid-template-rows: repeat(1000, auto) } .s { display: grid-lanes; grid-row: 1 / span 1000; grid-template-rows: subgrid } i { height: 4px }");
    eprintln!("40 * subgrid: {:?}", started.elapsed());
    let sub = "<div style='display:grid-lanes;grid-row:1 / span 1000;grid-template-rows:subgrid'><i></i></div>".repeat(1000);
    lay(&format!("<div style='display:grid'>{sub}</div>"), "");
}

#[test]
fn many_vertical_boxes_beside_many_subgrids() {
    let html = "<p><b>x</b></p>".repeat(5_000) + &"<div class=g><div class=s><u>x</u></div></div>".repeat(5_000);
    lay(&html, "p { float: left } b { display: block; writing-mode: vertical-rl } .g { display: grid } .s { display: grid; grid-template-rows: subgrid }");
}

// 一覧で出す select は、見せる行の数で高さが決まる。size containment では contain-intrinsic-size が代わりになる
#[test]
fn listbox_size() {
    let place = |css: &str| rect(&lay("<select multiple><option>aa</select>", &format!("select {{ padding: 0; border: 0; font-size: 20px; background: red; {css} }}")), RED);
    assert_eq!(place("").h, 102);
    for display in ["block", "grid", "flex", "grid-lanes"] {
        assert_eq!(place(&format!("display: {display}; contain: size; contain-intrinsic-size: 55px 66px")), r(0, 0, 55, 66), "{display}");
        assert_eq!(place(&format!("display: {display}; contain: size; contain-intrinsic-size: 55px none")), r(0, 0, 55, 102), "{display}");
        assert!(place(&format!("display: {display}")).w < 100, "{display}");
    }
    assert_eq!(place("height: 30px").h, 30);
}

// 領域の間に続けて書いた [名前] は、行の終わりと次の行の始まりの名前になる。calc() の負の大きさは 0 になる
#[test]
fn grid_template_names_between_areas() {
    let place = |template: &str| rect(&lay("<div id=g><p></p></div>", &format!("#g {{ display: grid; width: 100px; grid-template: {template} }} p {{ margin: 0; background: red; grid-row: x; min-height: 3px }}")), RED);
    assert_eq!(place("[top] 'a' 30px [end] [x] 'b' 20px [bottom] / 50px"), r(0, 30, 50, 20));
    assert_eq!(place("[top] 'a' 30px [x-start] [q] 'b' 20px [x-end] / 50px"), r(0, 30, 50, 20));
    // 組が 3 つ続くか、領域に挟まれていなければ、宣言は無効
    for bad in ["'a' 30px [end] [x] [q] 'b' 20px / 50px", "[q] [x] 'a' 30px / 50px", "'a' 30px [x] [q] / 50px"] {
        assert_eq!(place(bad).w, 100, "{bad}");
    }
    assert_eq!(place("[q] 7px [x] calc(5px - 1em) [end] 9px / minmax(calc(1px - 1em), 40px)").w, 40);
}

// 変換した祖先から外れるトップレイヤーの箱と、親からはみ出した箱にも当たる
#[test]
fn hits_outside_ancestors() {
    let html = "<div id=t><section><dialog open></dialog></section></div><p><b></b></p>";
    let css = "body { margin: 0 } #t { transform: translate(300px, 300px); width: 50px; height: 50px }
        dialog { position: absolute; left: 10px; top: 10px; width: 100px; height: 100px; margin: 0; padding: 0; border: 0 }
        p { position: absolute; left: 0; top: 200px; width: 10px; height: 10px; margin: 0 } b { position: absolute; left: 150px; top: 0; width: 20px; height: 20px }";
    let mut doc = engine::parse(html.as_bytes());
    let find = |doc: &engine::Document, name| doc.descendants(doc.root()).find(|&n| doc.is_html(n, name)).unwrap();
    let (dialog, b) = (find(&doc, engine::names::DIALOG), find(&doc, engine::names::B));
    doc.set_top_layer(&[dialog]);
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    let styles = sheets.compute(&doc, &Env { width: 800, height: 600, ..Env::default() }, &States::default());
    let mut l = Layouter::new();
    l.layout(&doc, &styles, Viewport { width: 800, height: 600, scale: 64 }, &mut Fixed);
    assert_eq!(l.element_at(&doc, &styles, 50, 50), Some(dialog));
    assert_eq!(l.element_at(&doc, &styles, 160, 210), Some(b));
}
