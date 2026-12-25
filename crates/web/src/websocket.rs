//! WebSocket（RFC 6455 と WebSockets Standard）
//!
//! 手順はここが受け持ち、アプリは TCP か TLS でつないで、バイトの並びを運ぶ。`Embedder::socket_open` のあと、
//! つながったら `opened`、届いたら `received`、送ったら `sent`、切れたら `closed` を呼ぶ。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};

use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::encoding::{b64_encode, bytes_of, dom_error, new_u8, random_bytes};
use crate::page;
use crate::security::{self, Client, Kind};
use crate::url::{Url, percent_decode};

/// 応答の頭の長さの上限
const MAX_HEAD: usize = 64 << 10;
/// 1 通の長さの上限。受け取り終わるまで JS のヒープの外にためるので、開く本数を掛けても足りる大きさにする
const MAX_MESSAGE: usize = 16 << 20;
/// 渡したものの記録を、この長さまでは 1 つにまとめる
const MERGE: usize = 4096;
/// close で「状態コードなし」「手順を踏まずに切れた」を表す番号
const UNAVAILABLE: &str = "WebSocket is not available";
const NO_STATUS: u16 = 1005;
const ABNORMAL: u16 = 1006;

const CONTINUE: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

#[derive(Default)]
pub(crate) struct State {
    hook: Option<Value>,
    list: Vec<Socket>,
}

struct Socket {
    id: u32,
    url: Url,
    protocols: Vec<String>,
    key: String,
    /// 同じ相手へのほかの接続が、つながるのを待っている（同時につなぎ始めるのは 1 つ。RFC 6455 の 4.1）
    waiting: Option<Client>,
    open: bool,
    /// 届いて、まだ読んでいないもの
    input: Vec<u8>,
    at: usize,
    /// 分けて届いている途中の 1 通（文字か、中身）
    partial: Option<(bool, Vec<u8>)>,
    /// close を渡した
    closing: bool,
    /// close を渡したか、そのあと最後に送るのが進んだ時刻
    moved: f64,
    /// 渡して、まだ送られていないもの（全体の長さ、そのうちのページの中身の長さ）
    queue: VecDeque<(usize, usize)>,
    /// queue の全体の長さ
    unsent: usize,
    /// 渡した pong が送られるまでの長さ。0 なら、待っている pong はない
    ponging: usize,
    /// その次に送る pong。溜めずに、最後の ping への 1 つだけにする（RFC 6455 の 5.5.3）
    pong: Option<Vec<u8>>,
    /// 溜めておけないものを頼まれた。もう何も渡さず、error で終わる（仕様の full）
    full: bool,
}

/// 届いたものから 1 つ読み取った結果
enum Step {
    /// 頭を読んだ。Set-Cookie の値と、つながったか（選ばれたプロトコル）
    Head(Vec<String>, Result<String, String>),
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Close(Option<(u16, String)>),
    Nothing,
    Broken(String),
}

impl Socket {
    /// つなぐときの要求。headers はアプリが足すもの（Cookie など）
    fn request(&self, origin: &str, agent: &str, headers: &[(String, String)]) -> Vec<u8> {
        let url = &self.url;
        let target = format!("{}{}", url.pathname(), url.query.as_ref().map_or(String::new(), |query| format!("?{query}")));
        let mut out = format!("GET {target} HTTP/1.1\r\nHost: {}\r\n", url.host_port());
        let mut add = |name: &str, value: &str| out.push_str(&format!("{name}: {value}\r\n"));
        add("Connection", "Upgrade");
        add("Pragma", "no-cache");
        add("Cache-Control", "no-cache");
        if !url.username.is_empty() || !url.password.is_empty() {
            let user = [percent_decode(url.username.as_bytes()), percent_decode(url.password.as_bytes())].join(&b':');
            add("Authorization", &format!("Basic {}", String::from_utf8_lossy(&b64_encode(&user))));
        }
        add("User-Agent", agent);
        add("Upgrade", "websocket");
        add("Origin", origin);
        add("Sec-WebSocket-Version", "13");
        for (name, value) in headers {
            add(name, value);
        }
        add("Sec-WebSocket-Key", &self.key);
        if !self.protocols.is_empty() {
            add("Sec-WebSocket-Protocol", &self.protocols.join(", "));
        }
        out.push_str("\r\n");
        out.into_bytes()
    }

