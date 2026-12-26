//! テスト用の偽のネットワークと環境。`http://test/<path>` を tests/pages の下のファイルに割り当て、
//! 小さな塊に分けて仮想時間で届ける。example（page.rs）と net_pages.rs で共有する。
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

#[path = "wssocket.rs"]
mod wssocket;

pub enum Ev {
    Response { id: u32, status: u16, text: String, headers: Vec<(String, String)>, url: String },
    Data { id: u32, bytes: Vec<u8> },
    Done { id: u32, err: Option<String> },
    /// WebSocket: つながった（要求に足すヘッダー）、届いた、送った、切れた
    SocketOpen { id: u32, headers: Vec<(String, String)> },
    SocketData { id: u32, bytes: Vec<u8> },
    SocketSent { id: u32, n: usize },
    SocketEnd { id: u32 },
}

#[derive(Default)]
pub struct Shared {
    pub events: Vec<(f64, u64, Ev)>,
    pub seq: u64,
    pub aborted: HashSet<u32>,
    /// 応答の見せ方
    pub tainting: HashMap<u32, web::net::Tainting>,
    pub cookies: Vec<(String, String)>,
    pub saved: Vec<(String, String)>,
    /// 実通信中のリクエスト（LIVE_HOSTS）
    pub live: Vec<Live>,
    sockets: wssocket::Server,
}

impl Shared {
    pub fn push(&mut self, at: f64, ev: Ev) {
        self.seq += 1;
        self.events.push((at, self.seq, ev));
    }

    pub fn socket_open(&mut self, now: f64, id: u32, headers: Vec<(String, String)>) {
        self.sockets.open(id);
        self.push(now + 5.0, Ev::SocketOpen { id, headers });
    }

    pub fn socket_send(&mut self, now: f64, id: u32, data: &[u8]) {
        self.push(now + 1.0, Ev::SocketSent { id, n: data.len() });
        for (after, out) in self.sockets.feed(id, now, data) {
            let at = now + 2.0 + after;
            match out {
                // 届く切れ目がどこでもよいことも確かめる
                wssocket::Out::Data(bytes) if bytes.len() < 1000 => bytes.chunks(7).for_each(|part| self.push(at, Ev::SocketData { id, bytes: part.to_vec() })),
                wssocket::Out::Data(bytes) => self.push(at, Ev::SocketData { id, bytes }),
                wssocket::Out::End => self.push(at, Ev::SocketEnd { id }),
            }
        }
    }

    pub fn socket_close(&mut self, id: u32) {
        self.sockets.close(id);
    }
}

/// curl に任せた 1 件
pub struct Live {
    id: u32,
    child: std::process::Child,
    /// 結果のファイルの頭（.h がヘッダー、.b が本文）
    base: PathBuf,
    url: String,
    label: String,
}

const LIVE_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn live_dir() -> PathBuf {
    let d = std::env::var("LIVE_TMP").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join(format!("kingy-live-{}", std::process::id())));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// LIVE_HOSTS=a.com,b.com/dir/: このホスト（とその下）への通信は本当に行う。/ があれば、その道の下だけ
fn is_live(rest: &str) -> bool {
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    std::env::var("LIVE_HOSTS").is_ok_and(|l| {
        l.split(',').any(|h| match h.contains('/') {
            true => rest.starts_with(h),
            false => !h.is_empty() && (host == h || host.ends_with(&format!(".{}", h))),
        })
    })
}

pub enum Out {
    Stdout,
    Buf(Rc<RefCell<String>>),
}

