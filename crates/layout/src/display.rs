//! 表示リスト: レイアウトの結果を、描く順に並べたもの。描く側（paint）との約束ごとなので、形を変えるときは両方を直す
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::Blend;

/// 字の起こし方。字の並ぶ向き（FontSpec::turn）が縦のとき、どの字を画面の向きに立てるか
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Glyphs {
    /// 立てない（横書きと、横倒し）
    #[default]
    Along,
    /// 漢字やかなだけ
    Mixed,
    /// 全部
    Upright,
    /// 並びの全部を 1em の枠の中に横に並べる（縦中横）。入りきらなければ幅を縮める
    Combined,
}

/// 字の指定。px は画素数（HiDPI の倍率を掛けた後）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FontSpec {
    pub mono: bool,
    pub bold: bool,
    pub italic: bool,
    pub px: u16,
    /// font-weight（1〜1000）
    pub weight: u16,
    /// Measure::family が返した、font-family の番号。0 は組み込みのフォントだけ
    pub family: u16,
    /// Measure::variation が返した、font-variation-settings の番号。0 は指定なし
    pub vary: u16,
    /// Measure::variation が返した、OpenType の機能の指定（名前, 値）の番号。0 は指定なし
    pub features: u16,
    /// font-synthesis。1: 太字を合成してよい、2: 斜体を合成してよい
    pub synth: u8,
    /// letter-spacing と word-spacing（1/64 px。字の送り幅に足す）
    pub letter: i16,
    pub word: i16,
    /// 字の並ぶ向き（右から、90 度時計回りが何回か）
    pub turn: u8,
    pub glyphs: Glyphs,
}

impl FontSpec {
    /// 字 c の後ろに足す間
    pub fn spacing(&self, c: char) -> i32 {
        self.letter as i32 + if matches!(c, ' ' | '\u{a0}') { self.word as i32 } else { 0 }
    }
}

/// 行の寸法（1/64 px）
#[derive(Clone, Copy, Debug)]
pub struct FontMetrics {
    pub ascent: i32,   // 基線から上
    pub descent: i32,  // 基線から下
    pub line_gap: i32, // 行と行の間に足す分
}

/// 画像そのものの大きさの手がかり（px）。None は決まっていない（SVG の auto）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Intrinsic {
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// 縦横の比 (幅, 高さ)。どちらも正
    pub ratio: Option<(u32, u32)>,
}

/// 字幅を測る口。アプリが font クレートで用意する
pub trait Measure {
    /// font-family の名前の並び（ジェネリックより前の、名前つきのもの）を、FontSpec::family に入れる番号にする。
    /// 同じ並びには同じ番号を返す。0 は「組み込みのフォントだけ」
    fn family(&mut self, _names: &[&str]) -> u16 {
        0
    }
    /// font-variation-settings の (軸の名前, 16.16 の値) の並びを、FontSpec::vary に入れる番号にする。
    /// 機能の指定（FontSpec::features）にも使う
    fn variation(&mut self, _axes: &[(u32, i32)]) -> u16 {
        0
    }
    fn metrics(&mut self, font: FontSpec) -> FontMetrics;
    /// 小文字 x と大文字 H の高さ（1/64 px。分からなければ 0）
    fn heights(&mut self, _font: FontSpec) -> (i32, i32) {
        (0, 0)
    }
    /// 字の送り幅（1/64 px）
    fn advance(&mut self, font: FontSpec, c: char) -> i32;
    /// 文字列の幅（1/64 px）
    fn width(&mut self, font: FontSpec, text: &str) -> i32 {
        text.chars().fold(0, |w: i32, c| w.saturating_add(self.advance(font, c)))
    }
    /// 合字やカーニングで、続けた字の幅が送り幅の合計と違うことのあるフォントか
    fn shapes(&mut self, _font: FontSpec) -> bool {
        false
    }
    /// advance を呼び終えた字の並びの幅（1/64 px）
    fn run(&mut self, font: FontSpec, text: &str) -> i32 {
        self.width(font, text)
    }
    /// 字ごとの、text の先頭から字の終わりまでの幅（1/64 px）
    fn stops(&mut self, font: FontSpec, text: &str) -> Vec<i32> {
        if font.glyphs == Glyphs::Combined {
            // 並びの全体で 1 字
            return text.chars().map(|_| font.px as i32 * 64).collect();
        }
        if text.len() <= 1024 && self.shapes(font) {
            return text.char_indices().map(|(i, c)| self.width(font, &text[..i + c.len_utf8()])).collect();
        }
        let mut pen = 0;
        text.chars()
            .map(|c| {
                pen += self.advance(font, c);
                pen
            })
            .collect()
    }
    /// 画像そのものの (幅, 高さ)。src は書かれていたまま。まだ読めていなければ None
    fn image_size(&mut self, _src: &str) -> Option<(u32, u32)> {
        None
    }
    /// 画像そのものの大きさの手がかり。読めていなければ None。ラスタ画像は image_size から
    fn image_intrinsic(&mut self, src: &str) -> Option<Intrinsic> {
        let (w, h) = self.image_size(src)?;
        Some(Intrinsic { width: Some(w), height: Some(h), ratio: (w > 0 && h > 0).then_some((w, h)) })
    }
    /// image_intrinsic と同じ。まだ読めていなくても、分かるなら答えてよい（読めなければ何も描かない所で使う）
    fn image_hint(&mut self, src: &str) -> Option<Intrinsic> {
        self.image_intrinsic(src)
    }
    /// 標準のフォントからではなく、指定したフォント自身（Web フォントなど）が字を持つか
    fn own_glyph(&mut self, _spec: FontSpec, _c: char) -> bool {
        true
    }
}

