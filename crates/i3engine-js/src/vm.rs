//! VM 全体: ヒープ、intern の表、コード、組み込みオブジェクト、GC の駆動

use crate::bytecode::{Code, FRESH_LEFT, FRESH_RIGHT};
use crate::heap::{Heap, Kind, header};
use crate::realm::RealmState;
use crate::shape::{self, ObjKind};
use crate::string::StringTable;
use crate::value::Value;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

macro_rules! values_struct {
    ($name:ident { $($field:ident),* $(,)? }) => {
        #[derive(Default)]
        #[repr(C)]
        pub struct $name { $(pub $field: Value,)* }
        impl $name {
            pub fn all(&self) -> &[Value] {
                unsafe { core::slice::from_raw_parts(self as *const Self as *const Value, core::mem::size_of::<Self>() / 4) }
            }
        }
    };
}

values_struct!(Intrinsics {
    object_proto, function_proto, array_proto, string_proto, number_proto, boolean_proto, symbol_proto,
    bigint_proto, error_proto, iterator_proto, array_iterator_proto, string_iterator_proto, map_iterator_proto,
    set_iterator_proto, regexp_string_iterator_proto, generator_proto, async_generator_proto,
    generator_function_proto, async_function_proto, async_generator_function_proto, async_from_sync_iterator_proto,
    promise_proto, regexp_proto, date_proto, map_proto, set_proto, weakmap_proto, weakset_proto, weakref_proto,
    finalization_registry_proto, proxy_ctor, arraybuffer_proto, dataview_proto, typedarray_proto,
    eval_error_proto, range_error_proto, reference_error_proto, syntax_error_proto, type_error_proto, uri_error_proto,
    aggregate_error_proto, suppressed_error_proto, disposable_stack_proto, async_disposable_stack_proto,
    async_iterator_proto, dispose_async_impl,
    object_ctor, function_ctor, array_ctor, promise_ctor, symbol_ctor, regexp_ctor,
    throw_type_error, array_proto_values, promise_resolve_fn, has_instance_fn, call_fn, apply_fn, has_own_fn, is_fn, iterator_ctor, iterator_helper_proto, wrap_valid_proto, shadow_realm_proto,
    // 形
    plain_shape, array_shape, function_shape, method_shape, arrow_shape, native_shape, ctor_native_shape, html_dda_shape,
    error_shape, arguments_shape, iter_result_shape, generator_shape, async_function_shape, class_ctor_shape,
    async_generator_shape, strict_arguments_shape, sloppy_function_shape, throw_type_error_accessor,
    typed_table, from_async_impl, temporal_table, intl_table,
    // this と globalThis（iframe の中なら WindowProxy）と、WindowProxy を素通しにする前の中身
    global_this, proxy_target, proxy_handler,
});

values_struct!(Atoms {
    length, prototype, constructor, name, message, value, done, next, get, set, writable, enumerable, configurable,
    to_string, value_of, call, apply, then, cause, errors, index, input, groups, indices, last_index, callee,
    caller, arguments, join, raw, default, empty, undefined, null, true_, false_, object, function, number, string,
    boolean, symbol, bigint, nan, infinity, minus_infinity, zero, anonymous, return_, throw_, stack,
    // well-known symbols
    sym_iterator, sym_async_iterator, sym_has_instance, sym_to_primitive, sym_to_string_tag, sym_species,
    sym_is_concat_spreadable, sym_unscopables, sym_match, sym_match_all, sym_replace, sym_search, sym_split,
    sym_dispose, sym_async_dispose, sym_metadata,
});

const SHAPE_CACHE: usize = 64;
/// guards の数（2 の累乗。末尾の 1 つを除く）
pub(crate) const GUARDS: usize = 256;
/// IC で扱うプロトタイプの鎖の長さ（HTML の要素が 6）
pub(crate) const CHAIN: usize = 6;
/// chains の数の上限
pub(crate) const CHAINS: usize = 1 << 14;
/// next_cache の数（2 の累乗）
pub(crate) const NEXT_CACHE: usize = 256;
/// prop_cache の数（2 の累乗）
pub(crate) const PROP_CACHE: usize = 512;
/// lookup_cache の数（2 の累乗）
pub(crate) const LOOKUP_CACHE: usize = 1024;
/// for_in_cache の数（2 の累乗）
pub(crate) const FOR_IN_CACHE: usize = 128;
/// レジスタのスタックの大きさ（値の数）。作り直さない
pub const STACK_MAX: usize = 256 * 1024;

/// 添字や名前のプロパティを外が持つオブジェクト（WebIDL の legacy platform object）。
/// 添字（Smi のキー）は自分のプロパティより先に、名前はプロトタイプのどこにもないときだけ聞く
#[derive(Clone, Copy)]
pub struct HostHooks {
    /// あればその値
    pub get: fn(&mut Vm, Value, Value) -> crate::R<Option<Value>>,
    /// 引き受けたら true（引き受けなければ普通のプロパティとして足す）
    pub set: fn(&mut Vm, Value, Value, Value) -> crate::R<bool>,
    /// 引き受けたら Some(消せたか)
    pub delete: fn(&mut Vm, Value, Value) -> crate::R<Option<bool>>,
    /// 持っているキー（添字は Smi）
    pub keys: fn(&mut Vm, Value, &mut Vec<Value>) -> crate::R<()>,
    /// WebIDL の特殊操作の有無（HOST_*）。0 なら従来どおり
    pub caps: fn(&mut Vm, Value) -> u16,
    /// [[Call]]（関数, this, 引数）。shape::CALLABLE のものだけ
    pub call: fn(&mut Vm, Value, Value, &[Value]) -> crate::R<Value>,
}