pub struct Fake {
    pub clock: Rc<Cell<f64>>,
    pub shared: Rc<RefCell<Shared>>,
    pub dir: PathBuf,
    pub out: Out,
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl Fake {
    fn push(&self, at: f64, ev: Ev) {
        let mut s = self.shared.borrow_mut();
        s.seq += 1;
        let n = s.seq;
        s.events.push((at, n, ev));
    }

    fn deliver(&self, id: u32, mut t: f64, status: u16, text: &str, mut headers: Vec<(String, String)>, url: &str, body: &[u8], chunk: usize, gap: f64) {
        headers.push(("x-test".into(), "yes".into()));
        self.push(t, Ev::Response { id, status, text: text.into(), headers, url: url.into() });
        for c in body.chunks(chunk.max(1)) {
            t += gap;
            self.push(t, Ev::Data { id, bytes: c.to_vec() });
        }
        self.push(t + gap, Ev::Done { id, err: None });
    }
}

impl Fake {
    /// SITE_ROOT=<dir> なら、http(s)://<host>/<path> を <dir>/<host>/<path> から返す（保存した実サイトを動かす用）。
    /// ファイルがなければ 404 にして、何を取りに来たかを stderr に出す
    fn fetch_site(&self, id: u32, req: &web::net::NetRequest) {
        let now = self.clock.get();
        let root = std::env::var("SITE_ROOT").ok();
        let rest = req.url.split_once("://").map(|x| x.1);
        let (Some(root), Some(rest)) = (root, rest) else {
            self.push(now + 5.0, Ev::Done { id, err: Some("net::ERR_NAME_NOT_RESOLVED".into()) });
            return;
        };
        // 保存したサイトは元の応答ヘッダーを持たないので、CORS は許す応答にする（プリフライトにも応える）
        let hget = |n: &str| req.headers.iter().find(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.clone());
        let mut cors = Vec::new();
        if let Some(o) = hget("origin") {
            cors.push(("access-control-allow-origin".to_string(), o));
            cors.push(("access-control-allow-credentials".to_string(), "true".to_string()));
        }
        if req.method == "OPTIONS" && hget("access-control-request-method").is_some() {
            cors.push(("access-control-allow-methods".to_string(), hget("access-control-request-method").unwrap_or_default()));
            if let Some(h) = hget("access-control-request-headers") {
                cors.push(("access-control-allow-headers".to_string(), h));
            }
            self.deliver(id, now + 10.0, 204, "No Content", cors, &req.url, b"", 64, 1.0);
            return;
        }
        let path = rest.split(['?', '#']).next().unwrap();
        let ct = if path.ends_with(".css") {
            "text/css"
        } else if path.ends_with(".json") {
            "application/json"
        } else if path.ends_with(".html") {
            "text/html; charset=utf-8"
        } else {
            "text/javascript"
        };
        match std::fs::read(PathBuf::from(root).join(path)) {
            Ok(b) => {
                let mut headers = vec![("content-type".to_string(), ct.to_string()), ("content-length".to_string(), b.len().to_string())];
                headers.extend(cors);
                self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, &b, 65536, 1.0);
            }
            Err(_) if is_live(rest) => self.fetch_live(id, req),
            Err(_) => {
                eprintln!("[net miss] {} {} ({} bytes)", req.method, req.url, req.body.len());
                let mut headers = vec![("content-type".to_string(), "text/plain".to_string())];
                headers.extend(cors);
                self.deliver(id, now + 10.0, 404, "Not Found", headers, &req.url, b"not found", 64, 1.0);
            }
        }
    }
}

impl Fake {
    /// curl を起動して任せる（結果は poll_live が拾う）
    fn fetch_live(&self, id: u32, req: &web::net::NetRequest) {
        let dir = live_dir();
        let base = dir.join(format!("r{}", id));
        let jar = dir.join("cookies.txt");
        let mut c = std::process::Command::new("curl");
        c.arg("-sS").arg("--compressed").arg("--max-time").arg("60").arg("-X").arg(&req.method);
        c.arg("-D").arg(base.with_extension("h")).arg("-o").arg(base.with_extension("b"));
        c.arg("-A").arg(LIVE_UA).arg("-b").arg(&jar);
        if req.url.contains("://www.youtube.com/") {
            c.arg("-c").arg(&jar);
        }
        if matches!(req.redirect, web::net::Redirect::Follow) {
            c.arg("-L");
        }
        let skip = ["host", "content-length", "cookie", "user-agent", "origin", "referer", "accept-encoding"];
        for (k, v) in req.headers.iter() {
            if !skip.contains(&k.to_ascii_lowercase().as_str()) {
                c.arg("-H").arg(format!("{}: {}", k, v));
            }
        }
        if let Some((scheme, rest)) = req.client.url.split_once("://") {
            let origin = format!("{}://{}", scheme, rest.split(['/', '?', '#']).next().unwrap_or(""));
            c.arg("-H").arg(format!("Origin: {}", origin)).arg("-H").arg(format!("Referer: {}/", origin));
        }
        if !req.body.is_empty() || req.method == "POST" {
            let body = base.with_extension("q");
            let _ = std::fs::write(&body, &req.body);
            c.arg("--data-binary").arg(format!("@{}", body.display()));
        }
        c.arg(&req.url);
        let short: String = req.url.split(['?', '#']).next().unwrap_or("").chars().take(90).collect();
        let label = format!("{} {} ({} bytes)", req.method, short, req.body.len());
        if std::env::var("LIVE_URLS").is_ok() {
            eprintln!("[url] {} {}", base.display(), req.url);
        }
        match c.stdin(std::process::Stdio::null()).spawn() {
            Ok(child) => self.shared.borrow_mut().live.push(Live { id, child, base, url: req.url.clone(), label }),
            Err(e) => {
                eprintln!("[live] curl: {}", e);
                self.push(self.clock.get(), Ev::Done { id, err: Some("net::ERR_FAILED".into()) });
            }
        }
    }
}

