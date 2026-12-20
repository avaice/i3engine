//! HTTP/1.1 のリクエストの組み立てと、レスポンスの逐次解析

use alloc::string::String;
use alloc::vec::Vec;

use crate::url::{self, Url, UrlError};

/// ステータス行とヘッダを合わせた大きさの上限
pub const MAX_HEAD: usize = 256 * 1024;
/// ヘッダの行数の上限
pub const MAX_HEADERS: usize = 1024;
/// チャンクのあとのトレーラの大きさの上限
pub const MAX_TRAILER: usize = 64 * 1024;
/// チャンクの長さの行に付く拡張（`;name=value`）の長さの上限
pub const MAX_CHUNK_EXT: usize = 4096;

pub const USER_AGENT: &str = "Mozilla/5.0 (Kingy; x86_64) Kingy/0.1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpError {
    /// ステータス行が HTTP/1.x のものでない
    StatusLine,
    /// ヘッダ（またはトレーラ）が上限を超えた
    HeadTooLarge,
    /// `Content-Length` が数でない、または食い違う値が複数ある
    ContentLength,
    /// チャンクの長さや区切りが正しくない
    Chunk,
    /// 応答の途中で接続が閉じた
    Truncated,
    /// 1 バイトも届かずに接続が閉じた（使い回した接続が切れていたときなど）
    Closed,
}

/// HTTP のトークンに使えるバイトか。
pub fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t' | b'\r' | b'\n', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t' | b'\r' | b'\n'] = s {
        s = rest;
    }
    s
}

// ---- ヘッダ ----

#[derive(Clone, Copy)]
struct Item {
    name: u32,
    name_len: u32,
    value: u32,
    value_len: u32,
}

/// ヘッダの並び。名前の大文字小文字は区別せず、同じ名前を複数持てる
#[derive(Clone, Default)]
pub struct Headers {
    buf: Vec<u8>,
    items: Vec<Item>,
}

impl Headers {
    pub fn new() -> Headers {
        Headers::default()
    }

    fn name_of(&self, item: &Item) -> &[u8] {
        &self.buf[item.name as usize..(item.name + item.name_len) as usize]
    }

    fn value_of(&self, item: &Item) -> &[u8] {
        &self.buf[item.value as usize..(item.value + item.value_len) as usize]
    }

