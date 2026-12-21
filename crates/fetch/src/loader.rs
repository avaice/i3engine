//! 読み込みの流れ: リクエストを作り、届いたバイト列を HTTP → 展開 → 文字コード変換の順に通す

use alloc::string::String;
use alloc::vec::Vec;

use crate::data_url;
use crate::encoding::{Encoding, TextDecoder};
use crate::http::{self, ContentType, HttpError, Request, Response, ResponseParser};
use crate::inflate::{Format, Inflate, InflateError};
use crate::url::{Url, UrlError};

/// リダイレクトをたどる回数の上限（Fetch Standard と同じ）
pub const MAX_REDIRECTS: u32 = 20;
/// 展開したあとの本文の大きさの上限の初期値
pub const MAX_BODY: u64 = 256 * 1024 * 1024;
/// リダイレクトの応答の本文を、接続を使い回すために読み捨てる量の上限
const MAX_DRAIN: u64 = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoadError {
    /// http・https・data 以外のスキーム（リダイレクト先は http・https だけ）
    Scheme,
    /// リダイレクト先の URL が正しくない
    Url(UrlError),
    Http(HttpError),
    Inflate(InflateError),
    /// 扱えない `Content-Encoding`
    ContentEncoding,
    TooManyRedirects,
    /// 本文が上限を超えた
    TooLarge,
    /// data: URL の形が正しくない
    DataUrl,
}

/// 本文の渡し方
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BodyMode {
    /// `Content-Type` が文字の種類（または指定なし）なら Text、それ以外は Bytes
    Auto,
    Text,
    Bytes,
}

/// 呼び出し側に次にしてほしいこと
#[derive(Debug)]
pub enum Step<'a> {
    /// いまの接続があれば閉じて、ここへつなぐ（`tls` なら TLS で）
    Connect {
        host: &'a str,
        port: u16,
        tls: bool,
    },
    /// これを全部送る
    Send(&'a [u8]),
    /// 受信して `feed` に渡す。相手が閉じたら `closed` を呼ぶ
    Recv,
    Done,
    Failed(LoadError),
}

