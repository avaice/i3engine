//! ブラウザの DOM と Web API を JavaScript（crates/js）につなぐ
//!
//! `Page` が文書・ラッパーの表・タイマーを持つ。Vm の `user` が Page を指すので、
//! ネイティブ関数は `page(vm)` で自分の状態にたどり着く。
//! DOM のノードの JS オブジェクト（ラッパー）は 1 ノードに 1 つ。文書につながったノードのラッパーは
//! 生かし続け、外れた木は、その木のどれかのラッパーが生きている間だけ生かす（gc.rs）。
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod agent;
mod attrs;
mod ariaref;
mod attrsteps;
pub mod dir;
pub mod binding;
pub mod canvas;
pub mod credentials;
mod cssprops;
mod custom;
pub mod dom;
mod domext;
mod form;
pub mod geometry;
mod editing;
pub mod host;
mod focus;
pub mod frames;
mod dialog;
pub mod input;
mod img;
pub mod reflect;
mod reflect_table;
pub mod style;
pub mod events;
mod gc;
mod idna;
mod idna_data;
mod link;
mod importmap;
mod lists;
mod mainfetch;
pub mod node;
pub mod effect;
mod encoding;
pub mod exotic;
pub mod location;
pub mod media;
mod mutation;
pub mod net;
pub mod permissions;
pub mod script;
pub mod security;
mod jscache;
mod prompts;
mod prelude;
mod refresh;
pub mod shadow;
pub mod storage;
pub mod url;
pub mod window;
pub mod websocket;
pub mod workers;
mod fonts;
mod zip;

use alloc::boxed::Box;
use alloc::vec::Vec;

use engine::{Document, NodeId};
use i3engine_js::{Value, Vm};

/// 埋め込む側（ブラウザのアプリ）が用意するもの
pub use jscache::CodeCache;

/// 答えを待つ間にページを離れるので、スクリプトを続けない
pub struct Abort;

pub trait Embedder {
    /// console.log など。level: 0 log、1 warn、2 error
    fn console(&mut self, level: u8, message: &str);
    /// 今の時刻（ミリ秒。増える一方）
    fn now(&mut self) -> f64;
    /// 組み込みの JS のコンパイル結果の置き場。ページに同じものを返すと、2 つめのページから解析を省く
    fn code_cache(&mut self) -> Option<alloc::sync::Arc<CodeCache>> {
        None
    }

    // ---- ネットワーク（結果は net::net_response / net_data / net_done で返す） ----
    /// リクエストを非同期に始める。id は JS が振った番号
    fn fetch(&mut self, _id: u32, _req: &net::NetRequest) {}
    /// 中止（以後その id の結果は返さなくてよい）
    fn abort(&mut self, _id: u32) {}
    /// fetch と XMLHttpRequest で CORS を検査するか。false はページでない実行環境（WinterTC の Minimum Common API）で、
    /// サーバーの JS の実行環境と同じく、オリジンを送らず、どこへの通信も同一オリジンとして扱う
    fn cors(&mut self) -> bool {
        true
    }
    /// 先読み（`NetRequest::low`）で始めた通信が、すぐ要るようになった
    fn hurry(&mut self, _id: u32) {}
    /// ローカル文書で使う動画ファイル。
    fn read_media_file(&mut self, _url: &str) -> Option<Vec<u8>> { None }
    /// 動画を別のスレッドで復号する関数（media::Background）。None なら media::tick の中で復号する
    fn background(&mut self) -> Option<media::Background> {
        None
    }
    /// 利用者の操作なしで、音の出る動画や音声を再生してよいか
    fn autoplay(&mut self) -> media::Autoplay {
        media::Autoplay::Allowed
    }

