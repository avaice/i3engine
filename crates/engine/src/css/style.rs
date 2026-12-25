// 計算済みスタイルの型と、同じ内容を 1 つにまとめる入れ物

use alloc::vec::Vec;
use core::hash::{Hash, Hasher};

use super::color::Interpolation;
use super::props::{LAST_BIT, SAFE_BIT, UNSAFE_BIT};
use super::syntax::Texts;
use super::value::{CalcOp, Color, Len, ONE, PX};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

// ---- 入れ物 ----

// 表を引くためのハッシュ（速さ優先）
pub(crate) struct FxHasher(pub u64);

impl FxHasher {
    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
}

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        let mut last = 0u64;
        for (i, &b) in rest.iter().enumerate() {
            last |= (b as u64) << (i * 8);
        }
        self.add(last ^ (bytes.len() as u64) << 56);
    }

    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }

    fn write_u16(&mut self, v: u16) {
        self.add(v as u64);
    }

    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }

    fn write_i32(&mut self, v: i32) {
        self.add(v as u32 as u64);
    }

    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }

    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
}

pub(crate) fn hash_of<T: Hash + ?Sized>(v: &T) -> u64 {
    let mut h = FxHasher(0);
    v.hash(&mut h);
    // 上位と下位を混ぜる（表は下位ビットで引く）
    h.0 ^ h.0 >> 29
}

// 開番地法の表。番号と、そのハッシュの下位 32 ビットを持つ
pub(crate) struct Table {
    slots: Vec<(u32, u32)>, // (番号 + 1, ハッシュ)。番号 0 は空き
    len: usize,
}

impl Table {
    pub fn new() -> Table {
        Table { slots: Vec::new(), len: 0 }
    }

    #[inline]
    pub fn find(&self, hash: u64, mut same: impl FnMut(u32) -> bool) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let h = hash as u32;
        let mut i = h as usize & mask;
        loop {
            let (v, vh) = self.slots[i];
            if v == 0 {
                return None;
            }
            if vh == h && same(v - 1) {
                return Some(v - 1);
            }
            i = (i + 1) & mask;
        }
    }

    /// まだ入っていない番号を登録する
    pub fn insert(&mut self, hash: u64, id: u32) {
        if (self.len + 1) * 2 > self.slots.len() {
            let old = core::mem::take(&mut self.slots);
            self.slots.resize((old.len() * 2).max(16), (0, 0));
            for (v, h) in old {
                if v != 0 {
                    self.place(v, h);
                }
            }
        }
        self.place(id + 1, hash as u32);
        self.len += 1;
    }

    fn place(&mut self, v: u32, h: u32) {
        let mask = self.slots.len() - 1;
        let mut i = h as usize & mask;
        while self.slots[i].0 != 0 {
            i = (i + 1) & mask;
        }
        self.slots[i] = (v, h);
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.len = 0;
    }

    pub fn memory(&self) -> usize {
        self.slots.capacity() * 8
    }
}

/// 同じ内容の値を 1 つにまとめて、番号で指す
pub(crate) struct Interner<T> {
    pub items: Vec<T>,
    table: Table,
}

impl<T: Hash + Eq + Clone> Interner<T> {
    pub fn new() -> Interner<T> {
        Interner { items: Vec::new(), table: Table::new() }
    }

    pub fn intern(&mut self, v: &T) -> u32 {
        let h = hash_of(v);
        if let Some(id) = self.table.find(h, |i| self.items[i as usize] == *v) {
            return id;
        }
        let id = self.items.len() as u32;
        self.items.push(v.clone());
        self.table.insert(h, id);
        id
    }

    pub fn memory(&self) -> usize {
        self.items.capacity() * size_of::<T>() + self.table.memory()
    }
}

/// 同じ内容の並びを 1 つにまとめる。番号 0 は空の並び
pub(crate) struct ListInterner<T> {
    pub items: Vec<T>,
    lists: Vec<(u32, u32)>,
    table: Table,
}

impl<T: Hash + Eq + Clone> ListInterner<T> {
    pub fn new() -> ListInterner<T> {
        let mut l = ListInterner { items: Vec::new(), lists: Vec::new(), table: Table::new() };
        l.intern(&[]);
        l
    }

    pub fn get(&self, id: u32) -> &[T] {
        match self.lists.get(id as usize) {
            Some(&(start, len)) => &self.items[start as usize..(start + len) as usize],
            None => &[],
        }
    }

    pub fn intern(&mut self, v: &[T]) -> u32 {
        let h = hash_of(v);
        if let Some(id) = self.table.find(h, |i| self.get(i) == v) {
            return id;
        }
        let id = self.lists.len() as u32;
        self.lists.push((self.items.len() as u32, v.len() as u32));
        self.items.extend_from_slice(v);
        self.table.insert(h, id);
        id
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.lists.clear();
        self.table.clear();
        self.intern(&[]);
    }

    pub fn memory(&self) -> usize {
        self.items.capacity() * size_of::<T>() + self.lists.capacity() * 8 + self.table.memory()
    }
}

/// 文字列を 1 つにまとめる
pub(crate) struct StrInterner {
    pub texts: Texts,
    table: Table,
}

impl StrInterner {
    pub fn new() -> StrInterner {
        StrInterner { texts: Texts::new(), table: Table::new() }
    }

    pub fn intern(&mut self, s: &str) -> u32 {
        let h = hash_of(s);
        if let Some(id) = self.table.find(h, |i| self.texts.get(i) == s) {
            return id;
        }
        let id = self.texts.add(s);
        self.table.insert(h, id);
        id
    }

    pub fn get(&self, id: u32) -> &str {
        self.texts.get(id)
    }

    /// 登録済みなら、その番号
    pub fn find(&self, s: &str) -> Option<u32> {
        self.table.find(hash_of(s), |i| self.texts.get(i) == s)
    }

    pub fn clear(&mut self) {
        self.texts.buf.clear();
        self.texts.spans.clear();
        self.table.clear();
    }
}

/// キー（u64）から番号を引く表
pub(crate) struct Memo {
    keys: Vec<u64>,
    vals: Vec<u32>,
    table: Table,
}

impl Memo {
    pub fn new() -> Memo {
        Memo { keys: Vec::new(), vals: Vec::new(), table: Table::new() }
    }

    #[inline]
    pub fn get(&self, key: u64) -> Option<u32> {
        let h = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 24;
        self.table.find(h, |i| self.keys[i as usize] == key).map(|i| self.vals[i as usize])
    }

    pub fn insert(&mut self, key: u64, val: u32) {
        let h = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 24;
        self.table.insert(h, self.keys.len() as u32);
        self.keys.push(key);
        self.vals.push(val);
    }
}

// ---- キーワードの値 ----

pub(crate) trait Keyword {
    fn css(self) -> &'static str;
}

// キーワードだけを取るプロパティの値。先頭が初期値
macro_rules! keywords {
    ($(#[$m:meta])* $name:ident { $($var:ident = $($atom:path)|+),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u8)]
        pub enum $name { $($var),* }

        impl $name {
            pub(crate) const TABLE: &'static [(Atom, u8)] = &[$($(($atom, $name::$var as u8)),+),*];
            const ALL: &'static [$name] = &[$($name::$var),*];

            pub(crate) fn from_u8(v: u8) -> $name {
                Self::ALL.get(v as usize).copied().unwrap_or(Self::ALL[0])
            }

            /// CSS での書き方
            pub fn name(self) -> &'static str {
                Self::TABLE.iter().find(|e| e.1 == self as u8).map_or("", |e| e.0.builtin())
            }
        }

        impl Keyword for $name {
            fn css(self) -> &'static str {
                self.name()
            }
        }
    };
}