/// 終わった実通信の結果を、届いたことにする
pub fn poll_live(shared: &Rc<RefCell<Shared>>, now: f64) {
    let mut done = Vec::new();
    {
        let mut s = shared.borrow_mut();
        let mut i = 0;
        while i < s.live.len() {
            match s.live[i].child.try_wait() {
                Ok(None) => i += 1,
                r => {
                    let l = s.live.remove(i);
                    done.push((l, r.ok().flatten().is_some_and(|st| st.success())));
                }
            }
        }
    }
    for (l, ok) in done {
        let head = std::fs::read_to_string(l.base.with_extension("h")).unwrap_or_default();
        let body = std::fs::read(l.base.with_extension("b")).unwrap_or_default();
        // リダイレクトをたどったときは最後の応答
        let block = head.split("\r\n\r\n").filter(|b| b.starts_with("HTTP/")).last().unwrap_or("");
        let mut lines = block.lines();
        let status: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse().ok()).unwrap_or(0);
        let drop = ["content-encoding", "content-length", "transfer-encoding"];
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .filter(|(k, _)| !drop.contains(&k.as_str()))
            .collect();
        eprintln!("[live] {} -> {} {} bytes", l.label, status, body.len());
        let mut s = shared.borrow_mut();
        let mut push = |ev: Ev| {
            s.seq += 1;
            let n = s.seq;
            s.events.push((now, n, ev));
        };
        if !ok || status == 0 {
            push(Ev::Done { id: l.id, err: Some("net::ERR_FAILED".into()) });
            continue;
        }
        push(Ev::Response { id: l.id, status, text: String::new(), headers, url: l.url.clone() });
        for c in body.chunks(256 << 10) {
            push(Ev::Data { id: l.id, bytes: c.to_vec() });
        }
        push(Ev::Done { id: l.id, err: None });
    }
}

fn wall_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// 動画の 1 フレームを BMP に書く（目で確かめる用）
fn save_frame(f: &web::media::VideoFrame, path: &std::path::Path) {
    let (w, h) = (f.width as usize, f.height as usize);
    let mut px = vec![0u32; w * h];
    f.convert(&mut px, w, w, h, web::media::PixelLayout::XRGB, web::media::Filter::Nearest);
    let mut out = Vec::with_capacity(54 + w * h * 4);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + w * h * 4) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for p in px {
        out.extend_from_slice(&p.to_le_bytes());
    }
    let _ = std::fs::write(path, out);
}