pub const HOST_INDEXED_GETTER: u16 = 1;
pub const HOST_INDEXED_SETTER: u16 = 2;
pub const HOST_NAMED_GETTER: u16 = 4;
pub const HOST_NAMED_SETTER: u16 = 8;
pub const HOST_NAMED_DELETER: u16 = 16;
/// [LegacyUnenumerableNamedProperties]
pub const HOST_UNENUMERABLE_NAMES: u16 = 32;
/// 名前は自分のプロパティではなくプロトタイプのアクセサ相当（`in`・[[Get]]・[[Set]] では見える）
pub const HOST_PROTO_NAMES: u16 = 64;
/// named properties object（WebIDL §3.7.4、WindowProperties）。名前の可視性は realm のグローバルオブジェクトで決まる。
/// 名前は writable・configurable な自分のプロパティに見えるが [[OwnPropertyKeys]] には出ない。
/// [[DefineOwnProperty]]・[[Delete]]・[[PreventExtensions]] は false、[[SetPrototypeOf]] は不変
pub const HOST_NAMED_PROPERTIES_OBJECT: u16 = 128;
/// [LegacyOverrideBuiltIns]。名前の可視性でプロトタイプを見ない（自分のプロパティだけ）
pub const HOST_OVERRIDE_BUILTINS: u16 = 256;

/// 現在でない Realm が持つ状態（現在の Realm の分は Vm の同名のフィールドにある）
pub struct RealmData {
    pub intr: Intrinsics,
    pub global: Value,
    pub global_lex: BTreeMap<u32, u32>,
    pub global_lex_names: Vec<Value>,
    pub global_lex_values: Value,
    pub global_const: alloc::collections::BTreeSet<u32>,
    pub global_var_names: alloc::collections::BTreeSet<u32>,
    pub persistent: Vec<Value>,
    pub legacy: crate::builtins::regexp_legacy::State,
    pub user: *mut (),
    pub eval_allowed: bool,
    pub host: Option<Box<dyn crate::Host>>,
}

impl RealmData {
    fn values(&self) -> impl Iterator<Item = Value> + '_ {
        let names = self.global_lex_names.iter().chain(self.persistent.iter()).chain([&self.global, &self.global_lex_values]);
        self.intr.all().iter().chain(names).copied().chain(self.global_var_names.iter().map(|&n| Value(n)))
    }
}

impl Default for RealmData {
    fn default() -> RealmData {
        RealmData {
            intr: Default::default(),
            global: Default::default(),
            global_lex: Default::default(),
            global_lex_names: Vec::new(),
            global_lex_values: Default::default(),
            global_const: Default::default(),
            global_var_names: Default::default(),
            persistent: Vec::new(),
            legacy: Default::default(),
            user: core::ptr::null_mut(),
            eval_allowed: true,
            host: None,
        }
    }
}

/// 組み込み関数の番号に Realm の番号を足した形（固定フィールド 0 の Smi）
pub const NATIVE_INDEX_BITS: u32 = 18;
pub const MAX_REALMS: usize = 1 << (30 - NATIVE_INDEX_BITS);

/// reject されたのに処理されていない Promise。handled なら、知らせたあとで処理されたもの
pub struct Rejection {
    pub promise: Value,
    pub reason: Value,
    pub handled: bool,
    pub realm: u32,
}

pub type NativeFn = fn(&mut Vm, Value, &[Value]) -> Result<Value, Value>;

pub struct Native {
    pub f: NativeFn,
    pub name: &'static str,
    pub length: u32,
    /// 埋め込む側の関数。this の Host オブジェクトの Realm で動かす
    pub(crate) host: bool,
}

