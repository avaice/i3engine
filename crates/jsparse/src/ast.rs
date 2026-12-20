//! JavaScript の構文木（ESTree に近い形）。位置はソースのバイト位置。

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// 識別子。エスケープがなければソースをそのまま指す
pub type Name<'a> = Cow<'a, str>;

/// 文字列リテラルの値。単独のサロゲートを含むときだけ UTF-16 で持つ
#[derive(Clone, Debug, PartialEq)]
pub enum Str<'a> {
    Utf8(Cow<'a, str>),
    Utf16(Vec<u16>),
}

#[derive(Clone, Debug)]
pub struct Ident<'a> {
    pub name: Name<'a>,
    pub span: Span,
}

// ---- プログラム ----

#[derive(Debug)]
pub struct Program<'a> {
    pub body: Vec<Stmt<'a>>,
    pub module: bool,
    pub strict: bool,
    pub span: Span,
    /// 中の関数を含めて参照しているのに、プログラムの中で宣言されていない名前（グローバル）
    pub free: Vec<Name<'a>>,
}

// ---- 文 ----

#[derive(Debug)]
pub struct Stmt<'a> {
    pub kind: StmtKind<'a>,
    pub span: Span,
}

#[derive(Debug)]
pub enum StmtKind<'a> {
    Expr(Expr<'a>),
    /// "use strict" などの指令。Expr と同じだが、指令の並びの中にあったことを示す
    Directive(Str<'a>),
    Block(Vec<Stmt<'a>>),
    Empty,
    Debugger,
    Var(VarDecl<'a>),
    Function(Box<Function<'a>>),
    Class(Box<Class<'a>>),
    If { test: Expr<'a>, then: Box<Stmt<'a>>, otherwise: Option<Box<Stmt<'a>>> },
    For { init: Option<ForInit<'a>>, test: Option<Expr<'a>>, update: Option<Expr<'a>>, body: Box<Stmt<'a>> },
    ForIn { left: ForHead<'a>, right: Expr<'a>, body: Box<Stmt<'a>> },
    ForOf { left: ForHead<'a>, right: Expr<'a>, body: Box<Stmt<'a>>, is_await: bool },
    While { test: Expr<'a>, body: Box<Stmt<'a>> },
    DoWhile { body: Box<Stmt<'a>>, test: Expr<'a> },
    Return(Option<Expr<'a>>),
    Break(Option<Ident<'a>>),
    Continue(Option<Ident<'a>>),
    Throw(Expr<'a>),
    Try { block: Vec<Stmt<'a>>, handler: Option<Catch<'a>>, finalizer: Option<Vec<Stmt<'a>>> },
    Switch { discriminant: Expr<'a>, cases: Vec<SwitchCase<'a>> },
    Labeled { label: Ident<'a>, body: Box<Stmt<'a>> },
    With { object: Expr<'a>, body: Box<Stmt<'a>> },
    Import(Box<ImportDecl<'a>>),
    Export(Box<ExportDecl<'a>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
    /// `using x = ...`
    Using,
    /// `await using x = ...`
    AwaitUsing,
}

#[derive(Debug)]
pub struct VarDecl<'a> {
    pub kind: VarKind,
    pub decls: Vec<Declarator<'a>>,
}

#[derive(Debug)]
pub struct Declarator<'a> {
    pub target: Pattern<'a>,
    pub init: Option<Expr<'a>>,
    pub span: Span,
}

#[derive(Debug)]
pub enum ForInit<'a> {
    Var(VarDecl<'a>),
    Expr(Expr<'a>),
}

/// for-in / for-of の左辺
#[derive(Debug)]
pub enum ForHead<'a> {
    /// `for (let x of ...)`。宣言はちょうど 1 つ。初期値は sloppy の `for (var x = 1 in o)` だけ
    Var(VarDecl<'a>),
    Pattern(Pattern<'a>),
}

#[derive(Debug)]
pub struct Catch<'a> {
    pub param: Option<Pattern<'a>>,
    pub body: Vec<Stmt<'a>>,
    pub span: Span,
}

#[derive(Debug)]
pub struct SwitchCase<'a> {
    /// None は default
    pub test: Option<Expr<'a>>,
    pub body: Vec<Stmt<'a>>,
    pub span: Span,
}

// ---- モジュール ----

#[derive(Debug)]
pub struct ImportDecl<'a> {
    pub specifiers: Vec<ImportSpecifier<'a>>,
    pub source: Str<'a>,
    pub attributes: Vec<(Str<'a>, Str<'a>)>,
}

#[derive(Debug)]
pub enum ImportSpecifier<'a> {
    /// `import x from`
    Default(Ident<'a>),
    /// `import * as x from`
    Namespace(Ident<'a>),
    /// `import { imported as local }`。imported は文字列の名前もあり得る
    Named { imported: Str<'a>, local: Ident<'a> },
    /// `import source x from`
    Source(Ident<'a>),
    /// `import defer * as x from`
    DeferNamespace(Ident<'a>),
}

#[derive(Debug)]
pub enum ExportDecl<'a> {
    /// `export var/let/const/function/class ...`
    Decl(Stmt<'a>),
    /// `export default function/class ...`（名前がなくてもよい）
    DefaultDecl(Stmt<'a>),
    /// `export default <式>;`
    DefaultExpr(Expr<'a>),
    /// `export { local as exported }`、`export { a as b } from "m"`
    Named { specifiers: Vec<(Str<'a>, Str<'a>)>, source: Option<Str<'a>>, attributes: Vec<(Str<'a>, Str<'a>)> },
    /// `export * from "m"`、`export * as ns from "m"`
    All { exported: Option<Str<'a>>, source: Str<'a>, attributes: Vec<(Str<'a>, Str<'a>)> },
}

// ---- 式 ----

#[derive(Debug)]
pub struct Expr<'a> {
    pub kind: ExprKind<'a>,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind<'a> {
    Ident(Name<'a>),
    This,
    Super,
    Null,
    Bool(bool),
    Num(f64),
    /// 10 進の数字列（`0x10n` なら "16"）。区切りの `_` は除く
    BigInt(Cow<'a, str>),
    Str(Str<'a>),
    Regex { pattern: Cow<'a, str>, flags: Cow<'a, str> },
    Template(Template<'a>),
    TaggedTemplate { tag: Box<Expr<'a>>, quasi: Template<'a> },
    /// None は穴（`[1, , 2]`）
    Array(Vec<Option<Element<'a>>>),
    Object(Vec<Property<'a>>),
    /// 関数式とアロー関数（Function::arrow で区別）
    Function(Box<Function<'a>>),
    Class(Box<Class<'a>>),
    Unary { op: UnaryOp, arg: Box<Expr<'a>> },
    Update { op: UpdateOp, prefix: bool, target: Box<Expr<'a>> },
    Binary { op: BinaryOp, left: Box<Expr<'a>>, right: Box<Expr<'a>> },
    Logical { op: LogicalOp, left: Box<Expr<'a>>, right: Box<Expr<'a>> },
    /// `#x in obj`
    PrivateIn { name: Name<'a>, right: Box<Expr<'a>> },
    /// op が Assign 以外なら target は単純な参照（Ident か Member）
    Assign { op: AssignOp, target: Box<Pattern<'a>>, value: Box<Expr<'a>> },
    Cond { test: Box<Expr<'a>>, then: Box<Expr<'a>>, otherwise: Box<Expr<'a>> },
    /// optional は `f?.()`
    Call { callee: Box<Expr<'a>>, args: Vec<Element<'a>>, optional: bool },
    New { callee: Box<Expr<'a>>, args: Vec<Element<'a>> },
    /// optional は `a?.b`
    Member { object: Box<Expr<'a>>, prop: MemberProp<'a>, optional: bool },
    /// `a?.b.c` 全体を包む。中の optional な所で undefined になったら、ここまで飛ぶ
    OptionalChain(Box<Expr<'a>>),
    Seq(Vec<Expr<'a>>),
    Yield { arg: Option<Box<Expr<'a>>>, delegate: bool },
    Await(Box<Expr<'a>>),
    NewTarget,
    ImportMeta,
    /// `import(source, options)`。phase は 0: 通常、1: `import.source`、2: `import.defer`
    Import { source: Box<Expr<'a>>, options: Option<Box<Expr<'a>>>, phase: u8 },
}

#[derive(Debug)]
pub enum Element<'a> {
    Expr(Expr<'a>),
    Spread(Expr<'a>),
}

#[derive(Debug)]
pub enum MemberProp<'a> {
    /// `a.b`
    Name(Name<'a>),
    /// `a.#b`
    Private(Name<'a>),
    /// `a[b]`
    Computed(Box<Expr<'a>>),
}

#[derive(Debug)]
pub struct Template<'a> {
    /// 式より 1 つ多い。cooked が None なのは不正なエスケープ（タグ付きテンプレートだけで許される）
    pub quasis: Vec<TemplatePart<'a>>,
    pub exprs: Vec<Expr<'a>>,
}

#[derive(Debug)]
pub struct TemplatePart<'a> {
    pub cooked: Option<Str<'a>>,
    /// 改行は \n に正規化済み
    pub raw: Cow<'a, str>,
    pub span: Span,
}

#[derive(Debug)]
pub enum PropKey<'a> {
    /// 識別子の名前（予約語も含む）
    Name(Name<'a>),
    Str(Str<'a>),
    Num(f64),
    BigInt(Cow<'a, str>),
    Computed(Box<Expr<'a>>),
    /// クラスの中だけ
    Private(Name<'a>),
}

#[derive(Debug)]
pub enum Property<'a> {
    /// `key: value`。shorthand は `{ a }`
    Init { key: PropKey<'a>, value: Expr<'a>, shorthand: bool, span: Span },
    Method { key: PropKey<'a>, kind: MethodKind, func: Box<Function<'a>>, span: Span },
    Spread(Expr<'a>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodKind {
    Method,
    Get,
    Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Minus,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Eq,
    NotEq,
    StrictEq,
    StrictNotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Shl,
    Shr,
    UShr,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitOr,
    BitXor,
    BitAnd,
    In,
    Instanceof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalOp {
    Or,
    And,
    Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Binary(BinaryOp),
    Logical(LogicalOp),
}

// ---- パターン（代入先・束縛） ----

#[derive(Debug)]
pub struct Pattern<'a> {
    pub kind: PatternKind<'a>,
    pub span: Span,
}

#[derive(Debug)]
pub enum PatternKind<'a> {
    Ident(Name<'a>),
    /// 代入式の左辺だけ（`a.b = 1`、`[a.b] = x`）。中身は Member か OptionalChain でない式
    Expr(Box<Expr<'a>>),
    Array { elems: Vec<Option<Pattern<'a>>>, rest: Option<Box<Pattern<'a>>> },
    Object { props: Vec<PatternProp<'a>>, rest: Option<Box<Pattern<'a>>> },
    /// 初期値つき（`a = 1`）
    Default { target: Box<Pattern<'a>>, value: Box<Expr<'a>> },
}

#[derive(Debug)]
pub struct PatternProp<'a> {
    pub key: PropKey<'a>,
    pub value: Pattern<'a>,
    pub shorthand: bool,
}

// ---- 関数とクラス ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionKind {
    Normal,
    Arrow,
    Method,
    Getter,
    Setter,
    /// クラスの constructor
    Constructor,
    /// extends のあるクラスの constructor
    DerivedConstructor,
}

#[derive(Debug)]
pub struct Function<'a> {
    pub id: Option<Ident<'a>>,
    pub kind: FunctionKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub params: Vec<Pattern<'a>>,
    /// `...rest`
    pub rest: Option<Pattern<'a>>,
    pub body: Body<'a>,
    /// 関数全体（Function.prototype.toString が返す範囲）
    pub span: Span,
    /// この関数自身が strict か（外から受け継いだ分も含む）
    pub strict: bool,
    /// 仮引数がすべて単純な識別子で、初期値も rest もない
    pub simple_params: bool,
    /// 中の関数を含めて参照しているのに、この関数の中で宣言されていない名前
    pub free: Vec<Name<'a>>,
    /// 直接の eval を含む（中の関数も含む）。外側の変数をすべて残す必要がある
    pub has_eval: bool,
    /// `arguments` を使う（アローの中も含む。アロー自身では外側の arguments を指す）
    pub uses_arguments: bool,
    /// this・super・new.target を使う（中のアローも含む）
    pub uses_this: bool,
    /// この関数を読み直すときに要る、外側の文脈
    pub context: Context,
}

/// 関数の外側の文脈。遅延パースした関数を parse_function で読み直すときに渡す
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub strict: bool,
    pub module: bool,
    /// new.target を書ける（関数の中）
    pub new_target: bool,
    /// super.x を書ける（メソッドの中）
    pub super_property: bool,
    /// super() を書ける（派生クラスの constructor の中）
    pub super_call: bool,
    /// await が演算子（async 関数の中、またはモジュールの最上位）
    pub await_op: bool,
    /// yield が演算子（ジェネレータの中）
    pub yield_op: bool,
    /// クラスの中（#x を書ける）
    pub in_class: bool,
    /// クラスのフィールドの初期値の中（arguments を書けない）
    pub field_init: bool,
    /// 名前つきの関数式（自分の名前を自分で束縛するので、free に入らない）
    pub named_expr: bool,
}

#[derive(Debug)]
pub enum Body<'a> {
    Block(Vec<Stmt<'a>>),
    /// アローの `=> 式`
    Expr(Box<Expr<'a>>),
    /// 遅延パースで捨てた。Function::span の位置から parse_function で読み直す
    Lazy,
}

#[derive(Debug)]
pub struct Class<'a> {
    pub id: Option<Ident<'a>>,
    pub super_class: Option<Expr<'a>>,
    /// constructor も members の中の Method（kind が Constructor / DerivedConstructor）として入る
    pub members: Vec<ClassMember<'a>>,
    /// `@dec class {}`。書かれた順
    pub decorators: Vec<Expr<'a>>,
    pub span: Span,
}

#[derive(Debug)]
pub enum ClassMember<'a> {
    Method {
        key: PropKey<'a>,
        kind: MethodKind,
        is_static: bool,
        func: Box<Function<'a>>,
        decorators: Vec<Expr<'a>>,
        span: Span,
    },
    /// フィールドの初期値は、引数のない Method 関数（kind = Method、body = Expr）として持つ。free などを使えるように
    /// accessor は `accessor x = 1`（自動アクセサー）
    Field {
        key: PropKey<'a>,
        is_static: bool,
        accessor: bool,
        value: Option<Box<Function<'a>>>,
        decorators: Vec<Expr<'a>>,
        span: Span,
    },
    /// `static { ... }`。引数のない Method 関数として持つ
    StaticBlock(Box<Function<'a>>),
}