keywords!(Display {
    Inline = k::INLINE,
    Block = k::BLOCK,
    None = k::NONE,
    Contents = k::CONTENTS,
    FlowRoot = k::FLOW_ROOT,
    InlineBlock = k::INLINE_BLOCK,
    Flex = k::FLEX | k::_WEBKIT_FLEX | k::_WEBKIT_BOX,
    InlineFlex = k::INLINE_FLEX | k::_WEBKIT_INLINE_FLEX | k::_WEBKIT_INLINE_BOX,
    Grid = k::GRID,
    InlineGrid = k::INLINE_GRID,
    GridLanes = k::GRID_LANES,
    InlineGridLanes = k::INLINE_GRID_LANES,
    ListItem = k::LIST_ITEM,
    Table = k::TABLE,
    InlineTable = k::INLINE_TABLE,
    TableRowGroup = k::TABLE_ROW_GROUP,
    TableHeaderGroup = k::TABLE_HEADER_GROUP,
    TableFooterGroup = k::TABLE_FOOTER_GROUP,
    TableRow = k::TABLE_ROW,
    TableCell = k::TABLE_CELL,
    TableColumnGroup = k::TABLE_COLUMN_GROUP,
    TableColumn = k::TABLE_COLUMN,
    TableCaption = k::TABLE_CAPTION,
    Ruby = k::RUBY,
    RubyText = k::RUBY_TEXT,
});
impl Display {
    /// 行内の箱（中身が親の行に続く）か
    pub fn is_inline(self) -> bool {
        matches!(self, Display::Inline | Display::Ruby | Display::RubyText)
    }

    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }

    /// 格子の入れ物（grid-lanes を含む）か
    pub fn is_grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid) || self.is_lanes()
    }

    pub fn is_lanes(self) -> bool {
        matches!(self, Display::GridLanes | Display::InlineGridLanes)
    }

    /// 行の中に 1 つの箱として並ぶものか
    pub fn is_inline_level_box(self) -> bool {
        matches!(self, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineGridLanes | Display::InlineTable)
    }
}
keywords!(Position {
    Static = k::STATIC,
    Relative = k::RELATIVE,
    Absolute = k::ABSOLUTE,
    Fixed = k::FIXED,
    Sticky = k::STICKY | k::_WEBKIT_STICKY,
});
keywords!(Float { None = k::NONE, Left = k::LEFT | k::INLINE_START, Right = k::RIGHT | k::INLINE_END });
keywords!(Clear {
    None = k::NONE,
    Left = k::LEFT | k::INLINE_START,
    Right = k::RIGHT | k::INLINE_END,
    Both = k::BOTH,
});
keywords!(TransformBox {
    ViewBox = k::VIEW_BOX,
    ContentBox = k::CONTENT_BOX,
    BorderBox = k::BORDER_BOX,
    FillBox = k::FILL_BOX,
    StrokeBox = k::STROKE_BOX,
});
keywords!(TransformStyle { Flat = k::FLAT, Preserve3d = k::PRESERVE_3D });
keywords!(BackfaceVisibility { Visible = k::VISIBLE, Hidden = k::HIDDEN });
keywords!(ObjectFit { Fill = k::FILL, Contain = k::CONTAIN, Cover = k::COVER, None = k::NONE, ScaleDown = k::SCALE_DOWN });
keywords!(ScrollbarWidth { Auto = k::AUTO, Thin = k::THIN, None = k::NONE });
keywords!(ContentVisibility { Visible = k::VISIBLE, Auto = k::AUTO, Hidden = k::HIDDEN });
keywords!(Isolation { Auto = k::AUTO, Isolate = k::ISOLATE });
keywords!(Blend {
    Normal = k::NORMAL,
    Multiply = k::MULTIPLY,
    Screen = k::SCREEN,
    Overlay = k::OVERLAY,
    Darken = k::DARKEN,
    Lighten = k::LIGHTEN,
    ColorDodge = k::COLOR_DODGE,
    ColorBurn = k::COLOR_BURN,
    HardLight = k::HARD_LIGHT,
    SoftLight = k::SOFT_LIGHT,
    Difference = k::DIFFERENCE,
    Exclusion = k::EXCLUSION,
    Hue = k::HUE,
    Saturation = k::SATURATION,
    Color = k::COLOR,
    Luminosity = k::LUMINOSITY,
    PlusLighter = k::PLUS_LIGHTER,
});
keywords!(PointerEvents { Auto = k::AUTO | k::VISIBLEPAINTED | k::VISIBLEFILL | k::VISIBLESTROKE | k::VISIBLE | k::PAINTED | k::FILL | k::STROKE | k::ALL, None = k::NONE });
keywords!(OutlineStyle {
    None = k::NONE,
    Auto = k::AUTO,
    Solid = k::SOLID,
    Dashed = k::DASHED,
    Dotted = k::DOTTED,
    Double = k::DOUBLE,
    Groove = k::GROOVE,
    Ridge = k::RIDGE,
    Inset = k::INSET,
    Outset = k::OUTSET,
});
keywords!(Attachment { Scroll = k::SCROLL, Fixed = k::FIXED, Local = k::LOCAL });
keywords!(BoxSizing { ContentBox = k::CONTENT_BOX, BorderBox = k::BORDER_BOX });
keywords!(Overflow {
    Visible = k::VISIBLE,
    Hidden = k::HIDDEN,
    Clip = k::CLIP,
    Scroll = k::SCROLL,
    Auto = k::AUTO | k::OVERLAY,
});
keywords!(Visibility { Visible = k::VISIBLE, Hidden = k::HIDDEN, Collapse = k::COLLAPSE });
keywords!(ImageRendering {
    Auto = k::AUTO | k::SMOOTH | k::HIGH_QUALITY,
    Pixelated = k::PIXELATED,
    CrispEdges = k::CRISP_EDGES | k::_MOZ_CRISP_EDGES,
});
keywords!(FontSynthesis { Auto = k::AUTO, None = k::NONE });
keywords!(FontKerning { Auto = k::AUTO, Normal = k::NORMAL, None = k::NONE });
keywords!(FontCaps {
    Normal = k::NORMAL,
    SmallCaps = k::SMALL_CAPS,
    AllSmallCaps = k::ALL_SMALL_CAPS,
    PetiteCaps = k::PETITE_CAPS,
    AllPetiteCaps = k::ALL_PETITE_CAPS,
    Unicase = k::UNICASE,
    TitlingCaps = k::TITLING_CAPS,
});

