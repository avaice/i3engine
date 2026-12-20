// 入口から描いて、画素の色で確かめる

const BLACK: u32 = 0xFF00_0000;
const RED: u32 = 0xFFFF_0000;
const LIME: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;
const NONE: u32 = 0;

fn wrap(body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 20 20">{body}</svg>"##
    )
}

// 20x20 に描いて、(x, y) の画素を返す
fn pixel(body: &str, x: usize, y: usize) -> u32 {
    let pixels = svg::render(wrap(body).as_bytes(), 20, 20, 0xFF12_3456).expect("render");
    assert_eq!(pixels.len(), 400);
    pixels[y * 20 + x]
}

fn near(a: u32, b: u32) -> bool {
    (0..4).all(|i| ((a >> (i * 8)) as u8).abs_diff((b >> (i * 8)) as u8) <= 3)
}

#[test]
fn detects() {
    assert!(svg::is_svg(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
    assert!(svg::is_svg(
        b"\xEF\xBB\xBF \n<?xml version=\"1.0\"?>\n<!-- a > b -->\n<!DOCTYPE svg [<!ENTITY a '>'>]>\n<svg>"
    ));
    assert!(svg::is_svg(b"<svg:svg xmlns:svg='http://www.w3.org/2000/svg'>"));
    assert!(svg::is_svg(b"<svg"));
    for other in
        [&b"<html><svg/></html>"[..], b"<svgx>", b"\x89PNG\r\n", b"", b"<?xml version='1.0'?>", b"<!-- <svg>", b"svg"]
    {
        assert!(!svg::is_svg(other), "{other:?}");
    }
}

#[test]
fn sizes() {
    let size = |attrs: &str| svg::size(format!("<svg {attrs}/>").as_bytes());
    assert_eq!(size("width='24' height='12'"), Some((24, 12)));
    assert_eq!(size("width='1in' height='2em' viewBox='0 0 5 5'"), Some((96, 32)));
    assert_eq!(size("viewBox='0 0 40 30'"), Some((40, 30)));
    assert_eq!(size("width='80' viewBox='0 0 40 30'"), Some((80, 60)));
    assert_eq!(size("height='60' viewBox='0 0 40 30'"), Some((80, 60)));
    assert_eq!(size("width='100%' height='100%' viewBox='0 0 40 30'"), Some((40, 30)));
    assert_eq!(size(""), Some((300, 150)));
    assert_eq!(size("width='50'"), Some((50, 150)));
    assert_eq!(size("width='1e30' height='-5'"), Some((65536, 150)));
    assert_eq!(size("width='0.2' height='10.5'"), Some((1, 11)));
    assert_eq!(svg::size(b"<html/>"), None);
    assert_eq!(svg::size(b"not xml"), None);
}

#[test]
fn output_limits() {
    let image = wrap("<rect width='20' height='20'/>");
    assert!(svg::render(image.as_bytes(), 0, 10, 0).is_none());
    assert!(svg::render(image.as_bytes(), 10, 0, 0).is_none());
    assert!(svg::render(image.as_bytes(), 1 << 16, 1 << 16, 0).is_none());
    assert!(svg::render(image.as_bytes(), u32::MAX, u32::MAX, 0).is_none());
    assert!(svg::render(b"<g/>", 10, 10, 0).is_none());
    assert_eq!(svg::render(image.as_bytes(), 3, 5, 0).map(|pixels| pixels.len()), Some(15));
}

#[test]
fn fills_and_colors() {
    assert_eq!(pixel("<rect width='20' height='20'/>", 10, 10), BLACK);
    assert_eq!(pixel("<rect width='20' height='20' fill='#f00'/>", 10, 10), RED);
    assert_eq!(pixel("<rect width='20' height='20' fill='none'/>", 10, 10), NONE);
    assert_eq!(pixel("<rect width='20' height='20' fill='currentColor'/>", 10, 10), 0xFF12_3456);
    assert_eq!(pixel("<g color='blue'><rect width='20' height='20' fill='currentColor'/></g>", 10, 10), BLUE);
    assert_eq!(pixel("<rect width='20' height='20' fill='url(#nothing) lime'/>", 10, 10), LIME);
    assert_eq!(pixel("<rect width='20' height='20' fill='url(#nothing)'/>", 10, 10), NONE);
    // 乗算済みでない色で返る
    assert!(near(pixel("<rect width='20' height='20' fill='red' fill-opacity='.5'/>", 10, 10), 0x80FF_0000));
    assert!(near(pixel("<rect width='20' height='20' fill='rgba(0,0,255,.25)'/>", 10, 10), 0x4000_00FF));
    // 外は透明
    assert_eq!(pixel("<rect x='5' y='5' width='10' height='10' fill='red'/>", 2, 2), NONE);
}

#[test]
fn shapes() {
    assert_eq!(pixel("<circle cx='10' cy='10' r='5' fill='red'/>", 10, 10), RED);
    assert_eq!(pixel("<circle cx='10' cy='10' r='5' fill='red'/>", 4, 4), NONE);
    assert_eq!(pixel("<ellipse cx='10' cy='10' rx='9' ry='2' fill='red'/>", 2, 10), RED);
    assert_eq!(pixel("<ellipse cx='10' cy='10' rx='9' ry='2' fill='red'/>", 10, 5), NONE);
    assert_eq!(pixel("<rect width='20' height='20' rx='8' fill='red'/>", 0, 0), NONE); // 角は丸い
    assert_eq!(pixel("<rect width='20' height='20' rx='8' fill='red'/>", 10, 0), RED);
    assert_eq!(pixel("<line x1='0' y1='10' x2='20' y2='10' stroke='red' stroke-width='4'/>", 10, 10), RED);
    assert_eq!(pixel("<line x1='0' y1='10' x2='20' y2='10' stroke-width='4'/>", 10, 10), NONE); // 線の色がない
    assert_eq!(pixel("<polygon points='0,0 20,0 20,20' fill='red'/>", 15, 5), RED);
    assert_eq!(pixel("<polygon points='0,0 20,0 20,20' fill='red'/>", 5, 15), NONE);
    assert_eq!(pixel("<polyline points='0,0 20,0 20,20' fill='red'/>", 15, 5), RED); // 塗りは閉じて塗る
    assert_eq!(pixel("<path d='M0 0H20V20H0Z M5 5V15H15V5Z' fill='red'/>", 10, 10), NONE); // 逆回りの穴
    assert_eq!(pixel("<path d='M0 0H20V20H0Z M5 5H15V15H5Z' fill='red'/>", 10, 10), RED);
    assert_eq!(pixel("<path d='M0 0H20V20H0Z M5 5H15V15H5Z' fill='red' fill-rule='evenodd'/>", 10, 10), NONE);
    assert_eq!(pixel("<rect width='50%' height='100%' fill='red'/>", 5, 10), RED);
    assert_eq!(pixel("<rect width='50%' height='100%' fill='red'/>", 15, 10), NONE);
}

#[test]
fn strokes() {
    let line = "<path d='M0 10H20' stroke='red' stroke-width='6'";
    assert_eq!(pixel(&format!("{line}/>"), 10, 8), RED);
    assert_eq!(pixel(&format!("{line}/>"), 10, 5), NONE);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='5'/>"), 2, 10), RED);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='5'/>"), 7, 10), NONE);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='5' stroke-dashoffset='5'/>"), 2, 10), NONE);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='none'/>"), 7, 10), RED);
    // pathLength は全長を 1 として測る
    assert_eq!(pixel(&format!("{line} stroke-dasharray='.5' pathLength='1'/>"), 2, 10), RED);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='.5' pathLength='1'/>"), 17, 10), NONE);
    assert_eq!(pixel(&format!("{line} stroke-dasharray='5 -1'/>"), 7, 10), RED); // 負の値は実線
    // 線の端
    let short = "<path d='M5 10H15' stroke='red' stroke-width='6'";
    assert_eq!(pixel(&format!("{short}/>"), 3, 10), NONE);
    assert_eq!(pixel(&format!("{short} stroke-linecap='square'/>"), 3, 10), RED);
    assert_eq!(pixel(&format!("{short} stroke-linecap='round'/>"), 3, 10), RED);
    assert_eq!(pixel(&format!("{short} stroke-linecap='square'/>"), 2, 7), RED);
    assert!(pixel(&format!("{short} stroke-linecap='round'/>"), 2, 7) >> 24 < 0x40); // 角は丸く欠ける
    // 塗りの上に線
    let both = "<rect x='4' y='4' width='12' height='12' fill='lime' stroke='blue' stroke-width='4'/>";
    assert_eq!((pixel(both, 10, 10), pixel(both, 4, 10), pixel(both, 1, 10)), (LIME, BLUE, NONE));
}