pub struct Vm {
    pub heap: Heap,
    pub strings: StringTable,
    pub single_chars: [Value; 256],
    pub codes: Vec<Option<Box<Code>>>,
    free_codes: Vec<u32>,
    /// まだコンパイルしていない関数の記録（cell が 0 なら空き）
    pub lazies: Vec<crate::bytecode::LazyRec>,
    free_lazies: Vec<u32>,
    /// LazyRec の自由な名前（段数と番号つき）の置き場
    pub lazy_free: Vec<(Value, u16, u32)>,
    /// toString で返す範囲が span と違う関数（クラスの constructor ならクラス全体）。関数のセルから引く
    pub code_texts: alloc::collections::BTreeMap<Value, (u32, u32)>,
    /// lazy_free の中の使われなくなった個数
    lazy_dead: usize,
    /// バイトコードを捨てた関数の数（数えるだけ）
    pub flushed: u32,
    pub natives: Vec<Native>,
    /// 遷移の一覧を持つ形（GC の後に死んだ子を消す）
    pub shapes_with_transitions: Vec<Value>,
    /// (プロトタイプ, 種類, インラインの数) → 根の形
    pub root_shapes: BTreeMap<(u32, u8, u8), Value>,
    pub intr: Intrinsics,
    pub atoms: Atoms,
    pub global: Value,
    /// 今の Realm の番号
    pub realm: u32,
    /// Realm ごとの状態（番号で引く。今の Realm の項目は空）
    pub realms: Vec<RealmData>,
    /// Realm が 2 つ以上ある（1 つだけのときは切り替えの確認を省く）
    pub multi_realm: bool,
    pub(crate) realm_info: Vec<crate::realm::RealmInfo>,
    /// Rust の呼び出しが戻る先など、途中の GC で捨てない Realm
    pub(crate) realm_pins: Vec<u32>,
    /// 使い終えたが、まだ捨てていない Realm の数
    pub(crate) retired: u32,
    /// レジスタ（フレームの中身）
    pub stack: crate::pile::Pile<Value>,
    pub frames: crate::pile::Pile<crate::interp::Frame>,
    /// 機械語の呼び出しで使う、Code ごとの情報（codes と同じ番号）
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub(crate) infos: crate::pile::Pile<crate::jit::Info>,
    /// 機械語を置く場所（set_code_memory で決める）
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    pub(crate) jit: Option<crate::jit::Shared>,
    /// Rust のヒープに置いた値を一時的に生かす
    pub roots: Vec<Value>,
    /// 外から持ち続ける値（Persistent）。None は空き
    pub persistent: Vec<Value>,
    pub jobs: alloc::collections::VecDeque<crate::interp::Job>,
    pub stack_base: usize,
    pub gc_enabled: bool,
    /// 仕様の組み込みオブジェクトを作っている途中
    pub(crate) building: bool,
    pub symbol_counter: u32,
    pub host: Option<Box<dyn crate::Host>>,
    /// 埋め込む側（ブラウザ）が自由に使うポインタ。ネイティブ関数から自分の状態にたどり着くため
    pub user: *mut (),
    /// shape::EXOTIC の Host オブジェクトのプロパティ
    pub host_hooks: Option<HostHooks>,
    /// eval や new Function で文字をコードにしてよいか（CSP）
    pub eval_allowed: bool,
    /// 埋め込む側が take_rejections で受け取る
    pub rejections: Vec<Rejection>,
    /// 受け手のない例外を先に受け取る（true を返せば Host::uncaught に回さない）。呼んでいる間は外れる
    pub error_hook: Option<fn(&mut Vm, Value) -> bool>,
    pub sources: Vec<alloc::sync::Arc<crate::bytecode::Source>>,
    pub regexps: Vec<Option<Box<regexp::Regex>>>,
    pub regexp_scratch: regexp::Scratch,
    pub legacy: crate::builtins::regexp_legacy::State,
    pub depth: u32,
    /// 次に pulse を呼ぶまでの仕事の量
    pub(crate) pulse: i32,
    /// root_shape の速い表 (proto, kind << 8 | inline, 形)
    shape_cache: [(u32, u32, u32); SHAPE_CACHE],
    /// (形, キー) → 属性が DEFAULT のプロパティを足した形。GC で空にする
    pub(crate) next_cache: Vec<(u32, u32, Value)>,
    /// 形とキーから引く、プロパティの読み取りの表 (キー, IC)。GC で空にする
    pub(crate) prop_cache: Vec<(u32, crate::bytecode::Ic)>,
    /// 書き込みの、形とキーで引く表。GC で空にする
    pub(crate) set_cache: Vec<(u32, crate::bytecode::Ic)>,
    /// キーのハッシュごとの番号。そのキーのアクセサか書き込めないプロパティをどこかに作るたびに進めて、
    /// 代入でプロパティを足す IC を無効にする（プロトタイプの setter を飛ばさないように）。
    /// 末尾は、プロトタイプを見ずに足すもの（オブジェクトリテラル）用で、進まない
    pub(crate) guards: Vec<u32>,
    /// 長いプロトタイプの鎖の IC が指す、プロトタイプの形の並び（足りない所は 0）。GC で空にする
    pub(crate) chains: Vec<[u32; CHAIN]>,
    /// 形とキーから引く、自身のプロパティの (形, キー, (スロット番号, 属性)) の表。GC で空にする
    pub(crate) lookup_cache: Vec<(u32, u32, Option<(u32, u32)>)>,
    /// 形から引く、for-in のキーの一覧の表。GC で空にする
    pub(crate) for_in_cache: Vec<crate::interp::ForInKeys>,
    /// 試験用: この回数の確保ごとに GC する（0 はしない）
    pub gc_stress: u32,
    /// これより長い関数は、文を 1 つずつ読みながらコンパイルする（バイト数）
    pub stream_min: u32,
    /// そうやってコンパイルした関数の数
    pub streamed: u32,
    gc_count: u32,
    /// 実行中の組み込み関数（data を読むため）と new.target
    pub native_callee: Value,
    pub native_new_target: Value,
    /// true になったら、動いているスクリプトを打ち切り、次も始めない。別のスレッドから止めるため。
    /// 正規表現の照合など、組み込みの処理の途中では止まらない
    pub stop: Option<alloc::sync::Arc<core::sync::atomic::AtomicBool>>,
    /// abort で打ち切っている途中。一番外の呼び出しまで戻り、次の呼び出しを始めるまで続く
    pub(crate) aborting: bool,
    /// Rust から始めた呼び出しとジョブの深さ
    pub(crate) entered: u32,
    /// 関数と名前のポインタ → natives の番号（実行時に作る組み込みの関数と、別の Realm で使い回す）
    pub native_ids: BTreeMap<(usize, usize, usize), u32>,
    /// スクリプトの最上位の let・const・class（名前 → global_lex_values の番号）
    pub global_lex: BTreeMap<u32, u32>,
    pub global_lex_names: Vec<Value>,
    /// スクリプトや eval の var・関数として大域に宣言した名前（VarNames）
    pub global_var_names: alloc::collections::BTreeSet<u32>,
    pub global_lex_values: Value,
    /// ES モジュール（番号で指す）
    pub modules: Vec<crate::module::Module>,
    /// 答えを待っている import()
    pub imports: Vec<crate::module::PendingImport>,
    /// ソースの番号 → モジュールの番号（import.meta 用）
    pub source_module: BTreeMap<u32, u32>,
    pub global_const: alloc::collections::BTreeSet<u32>,
    /// ジェネレータの return で finally を走らせている間の値
    pub returning: Option<Value>,
    pub marker_result: Option<Value>,
    /// 弱い参照の一覧（builtins/weak.rs）
    pub(crate) weak: Option<Value>,
    pub returning_now: bool,
    pub yield_star_result: Value,
    pub yield_raw: bool,
    /// SharedArrayBuffer のデータ（バッファのセル → 共有ブロック）。GC で死んだセルの分は捨てる
    pub shared_blocks: Vec<(Value, alloc::sync::Arc<crate::shared::SharedBlock>)>,
    /// Atomics.wait で止まる仕組み。None なら止まれない（[[CanBlock]] が false）
    pub blocker: Option<alloc::sync::Arc<dyn crate::shared::Blocker>>,
}

impl Vm {
    /// 空きになった JS ヒープのページを返す関数（先頭, バイト数）を決める。OS に返せない環境では呼ばなくてよい
    pub fn set_discard(&mut self, f: fn(*mut u8, usize)) {
        self.heap.set_discard(Some(f));
    }

    /// OS に返したヒープのバイト数の合計
    pub fn discarded_bytes(&self) -> usize {
        self.heap.discarded
    }

    pub fn new(heap_limit: usize) -> Box<Vm> {
        Self::try_new(heap_limit).expect("js heap")
    }