/// font-variant-ligatures の値。2 つずつの組（使う・使わない）
pub const LIGATURES: [Atom; 8] = [
    k::COMMON_LIGATURES,
    k::NO_COMMON_LIGATURES,
    k::DISCRETIONARY_LIGATURES,
    k::NO_DISCRETIONARY_LIGATURES,
    k::HISTORICAL_LIGATURES,
    k::NO_HISTORICAL_LIGATURES,
    k::CONTEXTUAL,
    k::NO_CONTEXTUAL,
];
pub const NO_LIGATURES: u8 = 0xFF;
/// font-variant-numeric の値。6 番目までは 2 つずつの組（どちらか 1 つ）
pub const NUMERIC: [Atom; 8] = [
    k::LINING_NUMS,
    k::OLDSTYLE_NUMS,
    k::PROPORTIONAL_NUMS,
    k::TABULAR_NUMS,
    k::DIAGONAL_FRACTIONS,
    k::STACKED_FRACTIONS,
    k::ORDINAL,
    k::SLASHED_ZERO,
];
keywords!(FontStyle { Normal = k::NORMAL, Italic = k::ITALIC, Oblique = k::OBLIQUE });
keywords!(TextAlign {
    Start = k::START,
    End = k::END,
    Left = k::LEFT,
    Right = k::RIGHT,
    Center = k::CENTER,
    Justify = k::JUSTIFY,
    // 中のブロックの箱も寄せる
    WebkitLeft = k::_WEBKIT_LEFT,
    WebkitRight = k::_WEBKIT_RIGHT,
    WebkitCenter = k::_WEBKIT_CENTER | k::_MOZ_CENTER,
});
keywords!(TextTransform {
    None = k::NONE,
    Capitalize = k::CAPITALIZE,
    Uppercase = k::UPPERCASE,
    Lowercase = k::LOWERCASE,
});
keywords!(WhiteSpaceCollapse {
    Collapse = k::COLLAPSE,
    Preserve = k::PRESERVE,
    PreserveBreaks = k::PRESERVE_BREAKS,
    PreserveSpaces = k::PRESERVE_SPACES,
    BreakSpaces = k::BREAK_SPACES,
});
keywords!(StrokeLinecap { Butt = k::BUTT, Round = k::ROUND, Square = k::SQUARE });
keywords!(StrokeLinejoin { Miter = k::MITER, Round = k::ROUND, Bevel = k::BEVEL });
keywords!(FillRule { Nonzero = k::NONZERO, Evenodd = k::EVENODD });
keywords!(TextAnchor { Start = k::START, Middle = k::MIDDLE, End = k::END });
keywords!(DominantBaseline {
    Auto = k::AUTO,
    TextBottom = k::TEXT_BOTTOM,
    Alphabetic = k::ALPHABETIC,
    Ideographic = k::IDEOGRAPHIC,
    Middle = k::MIDDLE,
    Central = k::CENTRAL,
    Mathematical = k::MATHEMATICAL,
    Hanging = k::HANGING,
    TextTop = k::TEXT_TOP | k::TEXT_BEFORE_EDGE,
});
keywords!(TextWrapMode { Wrap = k::WRAP, Nowrap = k::NOWRAP });
keywords!(AnimationDirection {
    Normal = k::NORMAL,
    Reverse = k::REVERSE,
    Alternate = k::ALTERNATE,
    AlternateReverse = k::ALTERNATE_REVERSE,
});
keywords!(FillMode { None = k::NONE, Forwards = k::FORWARDS, Backwards = k::BACKWARDS, Both = k::BOTH });
keywords!(PlayState { Running = k::RUNNING, Paused = k::PAUSED });
keywords!(TransitionBehavior { Normal = k::NORMAL, AllowDiscrete = k::ALLOW_DISCRETE });
keywords!(StepPosition {
    JumpEnd = k::JUMP_END | k::END,
    JumpStart = k::JUMP_START | k::START,
    JumpNone = k::JUMP_NONE,
    JumpBoth = k::JUMP_BOTH,
});
keywords!(TextSpacingTrim { Normal = k::NORMAL, SpaceAll = k::SPACE_ALL, SpaceFirst = k::SPACE_FIRST, TrimStart = k::TRIM_START, TrimBoth = k::TRIM_BOTH, TrimAll = k::TRIM_ALL, Auto = k::AUTO });
keywords!(TextAlignLast { Auto = k::AUTO, Start = k::START, End = k::END, Left = k::LEFT, Right = k::RIGHT, Center = k::CENTER, Justify = k::JUSTIFY });
keywords!(LineBreak { Auto = k::AUTO, Loose = k::LOOSE, Normal = k::NORMAL, Strict = k::STRICT, Anywhere = k::ANYWHERE });
keywords!(TextJustify { Auto = k::AUTO, None = k::NONE, InterWord = k::INTER_WORD, InterCharacter = k::INTER_CHARACTER, Distribute = k::DISTRIBUTE });
keywords!(Hyphens { Manual = k::MANUAL, None = k::NONE, Auto = k::AUTO });
keywords!(TextWrapStyle { Auto = k::AUTO, Balance = k::BALANCE, Stable = k::STABLE, Pretty = k::PRETTY });
keywords!(WordBreak { Normal = k::NORMAL, BreakAll = k::BREAK_ALL, KeepAll = k::KEEP_ALL, BreakWord = k::BREAK_WORD });
keywords!(OverflowWrap { Normal = k::NORMAL, BreakWord = k::BREAK_WORD, Anywhere = k::ANYWHERE });
keywords!(ListStyleType {
    Disc = k::DISC,
    Circle = k::CIRCLE,
    Square = k::SQUARE,
    Decimal = k::DECIMAL,
    DecimalLeadingZero = k::DECIMAL_LEADING_ZERO,
    LowerAlpha = k::LOWER_ALPHA | k::LOWER_LATIN,
    UpperAlpha = k::UPPER_ALPHA | k::UPPER_LATIN,
    LowerRoman = k::LOWER_ROMAN,
    UpperRoman = k::UPPER_ROMAN,
    LowerGreek = k::LOWER_GREEK,
    CjkDecimal = k::CJK_DECIMAL,
    Hiragana = k::HIRAGANA,
    Katakana = k::KATAKANA,
    HiraganaIroha = k::HIRAGANA_IROHA,
    KatakanaIroha = k::KATAKANA_IROHA,
    DisclosureOpen = k::DISCLOSURE_OPEN,
    DisclosureClosed = k::DISCLOSURE_CLOSED,
    None = k::NONE,
});
keywords!(ListStylePosition { Outside = k::OUTSIDE, Inside = k::INSIDE });
keywords!(Direction { Ltr = k::LTR, Rtl = k::RTL });
keywords!(WritingMode {
    HorizontalTb = k::HORIZONTAL_TB | k::LR | k::LR_TB | k::RL | k::RL_TB,
    VerticalRl = k::VERTICAL_RL | k::TB | k::TB_RL,
    VerticalLr = k::VERTICAL_LR,
    SidewaysRl = k::SIDEWAYS_RL,
    SidewaysLr = k::SIDEWAYS_LR,
});
keywords!(SkipInk { Auto = k::AUTO, None = k::NONE, All = k::ALL });
keywords!(TextOrientation { Mixed = k::MIXED, Upright = k::UPRIGHT, Sideways = k::SIDEWAYS | k::SIDEWAYS_RIGHT });
keywords!(TextCombine { None = k::NONE, All = k::ALL });

// 縦横の向きを入れ替えたもの。turned は、縦に並べるときに使う
impl BoxStyle {
    pub(crate) fn turned(&self) -> BoxStyle {
        let mut b = self.clone();
        (b.overflow_x, b.overflow_y) = (self.overflow_y, self.overflow_x);
        b.aspect_ratio.ratio = self.aspect_ratio.ratio.map(|(w, h)| (h, w));
        b
    }
}

impl SizeStyle {
    pub(crate) fn turned(&self, axes: Axes) -> SizeStyle {
        SizeStyle {
            width: self.height,
            height: self.width,
            min_width: self.min_height,
            min_height: self.min_width,
            max_width: self.max_height,
            max_height: self.max_width,
            intrinsic: [self.intrinsic[1], self.intrinsic[0]],
            margin: axes.turn(self.margin),
            padding: axes.turn(self.padding),
            inset: axes.turn(self.inset),
        }
    }
}

impl BorderStyle {
    pub(crate) fn turned(&self, axes: Axes) -> BorderStyle {
        let mut b = self.clone();
        b.width = axes.turn(self.width);
        b.style = axes.turn(self.style);
        b.color = axes.turn(self.color);
        // 左上・右上・右下・左下の角を、両隣の辺で引く
        let sides = axes.sides();
        b.radius = [(0, 3), (0, 1), (2, 1), (2, 3)].map(|(block, inline)| {
            let has = |c: &(usize, usize)| *c == (sides[block], sides[inline]) || *c == (sides[inline], sides[block]);
            let [x, y] = self.radius[[(0, 3), (0, 1), (2, 1), (2, 3)].iter().position(has).unwrap_or(0)];
            [y, x]
        });
        b
    }
}

/// 書く向きで決まる、論理の辺と画面の辺の対応。論理の側は、横書きと同じ「上が行の並びの始まり、左が行の始まり」で数える
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u8)]
pub enum Axes {
    /// 行は上から下へ並ぶ
    #[default]
    Down,
    /// 行は右から左へ並び、字は上から下へ進む
    Left,
    /// 行は左から右へ並び、字は上から下へ進む
    Right,
    /// 行は左から右へ並び、字は下から上へ進む
    RightUp,
}

impl Axes {
    pub(crate) const VERTICAL: [Axes; 3] = [Axes::Left, Axes::Right, Axes::RightUp];

    pub fn vertical(self) -> bool {
        self != Axes::Down
    }

    /// 論理の上・右・下・左が、画面の上・右・下・左（0〜3）のどれか
    pub fn sides(self) -> [usize; 4] {
        match self {
            Axes::Down => [0, 1, 2, 3],
            Axes::Left => [1, 2, 3, 0],
            Axes::Right => [3, 2, 1, 0],
            Axes::RightUp => [3, 0, 1, 2],
        }
    }

    /// 画面の 4 辺の値を、論理の 4 辺の順にする
    pub fn turn<T: Copy>(self, v: [T; 4]) -> [T; 4] {
        self.sides().map(|i| v[i])
    }
}

