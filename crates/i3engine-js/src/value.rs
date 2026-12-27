//! 値の表現。32 ビットに収める（V8 のポインタ圧縮と同じ考え方）
//!
//! ```text
//! ....xxx0  小さな整数（Smi、31 ビット符号つき）
//! ....x001  ヒープのセルへの参照（下位 3 ビットを除いたものが、ヒープの先頭を ORIGIN とするバイト位置。8 バイト境界）
//! ```
//! undefined・null・true・false・穴は、ヒープの先頭に置いた決まった位置のセル

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(transparent)]
pub struct Value(pub u32);

pub const SMI_MAX: i32 = (1 << 30) - 1;
pub const SMI_MIN: i32 = -(1 << 30);

impl Value {
    /// ヒープの先頭の位置。GC はスタックの語を値かもしれないと見るので、
    /// 長さや座標などの整数、x86 のアプリの番地（0xC0000000 未満）、よくある小数の上半分と重ならない所に置く
    pub const ORIGIN: u32 = 0xC800_0000;
    pub const EMPTY: Value = Value(0); // どこも指さない（「値なし」。JS からは見えない）
    pub const UNDEFINED: Value = Value::from_off(Value::ORIGIN + 8);
    pub const NULL: Value = Value::from_off(Value::ORIGIN + 16);
    pub const TRUE: Value = Value::from_off(Value::ORIGIN + 24);
    pub const FALSE: Value = Value::from_off(Value::ORIGIN + 32);
    /// 配列の穴、まだ初期化されていない let/const（TDZ）
    pub const HOLE: Value = Value::from_off(Value::ORIGIN + 40);
    /// 先頭の固定セルが終わる位置
    pub const FIXED_END: u32 = Value::ORIGIN + 48;

    #[inline(always)]
    pub const fn smi(n: i32) -> Value {
        Value((n as u32) << 1)
    }
    #[inline(always)]
    pub fn try_smi(n: i64) -> Option<Value> {
        if n >= SMI_MIN as i64 && n <= SMI_MAX as i64 { Some(Value::smi(n as i32)) } else { None }
    }
    #[inline(always)]
    pub const fn is_smi(self) -> bool {
        self.0 & 1 == 0
    }
    #[inline(always)]
    pub const fn as_smi(self) -> i32 {
        (self.0 as i32) >> 1
    }
    #[inline(always)]
    pub const fn is_ref(self) -> bool {
        self.0 & 1 == 1
    }
    /// セルの位置
    #[inline(always)]
    pub const fn off(self) -> u32 {
        self.0 & !7
    }
    #[inline(always)]
    pub const fn from_off(off: u32) -> Value {
        Value(off | 1)
    }
    #[inline(always)]
    pub fn bool(b: bool) -> Value {
        if b { Value::TRUE } else { Value::FALSE }
    }
    #[inline(always)]
    pub fn is_undefined(self) -> bool {
        self == Value::UNDEFINED
    }
    #[inline(always)]
    pub fn is_nullish(self) -> bool {
        self == Value::UNDEFINED || self == Value::NULL
    }
    #[inline(always)]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl core::fmt::Debug for Value {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match *self {
            Value::EMPTY => f.write_str("<empty>"),
            Value::UNDEFINED => f.write_str("undefined"),
            Value::NULL => f.write_str("null"),
            Value::TRUE => f.write_str("true"),
            Value::FALSE => f.write_str("false"),
            Value::HOLE => f.write_str("<hole>"),
            v if v.is_smi() => write!(f, "{}", v.as_smi()),
            v => write!(f, "@{}", v.off()),
        }
    }
}