    // ---- WebSocket（結果は websocket::opened / received / sent / closed で返す） ----
    /// WebSocket を使えるか。false なら、ページから見えないままにする
    fn has_sockets(&mut self) -> bool {
        false
    }
    /// url へ TCP（wss なら TLS）でつなぎ始める。client は要求元（cookie の扱いに使う）。できなければ false
    fn socket_open(&mut self, _id: u32, _url: &url::Url, _client: &security::Client) -> bool {
        false
    }
    /// ページが送る len バイトの 1 通を、溜めておけるか。false なら、以後は `socket_send` で何も渡さない。アプリはあとで `websocket::failed` を呼ぶ
    fn socket_room(&mut self, _id: u32, _len: usize) -> bool {
        true
    }
    fn socket_send(&mut self, _id: u32, _data: Vec<u8>) {}
    /// 渡してあるものを送ってから閉じる。以後その id の結果は返さなくてよい
    fn socket_close(&mut self, _id: u32) {}
    /// サーバーが送ってきた Set-Cookie の値
    fn socket_cookies(&mut self, _id: u32, _cookies: &[alloc::string::String]) {}

    /// document.cookie の読み取り（url は文書の URL）
    /// ページがクリップボードに文字を書く（利用者の操作の中だけ）。書けたら true
    fn clipboard_write(&mut self, _text: &str) -> bool {
        false
    }
    /// このページで clipboard_write が使えるか（navigator.permissions の答え）。決めないアプリでは prompt と答える
    fn has_clipboard_write(&mut self) -> Option<bool> {
        None
    }
    fn cookie_get(&mut self, _url: &str) -> alloc::string::String {
        alloc::string::String::new()
    }
    fn cookie_set(&mut self, _url: &str, _cookie: &str) {}

    // ---- 公開鍵の資格情報（Web Authentication。結果は credentials::finished で返す） ----
    /// ほかの機器のパスキーを使えるか。false なら、navigator.credentials をページから見えないままにする
    fn has_credentials(&mut self) -> bool {
        false
    }
    /// domain の下に、誰でも名前を取れるか（Public Suffix List）
    fn public_suffix(&mut self, domain: &str) -> bool {
        !domain.contains('.')
    }
    /// 資格情報を作るか使うように、利用者に頼む
    fn credential_start(&mut self, _id: u32, _request: credentials::Request) {}
    /// 中止（以後その id の結果は返さなくてよい）
    fn credential_abort(&mut self, _id: u32) {}

    // ---- localStorage（origin は "https://example.com" の形） ----
    fn storage_load(&mut self, _origin: &str) -> Vec<(alloc::string::String, alloc::string::String)> {
        Vec::new()
    }
    fn storage_save(&mut self, _origin: &str, _items: &[(alloc::string::String, alloc::string::String)]) {}
    // ---- sessionStorage（ウィンドウを閉じるまで、出どころごとに持つ） ----
    fn session_load(&mut self, _origin: &str) -> Vec<(alloc::string::String, alloc::string::String)> {
        Vec::new()
    }
    fn session_save(&mut self, _origin: &str, _items: &[(alloc::string::String, alloc::string::String)]) {}

    // ---- ナビゲーション ----
    /// 利用者が選んだリンクをホストで開く場合は true
    fn handle_link(&mut self, _url: &url::Url) -> bool { false }
    /// location.assign / replace / href=（別の文書への移動。url は絶対 URL）
    fn navigate(&mut self, _url: &str, _replace: bool) {}
    fn reload(&mut self) {}
    /// pushState(0) / replaceState(1) / 同じ文書の履歴をたどった(2) で文書の URL が変わった
    fn history_update(&mut self, _url: &str, _kind: u8) {}
    /// 今の履歴の項目が変わった。entry は変わった後のもの（Traverse と Restoration では state は空）
    fn history_change(&mut self, step: location::HistoryStep, entry: &location::HistoryEntry) {
        match step {
            location::HistoryStep::Push => self.history_update(&entry.url, 0),
            location::HistoryStep::Replace => self.history_update(&entry.url, 1),
            location::HistoryStep::Traverse(_) => self.history_update(&entry.url, 2),
            location::HistoryStep::Restoration => {}
        }
    }
    /// history.back/forward/go で、この文書の外の履歴へ動く
    fn history_go(&mut self, _delta: i32) {}

    // ---- ダイアログ（利用者が答えるまで戻らない。その間、ページは止まる。呼び出しの中で Page と Vm にさわらないこと。
    // Err(Abort) なら、実行中のスクリプトを打ち切る） ----
    fn alert(&mut self, _message: &str) -> Result<(), Abort> {
        Ok(())
    }
    /// OK なら true
    fn confirm(&mut self, _message: &str) -> Result<bool, Abort> {
        Ok(false)
    }
    /// 入力した字。取り消したら None
    fn prompt(&mut self, _message: &str, _default: &str) -> Result<Option<alloc::string::String>, Abort> {
        Ok(None)
    }