impl WritingMode {
    pub fn axes(self) -> Axes {
        match self {
            WritingMode::HorizontalTb => Axes::Down,
            WritingMode::VerticalRl | WritingMode::SidewaysRl => Axes::Left,
            WritingMode::VerticalLr => Axes::Right,
            WritingMode::SidewaysLr => Axes::RightUp,
        }
    }
}
keywords!(Cursor {
    Auto = k::AUTO,
    Default = k::DEFAULT,
    Pointer = k::POINTER,
    Text = k::TEXT,
    Move = k::MOVE,
    NotAllowed = k::NOT_ALLOWED,
    Wait = k::WAIT,
    Help = k::HELP,
    Crosshair = k::CROSSHAIR,
    Progress = k::PROGRESS,
    Grab = k::GRAB,
    Grabbing = k::GRABBING,
    ColResize = k::COL_RESIZE,
    RowResize = k::ROW_RESIZE,
    EwResize = k::EW_RESIZE,
    NsResize = k::NS_RESIZE,
    ZoomIn = k::ZOOM_IN,
    ZoomOut = k::ZOOM_OUT,
    None = k::NONE,
});
keywords!(BorderCollapse { Separate = k::SEPARATE, Collapse = k::COLLAPSE });
keywords!(CaptionSide { Top = k::TOP, Bottom = k::BOTTOM });
keywords!(EmptyCells { Show = k::SHOW, Hide = k::HIDE });
keywords!(TableLayout { Auto = k::AUTO, Fixed = k::FIXED });
keywords!(UserSelect { Auto = k::AUTO, Text = k::TEXT, None = k::NONE, Contain = k::CONTAIN, All = k::ALL });
// compat-auto の値（button など）は auto と同じに扱うが、書かれた値は残す
keywords!(Appearance {
    None = k::NONE,
    Auto = k::AUTO,
    BaseSelect = k::BASE_SELECT,
    Searchfield = k::SEARCHFIELD,
    Textarea = k::TEXTAREA,
    Checkbox = k::CHECKBOX,
    Radio = k::RADIO,
    Menulist = k::MENULIST,
    Listbox = k::LISTBOX,
    Meter = k::METER,
    ProgressBar = k::PROGRESS_BAR,
    Button = k::BUTTON,
    Textfield = k::TEXTFIELD,
    MenulistButton = k::MENULIST_BUTTON,
});
keywords!(Continue {
    Normal = k::NORMAL,
    Collapse = k::COLLAPSE,
    Discard = k::DISCARD,
    WebkitLegacy = k::_WEBKIT_LEGACY,
});
/// max-lines: 行数（0 は指定なし）と、auto（高さの制約で切る）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MaxLines {
    pub lines: u32,
    pub auto: bool,
}
keywords!(LineStyle {
    None = k::NONE,
    Hidden = k::HIDDEN,
    Dotted = k::DOTTED,
    Dashed = k::DASHED,
    Solid = k::SOLID,
    Double = k::DOUBLE,
    Groove = k::GROOVE,
    Ridge = k::RIDGE,
    Inset = k::INSET,
    Outset = k::OUTSET,
});
keywords!(TextDecorationStyle {
    Solid = k::SOLID,
    Double = k::DOUBLE,
    Dotted = k::DOTTED,
    Dashed = k::DASHED,
    Wavy = k::WAVY,
});
keywords!(FlexDirection {
    Row = k::ROW,
    RowReverse = k::ROW_REVERSE,
    Column = k::COLUMN,
    ColumnReverse = k::COLUMN_REVERSE,
});
keywords!(FlexWrap { Nowrap = k::NOWRAP, Wrap = k::WRAP, WrapReverse = k::WRAP_REVERSE });
keywords!(
    /// 揃え方（justify-content、align-items など共通）
    Align {
        Auto = k::AUTO,
        Normal = k::NORMAL,
        Stretch = k::STRETCH,
        Start = k::START,
        End = k::END,
        FlexStart = k::FLEX_START | k::FLOW_START,
        FlexEnd = k::FLEX_END | k::FLOW_END,
        Center = k::CENTER,
        Baseline = k::BASELINE,
        SpaceBetween = k::SPACE_BETWEEN,
        SpaceAround = k::SPACE_AROUND,
        SpaceEvenly = k::SPACE_EVENLY,
        Left = k::LEFT,
        Right = k::RIGHT,
        SelfStart = k::SELF_START,
        SelfEnd = k::SELF_END,
    }
);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridAutoFlow {
    Row,
    Column,
    RowDense,
    ColumnDense,
}

impl GridAutoFlow {
    pub(crate) fn from_u8(v: u8) -> GridAutoFlow {
        [GridAutoFlow::Row, GridAutoFlow::Column, GridAutoFlow::RowDense, GridAutoFlow::ColumnDense][v as usize & 3]
    }
}

/// grid-lanes-direction
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct LanesDirection {
    /// 列を並べるか、行を並べるか。normal は None
    pub rows: Option<bool>,
    pub fill_reverse: bool,
    pub track_reverse: bool,
}

impl LanesDirection {
    pub(crate) const COLUMN: i32 = 1;
    pub(crate) const ROW: i32 = 2;
    pub(crate) const FILL_REVERSE: i32 = 4;
    pub(crate) const TRACK_REVERSE: i32 = 8;

    pub(crate) fn from_bits(v: i32) -> LanesDirection {
        LanesDirection { rows: (v & 3 != 0).then_some(v & Self::ROW != 0), fill_reverse: v & Self::FILL_REVERSE != 0, track_reverse: v & Self::TRACK_REVERSE != 0 }
    }
}

/// vertical-align
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum VerticalAlign {
    Baseline,
    Sub,
    Super,
    TextTop,
    TextBottom,
    Middle,
    Top,
    Bottom,
    /// 基線からのずれ（割合は line-height に対して）
    Length(Len),
}

pub(crate) static VERTICAL_ALIGN: &[(Atom, u8)] = &[
    (k::BASELINE, 0),
    (k::SUB, 1),
    (k::SUPER, 2),
    (k::TEXT_TOP, 3),
    (k::TEXT_BOTTOM, 4),
    (k::MIDDLE, 5),
    (k::TOP, 6),
    (k::BOTTOM, 7),
    (k::_WEBKIT_BASELINE_MIDDLE, 5),
];

impl VerticalAlign {
    pub(crate) fn from_u8(v: u8) -> VerticalAlign {
        use VerticalAlign::*;
        [Baseline, Sub, Super, TextTop, TextBottom, Middle, Top, Bottom].get(v as usize).copied().unwrap_or(Baseline)
    }
}

