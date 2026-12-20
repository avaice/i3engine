//! 値の表現。32 ビットに収める（V8 のポインタ圧縮と同じ考え方）
//!
//! ```text
//! ....xxx0  小さな整数（Smi、31 ビット符号つき）
//! ....x001  ヒープのセルへの参照（下位 3 ビットを除いたものがヒープの先頭からのバイト位置。8 バイト境界）
//! ```
//! undefined・null・true・false・穴は、ヒープの先頭に置いた決まった位置のセル

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(transparent)]
pub struct Value(pub u32);

pub const SMI_MAX: i32 = (1 << 30) - 1;
pub const SMI_MIN: i32 = -(1 << 30);

impl Value {
    pub const EMPTY: Value = Value(0); // どこも指さない（「値なし」。JS からは見えない）
    pub const UNDEFINED: Value = Value(8 | 1);
    pub const NULL: Value = Value(16 | 1);
    pub const TRUE: Value = Value(24 | 1);
    pub const FALSE: Value = Value(32 | 1);
    /// 配列の穴、まだ初期化されていない let/const（TDZ）
    pub const HOLE: Value = Value(40 | 1);
    /// 先頭の固定セルが終わる位置
    pub const FIXED_END: u32 = 48;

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
