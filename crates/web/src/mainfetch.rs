//! fetch() と XMLHttpRequest の通信の判断（Fetch の main fetch）
//!
//! CORS・プリフライト・リダイレクト・応答の見せ方は、ページの JS から触れないここで決める。
//! JS（fetch.js・xhr.js）は要求を渡して結果を受け取るだけなので、ページが標準メソッドを差し替えても判断は変わらない。
//!
//! アプリへは 1 段ずつ `Redirect::Manual` で頼み、3xx もそのまま返してもらう。番号は `HOP` 以上を使う。
//! アプリが Manual を無視してリダイレクトを追った場合は、最後の応答の URL で判断する。

use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::Vm;

use crate::net::{self, Credentials, NetRequest, Redirect, Tainting};
use crate::page;
use crate::security::{self, Client, ScriptMeta};
use crate::url::Url;

/// アプリに頼む通信の番号の始まり（JS の番号とも、script.rs の INTERNAL とも重ならない）
pub const HOP: u32 = 0x8000_0000;

const REDIRECT_STATUS: [u16; 5] = [301, 302, 303, 307, 308];
const MAX_AGE_LIMIT: f64 = 7200.0;

/// JS から来た要求
pub(crate) struct Query {
    pub method: String,
    /// 小文字の名前。forbidden request-header は net.rs が除いてある
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub mode: &'static str,
    pub credentials: Credentials,
    pub redirect: Redirect,
    pub dest: &'static str,
    pub referrer_policy: String,
    pub xhr: bool,
    /// アップロードの進み具合を見ている XHR（プリフライトを必ず送る）
    pub preflight: bool,
    pub script: Option<ScriptMeta>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Preflight,
    Main,
    /// 応答を JS に渡した（以後は本文を流す）
    Delivered,
}

struct Flow {
    /// JS の番号
    id: u32,
    /// いまアプリに頼んでいる通信の番号（0 はなし）
    hop: u32,
    stage: Stage,
    q: Query,
    client: Client,
    /// CORS を検査するか（`Embedder::cors`）
    cors: bool,
    url: String,
    url_count: usize,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    tainting: Tainting,
    /// 別の出どころを経由した（Origin を "null" にする）
    tainted: bool,
    redirects: u32,
    /// Accept をこちらで足す
    accept: bool,
    /// プリフライトで確かめるヘッダーの名前
    unsafe_names: Vec<String>,
    /// この段で送った URL
    sent: String,
}

/// CORS-preflight cache の 1 件。method か header のどちらか
struct Cached {
    origin: String,
    url: String,
    credentials: bool,
    expires: f64,
    method: Option<String>,
    header: Option<String>,
}

#[derive(Default)]
pub(crate) struct Flows {
    list: Vec<Flow>,
    next: u32,
    cache: Vec<Cached>,
}

fn origin_of(url: &str) -> String {
    Url::parse(url, None).map_or_else(|| String::from("null"), |u| u.origin())
}

fn same(a: &str, b: &str) -> bool {
    a != "null" && a == b
}

