//! WebSocket のサーバーの代わり。WPT の websockets/handlers/*_wsh.py（pywebsocket）と同じ動きをする
#![allow(dead_code)]
use std::collections::HashMap;

/// サーバーからの返し。時刻は、受け取ってからのミリ秒
pub enum Out {
    Data(Vec<u8>),
    End,
}

#[derive(Default)]
struct Conn {
    path: String,
    query: String,
    shaken: bool,
    input: Vec<u8>,
    fragments: Vec<u8>,
    closing: bool,
    /// ここまでの返しを出し終える時刻（最初からのミリ秒）
    busy: f64,
}

#[derive(Default)]
pub struct Server {
    conns: HashMap<u32, Conn>,
}

const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;

fn frame(op: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | op];
    match body.len() {
        n @ 0..=125 => out.push(n as u8),
        n @ 126..=0xFFFF => {
            out.push(126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(body);
    out
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut all = data.to_vec();
    all.push(0x80);
    while all.len() % 64 != 56 {
        all.push(0);
    }
    all.extend((data.len() as u64 * 8).to_be_bytes());
    for block in all.chunks(64) {
        let mut w: Vec<u32> = block.chunks(4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).collect();
        for i in 16..80 {
            w.push((w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1));
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5A82_7999u32),
                1 => (b ^ c ^ d, 0x6ED9_EBA1),
                2 => (b & c | b & d | c & d, 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (a, b, c, d, e) = (t, a, b.rotate_left(30), c, d);
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    for (o, h) in out.chunks_mut(4).zip(h) {
        o.copy_from_slice(&h.to_be_bytes());
    }
    out
}

fn base64(data: &[u8]) -> String {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for part in data.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { SET[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

impl Server {
    pub fn open(&mut self, id: u32) {
        self.conns.insert(id, Conn::default());
    }

    pub fn close(&mut self, id: u32) {
        self.conns.remove(&id);
    }

    /// 届いたものへの返し（now からのミリ秒と、返すもの）
    pub fn feed(&mut self, id: u32, now: f64, data: &[u8]) -> Vec<(f64, Out)> {
        let Some(conn) = self.conns.get_mut(&id) else { return Vec::new() };
        conn.input.extend(data);
        let mut out = Reply { at: conn.busy.max(now), list: Vec::new() };
        if !conn.shaken {
            let Some(end) = conn.input.windows(4).position(|w| w == b"\r\n\r\n") else { return Vec::new() };
            let head = String::from_utf8_lossy(&conn.input[..end]).into_owned();
            conn.input.drain(..end + 4);
            conn.shaken = true;
            conn.shake(&head, &mut out);
        }
        while let Some((op, body)) = conn.frame() {
            conn.message(op, body, &mut out);
        }
        conn.busy = out.at;
        out.list.into_iter().map(|(at, one)| (at - now, one)).collect()
    }
}

struct Reply {
    at: f64,
    list: Vec<(f64, Out)>,
}

impl Reply {
    fn raw(&mut self, data: Vec<u8>) {
        self.list.push((self.at, Out::Data(data)));
    }
    fn send(&mut self, op: u8, body: &[u8]) {
        self.raw(frame(op, body));
    }
    fn end(&mut self) {
        self.list.push((self.at, Out::End));
    }
}

/// 答える道（WPT の websockets/handlers と、tests/pages で使う bad-frame・fragments）。ほかは 404
const PATHS: &[&str] = &["bad-frame", "basic_auth", "delayed-passive-close", "echo", "echo-cookie", "echo-query", "echo-query_v13", "echo_close_data", "echo_exit", "echo_raw", "empty-message", "fragments", "handshake_no_extensions", "handshake_no_protocol", "handshake_protocol", "handshake_sleep_2", "invalid", "msg_channel", "origin", "passive-close-abort", "protocol", "protocol_array", "receive-backpressure", "receive-many-with-backpressure", "referrer", "remote-close", "send-backpressure", "set-cookie", "set-cookie-secure", "set-cookie_http", "set-cookies-samesite", "simple_handshake", "sleep_10_v13", "stash_responder", "stash_responder_blocking", "wrong_accept_key"];

impl Conn {
    fn shake(&mut self, head: &str, out: &mut Reply) {
        let mut lines = head.split("\r\n");
        let target = lines.next().unwrap().split(' ').nth(1).unwrap().to_string();
        let headers: Vec<(String, &str)> = lines.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        let get = |name: &str| headers.iter().find(|h| h.0 == name).map(|h| h.1);
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        (self.path, self.query) = (path.trim_start_matches('/').to_string(), query.to_string());
        let asked: Vec<&str> = get("sec-websocket-protocol").map_or(Vec::new(), |v| v.split(", ").collect());
        let mut protocol = None;
        let mut extra = Vec::new();
        let cookie = |tail: &str| ("Set-Cookie", format!("ws_test_{query}=test; Path=/{tail}"));
        match self.path.as_str() {
            "echo" | "handshake_no_extensions" if asked.contains(&"echo") => protocol = Some("echo".to_string()),
            "protocol" => protocol = get("sec-websocket-protocol").map(String::from),
            "protocol_array" => protocol = asked.first().map(|p| p.to_string()),
            "handshake_protocol" => protocol = Some("foobar".to_string()),
            "handshake_sleep_2" => out.at += 2000.0,
            "sleep_10_v13" => out.at += 10_000.0,
            "set-cookie" => extra.push(cookie("")),
            "set-cookie-secure" => extra.push(cookie("; Secure")),
            "set-cookie_http" => extra.push(cookie("; HttpOnly")),
            "basic_auth" if get("authorization") != Some("Basic Zm9vOmJhcg==") => {
                out.raw(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec());
                return out.end();
            }
            "websockets/opening-handshake/resources/redirect_response.py" => {
                out.raw(b"HTTP/1.1 301 Moved Permanently\r\nLocation: /echo\r\nContent-Length: 0\r\n\r\n".to_vec());
                return out.end();
            }
            "invalid" => {
                out.raw(b"FOO BAR BAZ\r\n\r\n".to_vec());
                return out.end();
            }
            path if !PATHS.contains(&path) => {
                out.raw(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec());
                return out.end();
            }
            _ => {}
        }
        let accept = match self.path.as_str() {
            "wrong_accept_key" => "thisisawrongacceptkey".to_string(),
            _ => base64(&sha1(format!("{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11", get("sec-websocket-key").unwrap_or("")).as_bytes())),
        };
        let mut text = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n");
        if let Some(protocol) = protocol.as_ref() {
            text += &format!("Sec-WebSocket-Protocol: {protocol}\r\n");
        }
        for (name, value) in extra {
            text += &format!("{name}: {value}\r\n");
        }
        let mut data = (text + "\r\n").into_bytes();
        if self.path == "simple_handshake" {
            data.extend(frame(CLOSE, b"\x03\xE9PASS"));
            self.closing = true;
        }
        out.raw(data);
        let say = match self.path.as_str() {
            "protocol" | "protocol_array" => Some(protocol.unwrap_or_default()),
            "origin" => get("origin").map(String::from),
            "referrer" => Some(get("referer").unwrap_or("MISSING AS PER FETCH").to_string()),
            "echo-cookie" => Some(get("cookie").unwrap_or("(none)").to_string()),
            "echo-query" | "echo-query_v13" => Some(self.query.clone()),
            _ => None,
        };
        if let Some(say) = say {
            out.send(TEXT, say.as_bytes());
        }
        match self.path.as_str() {
            "remote-close" => {
                let get = |name: &str| self.query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='));
                if get("abrupt").is_some() {
                    out.send(PING, b"ping");
                    return out.end();
                }
                let body = get("code").map_or(Vec::new(), |code| [&code.parse::<u16>().unwrap().to_be_bytes(), get("reason").unwrap_or("").as_bytes()].concat());
                self.close(&body, out);
            }
            "protocol" | "protocol_array" | "origin" | "referrer" | "echo-cookie" | "echo-query" | "echo-query_v13" | "basic_auth" | "handshake_no_extensions" | "handshake_no_protocol" | "handshake_protocol" => self.close(&1000u16.to_be_bytes(), out),
            // 文字の 1 通を、間に ping をはさんで 3 つに分けて送る
            "fragments" => {
                out.raw([&[0x01, 3][..], "あ".as_bytes(), &[0x00, 1], &"い".as_bytes()[..1]].concat());
                out.send(PING, b"p");
                out.raw([&[0x80, 2][..], &"い".as_bytes()[1..]].concat());
            }
            "bad-frame" => {
                let bad: &[u8] = match self.query.as_str() {
                    "masked" => &[0x81, 0x81, 0, 0, 0, 0, b'x'],
                    "reserved" => &[0xC1, 1, b'x'],
                    "opcode" => &[0x83, 0],
                    "continue" => &[0x80, 1, b'x'],
                    "utf8" => &[0x81, 1, 0xFF],
                    "ping" => &[0x89, 126, 0, 126],
                    "code" => &[0x88, 2, 3, 0xED],
                    "over" => &[0x82, 127, 0, 0, 0, 0, 1, 0, 0, 1],
                    "over-parts" => &[0x02, 1, b'x', 0x80, 127, 0, 0, 0, 0, 1, 0, 0, 0],
                    "long" => &[0x82, 127, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
                    _ => &[],
                };
                out.raw(bad.to_vec());
            }
            _ => {}
        }
    }

    fn close(&mut self, body: &[u8], out: &mut Reply) {
        self.closing = true;
        out.send(CLOSE, body);
    }

    fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let (first, second) = (*self.input.first()?, *self.input.get(1)?);
        assert!(second & 0x80 != 0, "client frame is not masked");
        let (len, at) = match second & 0x7F {
            126 => (u16::from_be_bytes(self.input.get(2..4)?.try_into().unwrap()) as usize, 4),
            127 => (u64::from_be_bytes(self.input.get(2..10)?.try_into().unwrap()) as usize, 10),
            n => (n as usize, 2),
        };
        let mask: Vec<u8> = self.input.get(at..at + 4)?.to_vec();
        let body = self.input.get(at + 4..at + 4 + len)?.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m).collect();
        self.input.drain(..at + 4 + len);
        Some((first & 0x0F, body))
    }

    fn message(&mut self, op: u8, body: Vec<u8>, out: &mut Reply) {
        if op == CLOSE {
            if self.closing {
                return out.end();
            }
            self.closing = true;
            match self.path.as_str() {
                "passive-close-abort" => return out.end(),
                "silent" => return,
                "delayed-passive-close" => out.at += 1000.0,
                _ => {}
            }
            out.send(CLOSE, &body);
            return out.end();
        }
        if self.closing {
            return;
        }
        match self.path.as_str() {
            "fragments" if op == 10 => out.send(TEXT, &[b"pong ", &body[..]].concat()),
            _ if op != TEXT && op != BINARY => {}
            "echo_raw" if body == b"exit" => self.close(&1000u16.to_be_bytes(), out),
            "echo_raw" => out.raw(body),
            "empty-message" => {
                out.send(TEXT, if body.is_empty() { b"pass" } else { b"fail" });
                self.close(&1000u16.to_be_bytes(), out);
            }
            "echo_exit" | "echo_close_data" if body == b"Goodbye" => self.close(&1000u16.to_be_bytes(), out),
            "receive-many-with-backpressure" => {
                out.at += 100.0;
                out.send(TEXT, body.len().to_string().as_bytes());
            }
            "echo" | "sleep_10_v13" | "handshake_sleep_2" => {
                out.send(op, &body);
                if body == b"Goodbye" {
                    self.close(&1000u16.to_be_bytes(), out);
                }
            }
            _ => {}
        }
    }
}