#[test]
fn transforms_and_view_box() {
    let square = "<rect width='5' height='5' fill='red'";
    assert_eq!(pixel(&format!("{square} transform='translate(10 10)'/>"), 12, 12), RED);
    assert_eq!(pixel(&format!("{square} transform='translate(10 10)'/>"), 2, 2), NONE);
    assert_eq!(pixel(&format!("<g transform='scale(2)'>{square} transform='translate(5 0)'/></g>"), 15, 5), RED);
    assert_eq!(pixel(&format!("{square} style='transform: translate(10px, 10px)'/>"), 12, 12), RED);
    assert_eq!(pixel(&format!("{square} transform='scale(0)'/>"), 0, 0), NONE);
    assert_eq!(pixel(&format!("{square} transform='bogus'/>"), 2, 2), RED);

    // 出力の縦横比が違うとき: 既定は中央に合わせる
    let image =
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10' fill='red'/></svg>";
    let pixels = svg::render(image.as_bytes(), 40, 20, 0).unwrap();
    assert_eq!((pixels[10 * 40 + 5], pixels[10 * 40 + 20], pixels[10 * 40 + 35]), (NONE, RED, NONE));
    let stretched = image.replace("viewBox", "preserveAspectRatio='none' viewBox");
    assert_eq!(svg::render(stretched.as_bytes(), 40, 20, 0).unwrap()[10 * 40 + 5], RED);
    let left = image.replace("viewBox", "preserveAspectRatio='xMinYMid' viewBox");
    assert_eq!(svg::render(left.as_bytes(), 40, 20, 0).unwrap()[10 * 40 + 5], RED);
    // viewBox がなければ width と height を viewBox の代わりにする
    let sized = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect x='5' width='5' height='10' fill='red'/></svg>";
    let pixels = svg::render(sized.as_bytes(), 40, 40, 0).unwrap();
    assert_eq!((pixels[20 * 40 + 10], pixels[20 * 40 + 30]), (NONE, RED));
    // どちらもなければ等倍
    let bare = "<svg xmlns='http://www.w3.org/2000/svg'><rect x='5' width='5' height='10' fill='red'/></svg>";
    let pixels = svg::render(bare.as_bytes(), 40, 40, 0).unwrap();
    assert_eq!((pixels[5 * 40 + 7], pixels[20 * 40 + 30]), (RED, NONE));
}