impl web::Embedder for Fake {
    fn console(&mut self, level: u8, message: &str) {
        let line = match level {
            0 => message.to_string(),
            1 => format!("[warn] {}", message),
            _ => format!("[error] {}", message),
        };
        match &self.out {
            Out::Stdout => println!("{}", line),
            Out::Buf(b) => {
                let mut b = b.borrow_mut();
                b.push_str(&line);
                b.push('\n');
            }
        }
    }
    fn now(&mut self) -> f64 {
        self.clock.get()
    }
    fn fetch(&mut self, id: u32, req: &web::net::NetRequest) {
        let now = self.clock.get();
        let url = web::url::Url::parse(&req.url, None).unwrap();
        if let Err(e) = req.check(&url, false) {
            self.push(now + 5.0, Ev::Done { id, err: Some(e.into()) });
            return;
        }
        self.shared.borrow_mut().tainting.insert(id, web::net::tainting(req, &req.url));
        // http://other は別のサイト。/cors の下だけが CORS を許す
        if let Some(rest) = req.url.strip_prefix("http://other/") {
            let (cors, path) = rest.strip_prefix("cors/").map_or((false, rest), |path| (true, path));
            let mut headers = vec![("content-type".into(), if path.ends_with(".css") { "text/css" } else if path.ends_with(".js") { "text/javascript" } else { "application/octet-stream" }.into())];
            if cors {
                headers.push(("access-control-allow-origin".into(), "*".into()));
                headers.push(("access-control-expose-headers".into(), "x-shown".into()));
                headers.push(("x-shown".into(), "1".into()));
                headers.push(("x-hidden".into(), "1".into()));
            }
            // fetch() と XHR（Manual）の CORS はエンジンが確かめる。ここでは確かめない
            if req.mode == "cors" && req.redirect != web::net::Redirect::Manual && !web::security::cors_ok(&headers, &req.client.origin, req.credentials == web::net::Credentials::Include) {
                self.push(now + 5.0, Ev::Done { id, err: Some("net::ERR_FAILED".into()) });
                return;
            }
            let body = std::fs::read(self.dir.join(path)).unwrap();
            self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, &body, 65536, 5.0);
            return;
        }
        let Some(rest) = req.url.strip_prefix("http://test").filter(|r| r.is_empty() || r.starts_with(['/', '?', '#'])) else {
            self.fetch_site(id, req);
            return;
        };
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let path = path.split('#').next().unwrap();
        let cookie_hdr = {
            let s = self.shared.borrow();
            if req.credentials == web::net::Credentials::Omit || s.cookies.is_empty() {
                None
            } else {
                Some(s.cookies.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; "))
            }
        };
        let mut headers: Vec<(String, String)> = Vec::new();
        let ct = |p: &str| match p.rsplit('.').next().unwrap_or("") {
            "json" => "application/json",
            "txt" => "text/plain",
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript",
            _ => "application/octet-stream",
        };
        match path {
            "/echo" => {
                let mut hs: Vec<(String, String)> = req.headers.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
                if let Some(c) = &cookie_hdr {
                    hs.push(("cookie".into(), c.clone()));
                }
                hs.sort();
                let hj: Vec<String> = hs.iter().map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))).collect();
                let body = format!(
                    "{{\"method\":{},\"url\":{},\"cred\":\"{:?}\",\"headers\":{{{}}},\"body\":{}}}",
                    json_str(&req.method),
                    json_str(rest),
                    req.credentials,
                    hj.join(","),
                    json_str(&String::from_utf8_lossy(&req.body))
                );
                headers.push(("content-type".into(), "application/json".into()));
                self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, body.as_bytes(), 4096, 5.0);
            }
            "/bin" => {
                // n バイトの決まった並び（(i*7+3) & 255）。nolen なら Content-Length なし
                let mut n = 0usize;
                let mut with_len = true;
                for kv in query.split('&') {
                    match kv.split_once('=') {
                        Some(("n", v)) => n = v.parse().unwrap_or(0),
                        _ if kv == "nolen" => with_len = false,
                        _ => {}
                    }
                }
                let body: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
                headers.push(("content-type".into(), "application/octet-stream".into()));
                if with_len {
                    headers.push(("content-length".into(), n.to_string()));
                }
                self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, &body, 65536, 5.0);
            }
            "/fail" => self.push(now + 5.0, Ev::Done { id, err: Some("net::ERR_CONNECTION_REFUSED".into()) }),
            "/failmid" => {
                self.push(now + 10.0, Ev::Response { id, status: 200, text: "OK".into(), headers: vec![], url: req.url.clone() });
                self.push(now + 15.0, Ev::Data { id, bytes: b"partial".to_vec() });
                self.push(now + 20.0, Ev::Done { id, err: Some("net::ERR_INCOMPLETE_CHUNKED_ENCODING".into()) });
            }
            "/slow" => self.deliver(id, now + 1000.0, 200, "OK", vec![("content-type".into(), "text/plain".into())], &req.url, b"slow", 4, 5.0),
            "/stream" => {
                headers.push(("content-type".into(), "text/plain".into()));
                headers.push(("x-test".into(), "yes".into()));
                self.push(now + 10.0, Ev::Response { id, status: 200, text: "OK".into(), headers, url: req.url.clone() });
                for i in 0..5 {
                    self.push(now + 100.0 * (i + 1) as f64, Ev::Data { id, bytes: format!("chunk{}\n", i).into_bytes() });
                }
                self.push(now + 600.0, Ev::Done { id, err: None });
            }
            "/redirect" => {
                let body = std::fs::read(self.dir.join("hello.txt")).unwrap_or_default();
                headers.push(("content-type".into(), "text/plain".into()));
                self.deliver(id, now + 10.0, 200, "OK", headers, "http://test/hello.txt", &body, 8, 5.0);
            }
            "/cookie" => {
                self.shared.borrow_mut().cookies.push(("srv".into(), "1".into()));
                headers.push(("set-cookie".into(), "srv=1; Path=/".into()));
                headers.push(("content-type".into(), "text/plain".into()));
                self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, b"ok", 8, 5.0);
            }
            "/cookies" => {
                headers.push(("content-type".into(), "text/plain".into()));
                self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, cookie_hdr.unwrap_or_default().as_bytes(), 64, 5.0);
            }
            _ if path.starts_with("/status/") => {
                let n: u16 = path[8..].parse().unwrap_or(500);
                headers.push(("content-type".into(), "text/plain".into()));
                let body = if matches!(n, 204 | 205 | 304) { String::new() } else { format!("status {}", n) };
                self.deliver(id, now + 10.0, n, "Status", headers, &req.url, body.as_bytes(), 64, 5.0);
            }
            _ => {
                let f = self.dir.join(path.trim_start_matches('/'));
                match std::fs::read(&f) {
                    Ok(b) => {
                        headers.push(("content-type".into(), ct(path).into()));
                        headers.push(("content-length".into(), b.len().to_string()));
                        let _ = query;
                        // 大きいファイル（実物のスクリプトなど）は大きな塊で
                        let chunk = if b.len() > 4096 { 65536 } else { 16 };
                        self.deliver(id, now + 10.0, 200, "OK", headers, &req.url, &b, chunk, 5.0);
                    }
                    Err(_) => {
                        headers.push(("content-type".into(), "text/plain".into()));
                        self.deliver(id, now + 10.0, 404, "Not Found", headers, &req.url, b"not found", 16, 5.0);
                    }
                }
            }
        }
    }
    fn abort(&mut self, id: u32) {
        let mut s = self.shared.borrow_mut();
        s.aborted.insert(id);
        if let Some(i) = s.live.iter().position(|l| l.id == id) {
            let mut l = s.live.remove(i);
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }
    fn cookie_get(&mut self, _url: &str) -> String {
        self.shared.borrow().cookies.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; ")
    }
    fn cookie_set(&mut self, _url: &str, cookie: &str) {
        let first = cookie.split(';').next().unwrap_or("");
        if let Some((k, v)) = first.split_once('=') {
            let mut s = self.shared.borrow_mut();
            s.cookies.retain(|(n, _)| n != k.trim());
            s.cookies.push((k.trim().into(), v.trim().into()));
        }
    }
    fn storage_load(&mut self, origin: &str) -> Vec<(String, String)> {
        if origin == "http://test" { vec![("seed".into(), "1".into())] } else { vec![] }
    }
    fn storage_save(&mut self, origin: &str, items: &[(String, String)]) {
        let line = format!("[saved {}] {}", origin, items.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("&"));
        self.shared.borrow_mut().saved = items.to_vec();
        self.console(0, &line);
    }
    fn navigate(&mut self, url: &str, replace: bool) {
        self.console(0, &format!("[navigate{}] {}", if replace { " replace" } else { "" }, url));
    }
    fn has_sockets(&mut self) -> bool {
        true
    }
    fn socket_open(&mut self, id: u32, url: &web::url::Url, _client: &web::security::Client) -> bool {
        self.console(0, &format!("[socket] {}", url.href()));
        self.shared.borrow_mut().socket_open(self.clock.get(), id, vec![("Cookie".into(), "a=1".into())]);
        true
    }
    fn socket_send(&mut self, id: u32, data: Vec<u8>) {
        self.shared.borrow_mut().socket_send(self.clock.get(), id, &data);
    }
    fn socket_close(&mut self, id: u32) {
        self.shared.borrow_mut().socket_close(id);
    }
    fn socket_cookies(&mut self, _id: u32, cookies: &[String]) {
        self.console(0, &format!("[socket cookies] {cookies:?}"));
    }
    fn reload(&mut self) {
        self.console(0, "[reload]");
    }
    fn history_update(&mut self, url: &str, kind: u8) {
        self.console(0, &format!("[history {}] {}", ["push", "replace", "traverse"][kind as usize], url));
    }
    fn history_go(&mut self, delta: i32) {
        self.console(0, &format!("[history go] {}", delta));
    }
    fn environment(&mut self) -> web::location::Environment {
        web::location::Environment { inner_width: 800.0, inner_height: 600.0, outer_width: 820.0, outer_height: 680.0, screen_width: 1280.0, screen_height: 720.0, device_pixel_ratio: 1.5, scroll_x: 0.0, scroll_y: 10.0, dark: true, reduced_motion: false, language: "ja-JP".into() }
    }
}