    // ---- iframe ----
    /// iframe の中を出せるか
    fn has_frames(&mut self) -> bool {
        false
    }
    /// 別のフレームへの知らせ。to は iframe の番号か frames::PARENT / TOP
    fn frame_post(&mut self, _to: u32, _packet: frames::Packet) {}

    // ---- Worker ----
    fn has_workers(&mut self) -> bool {
        false
    }
    /// 専用 Worker を始める。source があれば、それがスクリプトの中身（blob: URL など）。context は作った文書の決まり
    fn worker_start(&mut self, _id: u32, _url: &str, _module: bool, _name: &str, _source: Option<&str>, _context: &security::Context) {}
    /// Worker への知らせ（値を文字にしたもの）
    fn worker_post(&mut self, _id: u32, _data: &str) {}
    fn worker_end(&mut self, _id: u32) {}
    /// Worker の中から親への知らせ
    fn worker_up(&mut self, _data: &str) {}
    /// Worker の中の、捕まえられなかったエラーを親へ
    fn worker_error(&mut self, _message: &str, _file: &str, _line: u32, _col: u32) {}
    /// Worker の中の close()
    fn worker_close(&mut self) {}

    // ---- フォント ----
    /// スクリプトが作った @font-face（css）に、中身 data を結びつける（url は fontface:id）。使えなければ false
    fn font_add(&mut self, _id: u32, _css: &str, _data: &[u8]) -> bool {
        false
    }
    fn font_remove(&mut self, _id: u32) {}
    /// family（小文字）の面の状態。0 なし、1 読み込み中、2 読めた、3 だめだった。force なら読み始める。
    /// family が空なら、読み込み中のフォントが 1 つでもあるか（1 か 2）
    fn font_state(&mut self, _family: &str, _force: bool) -> u8 {
        0
    }
    /// 別のフレームを移動させる（url は絶対 URL）
    fn frame_navigate(&mut self, _to: u32, _url: &str) {}

    // ---- 新しいウィンドウ（window.open と target=_blank） ----
    /// 新しいウィンドウを開けるか。開けなければ、_blank のリンクはこのページの場所に出す
    fn has_windows(&mut self) -> bool {
        false
    }
    /// url（http か https）を新しいウィンドウで開く。開いた側とはつながらない。referrer が false なら Referer を送らない
    fn open_window(&mut self, _url: &str, _referrer: bool) {}
    /// 利用者が、このページに新しいウィンドウを許しているか（has_windows が true のとき）。スクリプトとリンクが開く直前に聞く
    fn allows_windows(&mut self) -> bool {
        true
    }
    /// 許していないときに利用者が押した _blank のリンクを、一番上の文書の場所で開く。
    /// iframe の中なら、一番上の文書を移してよいかをアプリが確かめる
    fn open_in_place(&mut self, _url: &str, _referrer: bool) {}

    // ---- 環境 ----
    fn environment(&mut self) -> location::Environment {
        location::Environment::default()
    }
    fn user_agent(&mut self) -> alloc::string::String {
        alloc::string::String::from(location::DEFAULT_USER_AGENT)
    }
    /// resizeTo / resizeBy（ウィンドウの外側の大きさ。CSS px）。従わなくてもよい
    fn resize_window(&mut self, _width: f64, _height: f64) {}
    /// 乱数の種（crypto.getRandomValues と WebSocket）。4 回呼んで混ぜるので、呼ぶたびに、暗号に使える別の値を返す。
    /// 0 のままなら時刻だけから作り、暗号には使えない
    fn random(&mut self) -> u64 {
        0
    }

    // ---- レイアウト ----
    // JS が読むたびに呼ばれる（1 フレームに何百回も）。DOM やスタイルが前回から変わっていれば
    // レイアウトを最新にしてから答え、変わっていなければ前の結果をそのまま使うこと。
    // 座標と大きさは CSS px。