#[test]
fn groups_and_opacity() {
    assert_eq!(pixel("<g fill='red'><g><rect width='20' height='20'/></g></g>", 10, 10), RED);
    assert_eq!(pixel("<g display='none'><rect width='20' height='20'/></g>", 10, 10), NONE);
    assert_eq!(pixel("<g visibility='hidden'><rect width='20' height='20'/></g>", 10, 10), NONE);
    assert_eq!(
        pixel("<g visibility='hidden'><rect width='20' height='20' visibility='visible' fill='red'/></g>", 10, 10),
        RED
    );
    assert_eq!(pixel("<g opacity='0'><rect width='20' height='20'/></g>", 10, 10), NONE);
    // グループの不透明度は、重なった結果に掛かる（下の赤が透けない）
    let over =
        "<g opacity='.5'><rect width='20' height='20' fill='red'/><rect width='20' height='20' fill='blue'/></g>";
    assert!(near(pixel(over, 10, 10), 0x8000_00FF), "{:08x}", pixel(over, 10, 10));
    // 下地の上に重ねる
    let on = "<rect width='20' height='20' fill='red'/><g opacity='.5'><rect width='20' height='20' fill='blue'/></g>";
    assert!(near(pixel(on, 10, 10), 0xFF7F_0080), "{:08x}", pixel(on, 10, 10));
    // 塗りと線のある図形の opacity も同じ
    let shape = "<rect x='5' y='5' width='10' height='10' fill='red' stroke='blue' stroke-width='4' opacity='.5'/>";
    assert!(near(pixel(shape, 5, 10), 0x8000_00FF), "{:08x}", pixel(shape, 5, 10));
    assert_eq!(
        pixel(
            "<switch><foreignObject/><g requiredExtensions='x'><rect width='20' height='20'/></g><rect width='20' height='20' fill='red'/><rect width='20' height='20' fill='blue'/></switch>",
            10,
            10
        ),
        RED
    );
}