/// 次に届く通信の時刻
pub fn next_due(shared: &Rc<RefCell<Shared>>) -> Option<f64> {
    shared.borrow().events.iter().map(|e| e.0).fold(None, |a: Option<f64>, t| Some(a.map_or(t, |x| x.min(t))))
}

/// 時刻が来た通信を、早い順に JS に渡す
pub fn run_due(vm: &mut i3engine_js::Vm, clock: &Rc<Cell<f64>>, shared: &Rc<RefCell<Shared>>) {
    loop {
        let ev = {
            let mut s = shared.borrow_mut();
            let now = clock.get();
            let Some(i) = (0..s.events.len()).filter(|&i| s.events[i].0 <= now).min_by(|&a, &b| s.events[a].0.total_cmp(&s.events[b].0).then(s.events[a].1.cmp(&s.events[b].1))) else { return };
            s.events.remove(i).2
        };
        let id = match &ev {
            Ev::Response { id, .. } | Ev::Data { id, .. } | Ev::Done { id, .. } => *id,
            _ => 0,
        };
        if shared.borrow().aborted.contains(&id) {
            continue;
        }
        match ev {
            Ev::Response { id, status, text, headers, url } => {
                let tainting = shared.borrow().tainting.get(&id).copied().unwrap_or(web::net::Tainting::Basic);
                web::net::net_response(vm, id, status, &text, &headers, &url, tainting)
            }
            Ev::Data { id, bytes } => web::net::net_data(vm, id, &bytes),
            Ev::Done { id, err } => web::net::net_done(vm, id, err.as_deref()),
            Ev::SocketOpen { id, headers } => web::websocket::opened(vm, id, &headers),
            Ev::SocketData { id, bytes } => web::websocket::received(vm, id, &bytes),
            Ev::SocketSent { id, n } => web::websocket::sent(vm, id, n),
            Ev::SocketEnd { id } => web::websocket::closed(vm, id, "Connection closed before receiving a handshake response"),
        }
    }
}