    /// メモリを確保できなければ None
    pub fn try_new(heap_limit: usize) -> Option<Box<Vm>> {
        let heap = Heap::try_new(heap_limit)?;
        let mut stack = Vec::new();
        stack.try_reserve_exact(STACK_MAX).ok()?;
        let mut frames = Vec::new();
        frames.try_reserve_exact(crate::interp::MAX_FRAMES + 1).ok()?;
        let mut vm = Box::new(Vm {
            heap,
            strings: StringTable::new(),
            single_chars: [Value(0); 256],
            codes: Vec::new(),
            free_codes: Vec::new(),
            lazies: Vec::new(),
            free_lazies: Vec::new(),
            lazy_free: Vec::new(),
            code_texts: Default::default(),
            lazy_dead: 0,
            flushed: 0,
            natives: Vec::new(),
            shapes_with_transitions: Vec::new(),
            root_shapes: BTreeMap::new(),
            intr: Intrinsics::default(),
            atoms: Atoms::default(),
            global: Value(0),
            realm: 0,
            realms: alloc::vec![RealmData::default()],
            multi_realm: false,
            realm_info: alloc::vec![Default::default()],
            realm_pins: Vec::new(),
            retired: 0,
            stack: crate::pile::Pile::new(stack),
            frames: crate::pile::Pile::new(frames),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            infos: crate::pile::Pile::new(Vec::new()),
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            jit: None,
            roots: Vec::new(),
            persistent: Vec::new(),
            jobs: Default::default(),
            stack_base: 0,
            gc_enabled: false,
            building: true,
            symbol_counter: 0,
            host: None,
            user: core::ptr::null_mut(),
            host_hooks: None,
            eval_allowed: true,
            rejections: Vec::new(),
            error_hook: None,
            sources: Vec::new(),
            regexps: Vec::new(),
            regexp_scratch: regexp::Scratch::new(),
            legacy: Default::default(),
            depth: 0,
            pulse: jsparse::pulse::WORK,
            shape_cache: [(0, 0, 0); SHAPE_CACHE],
            next_cache: alloc::vec![(0, 0, Value(0)); NEXT_CACHE],
            prop_cache: alloc::vec![Default::default(); PROP_CACHE],
            set_cache: alloc::vec![Default::default(); PROP_CACHE],
            guards: alloc::vec![0; GUARDS + 1],
            chains: Vec::new(),
            lookup_cache: alloc::vec![Default::default(); LOOKUP_CACHE],
            for_in_cache: alloc::vec![Default::default(); FOR_IN_CACHE],
            gc_stress: 0,
            stream_min: jsparse::BIG_BODY,
            streamed: 0,
            gc_count: 0,
            native_callee: Value::UNDEFINED,
            native_new_target: Value::UNDEFINED,
            stop: None,
            aborting: false,
            entered: 0,
            native_ids: BTreeMap::new(),
            global_lex: BTreeMap::new(),
            global_lex_names: Vec::new(),
            global_var_names: Default::default(),
            global_lex_values: Value(0),
            modules: Vec::new(),
            imports: Vec::new(),
            source_module: BTreeMap::new(),
            global_const: Default::default(),
            returning: None,
            marker_result: None,
            weak: None,
            returning_now: false,
            yield_star_result: Value::UNDEFINED,
            yield_raw: false,
            shared_blocks: Vec::new(),
            blocker: None,
        });
        vm.note_stack();
        crate::builtins::init(&mut vm);
        vm.building = false;
        vm.gc_enabled = true;
        #[cfg(feature = "jit-host")]
        vm.set_code_memory(crate::codemem::host());
        Some(vm)
    }

    /// 外から呼ばれた所でスタックの底を覚える（保守的な走査の範囲）
    #[inline(always)]
    pub fn note_stack(&mut self) {
        let marker = 0u8;
        let here = &marker as *const u8 as usize;
        if here > self.stack_base {
            self.stack_base = here + 256;
        }
    }

    /// 底からここまでに使っているスタックのバイト数
    #[inline(always)]
    pub(crate) fn stack_used(&self) -> usize {
        let marker = 0u8;
        self.stack_base.saturating_sub(&marker as *const u8 as usize)
    }

    // ---- 確保 ----

    pub fn alloc(&mut self, size: usize, head: u32) -> Value {
        if self.gc_stress != 0 && self.gc_enabled {
            self.gc_count = self.gc_count.wrapping_add(1);
            if self.gc_count % self.gc_stress == 0 {
                self.gc();
            }
        }
        if self.gc_enabled && self.heap.wants_gc() {
            self.gc();
        }
        if let Some(v) = self.heap.alloc(size, head) {
            return v;
        }
        self.heap.gc_fail += 1;
        self.gc();
        match self.heap.alloc(size, head) {
            Some(v) => v,
            None => panic!("js: out of memory ({} bytes used, {} wanted, {} live)", self.heap.used(), size, self.heap.live_after_gc),
        }
    }

    pub fn alloc_array(&mut self, len: usize) -> Value {
        let a = self.alloc(8 + 4 * len, header(Kind::Array, 0));
        self.heap.w32(a.off() + 4, len as u32);
        a
    }

    #[inline]
    pub fn array_len(&self, a: Value) -> u32 {
        self.heap.r32(a.off() + 4)
    }
    #[inline]
    pub fn array_get(&self, a: Value, i: u32) -> Value {
        self.heap.rv(a.off() + 8 + 4 * i)
    }
    #[inline]
    pub fn array_set(&mut self, a: Value, i: u32, v: Value) {
        self.heap.wv(a.off() + 8 + 4 * i, v)
    }

    pub fn number(&mut self, x: f64) -> Value {
        let i = x as i32;
        if i as f64 == x && (i != 0 || x.is_sign_positive()) {
            if let Some(v) = Value::try_smi(i as i64) {
                return v;
            }
        }
        self.new_number(x)
    }

    /// Number のセルを作る
    pub(crate) fn new_number(&mut self, x: f64) -> Value {
        if self.gc_stress == 0 {
            if let Some(v) = self.heap.alloc_number(x) {
                return v;
            }
        }
        let n = self.alloc(16, header(Kind::Number, 0));
        self.heap.wf64(n.off() + 8, x);
        n
    }