/// 画面の大きさ。width と height は画素数、scale は CSS の 1px が何画素か（1/64 単位。1.5 倍なら 96）
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub width: i32,
    pub height: i32,
    pub scale: i32,
}

/// 長方形。ページの左上からの画素
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// 入力欄の行の置き方（画素）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FieldPlace {
    /// 最初の行の字の上の端。rect の上から
    pub top: i16,
    /// 字の上の端から基線まで
    pub ascent: u16,
    /// 字の上の端から下の端まで
    pub height: u16,
    /// 行の間隔（1/16 px）
    pub pitch: u16,
}

/// 描くもの。色は 0xAARRGGBB（AA = 255 で不透明）
#[derive(Clone, Copy, Debug)]
pub enum Item {
    /// 塗りつぶし（背景、枠線、下線、横線）
    Rect { rect: Rect, color: u32 },
    /// 下線と上線。すぐ後ろに続く Text の字に掛かる所は描かない。all でなければ、CJK の字は避けない
    Underline { rect: Rect, color: u32, all: bool },
    /// 文字。x は左端、y は基線。中身は DisplayList::text の start から len byte
    Text { x: i32, y: i32, font: FontSpec, color: u32, start: u32, len: u32 },
    /// 字の影。Text と同じ字を color で描いて、blur（1/16 px）だけぼかす。Entry の top / bottom は、ぼかしを含めた描く範囲
    TextShadow { x: i32, y: i32, font: FontSpec, color: u32, start: u32, len: u32, blur: u32 },
    /// 画像。DisplayList::images の image 番目を、rect の大きさに伸び縮みさせて描く（まだ読めていなければ何も描かない）
    /// pixelated は拡大を補間せずに最も近い画素で行う（image-rendering: pixelated・crisp-edges）
    Image { rect: Rect, image: u32, pixelated: bool },
    /// 描画には使わない。画像を読む範囲と、並べ直しに実寸が必要なことを伝える
    ImageSize { image: u32 },
    /// 描画には使わない。入力欄（input・textarea。node）の字の入る範囲 rect。値を描いていれば、続く Text から PopClip までがその字。
    /// place は、字の行の位置（scroll_offset を引く前）。color はカーソルの色
    Field { rect: Rect, node: u32, color: u32, place: FieldPlace },
    /// マスク。DisplayList::images の image 番目を rect の大きさに伸び縮みさせて、その不透明な所だけを color で塗る
    /// （アイコンを文字の色で出す書き方: background-color と mask-image の組）。まだ読めていなければ何も描かない
    Mask { rect: Rect, image: u32, color: u32 },
    /// グラデーション。DisplayList::gradients の gradient 番目を rect に描く（座標は rect の左上から）
    Gradient { rect: Rect, gradient: u32 },
    /// 次の項目（Image・Mask・Gradient のどれか）を、step（1/64 px）ずつずらして横と縦に count 個並べて、rect の中にだけ描く
    Repeat { rect: Rect, step: [i32; 2], count: [u32; 2] },
    /// これ以降は rect の中にだけ描く（PopClip まで）
    PushClip { rect: Rect },
    PopClip,
    /// 角丸の塗りつぶし。DisplayList::shapes の shape 番目の半径で rect の角を丸める
    /// thumb はスクロールバーのつまみ（スクロールする箱の中身より後に描く）
    RRect { rect: Rect, color: u32, shape: u32, thumb: bool },
    /// 箱の影。rect が影を作る箱（外側の影なら枠の外側、内側の影なら余白の外側）。DisplayList::shadows の shadow 番目。
    /// Entry の top / bottom は、ぼかしやずれを含めた描く範囲
    BoxShadow { rect: Rect, shadow: u32 },
    /// 枠線。rect が枠の外側。shape の radii（外側）・width・color・style（上右下左）から、外側と内側の角丸の間を塗る
    /// over は outline（積み重ね文脈の最後に描く）
    RBorder { rect: Rect, shape: u32, over: bool },
    /// background-clip: text。ここから対の PopClip までを背景として描き、描いた背景を、PopClip の直前の n 個の Text の文字の形にだけ残す
    /// （その Text は色が透明で、それ自体は描かない。背景を切る形としてだけ使う）。rect は背景を描く範囲
    PushText { rect: Rect, n: u32 },
    /// PushClip の角丸版（PopClip で終わる）。shape の radii で角を丸めた中にだけ描く
    PushRound { rect: Rect, shape: u32 },
    /// backdrop-filter。下に描いたものに、DisplayList::filters の (始まり, 数) を掛けて描き直す。shape は角丸（なければ NONE）
    Backdrop { rect: Rect, shape: u32, filter: (u32, u32) },
    /// 後ろから PopClip までを 1 つの絵として、不透明度 alpha（0〜255）で重ねる（opacity）。rect は中身が描く範囲
    /// transform は DisplayList::transforms の番号（なければ NONE）。あれば、絵を変換して重ねる
    PushOpacity { rect: Rect, alpha: u32, transform: u32 },
    /// PushOpacity の直後に置く。その組の絵を、切り抜く形（DisplayList::text の start から len byte の SVG のパス。座標は rect の左上から。
    /// len が 0 なら切り抜かない。even は偶奇規則）と、後ろの layers 個（MaskLayer の並び。奥の層から）で切り抜く。
    /// パスが「*倍率 x y*」で始まれば、残りのパスを倍率だけ広げて (x, y) へ動かす
    Masked { rect: Rect, start: u32, len: u32, even: bool, layers: u32 },
    /// マスクの 1 層。後ろの len 個を描いた濃さを、奥の層と op（0 足す 1 引く 2 重なり 3 重なり以外）で合わせる
    MaskLayer { len: u32, op: u8 },
    /// 並べている間だけの印（結果には残らない）。積み重ね文脈を作る箱（z-index が整数の positioned、opacity < 1 など）の始まり。
    /// 後ろ len 個がその箱の全部。late は、親の並べ終わりに置いた箱（absolute / fixed）
    Layer { len: u32, z: i32, node: u32, late: bool },
    /// 並べている間だけの印（結果には残らない）。z-index: auto の positioned の箱。後ろ len 個がその箱の全部
    Pos { len: u32, node: u32, late: bool },
    /// 並べている間だけの印（結果には残らない）。回り込み（inline が偽）か、行内の中身（行の文字・行内の箱）の 1 つぶん。
    /// 後ろ len 個がその全部。同じ文脈の中で、ブロックの背景のあとに、回り込み、行内の順に描く
    Part { len: u32, inline: bool },
    /// 並べている間だけの印（結果には残らない）。Layer の背景と枠線の終わり（z が負の子はここへ入る）
    Body,
}