    fn is_to(&self, url: &Url) -> bool {
        self.url.host == url.host && self.url.port == url.port && self.url.scheme == url.scheme
    }

    fn step(&mut self) -> Option<Step> {
        if self.open { self.frame() } else { self.head() }
    }

    fn head(&mut self) -> Option<Step> {
        let Some(end) = self.input.windows(4).position(|w| w == b"\r\n\r\n") else {
            return (self.input.len() > MAX_HEAD).then(|| Step::Broken("Response headers are too long".into()));
        };
        let text = String::from_utf8_lossy(&self.input[..end]).into_owned();
        self.at = end + 4;
        let mut lines = text.split("\r\n");
        let status = lines.next().unwrap_or("");
        let headers: Vec<(&str, &str)> = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name, value.trim_matches([' ', '\t']))).collect();
        let cookies = headers.iter().filter(|h| h.0.eq_ignore_ascii_case("set-cookie")).map(|h| h.1.into()).collect();
        let checked = self.check(status, &headers).map_err(|why| format!("Error during WebSocket handshake: {why}"));
        self.open = checked.is_ok();
        Some(Step::Head(cookies, checked))
    }

    /// 応答を確かめて、選ばれたプロトコルを返す（RFC 6455 の 4.1）
    fn check(&self, status: &str, headers: &[(&str, &str)]) -> Result<String, String> {
        let mut words = status.split(' ');
        let (version, code) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        if version != "HTTP/1.1" {
            return Err("Invalid status line".into());
        }
        if code != "101" {
            return Err(format!("Unexpected response code: {code}"));
        }
        let all = |name: &str| headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1).collect::<Vec<_>>();
        if !matches!(all("upgrade")[..], [value] if value.eq_ignore_ascii_case("websocket")) {
            return Err("'Upgrade' header is missing or is not 'WebSocket'".into());
        }
        if !all("connection").iter().flat_map(|value| value.split(',')).any(|word| word.trim().eq_ignore_ascii_case("upgrade")) {
            return Err("'Connection' header value must contain 'Upgrade'".into());
        }
        if all("sec-websocket-accept") != [accept(&self.key)] {
            return Err("Incorrect 'Sec-WebSocket-Accept' header value".into());
        }
        if all("sec-websocket-extensions").iter().any(|value| !value.is_empty()) {
            return Err("Server sent an extension that was not requested".into());
        }
        match all("sec-websocket-protocol")[..] {
            [] if self.protocols.is_empty() => Ok(String::new()),
            [name] if self.protocols.iter().any(|p| p == name) => Ok(name.into()),
            [] => Err("Sent non-empty 'Sec-WebSocket-Protocol' header but no response was received".into()),
            _ => Err("'Sec-WebSocket-Protocol' header value in response does not match any of sent values".into()),
        }
    }

    /// 1 つのフレームを読む（RFC 6455 の 5.2）。まだそろっていなければ None
    fn frame(&mut self) -> Option<Step> {
        let rest = &self.input[self.at..];
        let (first, second) = (*rest.first()?, *rest.get(1)?);
        let (last, op) = (first & 0x80 != 0, first & 0x0F);
        let broken = |why: &str| Some(Step::Broken(why.into()));
        if first & 0x70 != 0 {
            return broken("One or more reserved bits are on");
        }
        if second & 0x80 != 0 {
            return broken("A server must not mask any frames that it sends to the client");
        }
        let (len, head) = match second {
            126 => (u64::from(u16::from_be_bytes(rest.get(2..4)?.try_into().ok()?)), 4),
            127 => (u64::from_be_bytes(rest.get(2..10)?.try_into().ok()?), 10),
            len => (u64::from(len), 2),
        };
        if op >= CLOSE && (!last || len > 125) {
            return broken("Invalid control frame");
        }
        match op {
            CONTINUE if self.partial.is_none() => return broken("Received unexpected continuation frame"),
            TEXT | BINARY if self.partial.is_some() => return broken("Received start of new message but previous message is unfinished"),
            CONTINUE | TEXT | BINARY | CLOSE | PING | PONG => {}
            _ => return broken("Unrecognized frame opcode"),
        }
        let before = self.partial.as_ref().map_or(0, |partial| partial.1.len());
        if op < CLOSE && len > (MAX_MESSAGE - before) as u64 {
            return broken("Message is too large");
        }
        let body = rest.get(head..head + len as usize)?.to_vec();
        self.at += head + body.len();
        Some(match op {
            PING => Step::Ping(body),
            PONG => Step::Nothing,
            CLOSE => read_close(&body),
            _ => {
                let (text, data) = match self.partial.take() {
                    Some((text, mut data)) => {
                        data.extend_from_slice(&body);
                        (text, data)
                    }
                    None => (op == TEXT, body),
                };
                if !last {
                    self.partial = Some((text, data));
                    Step::Nothing
                } else if text {
                    String::from_utf8(data).map_or_else(|_| Step::Broken("Could not decode a text frame as UTF-8".into()), Step::Text)
                } else {
                    Step::Binary(data)
                }
            }
        })
    }

    fn buffered(&self) -> usize {
        self.queue.iter().map(|part| part.1).sum()
    }
}