    /// 要素の箱（ビューポート基準）。箱がなければ None（display: none、文書の外など）
    fn layout_box(&mut self, _doc: &Document, _node: NodeId) -> Option<geometry::LayoutBox> {
        None
    }
    /// 文書の中の svg 要素の、中身の座標と外接矩形。svg の中身の左上（ビューポートの座標）も返す
    fn svg_shapes(&mut self, _doc: &Document, _svg: NodeId) -> Option<(alloc::rc::Rc<geometry::SvgShapes>, (f64, f64))> {
        None
    }
    /// 行内の要素の、行ごとの箱（x, y, 幅, 高さ。座標は layout_box と同じ）。ほかの要素は空
    fn line_boxes(&mut self, _doc: &Document, _node: NodeId) -> Vec<[f64; 4]> {
        Vec::new()
    }
    /// 計算済みスタイルの 1 プロパティ。name は "margin-top" の形（ショートハンドは来ない）か "--x"。
    /// pseudo は "" か "::before" など。知らないものは空
    fn computed_style(&mut self, _doc: &Document, _node: NodeId, _pseudo: &str, _name: &str) -> alloc::string::String {
        alloc::string::String::new()
    }
    /// 祖先の分も掛けた CSS の zoom
    fn css_zoom(&mut self, _doc: &Document, _node: NodeId) -> f64 {
        1.0
    }
    /// スクロール位置。None はビューポート（environment の scroll_x / scroll_y と同じ値）
    fn scroll_position(&mut self, _doc: &Document, _node: Option<NodeId>) -> (f64, f64) {
        (0.0, 0.0)
    }
    /// スクロールする（範囲に収めるのはアプリ）。smooth は behavior: 'smooth'。あとから少しずつ動かすなら、その量を返す
    fn scroll_to(&mut self, _doc: &Document, _node: Option<NodeId>, _x: f64, _y: f64, _smooth: bool) -> (f64, f64) {
        (0.0, 0.0)
    }
    /// ビューポートの点にある要素。手前から
    fn hit_test(&mut self, _doc: &Document, _x: f64, _y: f64) -> Vec<NodeId> {
        Vec::new()
    }

    // ---- フォーム・フォーカス ----
    /// フォームを送る（form.submit()、submit イベントがキャンセルされなかった requestSubmit() など）。
    /// replace なら、この文書の場所に出すとき、今の履歴の項目を置き換える
    fn submit_form(&mut self, _doc: &Document, _form: NodeId, _submitter: Option<NodeId>, _replace: bool) {}
    /// JS が focus() / blur() でフォーカスを動かした（None は body に戻った）
    fn focus_changed(&mut self, _doc: &Document, _node: Option<NodeId>) {}

    // ---- canvas の字（font は CSS の font の値。寸法は canvas の画素） ----
    /// (幅, 基線から上, 基線から下)
    fn text_metrics(&mut self, _font: &str, _text: &str) -> (f64, f64, f64) {
        (0.0, 0.0, 0.0)
    }
    /// 字の濃さ（0〜255）を、1 行が width 個の coverage に描く。x は左端、y は基線
    fn text_coverage(&mut self, _font: &str, _text: &str, _x: f64, _y: f64, _coverage: &mut [u8], _width: usize) {}
}