#[test]
fn styles() {
    let rect = "<rect class='a' id='b' width='20' height='20' fill='red'";
    assert_eq!(pixel(&format!("<style>.a{{fill:lime}}</style>{rect}/>"), 10, 10), LIME);
    assert_eq!(pixel(&format!("<style><![CDATA[ #b {{ fill: blue }} ]]></style>{rect}/>"), 10, 10), BLUE);
    assert_eq!(pixel(&format!("<style>.a{{fill:lime}}</style>{rect} style='fill:blue'/>"), 10, 10), BLUE);
    assert_eq!(pixel(&format!("{rect}/><style>rect{{fill:blue}}</style>"), 10, 10), BLUE); // 後ろにあっても効く
    assert_eq!(pixel(&format!("<defs><style>g &gt; .a{{fill:lime}}</style></defs><g>{rect}/></g>"), 10, 10), LIME);
}

#[test]
fn uses() {
    let defs = "<defs><rect id='r' width='5' height='5'/><symbol id='s' viewBox='0 0 2 2'><rect width='2' height='2'/></symbol>\
                <g id='g' fill='blue'><rect width='5' height='5'/></g></defs>";
    let at = |body: &str, x, y| pixel(&format!("{defs}{body}"), x, y);
    assert_eq!(at("<use href='#r' x='10' y='10' fill='red'/>", 12, 12), RED); // use から継承する
    assert_eq!(at("<use xlink:href='#r' x='10' y='10' fill='red'/>", 12, 12), RED);
    assert_eq!(at("<use href='#r' x='10' y='10' fill='red'/>", 2, 2), NONE); // defs の中は描かない
    assert_eq!(at("<use href='#g' fill='red' transform='translate(10)'/>", 12, 2), BLUE); // 先の指定が勝つ
    assert_eq!(at("<use href='#s' x='10' y='10' width='10' height='10' fill='red'/>", 18, 18), RED);
    assert_eq!(at("<use href='#s' x='10' y='10' width='10' height='10' fill='red'/>", 8, 8), NONE);
    assert_eq!(at("<use href='#nothing'/><use href='other.svg#r'/><use/>", 2, 2), NONE);
    // symbol と入れ子の svg は枠の外を描かない
    let clipped =
        "<svg x='5' y='5' width='10' height='10'><rect x='-5' y='-5' width='30' height='30' fill='red'/></svg>";
    assert_eq!((pixel(clipped, 10, 10), pixel(clipped, 2, 10), pixel(clipped, 17, 10)), (RED, NONE, NONE));
    let visible = clipped.replace("<svg ", "<svg overflow='visible' ");
    assert_eq!(pixel(&visible, 17, 10), RED);
    let nested =
        "<svg x='10' y='10' width='10' height='10' viewBox='0 0 1 1'><rect width='1' height='1' fill='red'/></svg>";
    assert_eq!((pixel(nested, 15, 15), pixel(nested, 5, 5)), (RED, NONE));
}