/// filter の 1 段。長さは画素
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter {
    /// 色の行列（行ごとに r g b a と、足す量。0〜1 の、乗算していない色に掛ける）
    Color([f32; 20]),
    /// ぼかしの標準偏差（1/16 px）
    Blur(u32),
    Shadow { dx: i32, dy: i32, blur: u32, color: u32 },
    /// 文書の <filter>。DisplayList::text の start..start+len に「id、改行、SVG の文章」。bbox は絵の左上からの画素（x, y, 幅, 高さ）、k は CSS の 1px の画素数
    Reference { start: u32, len: u32, bbox: [f32; 4], k: f32 },
}

/// PushOpacity の変換。m は rect の左上を原点にした座標を写す 4x4 の行列（列ごと。CSS の matrix3d と同じ並び）。
/// persp は中身（子の変換）にかける遠近 (d, 消失点 x, y)（rect の左上から、画素。d = 0 は遠近なし）。
/// bounds は写した後の外接矩形（rect の左上から）
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub m: [f32; 16],
    pub persp: [f32; 3],
    /// transform-style: preserve-3d（子の変換を、この変換とつなげて 1 つの空間にする）
    pub preserve: bool,
    /// backface-visibility: hidden
    pub hidden_back: bool,
    /// 親の要素の遠近を受ける（遠近は子にだけ掛かる）
    pub in_persp: bool,
    /// 親の要素が preserve で、その空間に入る
    pub in_space: bool,
    /// DisplayList::filters の (始まり, 数)。絵に順に掛けてから変換する
    pub filter: (u32, u32),
    /// 下の絵との混ぜ方
    pub blend: Blend,
    /// 中に下の絵と混ぜる組がある（外の絵から切り離して描く）
    pub isolate: bool,
    pub bounds: [i32; 4],
}