pub struct Page {
    pub doc: Document,
    pub embedder: Box<dyn Embedder>,
    /// ノードの番号 → ラッパー（0 はまだない）
    pub(crate) wrappers: Vec<Value>,
    /// インターフェースの番号 → プロトタイプ
    pub(crate) protos: Vec<Value>,
    pub(crate) timers: Vec<window::Timer>,
    pub(crate) next_timer: u32,
    pub(crate) frame_callbacks: Vec<(u32, Value)>,
    /// 実行中の requestAnimationFrame の残り（実行中の cancelAnimationFrame が効くように）
    pub(crate) frame_running: Vec<(u32, Value)>,
    pub(crate) next_frame: u32,
    /// performance.now() の 0
    pub(crate) time_origin: f64,
    /// 文書の URL（location）
    pub(crate) url: alloc::string::String,
    /// URL の # が指す要素（:target）
    pub(crate) target: Option<NodeId>,
    /// 移動の行き先に使う URL。解析が終わったときと # の移動で決まり、履歴の URL だけを変えても変わらない。解析中は None で、今の URL を使う
    pub(crate) indicated_url: Option<alloc::string::String>,
    /// 文書の文字コード
    pub(crate) charset: fetch::encoding::Encoding,
    /// CSP・sandbox など
    pub(crate) security: security::Context,
    pub(crate) net: net::NetState,
    pub(crate) sockets: websocket::State,
    pub(crate) credentials: credentials::State,
    pub(crate) storage: storage::Stores,
    pub(crate) random: encoding::Random,
    pub(crate) zips: zip::Zips,
    pub(crate) u8_ctor: Value,
    pub(crate) events: events::State,
    /// 木か属性が変わるたびに増える（生きているリストの作り直し用）
    pub(crate) dom_version: u32,
    pub(crate) lists: lists::Lists,
    /// prelude に渡した N（URL が変わったことを知らせる先）
    pub(crate) prelude_n: Value,
    /// Window の名前つきプロパティの表（dom_version ごとに作り直す）
    pub(crate) win_named: window::NamedCache,
    /// 要素参照の反映で IDL から入れた要素（(node の番号, 属性の番号) → 要素）
    pub(crate) aria_refs: alloc::collections::BTreeMap<(usize, u8), alloc::vec::Vec<engine::NodeId>>,
    pub(crate) aria_last: alloc::collections::BTreeMap<(u32, u8), alloc::vec::Vec<engine::NodeId>>,
    /// 要素の nonce の内部スロット（node の番号 → 値）
    pub(crate) nonces: alloc::collections::BTreeMap<usize, alloc::string::String>,
    /// (ノードの番号, 種類) → そのノードの childNodes・classList など（弱い参照）
    pub(crate) node_cache: alloc::collections::BTreeMap<(u32, u8), Value>,
    pub(crate) accepts: style::Accepts,
    /// 文書から外れている木の根の候補（解放の候補）
    pub(crate) orphans: Vec<NodeId>,
    /// 最上位に戻るまで解放しないノード
    pub(crate) fresh: Vec<NodeId>,
    /// 孤児がこの数を超えたら掃除する
    pub(crate) orphan_limit: usize,
    pub(crate) scripts: script::Scripts,
    pub(crate) links: link::State,
    pub(crate) frames: frames::State,
    pub(crate) workers: workers::State,
    pub(crate) mutation: mutation::State,
    pub(crate) media: self::media::State,
    /// 解析済みのセレクタ
    pub(crate) selectors: Vec<(alloc::string::String, engine::css::SelectorList)>,
    /// 要素の状態（フォーカス・選択範囲など。reflect.rs）
    pub(crate) elems: reflect::State,
    /// カスタム要素（custom.rs）
    pub(crate) custom: custom::State,
    /// Shadow DOM（shadow.rs）
    pub(crate) shadow: shadow::State,
    /// <canvas> の絵（canvas.rs）
    pub(crate) canvas: canvas::State,
    /// ポインタ・キーの入力の状態（input.rs）
    pub(crate) input: input::State,
    /// dialog のトップレイヤー・フォーカス（dialog.rs）
    pub(crate) dialog: dialog::State,
    /// <img> の読み込み（img.rs）
    pub(crate) img: img::State,
    /// <meta http-equiv=refresh>（refresh.rs）
    pub(crate) refresh: refresh::State,
    /// Host オブジェクトのプロパティの読み書き（exotic.rs）
    pub(crate) exotics: exotic::Table,
}

/// ネイティブ関数から Page を取り出す。呼び出しをまたいで持ち続けないこと（JS の中から別のネイティブが使う）
#[allow(clippy::mut_from_ref)]
pub fn page(vm: &Vm) -> &'static mut Page {
    unsafe { &mut *(vm.user as *mut Page) }
}