fn read_close(body: &[u8]) -> Step {
    let Some((code, reason)) = body.split_at_checked(2) else {
        return if body.is_empty() { Step::Close(None) } else { Step::Broken("Received a broken close frame containing an invalid size body".into()) };
    };
    let code = u16::from_be_bytes([code[0], code[1]]);
    if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
        return Step::Broken("Received a broken close frame containing a reserved status code".into());
    }
    match core::str::from_utf8(reason) {
        Ok(reason) => Step::Close(Some((code, reason.into()))),
        Err(_) => Step::Broken("Received a broken close frame containing invalid UTF-8".into()),
    }
}

/// Sec-WebSocket-Key への正しい答え
pub fn accept(key: &str) -> String {
    let hash = crate::zip::sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    String::from_utf8_lossy(&b64_encode(&hash)).into_owned()
}

/// サブプロトコルの名前として使える字（RFC 9110 の token）か
fn is_token(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
}

fn close_body(code: Option<u16>, reason: &str) -> Vec<u8> {
    code.map_or(Vec::new(), |code| [&code.to_be_bytes(), reason.as_bytes()].concat())
}

fn find(vm: &Vm, id: u32) -> Option<&'static mut Socket> {
    page(vm).sockets.list.iter_mut().find(|socket| socket.id == id)
}

fn remove(vm: &mut Vm, id: u32) -> Option<Socket> {
    let list = &mut page(vm).sockets.list;
    let socket = list.iter().position(|socket| socket.id == id).map(|at| list.remove(at))?;
    if !socket.open {
        start_next(vm, &socket.url);
    }
    Some(socket)
}

/// url と同じ相手につなぎ始めているものがあるか
fn connecting(vm: &Vm, url: &Url) -> bool {
    page(vm).sockets.list.iter().any(|socket| !socket.open && socket.waiting.is_none() && socket.is_to(url))
}

/// url の相手につながるのを待っているものを、1 つ始める
fn start_next(vm: &mut Vm, url: &Url) {
    if connecting(vm, url) {
        return;
    }
    let p = page(vm);
    let Some(socket) = p.sockets.list.iter_mut().find(|socket| socket.waiting.is_some() && socket.is_to(url)) else { return };
    let Some(client) = socket.waiting.take() else { return };
    if !p.embedder.socket_open(socket.id, &socket.url, &client) {
        let id = socket.id;
        fail(vm, id, UNAVAILABLE);
    }
}

