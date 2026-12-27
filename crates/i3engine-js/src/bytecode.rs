//! バイトコード。アキュムレータ（acc）とレジスタの機械
//!
//! 命令は 1 バイトの番号の後に、決まった形の引数が続く。
//! R = レジスタ (u16)、K = 定数の番号 (u32)、I = 即値 (i32)、J = 飛び先 (u32、コードの先頭から)、
//! N = 個数 (u16)、C = IC の番号 (u32)、B = 1 バイト

use crate::heap::Heap;
use crate::value::Value;
use alloc::string::String;
use alloc::vec::Vec;

macro_rules! ops {
    ($($(#[$m:meta])* $name:ident = $args:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(u8)]
        pub enum Op { $($(#[$m])* $name,)* }
        pub const OP_ARGS: &[&str] = &[$($args,)*];
        pub const OP_NAMES: &[&str] = &[$(stringify!($name),)*];
        pub const OP_COUNT: usize = OP_ARGS.len();
    };
}

/// 二項演算の、左（R）と右（acc）の値が使い捨てである印。その式が作ったばかりで、ほかからは指されていない
pub const FRESH_LEFT: u32 = 1;
pub const FRESH_RIGHT: u32 = 2;

ops! {
    // 読み込み
    LdaUndefined = "",
    LdaNull = "",
    LdaTrue = "",
    LdaFalse = "",
    LdaHole = "",
    LdaZero = "",
    LdaSmi = "I",
    LdaConst = "K",
    Ldar = "R",
    Star = "R",
    Mov = "RR",
    LdaThis = "",
    LdaNewTarget = "",
    LdaFunction = "",
    // 環境
    LdaGlobal = "KC",
    LdaGlobalTypeof = "KC",
    StaGlobal = "KC",
    /// let/const/class を最上位で宣言（スクリプト間で共有する字句の表へ）
    DeclareGlobalLex = "KB",
    /// var と関数の宣言（グローバルオブジェクトへ）
    DeclareGlobalVar = "KB",
    /// スクリプトの大域の宣言を作る前の検査: 名前, 種類（0 let 系 1 var と関数の字句との衝突 2 関数 3 var）
    GlobalDeclCheck = "KB",
    /// 大域に名前があるかを acc に（厳格な代入が、右辺より前に束縛を決めるため）
    GlobalHas = "K",
    LdaCtx = "NN",
    StaCtx = "NN",
    /// TDZ を確かめて読む（K は名前）
    LdaCtxChecked = "NNK",
    StaCtxChecked = "NNK",
    PushCtx = "N",
    PopCtx = "",
    /// 今の環境を写して入れ替える（for の 1 周ごとの let）
    CloneCtx = "",
    /// レジスタが HOLE なら ReferenceError（K は名前）
    ThrowIfHole = "RK",
    // プロパティ
    GetNamed = "RKC",
    GetNamedAcc = "KC",
    SetNamed = "RKC",
    GetKeyed = "RC",
    SetKeyed = "RRC",
    /// CreateDataProperty(obj, key, acc)
    DefineField = "RR",
    DefineNamed = "RKC",
    /// acc の関数を getter / setter に（B: 1 は列挙できる）
    DefineGetter = "RRB",
    DefineSetter = "RRB",
    /// メソッドを定義する（列挙できない。home object を設定）: obj, key, B=列挙できるか
    DefineMethod = "RRB",
    Delete = "R",
    /// acc の値を source に CopyDataProperties。R は除外するキーの配列（なければ 0xffff）
    CopyData = "RR",
    GetSuper = "R",
    SetSuper = "RR",
    // 私的な名前（#x）: acc が値、R の obj、R の名前（private symbol）
    GetPrivate = "RR",
    SetPrivate = "RR",
    DefinePrivate = "RR",
    HasPrivate = "R",
    NewPrivateName = "K",
    // リテラル
    CreateObject = "N",
    /// N は、これから足す要素の数の見込み（その分の場所を先に取る）
    CreateArray = "N",
    ArrayPush = "R",
    ArrayPushHole = "R",
    ArraySpread = "R",
    CreateRegExp = "KK",
    CreateClosure = "K",
    /// クラスを作る: R にスーパークラス（なければ HOLE）。acc に constructor の関数。結果 acc = constructor、R+1 = prototype
    CreateClass = "R",
    /// デコレーターの処理 B 番。R は引数の配列、結果は acc
    Deco = "BR",
    TemplateObject = "K",
    /// クラスのインスタンスフィールドの表（[キー, 初期化関数, ...] の配列 R2）を constructor R1 に
    SetClassFields = "RR",
    /// 入れ物 R1 に定義した私的なメソッド・アクセサ（名前 R2）を、フィールドの表 R3 に [名前, 値, 種類] で足す
    PushPrivateMember = "RRR",
    /// acc の関数の home object を R に
    SetHome = "R",
    /// オブジェクトリテラルの __proto__: R のオブジェクトのプロトタイプを acc に
    SetProtoLit = "R",
    // 演算（acc = R op acc）。B は FRESH_* の印
    Add = "RB",
    Sub = "RB",
    Mul = "RB",
    Div = "RB",
    Mod = "RB",
    Exp = "RB",
    BitAnd = "RB",
    BitOr = "RB",
    BitXor = "RB",
    Shl = "RB",
    Shr = "RB",
    UShr = "RB",
    AddSmi = "I",
    Inc = "",
    Dec = "",
    Negate = "",
    BitNot = "",
    Not = "",
    Typeof = "",
    ToNumeric = "",
    ToStringOp = "",
    ToKey = "",
    ToObject = "",
    Eq = "R",
    NotEq = "R",
    StrictEq = "R",
    StrictNotEq = "R",
    Lt = "R",
    Le = "R",
    Gt = "R",
    Ge = "R",
    InstanceOf = "R",
    In = "R",
    // 制御
    Jump = "J",
    JumpIfTrue = "J",
    JumpIfFalse = "J",
    JumpIfNullish = "J",
    JumpIfNotNullish = "J",
    JumpIfUndefined = "J",
    JumpIfNotUndefined = "J",
    Return = "",
    Throw = "",
    /// 種類 B（0: TypeError、1: ReferenceError、2: SyntaxError、3: RangeError）と K の文
    ThrowError = "BK",
    /// finally の終わり: R の種類（0 なし、1 throw、2 return、3 break/continue の飛び先）に従う
    EndFinally = "R",
    /// 呼び出し: callee, this, 引数の最初のレジスタ, 個数
    Call = "RRRN",
    /// 引数は R の配列
    CallSpread = "RRR",
    New = "RRN",
    NewSpread = "RR",
    SuperCall = "RN",
    SuperCallSpread = "R",
    /// acc = R の関数の [[GetPrototypeOf]]（super() の引数より先に決める）
    GetSuperCtor = "R",
    /// acc = home object の [[GetPrototypeOf]]（super.x の親。キーの変換より先に決める）
    GetSuperBase = "",
    /// super(): R1 から N 個の引数、R3 が親の constructor、R4 が new.target。acc = 作った this（束縛はしない）
    SuperConstruct = "RNRR",
    /// 引数の配列が R1、R2 が親の constructor、R3 が new.target
    SuperConstructSpread = "RRR",
    /// acc を this に束縛する（すでに束縛されていれば ReferenceError）
    BindThis = "",
    /// acc（環境の this）が穴でなければフレームの this にする
    RefreshThis = "",
    /// acc（環境の this）が穴でなければ ReferenceError
    CheckThisUnbound = "",
    /// R1 の constructor のインスタンスフィールドを R2 のオブジェクトに付ける
    InitFields = "RR",
    CreateArguments = "",
    /// mapped な arguments: 仮引数ごとの環境の番号の配列の定数
    CreateMappedArguments = "K",
    /// 仮引数への代入を arguments に写す: arguments を持つ環境の段数, 番号, 仮引数の添字（値は acc）
    SyncArg = "NNN",
    /// eval が作った var の入れ物（環境の段数, 番号）に名前があれば acc に読んで飛ぶ: 名前, 段数, 番号, 飛び先
    DynGet = "KNNJ",
    /// 同じく、あれば reg の値を書いて acc にして飛ぶ: 名前, 段数, 番号, 値のレジスタ, 飛び先
    DynSet = "KNNRJ",
    /// 同じく、あれば消した結果を acc にして飛ぶ
    DynDelete = "KNNJ",
    /// eval の var・関数を入れ物に作る: 名前, 段数, 番号, 種類（0 var、1 関数で値は acc）
    DynDeclare = "KNNB",
    /// N 番目以降の引数の配列
    CreateRest = "N",
    // 反復
    /// acc から反復子を得て R（反復子）と R+1（next）に入れる。B=1 は非同期
    GetIterator = "RB",
    /// R の反復子を 1 つ進める。終わったら J へ。値は acc
    IteratorStep = "RJ",
    /// acc のキーを ToPropertyKey に。R の基底が null / undefined なら先に TypeError
    ToKeyOf = "R",
    IteratorClose = "R",
    /// 例外 R2（または generator の return）で抜けるとき、R3 が true でなければ反復子 R1 を閉じて抜け続ける。R3 が 0xFFFF なら常に閉じる
    IteratorAbort = "RRR",
    // for await: acc = next() の結果（この後 await する）
    IteratorNext = "R",
    // acc の結果オブジェクトが done なら跳ぶ。でなければ acc = value
    IteratorResult = "J",
    /// acc のオブジェクトの for-in の状態を R に
    ForInPrepare = "R",
    /// 次のキーを acc に。終わったら J へ
    ForInNext = "RJ",
    // ジェネレータと async
    /// 止まる（B: 0 は yield、1 は await、2 は開始前）。再開したら acc に送られた値
    Suspend = "B",
    /// yield* の 1 歩: R は [反復子, next, 送る値, 種類]。終われば J へ（acc は結果の値）
    YieldStar = "RJ",
    /// async の yield* の 1 歩目: 内側の next/throw/return を呼ぶ（acc は await する値）。R は YieldStar と同じ
    YieldStarCall = "R",
    /// async の yield* の 2 歩目: await した結果を調べる。終われば第 1 の J へ、やり直しは第 2 の J へ
    YieldStarCheck = "RJJ",
    /// async 関数の await の結果を受ける（R は種類）
    ResumeKind = "R",
    Debugger = "",
    Nop = "",
    /// R に acc を名前として関数の name を設定（計算されたキー）
    SetFunctionName = "RB",
    /// 動的 import（R は指定子、acc は options、B は phase）
    ImportCall = "RB",
    ImportMeta = "",
    /// 大域の this（スクリプトの最上位のアロー関数から）
    LdaGlobalThis = "",
    /// import した名前を読む: 環境の段数, 番号（中身はつなぐ先 [環境, 番号] のセル）, 名前（TDZ の表示用）
    LdaImport = "NNK",
    /// モジュールの環境（今の環境）を、I 番のモジュールに覚えさせる
    ModuleEnv = "I",
    /// 直接 eval: callee, 引数の最初, 個数, Code::evals の番号
    CallEval = "RRNN",
    /// 引数が配列 R2 の直接 eval
    CallEvalSpread = "RRN",
    /// with 文（R のオブジェクトを環境に）
    PushWith = "R",
    /// 名前 K を持つ with オブジェクトを環境 N 段の中から探して R に（なければ HOLE）
    WithFind = "KNR",
    /// R が HOLE なら跳ぶ
    JumpIfNoWith = "RJ",
    /// with オブジェクト R から名前 K を読む / 書く（acc）/ 消す
    WithGet = "RK",
    WithPut = "RK",
    WithDelete = "RK",
    /// acc が null/undefined なら TypeError（分割代入）
    RequireCoercible = "",
    /// acc がオブジェクトでなければ TypeError（反復子の結果など）
    RequireObject = "",
    // using: 廃棄の入れ物は R
    UsingNew = "R",
    /// acc を入れ物に足す（B=1 は await using）
    UsingAdd = "RB",
    /// 廃棄の始め: R2 は finally の種類（throw ならその値を覚える）
    UsingBegin = "RR",
    /// 1 つ廃棄する。await が要るなら acc にその値を置いて次へ、全部終わったら J へ
    UsingStep = "RJ",
    /// await の拒否（acc）を廃棄の失敗に足す
    UsingError = "R",
    /// 廃棄で出た例外があれば投げる
    UsingEnd = "R",
    /// 機械語に入る。Native::steps にだけある
    Native = "",
}

impl Op {
    #[inline(always)]
    pub fn from(b: u8) -> Op {
        debug_assert!((b as usize) < OP_COUNT);
        unsafe { core::mem::transmute(b) }
    }

    /// 命令全体の長さ
    #[inline(always)]
    pub fn size(self) -> usize {
        OP_SIZES[self as usize] as usize
    }
}

const OP_SIZES: [u8; OP_COUNT] = {
    let mut sizes = [1; OP_COUNT];
    let mut i = 0;
    while i < OP_COUNT {
        let args = OP_ARGS[i].as_bytes();
        let mut k = 0;
        while k < args.len() {
            sizes[i] += match args[k] {
                b'R' | b'N' => 2,
                b'B' => 1,
                _ => 4,
            };
            k += 1;
        }
        i += 1;
    }
    sizes
};

/// 例外の受け手
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    pub start: u32,
    pub end: u32,
    pub target: u32,
    /// 受けたときの環境の深さを戻すため、try の入口で環境を入れておいたレジスタ
    pub ctx_reg: u16,
    /// finally か（generator の return も受ける）
    pub finally: bool,
}

/// new で作るオブジェクトの形。関数の形と prototype の値が同じなら使える（GC のたびに消す）
#[derive(Clone, Copy, Default)]
pub struct ThisShape {
    /// 関数の形（0 は空）
    pub func_shape: u32,
    /// 関数の中の、prototype の値の位置
    pub off: u32,
    pub proto: Value,
    pub shape: Value,
}

/// プロパティの IC
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Ic {
    /// 受け手の形（0 は空）
    pub shape: u32,
    /// 見つかった所: 0 = 自分のインライン、1 = 自分の props、2 = プロトタイプ（holder）のインライン、3 = 遷移して足す、
    /// 4 = 遷移して props に足す、6 = getter（holder のインライン。holder が 0 なら自分）
    /// 7 = 配列の length、8 = 文字列のメソッド、9 = プロトタイプの鎖の終わり（holder）までどこにもない
    /// 10, 11, 12 = 3 段以上の鎖の 2、9、6。mid は Vm::chains の番号
    pub kind: u8,
    /// インラインならオブジェクトの先頭からのバイト数、props なら番号
    pub off: u32,
    /// プロトタイプで見つかったときの持ち主とその形 / 足すときは Vm::guards の番号と遷移先の形
    pub holder: u32,
    pub holder_shape: u32,
    /// 2 段上のプロトタイプで見つかったとき、間のプロトタイプの形（0 は 1 段以内） / 足すときは覚えたときの guards の値
    pub mid: u32,
}

/// with 文の環境（Context のヘッダのフラグ）
pub const WITH_CTX: u32 = 1;

pub const STRICT: u32 = 1;
pub const ARROW: u32 = 2;
pub const GENERATOR: u32 = 4;
pub const ASYNC: u32 = 8;
pub const CLASS_CTOR: u32 = 16;
pub const DERIVED: u32 = 32;
pub const METHOD: u32 = 64;
/// new できる（普通の関数とクラス）
pub const CONSTRUCTABLE: u32 = 128;
/// this を環境の 1 番に置く（中のアローが使う）
pub const THIS_IN_CTX: u32 = 256;
pub const SCRIPT: u32 = 512;
pub const GETTER: u32 = 1024;
pub const SETTER: u32 = 2048;
/// 関数自身の環境（PushCtx）を入口で作る
pub const HAS_CTX: u32 = 4096;
pub const MODULE: u32 = 8192;
/// 本体を作るまでに `arguments` を作る
pub const USES_ARGUMENTS: u32 = 16384;
/// クラスフィールドの初期化関数（constructor の入口で呼ぶ）
pub const FIELD_INIT: u32 = 32768;
/// 仮引数が単純でない（arguments は mapped にならない）
pub const NON_SIMPLE: u32 = 65536;

pub struct Source {
    pub text: String,
    pub name: String,
    /// 各行の先頭の位置（行・桁を初めて求めるときに作る）
    lines: crate::once::Once<Vec<u32>>,
}

impl Source {
    pub fn new(text: String, name: String) -> Source {
        Source { text, name, lines: crate::once::Once::new() }
    }

    /// 位置から行と桁（どちらも 1 始まり）
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.text.len());
        let lines = self.lines.get_or_init(|| {
            let mut lines = alloc::vec![0];
            lines.extend(self.text.bytes().enumerate().filter(|&(_, b)| b == b'\n').map(|(i, _)| i as u32 + 1));
            lines
        });
        let line = lines.partition_point(|&start| start as usize <= pos);
        (line, pos - lines[line - 1] as usize + 1)
    }
}

/// まだコンパイルしていない関数の情報（コンパイル前の取り出し用）
pub struct Lazy {
    /// 自由な名前の在りか（段数、下位 16 ビットに環境内の番号、上位ビットに属性。段数 u16::MAX はグローバル）
    pub free: Vec<(Value, u16, u32)>,
    pub context: jsparse::ast::Context,
    pub kind: jsparse::ast::FunctionKind,
    pub is_async: bool,
    pub is_generator: bool,
}

/// セルの番号にこの印があれば、まだコンパイルしていない関数（Vm::lazies の番号）
pub const LAZY_BIT: u32 = 1 << 31;

/// まだコンパイルしていない関数の小さな記録。呼ばれるときに Code にする。
/// 自由な名前は Vm::lazy_free の free_at から free_len 個
#[derive(Clone, Copy)]
pub struct LazyRec {
    pub cell: Value,
    pub name: Value,
    pub source: u32,
    pub span: (u32, u32),
    pub flags: u32,
    pub free_at: u32,
    pub length: u16,
    pub free_len: u16,
    /// Context の各フラグ（ビット 0..9、12）と FunctionKind（ビット 9..12）
    pub ctx: u16,
    /// 関数の [[Realm]]
    pub realm: u16,
}

impl LazyRec {
    pub fn pack_ctx(c: &jsparse::ast::Context, k: jsparse::ast::FunctionKind) -> u16 {
        use jsparse::ast::FunctionKind as K;
        let bits = [c.strict, c.module, c.new_target, c.super_property, c.super_call, c.await_op, c.yield_op, c.in_class, c.named_expr];
        let mut v = 0u16;
        for (i, b) in bits.iter().enumerate() {
            v |= (*b as u16) << i;
        }
        let k = match k {
            K::Normal => 0,
            K::Arrow => 1,
            K::Method => 2,
            K::Getter => 3,
            K::Setter => 4,
            K::Constructor => 5,
            K::DerivedConstructor => 6,
        };
        v | k << 9 | (c.field_init as u16) << 12
    }

    pub fn context(&self) -> jsparse::ast::Context {
        let b = |i: u16| self.ctx >> i & 1 != 0;
        jsparse::ast::Context {
            strict: b(0),
            module: b(1),
            new_target: b(2),
            super_property: b(3),
            super_call: b(4),
            await_op: b(5),
            yield_op: b(6),
            in_class: b(7),
            named_expr: b(8),
            field_init: b(12),
        }
    }

    pub fn kind(&self) -> jsparse::ast::FunctionKind {
        use jsparse::ast::FunctionKind as K;
        match self.ctx >> 9 & 7 {
            0 => K::Normal,
            1 => K::Arrow,
            2 => K::Method,
            3 => K::Getter,
            4 => K::Setter,
            5 => K::Constructor,
            _ => K::DerivedConstructor,
        }
    }
}

pub struct Code {
    pub cell: Value,
    pub bytecode: Vec<u8>,
    pub consts: Vec<Value>,
    pub ics: Vec<Ic>,
    /// IC の個数。表は enable_ics で作る
    pub nics: u32,
    /// 呼ばれた回数（IC の表を作るまで数える）
    pub calls: u8,
    /// 遅延コンパイルで作った Code なら、作り直すための記録（自由な名前は Vm::lazy_free に残してある）
    pub flushable: bool,
    /// 最後に呼ばれてから GC を何回越えたか
    pub age: u8,
    pub free_at: u32,
    pub free_len: u16,
    pub ctx: u16,
    /// 関数の [[Realm]]
    pub realm: u16,
    pub handlers: Vec<Handler>,
    pub nregs: u16,
    pub nparams: u16,
    pub flags: u32,
    pub name: Value,
    /// Function.prototype.length
    pub length: u16,
    pub source: u32,
    pub span: (u32, u32),
    /// (pc, ソースの位置) の並びを、前との差の可変長で持つ（encode_positions）
    pub positions: Vec<u8>,
    /// クラスの constructor なら、フィールドの初期化関数（Code のセル）
    pub fields: Value,
    /// constructor なら、最初に作ったオブジェクトのプロパティの数（0 はまだ分からない）。次からその分の場所を中に取る
    pub this_props: u8,
    /// constructor なら、前に作ったオブジェクトの形
    pub this_shape: ThisShape,
    /// 直接 eval の呼び出し位置ごとの、見えている名前など
    pub evals: Vec<alloc::sync::Arc<crate::compiler::EvalSite>>,
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub jit: Option<alloc::boxed::Box<crate::jit::Native>>,
    /// 呼び出しと繰り返しの多さ
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub hot: u32,
    /// 場所がなくて置けなかった機械語の長さ（0 はまだ分からない）
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub jit_len: u32,
}

impl Code {
    /// インタプリタが読む命令の列
    #[inline(always)]
    pub fn steps(&self) -> *const u8 {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if let Some(jit) = &self.jit {
            return jit.steps();
        }
        self.bytecode.as_ptr()
    }

    pub fn new() -> Code {
        Code {
            cell: Value(0),
            bytecode: Vec::new(),
            consts: Vec::new(),
            ics: Vec::new(),
            nics: 0,
            calls: 0,
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            jit: None,
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            hot: 0,
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            jit_len: 0,
            flushable: false,
            age: 0,
            free_at: 0,
            free_len: 0,
            ctx: 0,
            realm: 0,
            handlers: Vec::new(),
            nregs: 0,
            nparams: 0,
            flags: 0,
            name: Value(0),
            length: 0,
            source: 0,
            span: (0, 0),
            positions: Vec::new(),
            fields: Value(0),
            this_props: 0,
            this_shape: ThisShape::default(),
            evals: Vec::new(),
        }
    }

    pub fn trace(&self, out: &mut impl FnMut(Value)) {
        for &v in self.consts.iter() {
            out(v);
        }
        out(self.name);
        out(self.fields);
        // IC の形は弱い。持ち主（holder）は形が生きている間だけ意味があるので、これも弱い
    }

    /// IC を読む（表がまだなければ空）
    #[inline(always)]
    pub fn ic(&self, i: u32) -> &Ic {
        const EMPTY: &Ic = &Ic { shape: 0, kind: 0, off: 0, holder: 0, holder_shape: 0, mid: 0 };
        // 表は空か、IC の個数ぶんある
        if self.ics.is_empty() { EMPTY } else { unsafe { self.ics.get_unchecked(i as usize) } }
    }

    /// IC に覚える（表がなければ覚えない）
    #[inline]
    pub fn set_ic(&mut self, i: u32, e: Ic) {
        if !self.ics.is_empty() {
            self.ics[i as usize] = e;
        }
    }

    /// IC の表を作る（2 度目の呼び出しとループで。1 度しか動かない関数には持たせない）
    #[cold]
    pub fn enable_ics(&mut self) {
        if self.ics.is_empty() {
            self.ics = alloc::vec![Ic::default(); self.nics as usize];
        }
    }

    pub fn clear_dead_ics(&mut self, heap: &Heap) {
        self.this_shape = ThisShape::default();
        for ic in self.ics.iter_mut() {
            if ic.shape != 0 {
                // 足すときの holder と mid は番号で、セルではない
                let adds = matches!(ic.kind, 3 | 4);
                let dead = ic.kind >= 10
                    || !heap.is_marked(Value(ic.shape))
                    || (!adds && ic.holder != 0 && !heap.is_marked(Value(ic.holder)))
                    || (ic.holder_shape != 0 && !heap.is_marked(Value(ic.holder_shape)))
                    || (!adds && ic.mid != 0 && !heap.is_marked(Value(ic.mid)));
                if dead {
                    *ic = Ic::default();
                }
            }
        }
    }

    /// pc に当たるソースの位置
    pub fn position(&self, pc: u32) -> u32 {
        let (mut at, mut p, mut pos) = (0, 0u32, 0u32);
        let mut found = self.span.0;
        while at < self.positions.len() {
            p = p.wrapping_add(read_varint(&self.positions, &mut at));
            let d = read_varint(&self.positions, &mut at);
            pos = pos.wrapping_add((d >> 1) ^ (d & 1).wrapping_neg());
            if p > pc {
                break;
            }
            found = pos;
        }
        found
    }
}

fn read_varint(b: &[u8], at: &mut usize) -> u32 {
    let (mut v, mut shift) = (0u32, 0);
    while let Some(&x) = b.get(*at) {
        *at += 1;
        v |= ((x & 0x7f) as u32) << shift;
        if x & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    v
}

fn write_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// (pc, 位置) の並び（pc は増える順）を、前との差（位置は符号つき）の可変長にする
pub fn encode_positions(list: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(list.len() * 3);
    let (mut p, mut pos) = (0u32, 0u32);
    for &(q, x) in list {
        write_varint(&mut out, q.wrapping_sub(p));
        let d = x.wrapping_sub(pos) as i32;
        write_varint(&mut out, ((d << 1) ^ (d >> 31)) as u32);
        p = q;
        pos = x;
    }
    out.shrink_to_fit();
    out
}

/// 逆アセンブル（試験と調べもの用）
pub fn disassemble(code: &Code) -> String {
    use core::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "; flags {:#x} nregs {} nparams {} handlers {:?}", code.flags, code.nregs, code.nparams,
        code.handlers.iter().map(|h| (h.start, h.end, h.target, h.finally)).collect::<Vec<_>>());
    let b = &code.bytecode;
    let mut pc = 0;
    while pc < b.len() {
        let op = Op::from(b[pc]);
        let _ = write!(out, "{:5} {:?}", pc, op);
        let mut p = pc + 1;
        for c in OP_ARGS[op as usize].bytes() {
            match c {
                b'R' | b'N' => {
                    let _ = write!(out, " {}{}", if c == b'R' { "r" } else { "" }, u16::from_le_bytes([b[p], b[p + 1]]));
                    p += 2;
                }
                b'B' => {
                    let _ = write!(out, " {}", b[p]);
                    p += 1;
                }
                _ => {
                    let v = u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
                    let _ = match c {
                        b'I' => write!(out, " {}", v as i32),
                        b'K' => write!(out, " k{}", v),
                        b'J' => write!(out, " ->{}", v),
                        _ => write!(out, " ic{}", v),
                    };
                    p += 4;
                }
            }
        }
        out.push('\n');
        pc = p;
    }
    out
}