#[test]
fn gradients() {
    let linear = "<linearGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>\
                  <rect width='20' height='20' fill='url(#g)'/>";
    assert!(near(pixel(linear, 0, 10), 0xFFF9_0006), "{:08x}", pixel(linear, 0, 10));
    assert!(near(pixel(linear, 19, 10), 0xFF06_00F9), "{:08x}", pixel(linear, 19, 10));
    // href で stop を借りる。座標は自分のもの
    let vertical = "<linearGradient id='base'><stop offset='0' stop-color='red'/><stop offset='100%' style='stop-color:blue'/></linearGradient>\
                    <linearGradient id='g' xlink:href='#base' x2='0' y2='1'/><rect width='20' height='20' fill='url(#g)'/>";
    assert!(near(pixel(vertical, 0, 19), 0xFF06_00F9), "{:08x}", pixel(vertical, 0, 19));
    assert!(near(pixel(vertical, 19, 0), 0xFFF9_0006), "{:08x}", pixel(vertical, 19, 0));
    // userSpaceOnUse と gradientTransform
    let user = "<linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' x2='5' gradientTransform='translate(10)'>\
                <stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient><rect width='20' height='20' fill='url(#g)'/>";
    assert_eq!((pixel(user, 5, 5), pixel(user, 18, 5)), (RED, BLUE));
    let radial = "<radialGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue' stop-opacity='0'/></radialGradient>\
                  <rect width='20' height='20' fill='url(#g)'/>";
    // 色は乗算する前の値で混ぜる: 中心から 7% の所は、赤 93%・青 7%・不透明度 93%
    assert!(near(pixel(radial, 10, 10), 0xEDED_0012), "{:08x}", pixel(radial, 10, 10));
    assert_eq!(pixel(radial, 0, 0) >> 24, 0);
    // stop が 1 つなら単色、なければ塗らない
    let single = "<linearGradient id='g'><stop stop-color='lime'/></linearGradient><rect width='20' height='20' fill='url(#g)'/>";
    assert_eq!(pixel(single, 10, 10), LIME);
    assert_eq!(pixel("<linearGradient id='g'/><rect width='20' height='20' fill='url(#g)'/>", 10, 10), NONE);
    // 繰り返しと折り返し: 幅 5 のグラデーションを 20 に敷く
    let spread = |mode: &str| {
        format!(
            "<linearGradient id='g' gradientUnits='userSpaceOnUse' x2='5' spreadMethod='{mode}'><stop stop-color='red'/>\
             <stop offset='1' stop-color='blue'/></linearGradient><rect width='20' height='20' fill='url(#g)'/>"
        )
    };
    let red_part = |body: &str, x| (pixel(body, x, 10) >> 16) & 0xFF;
    assert!(red_part(&spread("pad"), 12) < 8);
    assert!(red_part(&spread("repeat"), 5) > 200 && red_part(&spread("repeat"), 9) < 60);
    assert!(red_part(&spread("reflect"), 5) < 60 && red_part(&spread("reflect"), 9) > 200);
    // 同じ位置に stop が 2 つあれば、そこで色が切り替わる
    let hard = "<linearGradient id='g'><stop offset='.5' stop-color='red'/><stop offset='.5' stop-color='blue'/></linearGradient>\
                <rect width='20' height='20' fill='url(#g)'/>";
    assert_eq!((pixel(hard, 8, 10), pixel(hard, 11, 10)), (RED, BLUE));
    // 焦点が中心からずれた放射
    let focal = "<radialGradient id='g' fx='.2'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></radialGradient>\
                 <rect width='20' height='20' fill='url(#g)'/>";
    assert!(red_part(focal, 4) > 200 && red_part(focal, 18) < 60);
    // グループの不透明度と切り抜きの中でも同じ
    let clipped = format!(
        "<clipPath id='c'><rect width='10' height='20'/></clipPath><g clip-path='url(#c)' opacity='.5'>{linear}</g>"
    );
    assert!(near(pixel(&clipped, 0, 10), 0x80F9_0006), "{:08x}", pixel(&clipped, 0, 10));
    assert_eq!(pixel(&clipped, 15, 10), NONE);
    let direct = linear
        .replace("<rect ", "<clipPath id='c'><rect width='10' height='20'/></clipPath><rect clip-path='url(#c)' ");
    assert!(near(pixel(&direct, 0, 10), 0xFFF9_0006) && pixel(&direct, 15, 10) == NONE);
    // 線にも使える
    let framed = linear.replace("fill='url(#g)'", "fill='none' stroke='url(#g)' stroke-width='6'");
    assert!(near(pixel(&framed, 1, 10), 0xFFEC_0013), "{:08x}", pixel(&framed, 1, 10));
    assert_eq!(pixel(&framed, 10, 10), NONE);
    let stroke = format!(
        "{}<path d='M0 10H20' stroke='url(#g)' stroke-width='4' fill='none'/>",
        &linear[..linear.find("<rect").unwrap()]
    );
    assert_eq!(pixel(&stroke, 10, 10), NONE); // 高さ 0 の外接矩形では描けない
}