    /// 二項演算 a op b の結果。fresh の印（bytecode::FRESH_*）がある側は使い捨ての値なので、そのセルに書いて確保を省く
    #[inline(always)]
    pub fn number_in(&mut self, x: f64, fresh: u32, a: Value, b: Value) -> Value {
        let i = x as i32;
        if i as f64 == x && (i != 0 || x.is_sign_positive()) {
            if let Some(v) = Value::try_smi(i as i64) {
                return v;
            }
        }
        let cell = if fresh & FRESH_LEFT != 0 && a.is_ref() {
            a
        } else if fresh & FRESH_RIGHT != 0 && b.is_ref() {
            b
        } else {
            return self.new_number(x);
        };
        self.heap.wf64(cell.off() + 8, x);
        cell
    }

    #[inline]
    pub fn is_number(&self, v: Value) -> bool {
        v.is_smi() || self.heap.kind(v) == Kind::Number
    }

    /// 数の値（Smi か Number のセルであること）
    #[inline]
    pub fn num(&self, v: Value) -> f64 {
        if v.is_smi() { v.as_smi() as f64 } else { self.heap.rf64(v.off() + 8) }
    }

    pub fn new_accessor(&mut self, get: Value, set: Value) -> Value {
        let a = self.alloc(16, header(Kind::Accessor, 0));
        self.heap.wv(a.off() + 4, get);
        self.heap.wv(a.off() + 8, set);
        a
    }

    pub fn new_symbol(&mut self, description: Value) -> Value {
        let s = self.alloc(16, header(Kind::Symbol, 0));
        self.heap.wv(s.off() + 4, description);
        self.symbol_counter = self.symbol_counter.wrapping_add(0x9e37_79b9) | 1;
        self.heap.w32(s.off() + 8, self.symbol_counter);
        s
    }

    // ---- 形 ----

    pub fn alloc_shape(&mut self) -> Value {
        self.alloc(shape::SHAPE_SIZE, header(Kind::Shape, 0))
    }

    /// 外がプロパティを持つ Host オブジェクトの形（host_hooks を通る）
    pub fn exotic_shape(&mut self, proto: Value, inline: u32) -> Value {
        self.host_shape(proto, inline, shape::EXOTIC, 252)
    }

    /// [[IsHTMLDDA]] を持ち、呼び出せる（host_hooks の call）Host オブジェクトの形（document.all）
    pub fn exotic_html_dda_shape(&mut self, proto: Value, inline: u32) -> Value {
        self.host_shape(proto, inline, shape::EXOTIC | shape::CALLABLE | shape::HTMLDDA, 248)
    }

    /// 固定フィールドを fixed 個持つ Host オブジェクトの形。
    /// exotic_shape と root_shape の Host は 2 個で、その先はページが足すプロパティの置き場所
    pub fn fixed_host_shape(&mut self, proto: Value, fixed: u32, flags: u32) -> Value {
        const { assert!((ObjKind::Host as u8) < 32) }
        let exotic = (flags & shape::EXOTIC != 0) as u8;
        let callable = (flags & shape::CALLABLE != 0) as u8;
        let key = (proto.0, ObjKind::Host as u8 | 0x80 | exotic << 5 | callable << 6, fixed as u8);
        if let Some(&s) = self.root_shapes.get(&key) {
            return s;
        }
        let s = self.alloc_shape();
        shape::init_fixed(&mut self.heap, s, ObjKind::Host, proto, fixed, 0, flags);
        self.add_root_shape(key, s, proto);
        s
    }

    fn add_root_shape(&mut self, key: (u32, u8, u8), s: Value, proto: Value) {
        self.root_shapes.insert(key, s);
        if proto.is_ref() && self.heap.is_object(proto) {
            self.mark_prototype(proto);
        }
    }

    fn host_shape(&mut self, proto: Value, inline: u32, flags: u32, tag: u8) -> Value {
        let key = (proto.0, ObjKind::Host as u8, tag ^ inline.min(3) as u8);
        if let Some(&s) = self.root_shapes.get(&key) {
            return s;
        }
        let s = self.alloc_shape();
        shape::init(&mut self.heap, s, ObjKind::Host, proto, inline, flags);
        self.add_root_shape(key, s, proto);
        s
    }

    pub fn root_shape(&mut self, kind: ObjKind, proto: Value, inline: u32) -> Value {
        let key = (proto.0, kind as u8, inline.min(255) as u8);
        let ci = ((proto.0 >> 3) ^ (kind as u32) << 5 ^ inline) as usize & (SHAPE_CACHE - 1);
        let c = self.shape_cache[ci];
        if c.0 == key.0 && c.1 == (kind as u32) << 8 | inline.min(255) && c.2 != 0 {
            return Value(c.2);
        }
        if let Some(&s) = self.root_shapes.get(&key) {
            self.shape_cache[ci] = (key.0, (kind as u32) << 8 | inline.min(255), s.0);
            return s;
        }
        let s = self.alloc_shape();
        let mut flags = 0;
        if matches!(kind, ObjKind::Function | ObjKind::Native | ObjKind::Bound | ObjKind::Wrapped) {
            flags |= shape::CALLABLE;
        }
        shape::init(&mut self.heap, s, kind, proto, inline, flags);
        self.add_root_shape(key, s, proto);
        s
    }

    // ---- コード ----

    pub fn add_code(&mut self, mut code: Box<Code>) -> Value {
        let index = match self.free_codes.pop() {
            Some(i) => i,
            None => {
                self.codes.push(None);
                self.codes.len() as u32 - 1
            }
        };
        let cell = self.alloc(8, header(Kind::Code, 0));
        self.heap.w32(cell.off() + 4, index);
        code.cell = cell;
        code.realm = self.realm as u16;
        self.codes[index as usize] = Some(code);
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        self.clear_info(index);
        cell
    }

    #[inline]
    pub fn code_index(&self, cell: Value) -> u32 {
        self.heap.r32(cell.off() + 4)
    }

    /// コンパイル前の関数の記録を足す
    pub fn add_lazy(&mut self, mut rec: crate::bytecode::LazyRec) -> Value {
        let index = match self.free_lazies.pop() {
            Some(i) => i,
            None => {
                grow(&mut self.lazies, 1);
                self.lazies.push(rec);
                self.lazies.len() as u32 - 1
            }
        };
        let cell = self.alloc(8, header(Kind::Code, 0));
        self.heap.w32(cell.off() + 4, index | crate::bytecode::LAZY_BIT);
        rec.cell = cell;
        self.lazies[index as usize] = rec;
        cell
    }