    /// 最初に現れた値
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.get_all(name).next()
    }

    /// 最初に現れた値。UTF-8 として読めなければ None
    pub fn get_str(&self, name: &str) -> Option<&str> {
        core::str::from_utf8(self.get(name)?).ok()
    }

    /// 同じ名前の値を、現れた順に
    pub fn get_all<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a [u8]> {
        self.items
            .iter()
            .filter(move |item| self.name_of(item).eq_ignore_ascii_case(name.as_bytes()))
            .map(|item| self.value_of(item))
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// すべてのヘッダを（名前、値）で、現れた順に
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        // 名前はトークンの文字だけなので、いつも ASCII
        self.items
            .iter()
            .map(|item| (core::str::from_utf8(self.name_of(item)).unwrap_or_default(), self.value_of(item)))
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 末尾に足す。名前がトークンでなければ足さずに false を返す。値の改行と NUL は取り除く
    pub fn append(&mut self, name: &str, value: &[u8]) -> bool {
        if name.is_empty()
            || !name.bytes().all(is_token)
            || self.buf.len() + name.len() + value.len() > u32::MAX as usize
        {
            return false;
        }
        let name_start = self.buf.len() as u32;
        self.buf.extend_from_slice(name.as_bytes());
        let value_start = self.buf.len() as u32;
        self.buf.extend(trim(value).iter().filter(|&&b| !matches!(b, b'\r' | b'\n' | 0)));
        self.items.push(Item {
            name: name_start,
            name_len: name.len() as u32,
            value: value_start,
            value_len: self.buf.len() as u32 - value_start,
        });
        true
    }

    /// 同じ名前のものを消してから足す
    pub fn set(&mut self, name: &str, value: &[u8]) -> bool {
        self.remove(name);
        self.append(name, value)
    }

    pub fn remove(&mut self, name: &str) {
        let buf = &self.buf;
        self.items.retain(|item| {
            !buf[item.name as usize..(item.name + item.name_len) as usize].eq_ignore_ascii_case(name.as_bytes())
        });
    }

    /// カンマ区切りの値のどれかが `token` と一致する（大文字小文字は区別しない）
    pub fn has_token(&self, name: &str, token: &str) -> bool {
        self.get_all(name)
            .any(|value| value.split(|&b| b == b',').any(|t| trim(t).eq_ignore_ascii_case(token.as_bytes())))
    }

    /// `buf[start..]` のヘッダ行を読んで、位置を登録する。空行か末尾で止まる
    fn parse_lines(&mut self, start: usize) -> Result<(), HttpError> {
        let mut pos = start;
        while pos < self.buf.len() {
            let line_start = pos;
            let line_end = self.buf[pos..].iter().position(|&b| b == b'\n').map_or(self.buf.len(), |n| pos + n);
            pos = line_end + 1;
            let (text_start, text_end) = trim_range(&self.buf, line_start, line_end);
            if text_start == text_end {
                break;
            }
            if matches!(self.buf[line_start], b' ' | b'\t') {
                // 空白で始まる行は前の行の続き。間の改行を空白にして、前の値を延ばす
                if let Some(last) = self.items.last_mut() {
                    self.buf[(last.value + last.value_len) as usize..text_start].fill(b' ');
                    last.value_len = text_end as u32 - last.value;
                }
                continue;
            }
            // ':' のない行と、名前がトークンでない行は読み飛ばす
            let Some(colon) = self.buf[text_start..text_end].iter().position(|&b| b == b':') else { continue };
            let (name_start, name_end) = trim_range(&self.buf, text_start, text_start + colon);
            if name_start == name_end || !self.buf[name_start..name_end].iter().all(|&b| is_token(b)) {
                continue;
            }
            let (value_start, value_end) = trim_range(&self.buf, text_start + colon + 1, text_end);
            if self.items.len() == MAX_HEADERS {
                return Err(HttpError::HeadTooLarge);
            }
            self.items.push(Item {
                name: name_start as u32,
                name_len: (name_end - name_start) as u32,
                value: value_start as u32,
                value_len: (value_end - value_start) as u32,
            });
        }
        Ok(())
    }
}

/// `buf[start..end]` の前後の空白を除いた範囲
fn trim_range(buf: &[u8], start: usize, end: usize) -> (usize, usize) {
    let inner = trim(&buf[start..end]);
    if inner.is_empty() {
        return (start, start);
    }
    let lead = buf[start..end].iter().take_while(|&&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')).count();
    (start + lead, start + lead + inner.len())
}

// ---- リクエスト ----

/// 送るリクエスト。`headers` は自由に足したり消したりできる
#[derive(Clone)]
pub struct Request {
    pub method: String,
    pub url: Url,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Request {
    /// 既定のヘッダ（`User-Agent`、`Accept`、`Accept-Encoding`、`Connection`）をつけて作る
    pub fn new(method: &str, url: Url) -> Request {
        let mut headers = Headers::new();
        headers.append("User-Agent", USER_AGENT.as_bytes());
        headers.append("Accept", b"*/*");
        headers.append("Accept-Encoding", b"gzip, deflate");
        headers.append("Connection", b"keep-alive");
        Request { method: method.into(), url, headers, body: Vec::new() }
    }

    pub fn get(url: Url) -> Request {
        Request::new("GET", url)
    }

    /// 送るバイト列を `out` に足す。`Host` と `Content-Length` は、指定がなければここで付ける
    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.method.bytes().filter(|&b| is_token(b)));
        out.push(b' ');
        let target = self.url.request_target();
        out.extend_from_slice(if target.is_empty() { b"/" } else { target.as_bytes() });
        out.extend_from_slice(b" HTTP/1.1\r\n");
        if !self.headers.contains("Host") {
            out.extend_from_slice(b"Host: ");
            out.extend_from_slice(self.url.host().unwrap_or("").as_bytes());
            if let Some(port) = self.url.port() {
                out.push(b':');
                push_decimal(out, port as u64);
            }
            out.extend_from_slice(b"\r\n");
        }
        for (name, value) in self.headers.iter() {
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value);
            out.extend_from_slice(b"\r\n");
        }
        let has_body = !self.body.is_empty() || matches!(self.method.as_str(), "POST" | "PUT" | "PATCH");
        if has_body && !self.headers.contains("Content-Length") {
            out.extend_from_slice(b"Content-Length: ");
            push_decimal(out, self.body.len() as u64);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
    }
}