impl Page {
    /// 文書を JS から使えるようにする。返した Box は Vm より長く生かすこと
    pub fn new(vm: &mut Vm, doc: Document, mut embedder: Box<dyn Embedder>) -> Box<Page> {
        vm.note_stack();
        let time_origin = embedder.now();
        let mut page = Box::new(Page {
            doc,
            embedder,
            wrappers: Vec::new(),
            protos: Vec::new(),
            timers: Vec::new(),
            next_timer: 1,
            frame_callbacks: Vec::new(),
            frame_running: Vec::new(),
            next_frame: 1,
            time_origin,
            url: alloc::string::String::from("about:blank"),
            target: None,
            indicated_url: None,
            charset: fetch::encoding::Encoding::Utf8,
            security: Default::default(),
            net: net::NetState::new(),
            sockets: Default::default(),
            credentials: Default::default(),
            storage: Default::default(),
            random: encoding::Random::default(),
            zips: zip::Zips::default(),
            u8_ctor: Value::UNDEFINED,
            events: events::State::new(),
            dom_version: 0,
            lists: Default::default(),
            prelude_n: Value::UNDEFINED,
            win_named: Default::default(),
            nonces: Default::default(),
            aria_last: Default::default(),
            aria_refs: Default::default(),
            node_cache: Default::default(),
            accepts: Default::default(),
            orphans: Vec::new(),
            fresh: Vec::new(),
            orphan_limit: 0,
            scripts: Default::default(),
            links: Default::default(),
            frames: Default::default(),
            workers: Default::default(),
            mutation: Default::default(),
            media: Default::default(),
            selectors: Vec::new(),
            elems: Default::default(),
            custom: Default::default(),
            shadow: Default::default(),
            canvas: Default::default(),
            input: Default::default(),
            dialog: Default::default(),
            img: Default::default(),
            refresh: Default::default(),
            exotics: Default::default(),
        });
        let ptr = &mut *page as *mut Page;
        vm.user = ptr as *mut ();
        vm.host = Some(Box::new(gc::Link::new(ptr)));
        // Intl の既定のロケールは navigator.language
        let language = page.embedder.environment().language;
        i3engine_js::builtins::intl::set_default_locale(&language);
        binding::define_interfaces(vm);
        node::init(vm);
        dom::init(vm);
        script::init(vm);
        window::init(vm);
        events::init(vm);
        vm.error_hook = Some(events::error_hook);
        exotic::install(vm);
        lists::init(vm);
        mutation::init(vm);
        reflect::init(vm);
        ariaref::init(vm);
        canvas::init(vm);
        attrs::init(vm);
        style::init(vm);
        geometry::init(vm);
        domext::init(vm);
        shadow::init(vm);
        custom::init(vm);
        prelude::init(vm);
        domext::late(vm);
        page
    }

    /// ノードのラッパー（なければ作る）
    pub fn wrap(vm: &mut Vm, n: NodeId) -> Value {
        binding::wrap(vm, n)
    }

    /// 文書のスクリプトを動かし始める（外部スクリプトも取りに行く）。終わると DOMContentLoaded と load が出る
    pub fn start(vm: &mut Vm) {
        script::start(vm);
    }

    /// 文書の中の <script>（src のないもの）を順に実行する
    pub fn run_inline_scripts(vm: &mut Vm) {
        let mut scripts = Vec::new();
        {
            let p = page(vm);
            let root = p.doc.root();
            for n in p.doc.descendants(root) {
                if p.doc.is_html(n, engine::names::SCRIPT) && p.doc.attr(n, engine::names::SRC).is_none() && script::is_js(&p.doc, n) {
                    let mut text = alloc::string::String::new();
                    for c in p.doc.children(n) {
                        text.push_str(p.doc.text(c));
                    }
                    scripts.push(text);
                }
            }
        }
        for (i, s) in scripts.iter().enumerate() {
            let name = alloc::format!("inline#{}", i);
            Page::run_script(vm, s, &name);
        }
    }

    /// スクリプトを 1 つ実行する。例外は error イベントにし、最後にマイクロタスクを回す
    pub fn run_script(vm: &mut Vm, text: &str, name: &str) {
        vm.note_stack();
        dom::housekeeping(vm);
        match vm.compile(text, name) {
            Err(e) => events::report_error_text(vm, &e, name),
            Ok(code) => {
                vm.roots.push(code);
                let r = vm.run_script(code);
                vm.roots.pop();
                if let Err(e) = r {
                    events::report_exception(vm, e);
                }
            }
        }
        events::checkpoint(vm);
    }
}