    /// 自由な名前を置き場に足す（at と個数を返す）
    pub fn push_lazy_free(&mut self, free: &[(Value, u16, u32)]) -> (u32, u16) {
        let at = self.lazy_free.len() as u32;
        grow(&mut self.lazy_free, free.len());
        self.lazy_free.extend_from_slice(free);
        (at, free.len() as u16)
    }

    #[inline]
    pub fn is_lazy(&self, cell: Value) -> bool {
        self.code_index(cell) & crate::bytecode::LAZY_BIT != 0
    }

    #[inline]
    fn lazy_ref(&self, cell: Value) -> &crate::bytecode::LazyRec {
        &self.lazies[(self.code_index(cell) & !crate::bytecode::LAZY_BIT) as usize]
    }

    /// コンパイル前でも使える読み出し
    #[inline]
    pub fn code_flags(&self, cell: Value) -> u32 {
        if self.is_lazy(cell) { self.lazy_ref(cell).flags } else { self.code(cell).flags }
    }

    #[inline]
    pub fn code_name(&self, cell: Value) -> Value {
        if self.is_lazy(cell) { self.lazy_ref(cell).name } else { self.code(cell).name }
    }

    #[inline]
    pub fn code_length(&self, cell: Value) -> u16 {
        if self.is_lazy(cell) { self.lazy_ref(cell).length } else { self.code(cell).length }
    }

    /// (ソースの番号, 範囲)
    pub fn code_span(&self, cell: Value) -> (u32, (u32, u32)) {
        if self.is_lazy(cell) {
            let l = self.lazy_ref(cell);
            (l.source, l.span)
        } else {
            let c = self.code(cell);
            (c.source, c.span)
        }
    }

    pub fn set_code_name(&mut self, cell: Value, name: Value) {
        if self.is_lazy(cell) {
            let i = (self.code_index(cell) & !crate::bytecode::LAZY_BIT) as usize;
            self.lazies[i].name = name;
        } else {
            self.code_mut(cell).name = name;
        }
    }

    /// 使い終えた記録を手放す（自由な名前の置き場は Code が引き継ぐ）
    pub fn release_lazy(&mut self, cell: Value) {
        let i = self.code_index(cell) & !crate::bytecode::LAZY_BIT;
        self.lazies[i as usize].cell = Value(0);
        self.free_lazies.push(i);
    }

    /// コンパイルした Code を、記録のかわりにセルへつなぐ
    pub fn install_code(&mut self, cell: Value, mut code: Box<Code>) {
        let index = match self.free_codes.pop() {
            Some(i) => i,
            None => {
                self.codes.push(None);
                self.codes.len() as u32 - 1
            }
        };
        self.heap.w32(cell.off() + 4, index);
        code.cell = cell;
        code.realm = self.realm as u16;
        self.codes[index as usize] = Some(code);
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        self.clear_info(index);
    }

    /// 関数のコードの [[Realm]]
    #[inline]
    pub fn code_realm(&self, cell: Value) -> u32 {
        (if self.is_lazy(cell) { self.lazy_ref(cell).realm } else { self.code(cell).realm }) as u32
    }

    #[inline]
    pub fn code(&self, cell: Value) -> &Code {
        self.codes[self.code_index(cell) as usize].as_deref().unwrap()
    }

    #[inline]
    pub fn code_mut(&mut self, cell: Value) -> &mut Code {
        let i = self.code_index(cell) as usize;
        self.codes[i].as_deref_mut().unwrap()
    }

    // ---- 外から持つ値 ----

    pub fn persist(&mut self, v: Value) -> usize {
        if let Some(i) = self.persistent.iter().position(|x| x.0 == 0) {
            self.persistent[i] = v;
            return i;
        }
        self.persistent.push(v);
        self.persistent.len() - 1
    }

    pub fn release(&mut self, handle: usize) {
        self.persistent[handle] = Value(0);
    }

    // ---- GC ----