fn push_decimal(out: &mut Vec<u8>, value: u64) {
    let mut digits = [0u8; 20];
    let mut n = 0;
    let mut v = value;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.extend(digits[..n].iter().rev());
}

// ---- レスポンス ----

/// ステータス行とヘッダ
#[derive(Clone)]
pub struct Response {
    /// HTTP/1.x の x
    pub minor: u8,
    pub status: u16,
    reason: (u32, u32),
    pub headers: Headers,
}

impl Response {
    /// ステータスコードに続く説明（"OK" など）
    pub fn reason(&self) -> &str {
        core::str::from_utf8(&self.headers.buf[self.reason.0 as usize..self.reason.1 as usize]).unwrap_or_default()
    }

    pub fn content_type(&self) -> Option<ContentType> {
        // 複数あれば、読めるもののうち最後を使う
        self.headers.get_all("Content-Type").filter_map(ContentType::parse).last()
    }

    /// リダイレクト（301・302・303・307・308）なら、`Location` を `base` に対して解決する
    pub fn redirect(&self, base: &Url) -> Option<Result<Url, UrlError>> {
        if !matches!(self.status, 301 | 302 | 303 | 307 | 308) {
            return None;
        }
        let location = self.headers.get("Location")?;
        // ASCII でないバイトは、文字コードを仮定せずにそのまま %XX にする
        let mut text = String::new();
        url::percent_encode(&mut text, location, 0);
        Some(base.join(&text).map(|mut to| {
            to.inherit_fragment(base);
            to
        }))
    }

    fn parse(buf: Vec<u8>) -> Result<Response, HttpError> {
        let line_end = buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len());
        let (start, end) = trim_range(&buf, 0, line_end);
        // "HTTP/1.1 200 OK"。説明はなくてもよい
        let [b'H', b'T', b'T', b'P', b'/', b'1', b'.', minor @ b'0'..=b'9', b' ', rest @ ..] = &buf[start..end] else {
            return Err(HttpError::StatusLine);
        };
        let spaces = rest.iter().take_while(|&&b| b == b' ').count();
        let [a @ b'1'..=b'9', b @ b'0'..=b'9', c @ b'0'..=b'9', reason @ ..] = &rest[spaces..] else {
            return Err(HttpError::StatusLine);
        };
        if !matches!(reason, [] | [b' ', ..]) {
            return Err(HttpError::StatusLine);
        }
        let status = (a - b'0') as u16 * 100 + (b - b'0') as u16 * 10 + (c - b'0') as u16;
        let minor = minor - b'0';
        let (reason_start, reason_end) = trim_range(&buf, end - reason.len(), end);
        let mut headers = Headers { buf, items: Vec::new() };
        headers.parse_lines(line_end + 1)?;
        Ok(Response { minor, status, reason: (reason_start as u32, reason_end as u32), headers })
    }
}

/// `Content-Type` の値
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ContentType {
    /// "text/html" のような、小文字の「種類/細目」
    pub essence: String,
    /// charset パラメータの値
    pub charset: Option<String>,
}