/// tab-size
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TabSize {
    /// 空白の幅の何倍か（16.16）
    Spaces(i32),
    /// 1/64 px
    Length(i32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LineHeight {
    Normal,
    /// font-size に対する倍率（1.0 = 65536）
    Number(i32),
    /// 1/64 px
    Length(i32),
}

/// text-decoration-line のビット
pub const UNDERLINE: u8 = 1;
pub const OVERLINE: u8 = 2;
pub const LINE_THROUGH: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Family {
    /// 名前は `Styles::string` で引く
    Named(u32),
    Serif,
    SansSerif,
    Monospace,
    Cursive,
    Fantasy,
    SystemUi,
    Math,
    Emoji,
    Fangsong,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ContentItem {
    /// content: none
    None,
    Text(u32),
    /// attr(名前, 属性がないときの文字列)
    Attr(u32, Option<u32>),
    Url(u32),
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
    /// counter(名前, 書式)
    Counter(u32, ListStyleType),
    /// counters(名前, 区切りの文字列, 書式)
    Counters(u32, u32, ListStyleType),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Breadth {
    Auto,
    MinContent,
    MaxContent,
    /// fr（1fr = 65536）
    Fr(i32),
    Length(Len),
    FitContent(Len),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TrackSize {
    pub min: Breadth,
    pub max: Breadth,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RepeatCount {
    Count(u32),
    AutoFill,
    AutoFit,
}

/// トラックの並びの 1 要素
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Track {
    Size(TrackSize),
    /// 線の名前（`Styles::string` で引く）
    LineName(u32),
    /// subgrid。続くのは線ごとの Line と、その線の LineName
    Subgrid,
    Line,
    /// repeat()。続く n 個の要素が繰り返しの中身
    Repeat(RepeatCount, u32),
}

/// subgrid に続く並びを、auto-fill の前・中身・後ろに分ける
pub fn subgrid_parts(list: &[Track]) -> (&[Track], &[Track], &[Track]) {
    let Some(at) = list.iter().position(|t| matches!(t, Track::Repeat(..))) else { return (list, &[], &[]) };
    let n = if let Track::Repeat(_, n) = list[at] { n as usize } else { 0 };
    let (body, tail) = list[at + 1..].split_at(n.min(list.len() - at - 1));
    (&list[..at], body, tail)
}

/// grid-template-areas の 1 領域。行と列は 0 始まりで、終わりは含まない。
/// 並びの先頭の 1 つは全体の大きさ（名前は u32::MAX）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct GridArea {
    pub name: u32,
    pub rows: (u16, u16),
    pub columns: (u16, u16),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridLine {
    Auto,
    /// 線の番号（負は終わりから）。名前つきなら名前（なければ u32::MAX）
    Line(i32, u32),
    Span(u32, u32),
    /// 領域の名前、または線の名前
    Named(u32),
}

/// aspect-ratio。`ratio` は (幅, 高さ) を 16.16 で
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct AspectRatio {
    pub auto: bool,
    pub ratio: Option<(i32, i32)>,
}

/// fill / stroke の値
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SvgPaint {
    None,
    Color(Color),
    /// currentcolor（要素自身の color で決まる）
    Current,
    /// `url(..) 代わりの色`。書き方のまま `Styles::string` で引く
    Url(u32),
}

// ---- 計算済みスタイルのグループ ----

/// 継承するプロパティ（文字まわり）
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct TextStyle {
    pub color: Color,
    /// `Styles::font_family` で引く。0 は指定なし
    pub font_family: u32,
    /// 1/64 px
    pub font_size: i32,
    /// font-size が既定の大きさだけから決まっている（px などの指定を受けていない）。等幅だけの font-family では 13/16 倍になる
    pub font_default: bool,
    pub font_weight: u16,
    pub font_style: FontStyle,
    pub font_synthesis_weight: FontSynthesis,
    pub font_synthesis_style: FontSynthesis,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub text_transform: TextTransform,
    pub white_space_collapse: WhiteSpaceCollapse,
    pub text_wrap_mode: TextWrapMode,
    pub text_wrap_style: TextWrapStyle,
    pub text_spacing_trim: TextSpacingTrim,
    pub hyphens: Hyphens,
    pub text_justify: TextJustify,
    pub line_break: LineBreak,
    pub text_align_last: TextAlignLast,
    /// (軸の名前, 16.16 の値) の並び。`Styles::font_variations` で引く。0 は normal
    pub font_variations: u32,
    /// (機能の名前, 値) の並び。`Styles::font_variations` で引く。0 は normal
    pub font_features: u32,
    pub font_kerning: FontKerning,
    /// font-variant-ligatures。`LIGATURES` の並びのビット。`NO_LIGATURES` は none
    pub font_ligatures: u8,
    /// font-variant-numeric。`NUMERIC` の並びのビット
    pub font_numeric: u8,
    pub font_caps: FontCaps,
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,
    pub letter_spacing: i32,
    pub text_underline_offset: Len,
    pub word_spacing: i32,
    pub text_indent: Len,
    pub list_style_type: ListStyleType,
    /// list-style-type の文字列。0 はなし、ほかは string() の番号 + 1
    pub list_style_string: u32,
    /// 並びは `Styles::images`（0 はなし）
    pub list_style_image: u32,
    /// 引用符（開く, 閉じる）の並び。`Styles::content` で引く。0 は auto、空の文字は none
    pub quotes: u32,
    pub tab_size: TabSize,
    /// 並びは `Styles::shadows`
    pub text_shadow: u32,
    pub pointer_events: PointerEvents,
    /// -webkit-text-fill-color。None は currentcolor
    pub text_fill: Option<Color>,
    pub list_style_position: ListStylePosition,
    pub visibility: Visibility,
    pub direction: Direction,
    pub writing_mode: WritingMode,
    pub text_orientation: TextOrientation,
    pub text_combine: TextCombine,
    pub text_decoration_skip_ink: SkipInk,
    pub cursor: Cursor,
    pub border_collapse: BorderCollapse,
    pub border_spacing: [i32; 2],
    pub caption_side: CaptionSide,
    pub empty_cells: EmptyCells,
    /// SVG の塗りと線（継承する）
    pub fill: SvgPaint,
    pub stroke: SvgPaint,
    /// 1/64 px
    pub stroke_width: i32,
    /// 0〜65536
    pub fill_opacity: i32,
    pub stroke_opacity: i32,
    pub stroke_linecap: StrokeLinecap,
    pub stroke_linejoin: StrokeLinejoin,
    /// 16.16
    pub stroke_miterlimit: i32,
    /// (% なら 1, 値) の並び。`Styles::dash_array` で引く。0 は none
    pub stroke_dasharray: u32,
    pub stroke_dashoffset: Len,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub text_anchor: TextAnchor,
    pub dominant_baseline: DominantBaseline,
    pub image_rendering: ImageRendering,
    /// block-ellipsis。0 は no-ellipsis、1 は ellipsis、2 以上は文字列（番号 - 2 を `Styles::string` で引く）
    pub block_ellipsis: u32,
    /// 祖先の分も掛けた zoom（16.16）
    pub(crate) zoom: i32,
    /// カスタムプロパティの組
    pub(crate) custom: u32,
}

impl BoxStyle {
    /// contain に、content-visibility が加える分をあわせたもの
    pub fn contained(&self) -> u8 {
        self.contain
            | match self.content_visibility {
                ContentVisibility::Visible => 0,
                ContentVisibility::Auto => CONTAIN_LAYOUT | CONTAIN_STYLE | CONTAIN_PAINT,
                ContentVisibility::Hidden => CONTAIN_SIZE | CONTAIN_LAYOUT | CONTAIN_STYLE | CONTAIN_PAINT,
            }
    }
}

/// contain の値
pub const CONTAIN_SIZE: u8 = 1;
pub const CONTAIN_INLINE_SIZE: u8 = 2;
pub const CONTAIN_LAYOUT: u8 = 4;
pub const CONTAIN_STYLE: u8 = 8;
pub const CONTAIN_PAINT: u8 = 16;

/// container-type
pub const CONTAINER_INLINE: u8 = 1;
pub const CONTAINER_SIZE: u8 = 3;
pub const CONTAINER_SCROLL: u8 = 4;

/// 箱の種類と配置
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BoxStyle {
    pub display: Display,
    /// 絶対配置でなければ行内の箱だったか（静的位置が変わる）
    pub was_inline: bool,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub box_sizing: BoxSizing,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub z_index: Option<i32>,
    /// 0〜65536
    pub opacity: i32,
    /// SVG のグラデーションの色
    pub stop_color: Color,
    pub stop_opacity: i32,
    pub vertical_align: VerticalAlign,
    pub text_decoration_line: u8,
    pub text_decoration_style: TextDecorationStyle,
    pub text_decoration_color: Color,
    pub text_decoration_thickness: Len,
    pub table_layout: TableLayout,
    /// text-overflow の (行の左端, 右端)。0 は clip、1 は ellipsis、2 以上は文字列（番号 - 2 を `Styles::string` で引く）
    pub text_overflow: [u32; 2],
    pub max_lines: MaxLines,
    pub cont: Continue,
    /// display が -webkit-box / -webkit-inline-box だったか（0 いいえ、1 box、2 inline-box）
    pub webkit_box: u8,
    pub box_orient_vertical: bool,
    /// `Styles::content` で引く。0 は normal
    pub content: u32,
    pub aspect_ratio: AspectRatio,
    /// カウンタの操作。`Styles::counters` で (名前, 値) の並びを引く。0 は none
    pub counter_reset: u32,
    pub counter_increment: u32,
    pub counter_set: u32,
    pub user_select: UserSelect,
    pub scrollbar_width: ScrollbarWidth,
    pub content_visibility: ContentVisibility,
    /// CONTAIN_* の組
    pub contain: u8,
    /// CONTAINER_* の組
    pub container_type: u8,
    /// コンテナの名前の並び。0 は none
    pub container_name: u32,
    pub isolation: Isolation,
    pub mix_blend_mode: Blend,
    pub appearance: Appearance,
    /// 16.16
    pub zoom: i32,
    // 線の色が currentcolor のまま（color が決まってから埋める）
    pub(crate) decoration_current: bool,
}

/// 大きさと余白。4 辺は上・右・下・左の順
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct SizeStyle {
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    /// contain-intrinsic-width / height（none は Len::None）
    pub intrinsic: [Len; 2],
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    /// top right bottom left
    pub inset: [Len; 4],
}

/// 背景やマスクの画像
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Image {
    None,
    /// url()。中身は `Styles::string` で引く（data: URL もそのまま入る）
    Url(u32),
    /// グラデーション。`Styles::gradient` で引く
    Gradient(u32),
}

/// グラデーションの計算値の 1 要素。先頭が種類（Linear / Radial / Conic）で、残りが色の停止点と中間点
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GradientPart {
    Linear { line: GradientLine, repeating: bool },
    /// size は円なら [r, r]
    Radial { circle: bool, size: RadialSize, at: [Len; 2], repeating: bool },
    /// from は度（16.16）
    Conic { from: i32, at: [Len; 2], repeating: bool },
    /// 色の停止点。current なら要素の color。at は位置（conic は 1 周を 100% とする割合）
    Stop { color: Color, current: bool, at: Option<Len> },
    /// 色の中間点（color hint）
    Hint(Len),
    /// 色の混ぜ方。書いてあれば種類の直後
    In(Interpolation),
}

/// 線形グラデーションの向き
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GradientLine {
    /// 度（16.16）。0 が上向き、時計回り
    Angle(i32),
    /// to の角。(横 -1 = 左 / 1 = 右, 縦 -1 = 上 / 1 = 下)
    Corner(i8, i8),
}

/// 放射グラデーションの大きさ
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RadialSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// 半径（横, 縦）
    Len([Len; 2]),
}

/// 画像の大きさ（background-size / mask-size）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageSize {
    Cover,
    Contain,
    /// (幅, 高さ)。`Len::Auto` か、長さ・割合（割合は置く領域に対するもの）
    Size([Len; 2]),
}

/// 画像の繰り返し方
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageRepeat {
    Repeat,
    Space,
    Round,
    NoRepeat,
}

/// 背景の領域（background-origin / background-clip の値）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BoxArea {
    BorderBox,
    PaddingBox,
    ContentBox,
    /// background-clip だけ。文字の形で切り抜く
    Text,
}

/// 背景やマスクの 1 層。先頭の層がいちばん手前
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageLayer {
    pub image: Image,
    /// (横, 縦) の位置。割合は「置く領域 − 画像の大きさ」に対するもの（50% で中央）
    pub position: [Len; 2],
    pub size: ImageSize,
    /// (横, 縦)
    pub repeat: [ImageRepeat; 2],
    /// 位置の基準（background-origin）
    pub origin: BoxArea,
    /// 描く範囲（background-clip）
    pub clip: BoxArea,
}

/// 変換の関数 1 つ。角度は度、数は 16.16、長さは Len
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TransformFn {
    /// matrix() と matrix3d()。CSS の matrix3d と同じ並び（列ごと）
    Matrix([i32; 16]),
    Translate { x: Len, y: Len, z: i32 },
    Scale { x: i32, y: i32, z: i32 },
    /// 軸 (x, y, z) のまわりに deg 度
    Rotate { x: i32, y: i32, z: i32, deg: i32 },
    Skew { x: i32, y: i32 },
    /// 1/64 px。0 は none
    Perspective(i32),
}

/// clip-path の形の部品。並びの先頭が基準の箱、次が形、残りがその続き（Inset などの Radii、Polygon の Point）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ClipPart {
    Box(BoxArea),
    /// 上・右・下・左の端から
    Inset([Len; 4]),
    /// 上・右・下・左の位置（左上から。auto は端）
    Rect([Len; 4]),
    /// 左上の位置と大きさ
    Xywh([Len; 4]),
    /// 左上・右上・右下・左下の (横, 縦) の半径
    Radii([[Len; 2]; 4]),
    /// 半径と中心。Auto は closest-side、None は farthest-side
    Circle(Len, [Len; 2]),
    Ellipse([Len; 2], [Len; 2]),
    /// 偶奇規則か
    Polygon(bool),
    Point([Len; 2]),
    /// 偶奇規則か、SVG のパス（文字列の番号）
    Path(bool, u32),
    /// 文書の <clipPath>（切り抜かない）
    Url(u32),
}

/// border-image-slice・width・outset の 1 辺の値
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BiVal {
    Auto,
    /// 数（16.16）。slice なら画像の画素、width なら border-width の倍数、outset なら border-width の倍数
    Number(i32),
    /// 長さか割合
    Length(Len),
    /// slice の fill（並びの最後に 1 つだけ）
    Fill,
}

/// border-image-repeat の 1 軸
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum BiRepeat {
    #[default]
    Stretch,
    Repeat,
    Round,
    Space,
}

/// filter の関数 1 つ。量は 16.16
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FilterFn {
    /// 1/64 px
    Blur(i32),
    Brightness(i32),
    Contrast(i32),
    Grayscale(i32),
    /// 度
    HueRotate(i32),
    Invert(i32),
    Opacity(i32),
    Saturate(i32),
    Sepia(i32),
    DropShadow(Shadow),
    /// 文書の <filter>（描かない）。文字列の番号
    Url(u32),
}

/// box-shadow の影 1 つ
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Shadow {
    /// current なら、要素の color
    pub color: Color,
    pub current: bool,
    pub inset: bool,
    /// (横, 縦) のずれ
    pub offset: [Len; 2],
    /// ぼかしの幅（負でない）
    pub blur: Len,
    pub spread: Len,
}

/// 枠線と背景。4 辺は上・右・下・左、角は左上・右上・右下・左下の順
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BorderStyle {
    /// 1/64 px。線の種類が none / hidden なら 0
    pub width: [i32; 4],
    pub style: [LineStyle; 4],
    pub color: [Color; 4],
    /// 角ごとの (横の半径, 縦の半径)
    pub radius: [[Len; 2]; 4],
    pub background_color: Color,
    /// 背景画像の並び。0 は画像なし。各層は `Styles::background_layer` で取り出す
    pub background_image: u32,
    /// (横, 縦) の並び
    pub background_position: [u32; 2],
    pub background_attachment: Attachment,
    pub background_size: u32,
    pub background_repeat: u32,
    pub background_origin: u32,
    pub background_clip: u32,
    /// マスク画像の並び。0 はマスクなし。各層は `Styles::mask_layer` で取り出す
    pub mask_image: u32,
    pub mask_position: u32,
    pub mask_size: u32,
    pub mask_repeat: u32,
    pub mask_origin: u32,
    pub mask_clip: u32,
    /// mask-composite の並び（0 add、1 subtract、2 intersect、3 exclude）
    pub mask_composite: u32,
    /// clip-path と clip。0 はなし（`Styles::clip_shape`）
    pub clip_path: u32,
    pub clip: u32,
    /// 影の並び。0 は影なし。先頭がいちばん手前（`Styles::shadows`）
    pub box_shadow: u32,
    /// 変換の並び（`Styles::transform_list`）。0 は none。translate / rotate / scale も同じ並びで、関数 1 つ
    pub transform: u32,
    pub translate: u32,
    pub rotate: u32,
    pub scale: u32,
    /// transform-origin の (横, 縦) と z（1/64 px）
    pub transform_origin: [Len; 2],
    pub origin_z: i32,
    pub transform_box: TransformBox,
    /// perspective（1/64 px）。0 は none
    pub perspective: i32,
    pub perspective_origin: [Len; 2],
    pub transform_style: TransformStyle,
    pub backface_visibility: BackfaceVisibility,
    /// filter と backdrop-filter の並び（`Styles::filters`）。0 は none
    pub filter: u32,
    pub backdrop_filter: u32,
    /// 1/64 px
    pub outline_width: i32,
    pub outline_style: OutlineStyle,
    pub outline_color: Color,
    pub outline_offset: i32,
    /// 色の指定がない <hr> の枠線（文字の色ではなく、薄い灰色で描く）
    pub pale: bool,
    pub object_fit: ObjectFit,
    pub object_position: [Len; 2],
    /// border-image-source（画像の並びの番号。0 は none）
    pub border_image_source: u32,
    /// border-image-slice・width・outset（Arena::bvals の番号。0 は初期値）。slice は上右下左と、あれば fill
    pub border_image_slice: u32,
    pub border_image_width: u32,
    pub border_image_outset: u32,
    pub border_image_repeat: [BiRepeat; 2],
    /// 部品（appearance が none でない要素）の枠か背景を、UA 以外のスタイルが決めている
    pub authored: bool,
    // currentcolor のままの辺（color が決まってから埋める）
    pub(crate) current: u8,
}

/// flex と、揃え・すき間
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FlexStyle {
    pub direction: FlexDirection,
    pub wrap: FlexWrap,
    /// 1.0 = 65536
    pub grow: i32,
    pub shrink: i32,
    pub basis: Len,
    pub justify_content: Align,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Align,
    pub justify_items: Align,
    pub justify_self: Align,
    pub order: i32,
    pub row_gap: Len,
    pub column_gap: Len,
    /// column-count（0 は auto）と column-width
    pub col_count: u32,
    pub col_width: Len,
    /// column-rule（太さ、線の種類、色。色が None なら currentcolor）
    pub rule_width: i32,
    pub rule_style: LineStyle,
    pub rule_color: Option<Color>,
    pub col_span_all: bool,
    pub col_fill_auto: bool,
    /// break-inside: avoid / avoid-column / avoid-page
    pub avoid_inside: bool,
    /// scrollbar-color のつまみの色（auto は None）
    pub thumb: Option<Color>,
    /// scrollbar-gutter: bit0 stable, bit1 both-edges
    pub gutter: u8,
    /// overflow-clip-margin の長さ
    pub clip_margin: i32,
    /// safe を付けた揃え（justify-content 1、align-items 2、align-self 4、align-content 8、justify-items 16、justify-self 32）
    pub safe: u8,
    /// unsafe を付けた揃え（印は safe と同じ）
    pub loose: u8,
    /// last baseline の揃え（印は safe と同じ）
    pub last: u8,
}

impl FlexStyle {
    pub(crate) fn mark(&mut self, v: i32, bit: u8) {
        for (set, flag) in [(&mut self.safe, SAFE_BIT), (&mut self.loose, UNSAFE_BIT), (&mut self.last, LAST_BIT)] {
            *set = *set & !bit | if v & flag != 0 { bit } else { 0 };
        }
    }
}

/// grid。トラックの並びと領域は `Styles::tracks` `Styles::areas` で引く（0 は none）
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct GridStyle {
    pub template_columns: u32,
    pub template_rows: u32,
    pub template_areas: u32,
    pub auto_columns: u32,
    pub auto_rows: u32,
    pub auto_flow: GridAutoFlow,
    pub row_start: GridLine,
    pub row_end: GridLine,
    pub column_start: GridLine,
    pub column_end: GridLine,
    pub lanes: LanesDirection,
    /// grid-lanes-pack: dense
    pub lanes_dense: bool,
    /// fit-tolerance。infinite は None
    pub tolerance: Len,
}

impl TextStyle {
    pub fn initial() -> TextStyle {
        TextStyle {
            color: Color::BLACK,
            font_family: 0,
            font_size: 16 * PX,
            font_default: true,
            font_weight: 400,
            font_style: FontStyle::Normal,
            font_synthesis_weight: FontSynthesis::Auto,
            font_synthesis_style: FontSynthesis::Auto,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            text_transform: TextTransform::None,
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            text_wrap_mode: TextWrapMode::Wrap,
            text_wrap_style: TextWrapStyle::Auto,
            text_spacing_trim: TextSpacingTrim::Normal,
            hyphens: Hyphens::Manual,
            text_justify: TextJustify::Auto,
            line_break: LineBreak::Auto,
            text_align_last: TextAlignLast::Auto,
            font_variations: 0,
            font_features: 0,
            font_kerning: FontKerning::Auto,
            font_ligatures: 0,
            font_numeric: 0,
            font_caps: FontCaps::Normal,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            text_underline_offset: Len::Auto,
            letter_spacing: 0,
            word_spacing: 0,
            text_indent: Len::ZERO,
            list_style_type: ListStyleType::Disc,
            list_style_string: 0,
            list_style_image: 0,
            quotes: 0,
            tab_size: TabSize::Spaces(8 * ONE),
            text_shadow: 0,
            pointer_events: PointerEvents::Auto,
            text_fill: None,
            list_style_position: ListStylePosition::Outside,
            visibility: Visibility::Visible,
            direction: Direction::Ltr,
            writing_mode: WritingMode::HorizontalTb,
            text_orientation: TextOrientation::Mixed,
            text_combine: TextCombine::None,
            text_decoration_skip_ink: SkipInk::Auto,
            cursor: Cursor::Auto,
            border_collapse: BorderCollapse::Separate,
            border_spacing: [0, 0],
            caption_side: CaptionSide::Top,
            empty_cells: EmptyCells::Show,
            fill: SvgPaint::Color(Color::BLACK),
            stroke: SvgPaint::None,
            stroke_width: PX,
            fill_opacity: ONE,
            stroke_opacity: ONE,
            stroke_linecap: StrokeLinecap::Butt,
            stroke_linejoin: StrokeLinejoin::Miter,
            stroke_miterlimit: 4 * ONE,
            stroke_dasharray: 0,
            stroke_dashoffset: Len::Px(0),
            fill_rule: FillRule::Nonzero,
            clip_rule: FillRule::Nonzero,
            text_anchor: TextAnchor::Start,
            dominant_baseline: DominantBaseline::Auto,
            image_rendering: ImageRendering::Auto,
            block_ellipsis: 0,
            zoom: ONE,
            custom: 0,
        }
    }
}

impl BoxStyle {
    pub(crate) fn initial() -> BoxStyle {
        BoxStyle {
            display: Display::Inline,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            box_sizing: BoxSizing::ContentBox,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            z_index: None,
            was_inline: false,
            opacity: ONE,
            stop_color: Color::BLACK,
            stop_opacity: ONE,
            vertical_align: VerticalAlign::Baseline,
            text_decoration_thickness: Len::Auto,
            text_decoration_line: 0,
            text_decoration_style: TextDecorationStyle::Solid,
            text_decoration_color: Color::BLACK,
            table_layout: TableLayout::Auto,
            text_overflow: [0, 0],
            max_lines: MaxLines { lines: 0, auto: true },
            cont: Continue::Normal,
            webkit_box: 0,
            box_orient_vertical: false,
            content: 0,
            aspect_ratio: AspectRatio { auto: true, ratio: None },
            counter_reset: 0,
            counter_increment: 0,
            counter_set: 0,
            user_select: UserSelect::Auto,
            scrollbar_width: ScrollbarWidth::Auto,
            content_visibility: ContentVisibility::Visible,
            contain: 0,
            container_type: 0,
            container_name: 0,
            isolation: Isolation::Auto,
            mix_blend_mode: Blend::Normal,
            appearance: Appearance::None,
            zoom: ONE,
            decoration_current: true,
        }
    }
}

impl SizeStyle {
    pub(crate) fn initial() -> SizeStyle {
        SizeStyle {
            width: Len::Auto,
            height: Len::Auto,
            min_width: Len::Auto,
            min_height: Len::Auto,
            max_width: Len::None,
            max_height: Len::None,
            intrinsic: [Len::None; 2],
            margin: [Len::ZERO; 4],
            padding: [Len::ZERO; 4],
            inset: [Len::Auto; 4],
        }
    }
}

impl BorderStyle {
    // 幅は指定値（medium）のまま。線の種類が none なら 0 にするのは finish で行う
    pub(crate) fn initial() -> BorderStyle {
        BorderStyle {
            width: [3 * PX; 4],
            style: [LineStyle::None; 4],
            color: [Color::BLACK; 4],
            radius: [[Len::ZERO; 2]; 4],
            background_color: Color::TRANSPARENT,
            background_image: 0,
            background_position: [0; 2],
            background_attachment: Attachment::Scroll,
            background_size: 0,
            background_repeat: 0,
            background_origin: 0,
            background_clip: 0,
            mask_image: 0,
            mask_position: 0,
            mask_size: 0,
            mask_repeat: 0,
            mask_origin: 0,
            mask_clip: 0,
            mask_composite: 0,
            clip_path: 0,
            clip: 0,
            box_shadow: 0,
            transform: 0,
            translate: 0,
            rotate: 0,
            scale: 0,
            // Auto は指定なし（HTML の箱では 50% 50%、SVG の要素では 0 0）
            transform_origin: [Len::Auto; 2],
            origin_z: 0,
            transform_box: TransformBox::ViewBox,
            perspective: 0,
            perspective_origin: [Len::Percent(50 << 16); 2],
            transform_style: TransformStyle::Flat,
            authored: false,
            backface_visibility: BackfaceVisibility::Visible,
            filter: 0,
            backdrop_filter: 0,
            outline_width: 3 * PX,
            outline_style: OutlineStyle::None,
            outline_color: Color::BLACK,
            outline_offset: 0,
            pale: false,
            object_fit: ObjectFit::Fill,
            object_position: [Len::Percent(50 * ONE); 2],
            border_image_source: 0,
            border_image_slice: 0,
            border_image_width: 0,
            border_image_outset: 0,
            border_image_repeat: [BiRepeat::Stretch; 2],
            current: 0b1111 | 16,
        }
    }

    pub(crate) fn finish(&mut self, color: Color) {
        self.pale &= self.current & 15 == 15 && self.style == [LineStyle::Inset; 4];
        for i in 0..4 {
            if matches!(self.style[i], LineStyle::None | LineStyle::Hidden) {
                self.width[i] = 0;
            }
            if self.current & (1 << i) != 0 {
                self.color[i] = color;
            }
        }
        if self.current & 16 != 0 {
            // auto の線は、部品の強調の色
            self.outline_color = if self.outline_style == OutlineStyle::Auto { Color(0x0075_FFFF) } else { color };
        }
        self.current = 0;
    }
}

impl FlexStyle {
    pub(crate) fn initial() -> FlexStyle {
        FlexStyle {
            direction: FlexDirection::Row,
            wrap: FlexWrap::Nowrap,
            grow: 0,
            shrink: ONE,
            basis: Len::Auto,
            justify_content: Align::Normal,
            align_items: Align::Normal,
            align_self: Align::Auto,
            align_content: Align::Normal,
            justify_items: Align::Normal,
            justify_self: Align::Auto,
            order: 0,
            row_gap: Len::Normal,
            column_gap: Len::Normal,
            col_count: 0,
            col_width: Len::Auto,
            rule_width: 3 * 64,
            rule_style: LineStyle::None,
            rule_color: None,
            col_span_all: false,
            col_fill_auto: false,
            avoid_inside: false,
            thumb: None,
            gutter: 0,
            clip_margin: 0,
            safe: 0,
            loose: 0,
            last: 0,
        }
    }
}

impl GridStyle {
    pub(crate) fn initial() -> GridStyle {
        GridStyle {
            template_columns: 0,
            template_rows: 0,
            template_areas: 0,
            auto_columns: 0,
            auto_rows: 0,
            auto_flow: GridAutoFlow::Row,
            row_start: GridLine::Auto,
            row_end: GridLine::Auto,
            column_start: GridLine::Auto,
            column_end: GridLine::Auto,
            lanes: LanesDirection::default(),
            lanes_dense: false,
            tolerance: Len::Normal,
        }
    }
}

/// 加速のしかた。数は 16.16
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Easing {
    Linear,
    Cubic([i32; 4]),
    Steps(i32, StepPosition),
    /// linear(...)。(入力, 出力) を交互に並べたもの（`Arena::nums`）
    Points(u32),
}

impl Easing {
    pub const EASE: Easing = Easing::Cubic([16384, 6554, 16384, ONE]);
    pub(crate) const IN: Easing = Easing::Cubic([27525, 0, ONE, ONE]);
    pub(crate) const OUT: Easing = Easing::Cubic([0, 0, 38011, ONE]);
    pub(crate) const IN_OUT: Easing = Easing::Cubic([27525, 0, 38011, ONE]);
}

/// animation-* と transition-*。どれもコンマ区切りの並びの番号で、0 は初期値
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct MotionStyle {
    /// 文字列の番号の並び。none は u32::MAX
    pub(crate) names: u32,
    /// 1/1000 秒
    pub(crate) durations: u32,
    pub(crate) easings: u32,
    pub(crate) delays: u32,
    /// 16.16。infinite は i32::MAX
    pub(crate) counts: u32,
    pub(crate) directions: u32,
    pub(crate) fills: u32,
    pub(crate) plays: u32,
    /// 進み方（timeline::STRIDE 個ずつ）
    pub(crate) timelines: u32,
    /// 進み方のどこからどこまでか（timeline::RANGE 個ずつ）
    pub(crate) range_starts: u32,
    pub(crate) range_ends: u32,
    /// プロパティの名前の文字列の番号の並び。none は u32::MAX
    pub(crate) props: u32,
    pub(crate) prop_durations: u32,
    pub(crate) prop_easings: u32,
    pub(crate) prop_delays: u32,
    pub(crate) behaviors: u32,
}

impl MotionStyle {
    pub(crate) fn initial() -> MotionStyle {
        MotionStyle {
            names: 0,
            durations: 0,
            easings: 0,
            delays: 0,
            counts: 0,
            directions: 0,
            fills: 0,
            plays: 0,
            timelines: 0,
            range_starts: 0,
            range_ends: 0,
            props: 0,
            prop_durations: 0,
            prop_easings: 0,
            prop_delays: 0,
            behaviors: 0,
        }
    }
}

/// 7 つのグループの番号の組。同じ組なら同じスタイル
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct StyleIds {
    pub text: u32,
    pub boxs: u32,
    pub size: u32,
    pub border: u32,
    pub flex: u32,
    pub grid: u32,
    pub motion: u32,
}

/// 並びや文字列を持つ値の置き場
pub(crate) struct Arena {
    pub strs: StrInterner,
    pub families: ListInterner<Family>,
    pub contents: ListInterner<ContentItem>,
    pub tracks: ListInterner<Track>,
    pub areas: ListInterner<GridArea>,
    pub calcs: ListInterner<CalcOp>,
    pub counters: ListInterner<(u32, i32)>,
    pub images: ListInterner<Image>,
    pub gradients: ListInterner<GradientPart>,
    pub positions: ListInterner<[Len; 2]>,
    pub image_sizes: ListInterner<ImageSize>,
    pub image_repeats: ListInterner<[ImageRepeat; 2]>,
    pub bg_boxes: ListInterner<BoxArea>,
    pub shadows: ListInterner<Shadow>,
    pub transforms: ListInterner<TransformFn>,
    pub filters: ListInterner<FilterFn>,
    pub clips: ListInterner<ClipPart>,
    pub nums: ListInterner<i32>,
    pub words: ListInterner<u32>,
    pub easings: ListInterner<Easing>,
    pub bvals: ListInterner<BiVal>,
}

impl Arena {
    pub fn new() -> Arena {
        Arena {
            strs: StrInterner::new(),
            families: ListInterner::new(),
            contents: ListInterner::new(),
            tracks: ListInterner::new(),
            areas: ListInterner::new(),
            calcs: ListInterner::new(),
            counters: ListInterner::new(),
            images: ListInterner::new(),
            gradients: ListInterner::new(),
            positions: ListInterner::new(),
            image_sizes: ListInterner::new(),
            image_repeats: ListInterner::new(),
            bg_boxes: ListInterner::new(),
            shadows: ListInterner::new(),
            transforms: ListInterner::new(),
            filters: ListInterner::new(),
            clips: ListInterner::new(),
            nums: ListInterner::new(),
            words: ListInterner::new(),
            easings: ListInterner::new(),
            bvals: ListInterner::new(),
        }
    }

    pub fn clear(&mut self) {
        self.strs.clear();
        self.families.clear();
        self.contents.clear();
        self.tracks.clear();
        self.areas.clear();
        self.calcs.clear();
        self.counters.clear();
        self.images.clear();
        self.positions.clear();
        self.image_sizes.clear();
        self.image_repeats.clear();
        self.bg_boxes.clear();
        self.gradients.clear();
        self.shadows.clear();
        self.transforms.clear();
        self.filters.clear();
        self.clips.clear();
        self.nums.clear();
        self.words.clear();
        self.easings.clear();
        self.bvals.clear();
    }

    pub fn memory(&self) -> usize {
        self.strs.texts.memory()
            + self.families.memory()
            + self.contents.memory()
            + self.tracks.memory()
            + self.areas.memory()
            + self.calcs.memory()
            + self.counters.memory()
            + self.images.memory()
            + self.positions.memory()
            + self.image_sizes.memory()
            + self.image_repeats.memory()
            + self.bg_boxes.memory()
            + self.shadows.memory()
            + self.transforms.memory()
            + self.filters.memory()
            + self.clips.memory()
            + self.nums.memory()
            + self.words.memory()
            + self.easings.memory()
            + self.bvals.memory()
    }
}