    #[inline(never)]
    pub fn gc(&mut self) {
        self.heap.retire();
        for info in self.realm_info.iter_mut() {
            info.used = false;
        }
        let running: Vec<u32> = self.frames.iter().flat_map(|f| [f.caller_realm as u32, self.code_realm(f.code)]).chain(self.realm_pins.iter().copied()).chain([self.realm]).collect();
        for r in running {
            let owner = self.realm_info[r as usize].owner;
            self.realm_info[owner as usize].used = true;
            self.realm_info[r as usize].used = true;
        }
        let mut work: Vec<u32> = Vec::with_capacity(1024);
        let roots: Vec<Value> = self
            .stack
            .iter()
            .chain(self.roots.iter())
            .chain(self.persistent.iter())
            .chain(self.intr.all().iter())
            .chain(self.atoms.all().iter())
            .chain(self.single_chars.iter())
            .chain(self.global_lex_names.iter())
            .copied()
            .chain(self.realms.iter().zip(&self.realm_info).filter(|(_, info)| info.state == RealmState::Live).flat_map(|(r, _)| r.values()))
            .chain(self.global_var_names.iter().map(|&n| Value(n)))
            .chain(self.rejections.iter().filter(|r| self.rooted(r.realm)).flat_map(|r| [r.promise, r.reason]))
            .chain(self.modules.iter().filter(|m| self.rooted(m.realm)).flat_map(|m| m.values()))
            .chain(self.imports.iter().filter(|i| self.rooted(i.realm)).map(|i| i.promise))
            .chain([
                self.global,
                self.global_lex_values,
                self.native_callee,
                self.native_new_target,
                self.yield_star_result,
                self.returning.unwrap_or(Value(0)),
                self.marker_result.unwrap_or(Value(0)),
                self.weak.unwrap_or(Value(0)),
            ])
            .collect();
        for v in roots {
            self.heap.mark_value(&mut work, v);
        }
        for f in self.frames.iter() {
            for v in f.roots() {
                debug_assert!(!v.is_ref() || v.off() < Value::FIXED_END || v.off() % 8 == 0 && self.heap.is_cell(v), "{}", v.0);
                self.heap.mark_value(&mut work, v);
            }
        }
        for job in self.jobs.iter() {
            for v in job.roots() {
                self.heap.mark_value(&mut work, v);
            }
        }
        // 実行中のコードは消さない
        let running: Vec<Value> = self.frames.iter().map(|f| f.code).collect();
        for v in running {
            self.heap.mark_value(&mut work, v);
        }
        let mut regs = [0usize; 12];
        let sp = crate::heap::spill_registers(&mut regs);
        let base = self.stack_base;
        self.heap.scan_conservative(&mut work, sp, base);

        self.drain(&mut work);
        // WeakMap の値から生きた物が、ホストの別の物や、使い終えた Realm を生かすこともある
        let mut rooted = alloc::vec![false; self.realms.len()];
        loop {
            while self.root_used_realms(&mut rooted, &mut work) | self.trace_hosts(&mut work) {}
            if !crate::builtins::weak::mark_values(self, &mut work) {
                break;
            }
            self.drain(&mut work);
        }
        crate::builtins::weak::process(self);
        self.free_realms();
        for r in 0..self.realms.len() {
            if let Some(mut h) = self.host_of(r).take() {
                h.after_mark(&crate::Gc { heap: &self.heap });
                *self.host_of(r) = Some(h);
            }
        }

        // 弱い参照を消す
        self.strings.prune(&self.heap);
        if !self.shared_blocks.is_empty() {
            let heap = &self.heap;
            self.shared_blocks.retain(|(c, _)| heap.is_marked(*c));
        }
        let mut i = 0;
        while i < self.shapes_with_transitions.len() {
            let s = self.shapes_with_transitions[i];
            if self.heap.is_marked(s) {
                shape::prune_transitions(&mut self.heap, s);
                i += 1;
            } else {
                self.shapes_with_transitions.swap_remove(i);
            }
        }
        self.shape_cache = [(0, 0, 0); SHAPE_CACHE];
        self.next_cache.fill((0, 0, Value(0)));
        self.prop_cache.fill(Default::default());
        self.set_cache.fill(Default::default());
        self.chains.clear();
        self.lookup_cache.fill(Default::default());
        self.for_in_cache.fill(Default::default());
        let heap = &self.heap;
        self.root_shapes.retain(|_, s| heap.is_marked(*s));
        self.code_texts.retain(|c, _| heap.is_marked(*c));
        for c in self.single_chars.iter_mut() {
            if c.0 != 0 && !heap.is_marked(*c) {
                *c = Value(0);
            }
        }
        let mut used = alloc::vec![false; self.sources.len()];
        for (i, l) in self.lazies.iter_mut().enumerate() {
            if l.cell.0 == 0 {
                continue;
            }
            if !heap.is_marked(l.cell) {
                self.lazy_dead += l.free_len as usize;
                l.cell = Value(0);
                self.free_lazies.push(i as u32);
            } else {
                used[l.source as usize] = true;
            }
        }
        // 動いているコードは年を戻す
        for f in self.frames.iter() {
            if let Some(Some(c)) = self.codes.get_mut(heap.r32(f.code.off() + 4) as usize) {
                c.age = 0;
            }
        }
        let mut flush: Vec<u32> = Vec::new();
        for (i, slot) in self.codes.iter_mut().enumerate() {
            if let Some(code) = slot {
                if !heap.is_marked(code.cell) {
                    if code.flushable {
                        self.lazy_dead += code.free_len as usize;
                    }
                    *slot = None;
                    self.free_codes.push(i as u32);
                } else {
                    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
                    if let Some(info) = self.infos.get_mut(i).filter(|info| info.used != 0) {
                        info.used = 0;
                        code.age = 0;
                    }
                    code.clear_dead_ics(heap);
                    used[code.source as usize] = true;
                    // しばらく呼ばれていない関数は、バイトコードを捨てて記録だけにする
                    // （ジェネレータと async は保存したフレームが指すので残す）
                    if code.flushable && code.flags & (crate::bytecode::GENERATOR | crate::bytecode::ASYNC) == 0 {
                        code.age = code.age.saturating_add(1);
                        if code.age >= FLUSH_AGE {
                            flush.push(i as u32);
                        }
                    }
                }
            }
        }
        self.flushed += flush.len() as u32;
        for i in flush {
            let code = self.codes[i as usize].take().unwrap();
            self.free_codes.push(i);
            let rec = crate::bytecode::LazyRec {
                cell: code.cell,
                name: code.name,
                source: code.source,
                span: code.span,
                flags: code.flags & !(crate::bytecode::THIS_IN_CTX | crate::bytecode::HAS_CTX),
                free_at: code.free_at,
                length: code.length,
                free_len: code.free_len,
                ctx: code.ctx,
                realm: code.realm,
            };
            let li = match self.free_lazies.pop() {
                Some(l) => l,
                None => {
                    grow(&mut self.lazies, 1);
                    self.lazies.push(rec);
                    self.lazies.len() as u32 - 1
                }
            };
            self.lazies[li as usize] = rec;
            self.heap.w32(rec.cell.off() + 4, li | crate::bytecode::LAZY_BIT);
        }
        // 使われなくなった自由な名前が半分を超えたら詰め直す
        if self.lazy_dead > 4096 && self.lazy_dead * 2 > self.lazy_free.len() {
            let mut pool = Vec::with_capacity(self.lazy_free.len() - self.lazy_dead);
            for l in self.lazies.iter_mut().filter(|l| l.cell.0 != 0) {
                let at = l.free_at as usize;
                l.free_at = pool.len() as u32;
                pool.extend_from_slice(&self.lazy_free[at..at + l.free_len as usize]);
            }
            for c in self.codes.iter_mut().flatten().filter(|c| c.flushable && self.heap.is_marked(c.cell)) {
                let at = c.free_at as usize;
                c.free_at = pool.len() as u32;
                pool.extend_from_slice(&self.lazy_free[at..at + c.free_len as usize]);
            }
            self.lazy_free = pool;
            self.lazy_dead = 0;
        }
        // どのコードも指さなくなったスクリプトの本文を手放す（関数のないデータだけのスクリプトなど）
        for (s, used) in self.sources.iter_mut().zip(used) {
            if !used && !s.text.is_empty() {
                *s = alloc::sync::Arc::new(crate::bytecode::Source::new(alloc::string::String::new(), s.name.clone()));
            }
        }
        self.heap.sweep();
    }