impl ContentType {
    /// MIME Sniffing Standard の「parse a MIME type」。読み取るパラメータは charset だけ
    pub fn parse(value: &[u8]) -> Option<ContentType> {
        let value = trim(value);
        let slash = value.iter().position(|&b| b == b'/')?;
        let rest = &value[slash + 1..];
        let end = rest.iter().position(|&b| b == b';').unwrap_or(rest.len());
        let (kind, subtype) = (&value[..slash], trim_end(&rest[..end]));
        if kind.is_empty() || subtype.is_empty() || !kind.iter().chain(subtype).all(|&b| is_token(b)) {
            return None;
        }
        let mut essence = String::with_capacity(kind.len() + 1 + subtype.len());
        for &b in kind.iter().chain(b"/").chain(subtype) {
            essence.push(b.to_ascii_lowercase() as char);
        }

        let mut charset = None;
        let mut rest = &rest[end..];
        while let [b';', after @ ..] = rest {
            let after = &after[after.iter().take_while(|&&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')).count()..];
            let name_end = after.iter().position(|&b| b == b';' || b == b'=').unwrap_or(after.len());
            let name = &after[..name_end];
            rest = &after[name_end..];
            let [b'=', after @ ..] = rest else { continue };
            let mut text = Vec::new();
            if let [b'"', quoted @ ..] = after {
                // 引用符つき。\ の次の 1 文字はそのまま読む
                let mut i = 0;
                while i < quoted.len() && quoted[i] != b'"' {
                    if quoted[i] == b'\\' && i + 1 < quoted.len() {
                        i += 1;
                    }
                    text.push(quoted[i]);
                    i += 1;
                }
                let after = &quoted[(i + 1).min(quoted.len())..];
                rest = &after[after.iter().position(|&b| b == b';').unwrap_or(after.len())..];
            } else {
                let value_end = after.iter().position(|&b| b == b';').unwrap_or(after.len());
                text.extend_from_slice(trim_end(&after[..value_end]));
                rest = &after[value_end..];
                if text.is_empty() {
                    continue;
                }
            }
            let valid = !name.is_empty()
                && name.iter().all(|&b| is_token(b))
                && text.iter().all(|&b| b == b'\t' || (0x20..=0x7E).contains(&b) || b >= 0x80);
            if valid && charset.is_none() && name.eq_ignore_ascii_case(b"charset") {
                charset = Some(text.iter().map(|&b| b as char).collect());
            }
        }
        Some(ContentType { essence, charset })
    }

    pub fn is_html(&self) -> bool {
        self.essence == "text/html" || self.essence == "application/xhtml+xml"
    }

    /// 文字として読む種類（text/*、JSON、JavaScript、XML）
    pub fn is_text(&self) -> bool {
        let e = self.essence.as_str();
        e.starts_with("text/")
            || e.ends_with("+xml")
            || e.ends_with("+json")
            || matches!(e, "application/json" | "application/javascript" | "application/ecmascript" | "application/xml")
    }
}

fn trim_end(mut s: &[u8]) -> &[u8] {
    while let [rest @ .., b' ' | b'\t' | b'\r' | b'\n'] = s {
        s = rest;
    }
    s
}

/// `feed` の結果
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event<'a> {
    /// 渡された分は読み終えた。続きが要る
    NeedMore,
    /// ステータス行とヘッダを読み終えた（`response()` で読める）
    Head,
    /// 本文の一部。渡された入力の一部をそのまま指す
    Body(&'a [u8]),
    /// この応答はここまで。入力に残りがあれば、次の応答の先頭
    End,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Head,
    /// `Content-Length` の分、または接続が閉じるまで
    Body,
    ChunkSize,
    ChunkExt,
    ChunkData,
    ChunkDataEnd,
    Trailer,
    End,
    Failed(HttpError),
}

/// レスポンスの逐次解析。入力をどこで区切って渡しても同じ結果になる
pub struct ResponseParser {
    state: State,
    /// HEAD への応答（本文がない）
    head_request: bool,
    /// ヘッダ部やトレーラを、空行が来るまでためる
    buf: Vec<u8>,
    response: Option<Response>,
    trailers: Headers,
    /// 本文かチャンクの残り
    remaining: u64,
    until_close: bool,
    chunk_digits: u8,
    chunk_ext: usize,
    keep_alive: bool,
    received: bool,
}

impl ResponseParser {
    /// `head_request` は、HEAD への応答を読むとき true
    pub fn new(head_request: bool) -> ResponseParser {
        ResponseParser {
            state: State::Head,
            head_request,
            buf: Vec::new(),
            response: None,
            trailers: Headers::new(),
            remaining: 0,
            until_close: false,
            chunk_digits: 0,
            chunk_ext: 0,
            keep_alive: false,
            received: false,
        }
    }

    /// ステータス行とヘッダ。`Event::Head` のあとで読める
    pub fn response(&self) -> Option<&Response> {
        self.response.as_ref()
    }

    /// チャンクのあとに付いていたヘッダ。`Event::End` のあとで読める
    pub fn trailers(&self) -> &Headers {
        &self.trailers
    }

    /// 応答を最後まで読み終えた
    pub fn is_done(&self) -> bool {
        self.state == State::End
    }

    /// 応答を読み終えていて、同じ接続で次のリクエストを送れる
    pub fn reusable(&self) -> bool {
        self.state == State::End && self.keep_alive
    }

    /// 届いた分を読む。戻り値は（読んだバイト数、起きたこと）。
    /// `NeedMore` か `End` が返るまで、入力の残りで繰り返し呼ぶ
    pub fn feed<'a>(&mut self, input: &'a [u8]) -> Result<(usize, Event<'a>), HttpError> {
        let result = self.advance(input);
        if let Err(e) = result {
            self.state = State::Failed(e);
        }
        result
    }

    /// 接続が閉じた。本文が「接続が閉じるまで」ならここで終わり、それ以外で途中なら誤り
    pub fn finish(&mut self) -> Result<(), HttpError> {
        match self.state {
            State::End => Ok(()),
            State::Body if self.until_close || self.remaining == 0 => {
                self.state = State::End;
                Ok(())
            }
            State::Failed(e) => Err(e),
            _ => {
                let e = if self.received { HttpError::Truncated } else { HttpError::Closed };
                self.state = State::Failed(e);
                Err(e)
            }
        }
    }

    fn advance<'a>(&mut self, input: &'a [u8]) -> Result<(usize, Event<'a>), HttpError> {
        self.received |= !input.is_empty();
        let mut i = 0;
        loop {
            match self.state {
                State::Head => {
                    let (used, complete) = self.take_block(&input[i..], MAX_HEAD, false)?;
                    i += used;
                    if !complete {
                        return Ok((i, Event::NeedMore));
                    }
                    let response = Response::parse(core::mem::take(&mut self.buf))?;
                    // 100 Continue などの途中経過は読み捨てて、次の応答を待つ
                    if (100..200).contains(&response.status) && response.status != 101 {
                        continue;
                    }
                    self.begin_body(&response)?;
                    self.response = Some(response);
                    return Ok((i, Event::Head));
                }
                State::Body => {
                    let rest = &input[i..];
                    if self.until_close {
                        return Ok((input.len(), if rest.is_empty() { Event::NeedMore } else { Event::Body(rest) }));
                    }
                    if self.remaining == 0 {
                        self.state = State::End;
                        continue;
                    }
                    let n = rest.len().min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
                    if n == 0 {
                        return Ok((i, Event::NeedMore));
                    }
                    self.remaining -= n as u64;
                    return Ok((i + n, Event::Body(&rest[..n])));
                }
                State::ChunkSize => {
                    let Some(&b) = input.get(i) else { return Ok((i, Event::NeedMore)) };
                    i += 1;
                    match b {
                        b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' => {
                            // 16 進 16 桁で u64 がいっぱいになる
                            if self.chunk_digits == 16 {
                                return Err(HttpError::Chunk);
                            }
                            let digit = (b as char).to_digit(16).unwrap_or(0) as u64;
                            self.remaining = self.remaining << 4 | digit;
                            self.chunk_digits += 1;
                        }
                        b'\r' => {}
                        b'\n' | b';' | b' ' | b'\t' if self.chunk_digits == 0 => return Err(HttpError::Chunk),
                        b'\n' => self.chunk_line_end(),
                        b';' | b' ' | b'\t' => self.state = State::ChunkExt,
                        _ => return Err(HttpError::Chunk),
                    }
                }
                State::ChunkExt => {
                    let rest = &input[i..];
                    let Some(n) = rest.iter().position(|&b| b == b'\n') else {
                        self.chunk_ext += rest.len();
                        if self.chunk_ext > MAX_CHUNK_EXT {
                            return Err(HttpError::Chunk);
                        }
                        return Ok((input.len(), Event::NeedMore));
                    };
                    if self.chunk_ext + n > MAX_CHUNK_EXT {
                        return Err(HttpError::Chunk);
                    }
                    i += n + 1;
                    self.chunk_line_end();
                }
                State::ChunkData => {
                    let rest = &input[i..];
                    let n = rest.len().min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
                    if n == 0 {
                        return Ok((i, Event::NeedMore));
                    }
                    self.remaining -= n as u64;
                    if self.remaining == 0 {
                        self.state = State::ChunkDataEnd;
                    }
                    return Ok((i + n, Event::Body(&rest[..n])));
                }
                State::ChunkDataEnd => {
                    // データのあとの改行
                    match input.get(i) {
                        None => return Ok((i, Event::NeedMore)),
                        Some(b'\r') => {}
                        Some(b'\n') => self.state = State::ChunkSize,
                        Some(_) => return Err(HttpError::Chunk),
                    }
                    i += 1;
                }
                State::Trailer => {
                    let (used, complete) = self.take_block(&input[i..], MAX_TRAILER, true)?;
                    i += used;
                    if !complete {
                        return Ok((i, Event::NeedMore));
                    }
                    self.trailers = Headers { buf: core::mem::take(&mut self.buf), items: Vec::new() };
                    self.trailers.parse_lines(0)?;
                    self.state = State::End;
                }
                State::End => return Ok((i, Event::End)),
                State::Failed(e) => return Err(e),
            }
        }
    }

    /// チャンクの長さの行を読み終えた。長さ 0 が最後のチャンク
    fn chunk_line_end(&mut self) {
        self.chunk_digits = 0;
        self.chunk_ext = 0;
        self.state = if self.remaining == 0 { State::Trailer } else { State::ChunkData };
    }

    /// 空行までを `buf` にためる。戻り値は（読んだバイト数、空行まで読めたか）。
    /// 先頭の空行は、`blank_ends` なら終わりとして扱い、そうでなければ読み飛ばす
    fn take_block(&mut self, input: &[u8], max: usize, blank_ends: bool) -> Result<(usize, bool), HttpError> {
        let mut used = 0;
        loop {
            let rest = &input[used..];
            if rest.is_empty() {
                return Ok((used, false));
            }
            let line = rest.iter().position(|&b| b == b'\n').map_or(rest.len(), |n| n + 1);
            if self.buf.len() + line > max {
                return Err(HttpError::HeadTooLarge);
            }
            self.buf.extend_from_slice(&rest[..line]);
            used += line;
            if self.buf.last() != Some(&b'\n') {
                continue;
            }
            if self.buf.ends_with(b"\n\r\n") || self.buf.ends_with(b"\n\n") {
                return Ok((used, true));
            }
            if self.buf == b"\r\n" || self.buf == b"\n" {
                if blank_ends {
                    return Ok((used, true));
                }
                self.buf.clear();
            }
        }
    }

    /// ヘッダから、本文の区切り方と、接続を使い回せるかを決める（RFC 9112 6.3）
    fn begin_body(&mut self, response: &Response) -> Result<(), HttpError> {
        let headers = &response.headers;
        self.keep_alive = if response.minor == 0 {
            headers.has_token("Connection", "keep-alive")
        } else {
            !headers.has_token("Connection", "close")
        };
        self.remaining = 0;
        self.until_close = false;
        self.state = State::Body;
        if self.head_request || matches!(response.status, 101 | 204 | 304) {
            return Ok(());
        }
        if headers.contains("Transfer-Encoding") {
            // chunked が最後に掛かっていればチャンク、そうでなければ接続が閉じるまで
            let last = headers.get_all("Transfer-Encoding").flat_map(|v| v.split(|&b| b == b',')).last();
            if last.is_some_and(|t| trim(t).eq_ignore_ascii_case(b"chunked")) {
                self.state = State::ChunkSize;
            } else {
                self.until_close = true;
                self.keep_alive = false;
            }
            // Content-Length と両方あるのは不正な中継の疑いがあるので、接続は使い回さない
            if headers.contains("Content-Length") {
                self.keep_alive = false;
            }
            return Ok(());
        }
        let mut length = None;
        for value in headers.get_all("Content-Length").flat_map(|v| v.split(|&b| b == b',')) {
            let value = trim(value);
            if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
                return Err(HttpError::ContentLength);
            }
            let n = value.iter().try_fold(0u64, |n, &b| n.checked_mul(10)?.checked_add((b - b'0') as u64));
            let n = n.ok_or(HttpError::ContentLength)?;
            if length.is_some_and(|other| other != n) {
                return Err(HttpError::ContentLength);
            }
            length = Some(n);
        }
        match length {
            Some(n) => self.remaining = n,
            None => {
                self.until_close = true;
                self.keep_alive = false;
            }
        }
        Ok(())
    }
}