/// HTML を動かして console の出力を返す（out が Stdout なら表示しながら）
pub fn run_page(html: &[u8], dir: PathBuf, page_name: &str, out: Out, limit_ms: f64) {
    let heap = std::env::var("JS_HEAP_MB").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(256);
    run_page_heap(html, dir, page_name, out, limit_ms, heap << 20);
}

/// Rust 側の確保量を返す関数（example が入れる）
pub static mut MEM_PROBE: Option<fn() -> (usize, usize)> = None;
/// 終わる直前（まだ全部生きているとき）に呼ぶ関数
pub static mut MEM_REPORT: Option<fn()> = None;

fn mem_trace(vm: &i3engine_js::Vm, at: f64, heap: usize) {
    if let Some(f) = unsafe { MEM_PROBE } {
        let (cur, peak) = f();
        let mb = |n: usize| n as f64 / 1048576.0;
        eprintln!("[mem] {:.1}s rust {:.1}MB (peak {:.1}MB) js used {:.1}MB live {:.1}MB", at / 1000.0, mb(cur.saturating_sub(heap)), mb(peak.saturating_sub(heap)), mb(vm.heap.used()), mb(vm.heap.live_after_gc));
    }
}

/// JS のヒープの大きさを決めて動かす
pub fn run_page_heap(html: &[u8], dir: PathBuf, page_name: &str, out: Out, limit_ms: f64, heap: usize) {
    let clock = Rc::new(Cell::new(0.0));
    let shared = Rc::new(RefCell::new(Shared::default()));
    let mut vm = i3engine_js::Vm::new(heap);
    if let Ok(s) = std::env::var("JS_GC_STRESS") {
        vm.gc_stress = s.parse().unwrap_or(0);
    }
    if let Some(n) = std::env::var("JS_STREAM_MIN").ok().and_then(|s| s.parse().ok()) {
        vm.stream_min = n;
    }
    let doc = engine::parse_scripting(html);
    let fake = Fake { clock: clock.clone(), shared: shared.clone(), dir, out };
    let _page = web::Page::new(&mut vm, doc, Box::new(fake));
    // PAGE_URL=<url> で文書の URL を変えられる（既定は http://test/<ファイル名>）
    let url = std::env::var("PAGE_URL").unwrap_or_else(|_| format!("http://test/{}", page_name));
    web::Page::set_url(&mut vm, &url);
    let csp = std::sync::Arc::new(web::security::Policies::read(&[], &web::page(&vm).doc, &url));
    web::Page::set_security(&mut vm, web::security::Context { csp, ..Default::default() });
    web::Page::start(&mut vm);
    // LIVE_HOSTS があれば実時間で動かす（時計も Date も本物）
    let live = std::env::var("LIVE_HOSTS").is_ok();
    let start = std::time::Instant::now();
    if live {
        i3engine_js::builtins::date::set_now(wall_now);
    }
    // 動画: 画面の更新（16ms ごと）のつもりで進める。音声の機器は、書かれた分を実時間で消費する模擬
    let (mut frames, mut samples, mut queued, mut last, mut shown) = (0u64, 0u64, 0usize, 0.0f64, 0.0f64);
    let (mut cpu_js, mut cpu_media, mut first_frame_at) = (0.0f64, 0.0f64, 0.0f64);
    let trace = std::env::var("MEM_TRACE").is_ok();
    let mut traced = -1.0f64;
    if trace {
        mem_trace(&vm, 0.0, heap);
    }
    while clock.get() < limit_ms {
        if trace && (clock.get() / 500.0).floor() > traced {
            traced = (clock.get() / 500.0).floor();
            mem_trace(&vm, clock.get(), heap);
        }
        if live {
            clock.set(start.elapsed().as_secs_f64() * 1000.0);
            poll_live(&shared, clock.get());
        }
        let t0 = std::time::Instant::now();
        run_due(&mut vm, &clock, &shared);
        web::Page::run_animation_frames(&mut vm);
        web::Page::run_timers(&mut vm);
        web::Page::flush_storage(&mut vm);
        let playing = web::media::active(&vm);
        let t1 = std::time::Instant::now();
        // 再生が始まってからの内訳だけ数える
        if frames > 0 {
            cpu_js += (t1 - t0).as_secs_f64();
        }
        if playing {
            let now = clock.get();
            queued = queued.saturating_sub(((now - last) * 48.0) as usize);
            last = now;
            web::media::tick(&mut vm, now as u64, Some(queued), |o| {
                if o.stop_audio {
                    queued = 0;
                }
                queued += o.pcm.len() / 2;
                samples += o.pcm.len() as u64 / 2;
                if let Some(f) = &o.frame {
                    frames += 1;
                    if live && [1, 60, 150, 300].contains(&frames) {
                        save_frame(f, &live_dir().join(format!("frame{}.bmp", frames)));
                    }
                }
            });
            if live && now - shown >= 2000.0 {
                shown = now;
                eprintln!("[media] {:.1}s frames {} samples {}", now / 1000.0, frames, samples);
            }
            if frames > 0 {
                cpu_media += t1.elapsed().as_secs_f64();
                if first_frame_at == 0.0 {
                    first_frame_at = now;
                }
            }
        }
        let a = web::Page::next_deadline(&vm);
        let b = next_due(&shared);
        let c = if playing { Some(clock.get() + 16.0) } else { None };
        let d = if shared.borrow().live.is_empty() { None } else { Some(clock.get() + 5.0) };
        let Some(t) = [a, b, c, d].into_iter().flatten().reduce(f64::min) else { break };
        if live {
            let wait = (t - clock.get()).clamp(0.0, 50.0);
            std::thread::sleep(std::time::Duration::from_micros((wait * 1000.0) as u64));
        } else {
            clock.set(t.max(clock.get() + 1.0).min(limit_ms));
        }
    }
    for l in shared.borrow_mut().live.iter_mut() {
        let _ = l.child.kill();
        let _ = l.child.wait();
    }
    if trace {
        vm.heap.census = Some(Vec::new());
        vm.gc();
        mem_trace(&vm, clock.get(), heap);
        let names = ["free", "oddball", "number", "str1", "str2", "cons", "symbol", "bigint", "array", "bytes", "shape", "accessor", "code", "context", "weak"];
        let mut c: Vec<(usize, (usize, usize))> = vm.heap.census.take().unwrap().into_iter().enumerate().filter(|e| e.1.0 > 0).collect();
        c.sort_by(|a, b| b.1.1.cmp(&a.1.1));
        for (k, (n, bytes)) in c {
            let name = if (64..127).contains(&k) { format!("arr<{}", 2usize << (k - 64)) } else { names.get(k).copied().unwrap_or("object").to_string() };
            eprintln!("[heap] {:10} {:7.1}MB {:8} 個", name, bytes as f64 / 1048576.0, n);
        }
        eprintln!("[vm] codes {} sources {:.1}MB gc {} (fail {}) streamed {}", vm.codes.len(), vm.sources.iter().map(|s| s.text.len()).sum::<usize>() as f64 / 1048576.0, vm.heap.gc_count, vm.heap.gc_fail, vm.streamed);
        let (mut bc, mut consts, mut ics, mut pos, mut handlers) = (0usize, 0usize, 0usize, 0usize, 0usize);
        let lazy = vm.lazies.iter().filter(|l| l.cell.0 != 0).count();
        let free = vm.lazy_free.capacity() * size_of::<(i3engine_js::Value, u16, u16)>();
        for c in vm.codes.iter().flatten() {
            bc += c.bytecode.capacity();
            consts += c.consts.capacity() * 4;
            ics += c.ics.capacity() * size_of::<i3engine_js::bytecode::Ic>();
            pos += c.positions.capacity();
            handlers += c.handlers.capacity() * size_of::<i3engine_js::bytecode::Handler>();
        }
        let mb = |n: usize| n as f64 / 1048576.0;
        eprintln!("[vm] lazy {} Code {}B Lazy {}B: structs {:.1}MB free {:.1}MB bytecode {:.1}MB consts {:.1}MB ics {:.1}MB positions {:.1}MB handlers {:.1}MB", lazy, size_of::<i3engine_js::bytecode::Code>(), size_of::<i3engine_js::bytecode::LazyRec>(), mb(vm.codes.len() * size_of::<i3engine_js::bytecode::Code>() + vm.lazies.len() * size_of::<i3engine_js::bytecode::LazyRec>()), mb(free), mb(bc), mb(consts), mb(ics), mb(pos), mb(handlers));
        if let Some(f) = unsafe { MEM_REPORT } {
            f();
        }
    }
    if live && frames > 0 {
        let secs = (clock.get() - first_frame_at) / 1000.0;
        eprintln!("[cpu] 再生 {:.1} 秒のうち JS {:.2} 秒、動画（復号とイベント） {:.2} 秒", secs, cpu_js, cpu_media);
    }
    if frames + samples > 0 {
        eprintln!("[media] frames {} samples {}", frames, samples);
    }
}