    /// Realm の中のものを、はじめから生かしておくか
    fn rooted(&self, realm: u32) -> bool {
        self.realm_info[realm as usize].state == RealmState::Live
    }

    fn host_of(&mut self, realm: usize) -> &mut Option<Box<dyn crate::Host>> {
        if realm == self.realm as usize { &mut self.host } else { &mut self.realms[realm].host }
    }

    /// 使い終えた Realm のうち、中のものに印がついたものの大域に印をつける
    fn root_used_realms(&mut self, rooted: &mut [bool], work: &mut Vec<u32>) -> bool {
        if self.retired == 0 {
            return false;
        }
        let mut any = false;
        for r in 0..self.realms.len() {
            let info = &self.realm_info[r];
            if info.state != RealmState::Retired || !info.used || rooted[r] {
                continue;
            }
            rooted[r] = true;
            any = true;
            let owner = info.owner as usize;
            self.realm_info[owner].used = true;
            let own = |realm: u32| realm as usize == r;
            let values: Vec<Value> = self.realms[r]
                .values()
                .chain(self.rejections.iter().filter(|x| own(x.realm)).flat_map(|x| [x.promise, x.reason]))
                .chain(self.modules.iter().filter(|m| own(m.realm)).flat_map(|m| m.values()))
                .chain(self.imports.iter().filter(|i| own(i.realm)).map(|i| i.promise))
                .collect();
            for v in values {
                self.heap.mark_value(work, v);
            }
        }
        self.drain(work);
        any
    }

    /// Host が生かすものに印をつける。印をつけたものがあれば true
    fn trace_hosts(&mut self, work: &mut Vec<u32>) -> bool {
        let mut any = false;
        let mut more = Vec::new();
        for r in 0..self.realms.len() {
            if self.realm_info[r].state == RealmState::Retired && !self.realm_info[r].used {
                continue;
            }
            let Some(mut h) = self.host_of(r).take() else { continue };
            loop {
                h.trace(&crate::Gc { heap: &self.heap }, &mut more);
                if more.is_empty() {
                    break;
                }
                any |= self.realms.len() > 1;
                for v in more.drain(..) {
                    self.heap.mark_value(work, v);
                }
                self.drain(work);
            }
            *self.host_of(r) = Some(h);
        }
        any
    }

    /// どこからも届かなくなった Realm を捨てる
    fn free_realms(&mut self) {
        if self.retired == 0 {
            return;
        }
        for r in 0..self.realms.len() {
            if self.realm_info[r].state != RealmState::Retired || self.realm_info[r].used {
                continue;
            }
            self.retired -= 1;
            self.rejections.retain(|x| x.realm as usize != r);
            self.imports.retain(|i| i.realm as usize != r);
            for m in self.modules.iter_mut().filter(|m| m.realm as usize == r) {
                m.clear();
            }
            // Host は kept の中を指すことがあるので先に捨てる
            drop(core::mem::take(&mut self.realms[r]));
            self.realm_info[r] = crate::realm::RealmInfo { state: RealmState::Free, ..Default::default() };
        }
    }

    /// 印のついたオブジェクトの Realm は、使い終えていても捨てられない
    fn note_realm(&mut self, o: Value) {
        let realm = match self.obj_kind(o) {
            ObjKind::Native | ObjKind::Host => match self.fixed(o, 0) {
                v if v.is_smi() => v.as_smi() as u32 >> NATIVE_INDEX_BITS,
                _ => return,
            },
            ObjKind::Wrapped => self.fixed(o, 1).as_smi() as u32,
            ObjKind::ShadowRealm => self.fixed(o, 0).as_smi() as u32,
            _ => return,
        };
        self.realm_info[realm as usize].used = true;
    }

    pub fn drain(&mut self, work: &mut Vec<u32>) {
        let mut children: Vec<Value> = Vec::new();
        // 取り出したセルは、取り寄せを待つ間、列に並べておく（0 は空き。セルの位置は 0 にならない）
        let mut coming = [0u32; AHEAD];
        let (mut at, mut waiting) = (0, 0);
        loop {
            let next = work.pop().unwrap_or(0);
            if next == 0 && waiting == 0 {
                break;
            }
            if next != 0 {
                self.heap.prefetch(next);
                waiting += 1;
            }
            let off = core::mem::replace(&mut coming[at], next);
            at = (at + 1) % AHEAD;
            if off == 0 {
                continue;
            }
            waiting -= 1;
            self.heap.mark_children(work, off);
            let kind = self.heap.kind(Value::from_off(off));
            if self.retired > 0 && kind == Kind::Object {
                self.note_realm(Value::from_off(off));
            }
            if kind == Kind::Code {
                if self.retired > 0 {
                    let realm = self.code_realm(Value::from_off(off)) as usize;
                    self.realm_info[realm].used = true;
                }
                let i = self.heap.r32(off + 4);
                if i & crate::bytecode::LAZY_BIT != 0 {
                    let l = &self.lazies[(i & !crate::bytecode::LAZY_BIT) as usize];
                    children.push(l.name);
                    for &(n, _, _) in &self.lazy_free[l.free_at as usize..l.free_at as usize + l.free_len as usize] {
                        children.push(n);
                    }
                } else if let Some(code) = &self.codes[i as usize] {
                    code.trace(&mut |v| children.push(v));
                    if code.flushable {
                        let at = code.free_at as usize;
                        for &(n, _, _) in &self.lazy_free[at..at + code.free_len as usize] {
                            children.push(n);
                        }
                    }
                }
                for c in children.drain(..) {
                    self.heap.mark_value(work, c);
                }
            }
        }
    }
}

/// 印をつけるときに、先に取り寄せておくセルの数
const AHEAD: usize = 8;

/// この回数 GC を越えて呼ばれなかった関数のバイトコードを捨てる
const FLUSH_AGE: u8 = 8;

/// 倍々にせず 1/8 ずつ伸ばす（余白を小さく保つ）
fn grow<T>(v: &mut Vec<T>, add: usize) {
    if v.len() + add > v.capacity() {
        v.reserve_exact(add.max(v.len() / 8 + 256));
    }
}