#[test]
fn clips_and_masks() {
    let clip = "<clipPath id='c'><circle cx='10' cy='10' r='5'/></clipPath>";
    let body = format!("{clip}<rect width='20' height='20' fill='red' clip-path='url(#c)'/>");
    assert_eq!((pixel(&body, 10, 10), pixel(&body, 2, 2)), (RED, NONE));
    let group = format!("{clip}<g clip-path='url(#c)'><rect width='20' height='20' fill='red'/></g>");
    assert_eq!((pixel(&group, 10, 10), pixel(&group, 2, 2)), (RED, NONE));
    let bbox = "<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='.5' height='1'/></clipPath>\
                <rect x='4' y='4' width='12' height='12' fill='red' clip-path='url(#c)'/>";
    assert_eq!((pixel(bbox, 6, 10), pixel(bbox, 13, 10)), (RED, NONE));
    let empty = "<clipPath id='c'/><rect width='20' height='20' fill='red' clip-path='url(#c)'/>";
    assert_eq!(pixel(empty, 10, 10), NONE);
    assert_eq!(pixel("<rect width='20' height='20' fill='red' clip-path='url(#nothing)'/>", 10, 10), RED);

    // マスクは明るさで決まる: 白は通し、黒は通さない
    let mask = "<mask id='m'><rect width='10' height='20' fill='white'/><rect x='10' width='10' height='20' fill='black'/></mask>\
                <rect width='20' height='20' fill='red' mask='url(#m)'/>";
    assert_eq!((pixel(mask, 5, 10), pixel(mask, 15, 10)), (RED, NONE));
    let alpha = "<mask id='m' style='mask-type:alpha'><rect width='10' height='20' fill='black'/></mask>\
                 <g mask='url(#m)'><rect width='20' height='20' fill='red'/></g>";
    assert_eq!((pixel(alpha, 5, 10), pixel(alpha, 15, 10)), (RED, NONE));
}

#[test]
fn counts_skipped() {
    let body = "<text>a<tspan>b</tspan></text><image href='a.png'/><rect width='5' height='5' filter='blur(2px)'/>\
                <rect fill='url(#p)' width='5' height='5'/><pattern id='p'/><animate/><script/><foreignObject/><bogus/>\
                <path d='M0 0L5 5' marker-end='url(#m)'/><use href='#gone'/><style>a:hover{}</style>";
    let image = wrap(body);
    let (_, skipped) = svg::Svg::parse(image.as_bytes()).unwrap().render(20, 20, 0).unwrap();
    let expect = svg::Skipped {
        text: 1,
        image: 1,
        filter: 1,
        marker: 1,
        animation: 1,
        script: 1,
        foreign_object: 1,
        unknown: 1,
        css: 1,
        reference: 1,
        ..Default::default()
    };
    assert_eq!(skipped, expect);
    assert_eq!(skipped.total(), 10);
    let (_, clean) =
        svg::Svg::parse(wrap("<rect width='5' height='5'/>").as_bytes()).unwrap().render(20, 20, 0).unwrap();
    assert_eq!(clean.total(), 0);
}