/// グラデーションの形。長さは 1/64 画素で、Item::Gradient の rect の左上から
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GradientShape {
    /// 始点 (x, y) から (x + dx, y + dy) までの線
    Linear { x: i32, y: i32, dx: i32, dy: i32 },
    /// 中心 (x, y)、半径 (rx, ry)。半径が 0 の軸は、点か線に縮んだ形
    Radial { x: i32, y: i32, rx: i32, ry: i32 },
    /// 中心 (x, y)、始まりの角度 from（1 周 = 65536。上から時計回り）
    Conic { x: i32, y: i32, from: i32 },
}

/// グラデーション。stops は (位置, 色 0xAARRGGBB)。位置は形の線（半径・1 周）を 65536 とした値で、小さい順。
/// 色は位置の間で、乗算済みの sRGB で補う。repeating なら最初と最後の停止点の間を繰り返す
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Gradient {
    pub shape: GradientShape,
    pub repeating: bool,
    pub stops: Vec<(i32, u32)>,
}

/// 半径の単位（1px = 16）
pub const RADIUS_UNIT: i32 = 16;

/// 角丸の形。角は左上・右上・右下・左下の順で、それぞれ (横, 縦) の半径（1/16 px）。
/// 枠線は上・右・下・左の太さ（1/16 px）と色（0xAARRGGBB）と種類
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Shape {
    pub radii: [u16; 8],
    pub width: [u16; 4],
    pub color: [u32; 4],
    pub style: [LineKind; 4],
    /// 上の枠線を描かない所（左端からの位置, 幅。1/16 px）。fieldset の legend の分
    pub gap: [u16; 2],
}

/// 枠線の種類
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LineKind {
    #[default]
    Solid,
    Dotted,
    Dashed,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

/// 影 1 つ。長さは 1/16 px
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct BoxShadow {
    /// 箱の角の半径（Shape::radii と同じ並び）
    pub radii: [u16; 8],
    /// 0xAARRGGBB
    pub color: u32,
    pub dx: i32,
    pub dy: i32,
    pub blur: u32,
    pub spread: i32,
    pub inset: bool,
}

/// 描くもの1つと、それが占める縦の範囲（見えている所だけ描くのに使う）
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub top: i32,
    pub bottom: i32,
    pub item: Item,
}

/// リンク。rects は、そのリンクの文字が占める場所（行をまたぐと複数）
#[derive(Clone, Debug)]
pub struct Link {
    /// リンクの要素。入力欄やボタンでは href が空
    pub node: u32,
    pub href: String,
    pub rects: Vec<Rect>,
}

/// 文字の出どころ。DisplayList::text の out から len byte の字は、テキストノード node の
/// src（UTF-16 の位置）から始まる字に 1 字ずつ対応する。out の順に並ぶ
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Source {
    pub out: u32,
    pub len: u32,
    pub node: u32,
    pub src: u32,
}

/// ページ全体の、描くものの並び。entries は描く順（後のものが上に重なる）
#[derive(Clone, Debug, Default)]
pub struct DisplayList {
    pub entries: Vec<Entry>,
    pub text: String,
    pub sources: Vec<Source>, // text の字の出どころ（文書の字でないもの、::before などは入らない）
    pub links: Vec<Link>, // 文書の順
    pub shadows: Vec<BoxShadow>, // 影（BoxShadow の shadow が指す）
    pub transforms: Vec<Transform>, // PushOpacity の変換
    pub filters: Vec<Filter>,
    pub shapes: Vec<Shape>, // 角丸の形（RRect / RBorder / PushRound の shape が指す）
    pub gradients: Vec<Gradient>, // グラデーション（Gradient の gradient が指す）
    pub images: Vec<String>, // 画像の場所（src に書かれていたまま。同じものは1つにまとめる）
    pub width: i32,
    pub height: i32,
    pub locked: bool,        // 利用者はページを縦にスクロールできない（overflow: hidden）
    pub locked_across: bool, // 同じく、横に
    pub background: u32, // ページの地の色
    pub canvas: u32,     // 白と混ぜる前の、地の色
}