/// フレームを 1 つ送る。payload は bufferedAmount に数える長さ
fn send_frame(vm: &Vm, id: u32, op: u8, body: &[u8], payload: usize) {
    let mut mask = [0; 4];
    random_bytes(vm, &mut mask);
    let mut data = Vec::with_capacity(body.len() + 14);
    data.push(0x80 | op);
    match body.len() {
        len @ 0..=125 => data.push(0x80 | len as u8),
        len @ 126..=0xFFFF => {
            data.push(0x80 | 126);
            data.extend_from_slice(&(len as u16).to_be_bytes());
        }
        len => {
            data.push(0x80 | 127);
            data.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    data.extend_from_slice(&mask);
    data.extend(body.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    send(vm, id, data, payload);
}

fn send(vm: &Vm, id: u32, data: Vec<u8>, payload: usize) {
    if let Some(socket) = find(vm, id).filter(|socket| !socket.full) {
        socket.unsent += data.len();
        match socket.queue.back_mut() {
            Some(last) if last.0.max(last.1) + data.len() <= MERGE => *last = (last.0 + data.len(), last.1 + payload),
            _ => socket.queue.push_back((data.len(), payload)),
        }
        page(vm).embedder.socket_send(id, data);
    }
}

/// JS に知らせる（js/websocket.js の hook）
fn call(vm: &mut Vm, args: &[Value]) {
    let Some(hook) = page(vm).sockets.hook else { return };
    let base = vm.roots.len();
    vm.roots.extend_from_slice(args);
    crate::window::call_callback(vm, hook, args);
    vm.roots.truncate(base);
}

/// 終わったことを JS に知らせる。failed なら error も起きる
fn finish(vm: &mut Vm, id: u32, code: u16, reason: &str, clean: bool, failed: bool) {
    let Some(socket) = remove(vm, id) else { return };
    let reason = vm.new_str(reason);
    call(vm, &[Value::smi(3), Value::smi(id as i32), Value::smi(i32::from(code)), reason, Value::bool(clean), Value::bool(failed || socket.full), Value::smi(socket.buffered() as i32)]);
}

/// fail the WebSocket connection
fn fail(vm: &mut Vm, id: u32, why: &str) {
    let Some(socket) = find(vm, id) else { return };
    let shown = socket.url.href();
    if socket.open && !socket.closing {
        send_frame(vm, id, CLOSE, &close_body(Some(1002), ""), 0);
    }
    let p = page(vm);
    p.embedder.socket_close(id);
    p.embedder.console(2, &format!("WebSocket connection to '{shown}' failed: {why}"));
    finish(vm, id, ABNORMAL, "", false, true);
}

// ---- アプリから ----

/// つながった（wss なら TLS まで）。headers は要求に足すもの（Cookie・Accept-Language）
pub fn opened(vm: &mut Vm, id: u32, headers: &[(String, String)]) {
    vm.note_stack();
    let origin = security::client(vm).origin;
    let agent = page(vm).embedder.user_agent();
    if let Some(socket) = find(vm, id) {
        let request = socket.request(&origin, &agent, headers);
        send(vm, id, request, 0);
    }
}

/// データが届いた
pub fn received(vm: &mut Vm, id: u32, data: &[u8]) {
    vm.note_stack();
    let Some(socket) = find(vm, id).filter(|socket| !socket.full) else { return };
    socket.input.extend_from_slice(data);
    // JS を呼ぶたびに、閉じられているかもしれない
    while let Some(step) = find(vm, id).filter(|socket| !socket.full).and_then(Socket::step) {
        match step {
            Step::Head(cookies, checked) => {
                if !cookies.is_empty() {
                    page(vm).embedder.socket_cookies(id, &cookies);
                }
                match checked {
                    Ok(protocol) => {
                        if let Some(socket) = find(vm, id) {
                            start_next(vm, &socket.url.clone());
                        }
                        let protocol = vm.new_str(&protocol);
                        call(vm, &[Value::smi(0), Value::smi(id as i32), protocol]);
                    }
                    Err(why) => fail(vm, id, &why),
                }
            }
            Step::Text(text) => {
                let text = vm.new_str(&text);
                call(vm, &[Value::smi(1), Value::smi(id as i32), text]);
            }
            Step::Binary(data) => match new_u8(vm, &data) {
                Ok(data) => call(vm, &[Value::smi(2), Value::smi(id as i32), data]),
                Err(_) => fail(vm, id, "Out of memory"),
            },
            Step::Ping(body) => {
                if let Some(socket) = find(vm, id).filter(|socket| !socket.closing) {
                    socket.pong = Some(body);
                    pong(vm, id);
                }
            }
            Step::Close(close) => {
                let (code, reason) = close.map_or((None, String::new()), |(code, reason)| (Some(code), reason));
                if find(vm, id).is_some_and(|socket| !socket.closing) {
                    send_frame(vm, id, CLOSE, &close_body(code, ""), 0);
                }
                page(vm).embedder.socket_close(id);
                finish(vm, id, code.unwrap_or(NO_STATUS), &reason, true, false);
            }
            Step::Nothing => {}
            Step::Broken(why) => fail(vm, id, &why),
        }
    }
    if let Some(socket) = find(vm, id) {
        socket.input.drain(..core::mem::take(&mut socket.at));
        if socket.full {
            (socket.input, socket.partial) = (Vec::new(), None); // もう読まない
        }
    }
}

/// 前の pong が送られていれば、次の pong を送る
fn pong(vm: &Vm, id: u32) {
    let Some(socket) = find(vm, id).filter(|socket| socket.ponging == 0 && !socket.closing) else { return };
    let Some(body) = socket.pong.take() else { return };
    send_frame(vm, id, PONG, &body, 0);
    socket.ponging = socket.unsent;
}

/// `socket_send` で渡したもののうち、n バイトを送った
pub fn sent(vm: &mut Vm, id: u32, mut n: usize) {
    let Some(socket) = find(vm, id) else { return };
    socket.unsent = socket.unsent.saturating_sub(n);
    if socket.closing {
        socket.moved = page(vm).embedder.now();
    }
    socket.ponging = socket.ponging.saturating_sub(n);
    while let Some((left, _)) = socket.queue.front_mut() {
        if *left > n {
            *left -= n;
            break;
        }
        n -= *left;
        socket.queue.pop_front();
    }
    pong(vm, id);
}

/// アプリの都合で続けられない（送るのを待つものが多すぎるなど）。つながった後でも error が起きる
pub fn failed(vm: &mut Vm, id: u32, why: &str) {
    vm.note_stack();
    fail(vm, id, why);
}

/// つながらなかったか、切れた
pub fn closed(vm: &mut Vm, id: u32, why: &str) {
    vm.note_stack();
    match find(vm, id) {
        Some(socket) if socket.open => finish(vm, id, ABNORMAL, "", false, false),
        Some(_) => fail(vm, id, why),
        None => {}
    }
}

// ---- JS から ----

fn set_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).sockets.hook = Some(f);
    Ok(Value::UNDEFINED)
}

/// N.socketOpen(id, URL, プロトコルの配列) → 始めたか。プロトコルが正しくなければ SyntaxError
fn open(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let text = vm.to_rust(arg(args, 1));
    let protocols: Vec<String> = vm.array_values(arg(args, 2)).into_iter().map(|name| vm.to_rust(name)).collect();
    for (i, name) in protocols.iter().enumerate() {
        let why = match name {
            name if !is_token(name) => "invalid",
            name if protocols[..i].iter().any(|before| before.eq_ignore_ascii_case(name)) => "duplicated",
            _ => continue,
        };
        return Err(dom_error(vm, &format!("Failed to construct 'WebSocket': The subprotocol '{name}' is {why}."), "SyntaxError"));
    }
    let Some(mut url) = Url::parse(&text, None).filter(|url| matches!(url.scheme.as_str(), "ws" | "wss")) else { return Ok(Value::FALSE) };
    let client = security::client(vm);
    security::upgrade(&client, Kind::Connect, &mut url);
    let mut key = vec![0; 16];
    random_bytes(vm, &mut key);
    let key = String::from_utf8_lossy(&b64_encode(&key)).into_owned();
    let refused = security::check(&client, Kind::Connect, None, false, &url, false).err();
    let busy = connecting(vm, &url);
    let p = page(vm);
    p.sockets.list.push(Socket { id, url: url.clone(), protocols, key, waiting: (busy && refused.is_none()).then(|| client.clone()), open: false, input: Vec::new(), at: 0, partial: None, closing: false, moved: 0.0, queue: VecDeque::new(), unsent: 0, ponging: 0, pong: None, full: false });
    let why = match refused {
        None if busy || p.embedder.socket_open(id, &url, &client) => return Ok(Value::TRUE),
        why => why.unwrap_or(UNAVAILABLE),
    };
    remove(vm, id);
    p.embedder.console(2, &format!("WebSocket connection to '{}' failed: {why}", url.href()));
    Ok(Value::FALSE)
}

/// N.socketSend(id, バイト列, 文字か) → 送れたか
fn send_message(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let Some(data) = bytes_of(vm, arg(args, 1)) else { return Ok(Value::FALSE) };
    let op = if vm.to_boolean(arg(args, 2)) { TEXT } else { BINARY };
    let Some(socket) = find(vm, id).filter(|socket| socket.open && !socket.closing && !socket.full) else { return Ok(Value::FALSE) };
    // フレームを作る（写しができる）前に調べる
    socket.full = !page(vm).embedder.socket_room(id, data.len());
    if !socket.full {
        send_frame(vm, id, op, data, data.len());
    }
    Ok(Value::bool(!socket.full))
}

/// N.socketClose(id, code か undefined, 理由) → 閉じる手順に入ったか。つながる前なら、やめて false。もう閉じていれば何もしない
fn close(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let code = if arg(args, 1) == Value::UNDEFINED { None } else { Some(vm.to_number(arg(args, 1))? as u16) };
    let reason = vm.to_rust(arg(args, 2));
    if let Some(code) = code.filter(|code| !matches!(code, 1000 | 3000..=4999)) {
        return Err(dom_error(vm, &format!("Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999. {code} is neither."), "InvalidAccessError"));
    }
    if reason.len() > 123 {
        return Err(dom_error(vm, "Failed to execute 'close' on 'WebSocket': The close reason must not be greater than 123 UTF-8 bytes.", "SyntaxError"));
    }
    let code = code.or((!reason.is_empty()).then_some(1000));
    let Some(socket) = find(vm, id) else { return Ok(Value::TRUE) };
    if !socket.open {
        let shown = socket.url.href();
        remove(vm, id);
        let p = page(vm);
        p.embedder.socket_close(id);
        p.embedder.console(2, &format!("WebSocket connection to '{shown}' failed: WebSocket is closed before the connection is established."));
        return Ok(Value::FALSE);
    }
    if !socket.closing {
        send_frame(vm, id, CLOSE, &close_body(code, &reason), 0);
        (socket.closing, socket.moved) = (true, page(vm).embedder.now());
    }
    Ok(Value::TRUE)
}

/// N.socketDrop(id, wait): 送るのが wait ミリ秒進まず、相手も close に答えなければ切る → まだなら、残りの時間
fn drop_socket(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let wait = vm.to_number(arg(args, 1))?;
    let Some(socket) = find(vm, id) else { return Ok(Value::smi(0)) };
    let left = socket.moved + wait - page(vm).embedder.now();
    if left > 0.0 {
        return Ok(Value::smi(left as i32 + 1));
    }
    page(vm).embedder.socket_close(id);
    finish(vm, id, ABNORMAL, "", false, false);
    Ok(Value::smi(0))
}

/// N.socketBuffered(id) → まだ送られていないページの中身の長さ
fn buffered(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let n = find(vm, id).map_or(0, |socket| socket.buffered());
    Ok(vm.number(n as f64))
}

/// N.hasSockets() → アプリが WebSocket に対応しているか
fn has_sockets(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(if page(vm).embedder.has_sockets() { Value::TRUE } else { Value::FALSE })
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "hasSockets", 0, has_sockets);
    builtins::method(vm, n, "setSocketHook", 1, set_hook);
    builtins::method(vm, n, "socketOpen", 3, open);
    builtins::method(vm, n, "socketSend", 3, send_message);
    builtins::method(vm, n, "socketClose", 3, close);
    builtins::method(vm, n, "socketDrop", 2, drop_socket);
    builtins::method(vm, n, "socketBuffered", 1, buffered);
}

#[cfg(test)]
mod tests {
    // RFC 6455 の 1.3 の例
    #[test]
    fn accept() {
        assert_eq!(super::accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }
}