fn is_http(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

fn safe_method(m: &str) -> bool {
    matches!(m, "GET" | "HEAD" | "POST")
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn no_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// 名前ごとにまとめた値（Headers の get と同じ）
fn get(list: &[(String, String)], name: &str) -> Option<String> {
    let mut out: Option<String> = None;
    for (_, v) in list.iter().filter(|h| h.0.eq_ignore_ascii_case(name)) {
        match &mut out {
            Some(s) => {
                s.push_str(", ");
                s.push_str(v);
            }
            None => out = Some(v.clone()),
        }
    }
    out
}

/// 値を , で分けた列（get, decode, and split。"…" の中の , では分けない）
fn split(list: &[(String, String)], name: &str) -> Option<Vec<String>> {
    let v = get(list, name)?;
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if quoted {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
            cur.push(c);
        } else if c == ',' {
            out.push(String::from(cur.trim_matches([' ', '\t'])));
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    out.push(String::from(cur.trim_matches([' ', '\t'])));
    Some(out)
}

/// CORS-unsafe request-header names（小文字・重複なし・並べたもの）
fn unsafe_names(list: &[(String, String)]) -> Vec<String> {
    let total: usize = list.iter().filter(|h| security::simple_header(&h.0, &h.1)).map(|h| h.1.len()).sum();
    let mut names: Vec<String> = list.iter().filter(|h| total > 1024 || !security::simple_header(&h.0, &h.1)).map(|h| h.0.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    names
}

/// CORS check
fn cors_ok(flow: &Flow, headers: &[(String, String)]) -> bool {
    let Some(allow) = get(headers, "access-control-allow-origin") else { return false };
    let include = flow.q.credentials == Credentials::Include;
    if !include && allow == "*" {
        return true;
    }
    if req_origin(flow) != allow {
        return false;
    }
    !include || get(headers, "access-control-allow-credentials").as_deref() == Some("true")
}

/// request の origin を直列化したもの（リダイレクトで汚れていれば "null"）
fn req_origin(flow: &Flow) -> &str {
    if flow.tainted { "null" } else { &flow.client.origin }
}

fn now(vm: &mut Vm) -> f64 {
    page(vm).embedder.now()
}

impl Flows {
    fn cache_match(&self, flow: &Flow, at: f64) -> impl Iterator<Item = &Cached> {
        let origin = String::from(req_origin(flow));
        let include = flow.q.credentials == Credentials::Include;
        let url = flow.url.clone();
        self.cache.iter().filter(move |e| e.origin == origin && e.url == url && (e.credentials || !include) && e.expires > at)
    }

    fn method_cached(&self, flow: &Flow, at: f64) -> bool {
        let include = flow.q.credentials == Credentials::Include;
        self.cache_match(flow, at).any(|e| e.method.as_deref().is_some_and(|m| m == flow.method || m == "*" && !include))
    }

    fn header_cached(&self, flow: &Flow, name: &str, at: f64) -> bool {
        let include = flow.q.credentials == Credentials::Include;
        self.cache_match(flow, at).any(|e| e.header.as_deref().is_some_and(|h| h == name || h == "*" && !include && name != "authorization"))
    }

    fn cache_put(&mut self, origin: &str, url: &str, include: bool, method: Option<&str>, header: Option<&str>, expires: f64) {
        let found = self.cache.iter_mut().find(|e| e.origin == origin && e.url == url && e.credentials == include && e.method.as_deref() == method && e.header.as_deref() == header);
        match found {
            Some(e) => e.expires = expires,
            None => self.cache.push(Cached { origin: origin.into(), url: url.into(), credentials: include, expires, method: method.map(String::from), header: header.map(String::from) }),
        }
    }

    fn cache_clear(&mut self, origin: &str, url: &str) {
        self.cache.retain(|e| !(e.origin == origin && e.url == url));
    }
}

fn flows(vm: &mut Vm) -> &mut Flows {
    &mut page(vm).net.flows
}

fn find(vm: &mut Vm, id: u32) -> Option<usize> {
    flows(vm).list.iter().position(|f| f.id == id)
}

fn by_hop(vm: &mut Vm, hop: u32) -> Option<usize> {
    flows(vm).list.iter().position(|f| f.hop == hop && hop != 0)
}

/// fetch() / XMLHttpRequest の通信を始める（net.rs の netFetch から）
pub(crate) fn start(vm: &mut Vm, id: u32, url: String, q: Query) {
    let client = security::client(vm);
    let cors = page(vm).embedder.cors();
    let accept = !q.headers.iter().any(|h| h.0 == "accept");
    let flow = Flow {
        id,
        hop: 0,
        stage: Stage::Main,
        client,
        cors,
        sent: url.clone(),
        url,
        url_count: 1,
        method: q.method.clone(),
        headers: q.headers.clone(),
        body: q.body.clone(),
        tainting: Tainting::Basic,
        tainted: false,
        redirects: 0,
        accept,
        unsafe_names: Vec::new(),
        q,
    };
    flows(vm).list.push(flow);
    run(vm, id);
}

/// JS が止めた
pub(crate) fn abort(vm: &mut Vm, id: u32) -> bool {
    let Some(at) = find(vm, id) else { return false };
    let flow = flows(vm).list.remove(at);
    if flow.hop != 0 {
        page(vm).embedder.abort(flow.hop);
    }
    true
}

fn fail(vm: &mut Vm, id: u32, why: &str) {
    let Some(at) = find(vm, id) else { return };
    let flow = flows(vm).list.remove(at);
    if flow.hop != 0 {
        page(vm).embedder.abort(flow.hop);
    }
    net::finish(vm, id, Some(why));
}

/// 今の段の通信を捨てる（応答の頭だけ見て、次へ進むとき）
fn drop_hop(vm: &mut Vm, at: usize) {
    let hop = core::mem::replace(&mut flows(vm).list[at].hop, 0);
    if hop != 0 {
        page(vm).embedder.abort(hop);
    }
}

// main fetch の、送り先を決めるところ
fn run(vm: &mut Vm, id: u32) {
    let Some(at) = find(vm, id) else { return };
    let flow = &mut flows(vm).list[at];
    let cur = origin_of(&flow.url);
    if !flow.cors || same(&cur, &flow.client.origin) && flow.tainting == Tainting::Basic {
        return network(vm, id, false);
    }
    if flow.q.mode == "same-origin" {
        return fail(vm, id, "net::ERR_FAILED");
    }
    if flow.q.mode == "no-cors" {
        if flow.q.redirect != Redirect::Follow {
            return fail(vm, id, "net::ERR_FAILED");
        }
        flow.tainting = Tainting::Opaque;
        return network(vm, id, false);
    }
    if !is_http(&flow.url) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    flow.tainting = Tainting::Cors;
    let names = unsafe_names(&flow.headers);
    let asks = flow.q.preflight || !safe_method(&flow.method) || !names.is_empty();
    if asks {
        let at_time = now(vm);
        let fl = flows(vm);
        let f = &fl.list[at];
        let need_method = (!safe_method(&f.method) || f.q.preflight) && !fl.method_cached(f, at_time);
        let need_header = names.iter().any(|n| !fl.header_cached(f, n, at_time));
        if need_method || need_header {
            return preflight(vm, id, names);
        }
    }
    network(vm, id, true)
}

fn send(vm: &mut Vm, at: usize, method: String, headers: Vec<(String, String)>, body: Vec<u8>, credentials: Credentials) {
    let fl = flows(vm);
    fl.next = fl.next.wrapping_add(1) % (crate::script::INTERNAL - HOP);
    let hop = HOP + fl.next;
    let flow = &mut fl.list[at];
    flow.hop = hop;
    flow.sent = flow.url.clone();
    let req = NetRequest {
        method,
        url: flow.url.clone(),
        headers,
        body,
        credentials,
        redirect: Redirect::Manual,
        client: flow.client.clone(),
        script: flow.q.script.clone(),
        referrer_policy: flow.q.referrer_policy.clone(),
        xhr: flow.q.xhr,
        dest: flow.q.dest,
        mode: flow.q.mode,
        low: false,
        keep: false,
    };
    let redirected = flow.redirects > 0;
    // 行き先の検査（file:・mixed content・CSP）。リダイレクトのたびにも
    let checked = Url::parse(&req.url, None).ok_or("net::ERR_FAILED").and_then(|url| security::check(&req.client, req.kind(), req.script.as_ref(), req.mode == "cors", &url, redirected));
    let id = flow.id;
    if let Err(e) = checked {
        flows(vm).list[at].hop = 0;
        return fail(vm, id, e);
    }
    page(vm).embedder.fetch(hop, &req);
}

/// 送るヘッダーに Origin を足す（CORS の通信と、GET・HEAD でない通信）
fn with_origin(flow: &Flow, method: &str, mut list: Vec<(String, String)>, cors: bool) -> Vec<(String, String)> {
    if !flow.cors {
        return list;
    }
    let origin = String::from(req_origin(flow));
    let value = if cors {
        Some(origin)
    } else if method != "GET" && method != "HEAD" {
        let mut o = origin;
        if flow.q.mode != "cors" {
            let policy = if flow.q.referrer_policy.is_empty() { "strict-origin-when-cross-origin" } else { flow.q.referrer_policy.as_str() };
            let down = flow.client.origin.starts_with("https:") && !flow.url.starts_with("https:");
            let null = match policy {
                "no-referrer" => true,
                "no-referrer-when-downgrade" | "strict-origin" | "strict-origin-when-cross-origin" => down,
                "same-origin" => !same(&flow.client.origin, &origin_of(&flow.url)),
                _ => false,
            };
            if null {
                o = String::from("null");
            }
        }
        Some(o)
    } else {
        None
    };
    if let Some(v) = value {
        list.push((String::from("origin"), v));
    }
    list
}

fn preflight(vm: &mut Vm, id: u32, names: Vec<String>) {
    let Some(at) = find(vm, id) else { return };
    let flow = &mut flows(vm).list[at];
    flow.stage = Stage::Preflight;
    let mut list = alloc::vec![(String::from("accept"), String::from("*/*")), (String::from("access-control-request-method"), flow.method.clone())];
    if !names.is_empty() {
        list.push((String::from("access-control-request-headers"), names.join(",")));
    }
    flow.unsafe_names = names;
    let list = with_origin(flow, "OPTIONS", list, true);
    send(vm, at, String::from("OPTIONS"), list, Vec::new(), Credentials::Omit);
}

fn preflight_answer(vm: &mut Vm, at: usize, status: u16, headers: &[(String, String)]) {
    drop_hop(vm, at);
    let flow = &flows(vm).list[at];
    let id = flow.id;
    if !cors_ok(flow, headers) || !(200..300).contains(&status) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    let mut methods = split(headers, "access-control-allow-methods");
    let names = split(headers, "access-control-allow-headers");
    if methods.as_ref().is_some_and(|m| m.iter().any(|m| !is_token(m))) || names.as_ref().is_some_and(|n| n.iter().any(|n| !is_token(n))) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    if methods.is_none() && flow.q.preflight {
        methods = Some(alloc::vec![flow.method.clone()]);
    }
    let methods = methods.unwrap_or_default();
    let names: Vec<String> = names.unwrap_or_default().iter().map(|n| n.to_ascii_lowercase()).collect();
    let include = flow.q.credentials == Credentials::Include;
    if !methods.contains(&flow.method) && !safe_method(&flow.method) && (include || !methods.iter().any(|m| m == "*")) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    if flow.headers.iter().any(|h| h.0 == "authorization") && !names.iter().any(|n| n == "authorization") {
        return fail(vm, id, "net::ERR_FAILED");
    }
    if flow.unsafe_names.iter().any(|n| !names.contains(n) && (include || !names.iter().any(|a| a == "*"))) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    let max_age = get(headers, "access-control-max-age").filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).and_then(|v| v.parse::<f64>().ok()).unwrap_or(5.0).min(MAX_AGE_LIMIT);
    let expires = now(vm) + max_age * 1000.0;
    let flow = &flows(vm).list[at];
    let (origin, url) = (String::from(req_origin(flow)), flow.url.clone());
    for m in &methods {
        flows(vm).cache_put(&origin, &url, include, Some(m), None, expires);
    }
    for n in &names {
        flows(vm).cache_put(&origin, &url, include, None, Some(n), expires);
    }
    flows(vm).list[at].stage = Stage::Main;
    network(vm, id, true)
}

fn network(vm: &mut Vm, id: u32, cors: bool) {
    let Some(at) = find(vm, id) else { return };
    let flow = &mut flows(vm).list[at];
    flow.stage = Stage::Main;
    // 0 omit / same-origin（同一オリジンの basic のときだけ）/ include
    let credentials = match flow.q.credentials {
        Credentials::Include => Credentials::Include,
        Credentials::SameOrigin if flow.tainting == Tainting::Basic => Credentials::SameOrigin,
        _ => Credentials::Omit,
    };
    let mut list = Vec::new();
    if flow.accept {
        list.push((String::from("accept"), String::from("*/*")));
    }
    list.extend(flow.headers.iter().cloned());
    let method = flow.method.clone();
    let list = with_origin(flow, &method, list, cors);
    let body = flow.body.clone();
    send(vm, at, method, list, body, credentials);
}

fn redirect(vm: &mut Vm, at: usize, status: u16, location: &str) {
    let flow = &flows(vm).list[at];
    let id = flow.id;
    let Some(base) = Url::parse(&flow.url, None) else { return fail(vm, id, "net::ERR_FAILED") };
    let Some(mut to) = Url::parse(location, Some(&base)) else { return fail(vm, id, "net::ERR_FAILED") };
    if to.fragment.is_none() {
        to.fragment = base.fragment.clone();
    }
    let href = to.href();
    if !is_http(&href) || flow.redirects >= 20 {
        return fail(vm, id, "net::ERR_FAILED");
    }
    let creds = !to.username.is_empty() || !to.password.is_empty();
    let (from, next) = (origin_of(&flow.url), to.origin());
    if creds && (flow.cors && flow.q.mode == "cors" && !same(&flow.client.origin, &next) || flow.tainting == Tainting::Cors) {
        return fail(vm, id, "net::ERR_FAILED");
    }
    let flow = &mut flows(vm).list[at];
    flow.redirects += 1;
    if !same(&next, &from) && !same(&flow.client.origin, &from) {
        flow.tainted = true;
    }
    if (status == 301 || status == 302) && flow.method == "POST" || status == 303 && flow.method != "GET" && flow.method != "HEAD" {
        flow.method = String::from("GET");
        flow.body.clear();
        flow.headers.retain(|h| !matches!(h.0.as_str(), "content-encoding" | "content-language" | "content-location" | "content-type"));
    }
    if !same(&from, &next) {
        flow.headers.retain(|h| h.0 != "authorization");
    }
    flow.url = href;
    flow.url_count += 1;
    run(vm, id);
}

/// アプリからの応答の頭。flow の通信でなければ false
pub(crate) fn on_response(vm: &mut Vm, hop: u32, status: u16, status_text: &str, headers: &[(String, String)], url: &str) -> bool {
    if hop < HOP || hop >= crate::script::INTERNAL {
        return false;
    }
    let Some(at) = by_hop(vm, hop) else { return true };
    if flows(vm).list[at].stage == Stage::Preflight {
        preflight_answer(vm, at, status, headers);
        return true;
    }
    let flow = &mut flows(vm).list[at];
    let id = flow.id;
    if !url.is_empty() && no_fragment(url) != no_fragment(&flow.sent) {
        // アプリが自分でリダイレクトを追った（途中の応答は見えない）。最後の URL で判断する
        flow.url = String::from(url);
        flow.url_count += 1;
        if flow.cors && flow.tainting == Tainting::Basic && !same(&origin_of(url), &flow.client.origin) {
            if flow.q.mode == "same-origin" {
                return {
                    fail(vm, id, "net::ERR_FAILED");
                    true
                };
            }
            flow.tainting = if flow.q.mode == "no-cors" { Tainting::Opaque } else { Tainting::Cors };
        }
    }
    let flow = &flows(vm).list[at];
    if flow.tainting == Tainting::Cors && !cors_ok(flow, headers) {
        let (origin, u) = (String::from(req_origin(flow)), flow.url.clone());
        flows(vm).cache_clear(&origin, &u);
        fail(vm, id, "net::ERR_FAILED");
        return true;
    }
    let location = if REDIRECT_STATUS.contains(&status) { get(headers, "location") } else { None };
    if let Some(location) = location {
        drop_hop(vm, at);
        match flows(vm).list[at].q.redirect {
            Redirect::Error => fail(vm, id, "net::ERR_FAILED"),
            Redirect::Manual => {
                let flow = flows(vm).list.remove(at);
                net::deliver(vm, id, 0, "", &[], &flow.url, Tainting::Redirect, flow.url_count > 1);
                net::finish(vm, id, None);
            }
            Redirect::Follow => redirect(vm, at, status, &location),
        }
        return true;
    }
    let flow = &mut flows(vm).list[at];
    flow.stage = Stage::Delivered;
    let (tainting, url, redirected) = (flow.tainting, flow.url.clone(), flow.url_count > 1);
    net::deliver(vm, id, status, status_text, headers, &url, tainting, redirected);
    true
}

/// 本文。flow の通信でなければ false
pub(crate) fn on_data(vm: &mut Vm, hop: u32, chunk: &[u8]) -> bool {
    if hop < HOP || hop >= crate::script::INTERNAL {
        return false;
    }
    if let Some(at) = by_hop(vm, hop) {
        let flow = &flows(vm).list[at];
        if flow.stage == Stage::Delivered {
            let id = flow.id;
            net::data(vm, id, chunk);
        }
    }
    true
}

/// 終わり。flow の通信でなければ false
pub(crate) fn on_done(vm: &mut Vm, hop: u32, error: Option<&str>) -> bool {
    if hop < HOP || hop >= crate::script::INTERNAL {
        return false;
    }
    let Some(at) = by_hop(vm, hop) else { return true };
    let flow = flows(vm).list.remove(at);
    if flow.stage == Stage::Delivered {
        net::finish(vm, flow.id, error);
    } else {
        // 応答の頭が来る前に終わった
        net::finish(vm, flow.id, Some(error.unwrap_or("net::ERR_FAILED")));
    }
    true
}