/// 読み込みの途中で分かったこと
pub enum Event<'a> {
    /// リダイレクトされた。次のリクエストは `request_mut` で直せる
    Redirect { response: &'a Response, to: &'a Url },
    /// 最終の応答のヘッダ。このあと本文が続く
    Head(Head<'a>),
    /// 本文（UTF-8 に変換済み）
    Text(&'a str),
    /// 本文（文字として読まない種類）
    Bytes(&'a [u8]),
}

pub struct Head<'a> {
    /// リダイレクトをたどったあとの URL
    pub url: &'a Url,
    /// HTTP の応答。data: URL では None
    pub response: Option<&'a Response>,
    pub content_type: Option<&'a ContentType>,
    /// 本文を Text で渡す
    pub text: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Start,
    Send,
    Recv,
    Done,
    Failed(LoadError),
}

/// 1 つの URL の読み込み。通信はせず、`step` で次にすることを返す
pub struct Loader {
    request: Request,
    state: State,
    /// 送るバイト列
    out: Vec<u8>,
    parser: ResponseParser,
    inflate: Option<Inflate>,
    text: Option<TextDecoder>,
    /// いまつながっている相手（スキーム、ホスト、ポート）
    connected: Option<(bool, String, u16)>,
    /// いまの接続で応答を受け取ったことがある（使い回しの接続）
    reused: bool,
    redirects: u32,
    /// リダイレクトの応答の本文を読み捨てている
    draining: bool,
    drained: u64,
    body_len: u64,
    pub max_redirects: u32,
    /// false なら 3xx を追わず、そのまま応答として返す（Fetch の redirect mode "manual"）
    pub follow_redirects: bool,
    pub max_body: u64,
    pub body_mode: BodyMode,
    /// 文字コードの手がかりがないときに使うもの
    pub fallback: Encoding,
}

impl Loader {
    /// GET で読み込む
    pub fn new(url: Url) -> Loader {
        Loader::with_request(Request::get(url))
    }

    pub fn with_request(request: Request) -> Loader {
        Loader {
            request,
            state: State::Start,
            out: Vec::new(),
            parser: ResponseParser::new(false),
            inflate: None,
            text: None,
            connected: None,
            reused: false,
            redirects: 0,
            draining: false,
            drained: 0,
            body_len: 0,
            max_redirects: MAX_REDIRECTS,
            follow_redirects: true,
            max_body: MAX_BODY,
            body_mode: BodyMode::Auto,
            fallback: Encoding::Windows1252,
        }
    }

    /// いま読み込んでいる URL（リダイレクトのたびに変わる）
    pub fn url(&self) -> &Url {
        &self.request.url
    }

    /// 次に送るリクエスト。クッキーなどのヘッダを足せる
    pub fn request_mut(&mut self) -> &mut Request {
        &mut self.request
    }

    /// 最終の応答のヘッダ
    pub fn response(&self) -> Option<&Response> {
        self.parser.response()
    }

    /// 本文の文字コード（決まっていれば）
    pub fn encoding(&self) -> Option<Encoding> {
        self.text.as_ref()?.encoding()
    }

    /// 指定された文字コードが未対応だったときの名前
    pub fn unsupported_encoding(&self) -> Option<&'static str> {
        self.text.as_ref()?.unsupported()
    }

    /// いま `(tls, host, port)` につながっている（前の読み込みで `reusable` だった接続がある）。
    /// 行き先が同じなら `Connect` を返さずにそのまま送る。応答の前に切れていたら、つなぎ直して送り直す
    pub fn reuse(&mut self, tls: bool, host: &str, port: u16) {
        self.connected = Some((tls, host.into(), port));
    }

    /// 読み終えたあと、同じ接続で別のリクエストを送れる
    pub fn reusable(&self) -> bool {
        self.state == State::Done && self.parser.reusable() && !self.request.headers.has_token("Connection", "close")
    }

    /// 次にすることを返す。data: URL はここで本文まで `sink` に渡す
    pub fn step(&mut self, sink: &mut dyn FnMut(Event)) -> Step<'_> {
        if self.state == State::Start {
            self.start(sink);
        }
        match self.state {
            State::Start => {
                self.state = State::Send;
                let (tls, host, port) =
                    self.connected.as_ref().map_or((false, "", 0), |(tls, host, port)| (*tls, host, *port));
                Step::Connect { host, port, tls }
            }
            State::Send => {
                self.out.clear();
                self.request.write(&mut self.out);
                self.parser = ResponseParser::new(self.request.method == "HEAD");
                self.state = State::Recv;
                Step::Send(&self.out)
            }
            State::Recv => Step::Recv,
            State::Done => Step::Done,
            State::Failed(e) => Step::Failed(e),
        }
    }

    /// リクエストの行き先を決める。いまの接続を使えるなら、そのまま送る
    fn start(&mut self, sink: &mut dyn FnMut(Event)) {
        let url = &self.request.url;
        let tls = match url.scheme() {
            "http" => false,
            "https" => true,
            "data" => return self.load_data(sink),
            _ => return self.state = State::Failed(LoadError::Scheme),
        };
        let host = url.host().unwrap_or("");
        // つなぐ相手には、IPv6 の角かっこを外して渡す
        let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        let port = url.port_or_default().unwrap_or(0);
        if !self.request.headers.has_token("Connection", "close")
            && self.connected.as_ref().is_some_and(|(t, h, p)| (*t, h.as_str(), *p) == (tls, host, port))
        {
            self.reused = true;
            self.state = State::Send;
        } else {
            self.reused = false;
            self.connected = Some((tls, host.into(), port));
        }
    }

    fn load_data(&mut self, sink: &mut dyn FnMut(Event)) {
        let Some(data) = data_url::decode(&self.request.url) else {
            return self.state = State::Failed(LoadError::DataUrl);
        };
        self.begin_text(Some(&data.content_type));
        sink(Event::Head(Head {
            url: &self.request.url,
            response: None,
            content_type: Some(&data.content_type),
            text: self.text.is_some(),
        }));
        self.deliver(&data.body, sink);
        self.finish_body(sink);
        if self.state == State::Start {
            self.state = State::Done;
        }
    }

    /// 受信した分を渡す
    pub fn feed(&mut self, input: &[u8], sink: &mut dyn FnMut(Event)) {
        let mut data = input;
        while self.state == State::Recv {
            let (used, event) = match self.parser.feed(data) {
                Ok(result) => result,
                Err(e) => return self.fail(LoadError::Http(e), sink),
            };
            data = &data[used..];
            match event {
                http::Event::NeedMore => return,
                http::Event::Head => self.on_head(sink),
                http::Event::Body(chunk) if self.draining => {
                    self.drained += chunk.len() as u64;
                    // 読み捨てるには大きすぎる。接続をあきらめて次へ進む
                    if self.drained > MAX_DRAIN {
                        self.draining = false;
                        self.connected = None;
                        self.state = State::Start;
                    }
                }
                http::Event::Body(chunk) => self.on_body(chunk, sink),
                http::Event::End => self.on_end(sink),
            }
        }
    }

    /// 相手が接続を閉じた
    pub fn closed(&mut self, sink: &mut dyn FnMut(Event)) {
        if self.state != State::Recv {
            self.connected = None;
            return;
        }
        match self.parser.finish() {
            Ok(()) => self.on_end(sink),
            // 使い回した接続が、応答の前に切れていた。つなぎ直してもう一度送る
            Err(HttpError::Closed) if self.reused => self.state = State::Start,
            Err(_) if self.draining => {
                self.draining = false;
                self.state = State::Start;
            }
            Err(e) => self.fail(LoadError::Http(e), sink),
        }
        self.connected = None;
    }

    fn on_head(&mut self, sink: &mut dyn FnMut(Event)) {
        let Some(response) = self.parser.response() else { return };
        if let Some(to) = response.redirect(&self.request.url).filter(|_| self.follow_redirects) {
            let to = match to {
                Ok(to) if matches!(to.scheme(), "http" | "https") => to,
                Ok(_) => return self.state = State::Failed(LoadError::Scheme),
                Err(e) => return self.state = State::Failed(LoadError::Url(e)),
            };
            if self.redirects == self.max_redirects {
                return self.state = State::Failed(LoadError::TooManyRedirects);
            }
            self.redirects += 1;
            sink(Event::Redirect { response, to: &to });
            // 301・302 の POST と、303 の GET・HEAD 以外は、本文なしの GET に変わる
            let request = &mut self.request;
            let method = request.method.as_str();
            if matches!(response.status, 301 | 302) && method == "POST"
                || response.status == 303 && !matches!(method, "GET" | "HEAD")
            {
                request.method = "GET".into();
                request.body = Vec::new();
                for name in
                    ["Content-Encoding", "Content-Language", "Content-Location", "Content-Type", "Content-Length"]
                {
                    request.headers.remove(name);
                }
            }
            if !to.same_origin(&request.url) {
                request.headers.remove("Authorization");
            }
            request.url = to;
            (self.draining, self.drained) = (true, 0);
            return;
        }

        let coding = response.headers.get_all("Content-Encoding").flat_map(|v| v.split(|&b| b == b','));
        let mut format = None;
        for coding in coding.map(<[u8]>::trim_ascii).filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case(b"identity")) {
            let gzip = coding.eq_ignore_ascii_case(b"gzip") || coding.eq_ignore_ascii_case(b"x-gzip");
            // 重ね掛けは扱わない
            if format.is_some() || !(gzip || coding.eq_ignore_ascii_case(b"deflate")) {
                return self.state = State::Failed(LoadError::ContentEncoding);
            }
            format = Some(if gzip { Format::Gzip } else { Format::Auto });
        }
        let content_type = response.content_type();
        self.inflate = format.map(Inflate::new);
        self.body_len = 0;
        self.begin_text(content_type.as_ref());
        let Some(response) = self.parser.response() else { return };
        sink(Event::Head(Head {
            url: &self.request.url,
            response: Some(response),
            content_type: content_type.as_ref(),
            text: self.text.is_some(),
        }));
    }

    /// 本文を文字として読むなら、文字コードの判定を用意する
    fn begin_text(&mut self, content_type: Option<&ContentType>) {
        let text = match self.body_mode {
            BodyMode::Auto => content_type.is_none_or(ContentType::is_text),
            BodyMode::Text => true,
            BodyMode::Bytes => false,
        };
        self.text = text.then(|| {
            let charset = content_type.and_then(|c| c.charset.as_deref());
            let mut decoder =
                TextDecoder::new(charset.map(str::as_bytes), content_type.is_none_or(ContentType::is_html));
            decoder.set_fallback(self.fallback);
            decoder
        });
    }

    fn on_body(&mut self, chunk: &[u8], sink: &mut dyn FnMut(Event)) {
        let Some(mut inflate) = self.inflate.take() else { return self.deliver(chunk, sink) };
        // 圧縮データが終わったあとに続くバイトは読まない
        let result = inflate.feed(chunk, &mut |plain| self.deliver(plain, sink));
        self.inflate = Some(inflate);
        if let Err(e) = result {
            self.fail(LoadError::Inflate(e), sink);
        }
    }

    /// 展開済みの本文を、文字コードを変換して渡す
    fn deliver(&mut self, plain: &[u8], sink: &mut dyn FnMut(Event)) {
        if self.state != State::Recv && self.state != State::Start {
            return;
        }
        // 上限までは渡す
        let room = usize::try_from(self.max_body - self.body_len).unwrap_or(usize::MAX);
        let part = &plain[..plain.len().min(room)];
        self.body_len += part.len() as u64;
        match &mut self.text {
            Some(text) => text.feed(part, &mut |s| sink(Event::Text(s))),
            None if part.is_empty() => {}
            None => sink(Event::Bytes(part)),
        }
        if part.len() < plain.len() {
            self.fail(LoadError::TooLarge, sink);
        }
    }

    fn finish_body(&mut self, sink: &mut dyn FnMut(Event)) {
        if let Some(text) = &mut self.text {
            text.finish(&mut |s| {
                if !s.is_empty() {
                    sink(Event::Text(s))
                }
            });
        }
    }

    fn on_end(&mut self, sink: &mut dyn FnMut(Event)) {
        if self.draining {
            self.draining = false;
            if !self.parser.reusable() {
                self.connected = None;
            }
            return self.state = State::Start;
        }
        if let Some(Err(e)) = self.inflate.as_ref().map(Inflate::finish) {
            // 本文が空（HEAD や 304）なら、圧縮データがなくても誤りではない
            if self.body_len > 0 || e != InflateError::Truncated {
                return self.fail(LoadError::Inflate(e), sink);
            }
        }
        self.finish_body(sink);
        if !self.parser.reusable() {
            self.connected = None;
        }
        self.state = State::Done;
    }

    /// 読み込みをやめる。文字コードの判定待ちでためていた分は、ここで渡しきる
    fn fail(&mut self, error: LoadError, sink: &mut dyn FnMut(Event)) {
        if !matches!(self.state, State::Failed(_)) {
            if !self.draining {
                self.finish_body(sink);
            }
            self.state = State::Failed(error);
        }
    }
}
