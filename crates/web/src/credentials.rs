//! Web Authentication の要求と答え（js/credentials.js の下請け）
//!
//! 出どころと RP ID を確かめ、署名する中身（client data）を作るところは、ページから触れないここでする。
//! 利用者に頼むのはアプリで、`Embedder::credential_start` のあと `finished` を呼ぶ

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};
use sha2::{Digest, Sha256};

use crate::encoding::{b64_encode, bytes_of, dom_error, new_u8};
use crate::permissions::Feature;
use crate::url::{Url, domain_to_ascii};
use crate::{page, security};

#[derive(Default)]
pub(crate) struct State {
    hook: Option<Value>,
    /// 答えを待っている要求
    waiting: Option<Waiting>,
}

struct Waiting {
    id: u32,
    client_data: Vec<u8>,
    /// 認証器の証明を、そのままページに渡す
    attested: bool,
}

#[derive(Clone, Debug)]
pub struct Request {
    /// 利用者に見せる、要求した文書の出どころ
    pub origin: String,
    pub rp_id: String,
    pub client_data_hash: [u8; 32],
    /// 作るときは、すでにあれば断るもの。使うときは、使ってよいもの（空なら何でもよい）
    pub credentials: Vec<Vec<u8>>,
    pub verification: Verification,
    /// None なら使う
    pub create: Option<Create>,
    /// 利用者の操作のすぐあとか（transient activation）
    pub activated: bool,
}

/// 本人の確認（画面のロックの解除など）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verification {
    Discouraged,
    Preferred,
    Required,
}

#[derive(Clone, Debug)]
pub struct Create {
    pub rp_name: String,
    pub user_id: Vec<u8>,
    pub user_name: String,
    pub user_display_name: String,
    /// 署名の種類（COSE の番号）。前にあるものほど望ましい
    pub algorithms: Vec<i32>,
    /// 利用者の名前を入れなくても使えるようにする
    pub discoverable: bool,
}

#[derive(Clone, Debug)]
pub enum Answer {
    /// statement は CBOR のまま
    Created { format: String, authenticator_data: Vec<u8>, statement: Vec<u8> },
    Used { credential: Vec<u8>, authenticator_data: Vec<u8>, signature: Vec<u8>, user: Option<Vec<u8>> },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Refusal {
    /// `Request::credentials` のどれかを、もう持っている
    Excluded,
    /// 使える署名の種類がない
    Unsupported,
    /// 利用者がやめた、使えるものがないなど。ページには理由を伝えない
    Declined,
}

// ---- RP ID ----

fn domain(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('[') && host.parse::<core::net::Ipv4Addr>().is_err()
}

/// wanted を、host の文書が RP ID に使えるか（HTML の is a registrable domain suffix of or is equal to）
fn covers(wanted: &str, host: &str, mut public: impl FnMut(&str) -> bool) -> bool {
    if wanted == host {
        return true;
    }
    let Some(below) = host.strip_suffix(wanted).filter(|rest| domain(wanted) && rest.ends_with('.')) else { return false };
    // wanted 自身が違っても、その下に公開サフィックスがあれば（*.example の規則）、ほかの持ち主と共通になる
    !public(wanted) && !core::iter::once(0).chain(below.match_indices('.').map(|(at, _)| at + 1)).filter(|&at| at < below.len()).any(|at| public(&host[at..]))
}

// ---- client data ----

fn base64url(bytes: &[u8]) -> String {
    b64_encode(bytes).into_iter().filter(|&c| c != b'=').map(|c| match c {
        b'+' => '-',
        b'/' => '_',
        c => c as char,
    }).collect()
}

/// CCDToString の文字列
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\0'..='\x1F' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// CCDToString
fn client_data(create: bool, challenge: &[u8], origin: &str, top: Option<&str>) -> String {
    let kind = if create { "create" } else { "get" };
    let top = top.map_or(String::new(), |top| format!(",\"topOrigin\":{}", quoted(top)));
    let cross = !top.is_empty();
    format!("{{\"type\":\"webauthn.{kind}\",\"challenge\":\"{}\",\"origin\":{},\"crossOrigin\":{cross}{top}}}", base64url(challenge), quoted(origin))
}

// ---- 認証器のデータ ----

/// CBOR の頭（種類と長さか値）
fn head(data: &mut &[u8]) -> Option<(u8, usize)> {
    let (&first, rest) = data.split_first()?;
    let size = match first & 31 {
        small @ 0..=23 => {
            *data = rest;
            return Some((first >> 5, small as usize));
        }
        24 => 1,
        25 => 2,
        26 => 4,
        _ => return None,
    };
    let (value, rest) = rest.split_at_checked(size)?;
    *data = rest;
    Some((first >> 5, value.iter().fold(0, |all, &byte| all << 8 | byte as usize)))
}

fn integer(data: &mut &[u8]) -> Option<i64> {
    match head(data)? {
        (0, value) => Some(value as i64),
        (1, value) => Some(-1 - value as i64),
        _ => None,
    }
}

/// 公開鍵（COSE_Key）。中身は、整数かバイト列
#[derive(Default)]
struct Key<'a> {
    kind: i64,
    algorithm: i64,
    curve: i64,
    /// -1・-2・-3 のバイト列（RSA の n と e、楕円曲線の x と y）
    parts: [&'a [u8]; 3],
}

impl<'a> Key<'a> {
    fn read(mut data: &'a [u8]) -> Option<Key<'a>> {
        let (5, count) = head(&mut data)? else { return None };
        let mut key = Key::default();
        for _ in 0..count {
            let label = integer(&mut data)?;
            let mut rest = data;
            if let (2, length) = head(&mut rest)? {
                let (value, rest) = rest.split_at_checked(length)?;
                data = rest;
                if (-3..=-1).contains(&label) {
                    key.parts[(-1 - label) as usize] = value;
                }
                continue;
            }
            let value = integer(&mut data)?;
            match label {
                1 => key.kind = value,
                3 => key.algorithm = value,
                -1 => key.curve = value,
                _ => {}
            }
        }
        Some(key)
    }

    /// SubjectPublicKeyInfo（DER）。扱わない種類なら None
    fn spki(&self) -> Option<Vec<u8>> {
        const ED25519: &[u8] = &[0x06, 3, 0x2B, 0x65, 0x70];
        const P256: &[u8] = &[0x06, 7, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 2, 1, 0x06, 8, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 3, 1, 7];
        const RSA: &[u8] = &[0x06, 9, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 1, 1, 0x05, 0];
        let [first, x, y] = self.parts;
        let (algorithm, key) = match (self.kind, self.algorithm, self.curve) {
            (1, -8, 6) if x.len() == 32 => (ED25519, x.to_vec()),
            (2, -7, 1) if x.len() == 32 && y.len() == 32 => (P256, [&[4], x, y].concat()),
            (3, -257, _) if !first.is_empty() && !x.is_empty() => (RSA, der(0x30, &[unsigned(first), unsigned(x)].concat())),
            _ => return None,
        };
        Some(der(0x30, &[der(0x30, algorithm), der(3, &[&[0], &key[..]].concat())].concat()))
    }
}

fn der(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = alloc::vec![tag];
    match data.len() {
        length @ 0..=127 => out.push(length as u8),
        length @ 128..=255 => out.extend([0x81, length as u8]),
        length => out.extend([0x82, (length >> 8) as u8, length as u8]),
    }
    out.extend(data);
    out
}

fn unsigned(number: &[u8]) -> Vec<u8> {
    let number = &number[number.iter().take_while(|&&byte| byte == 0).count().min(number.len() - 1)..];
    if number[0] & 0x80 != 0 { der(2, &[&[0], number].concat()) } else { der(2, number) }
}

const AAGUID: usize = 37; // ハッシュ・フラグ・回数のあと
const ID: usize = AAGUID + 16 + 2;

/// 作った資格情報の番号と、公開鍵
fn attested(data: &[u8]) -> Option<(&[u8], Key<'_>)> {
    let length = u16::from_be_bytes(data.get(ID - 2..ID)?.try_into().ok()?) as usize;
    let (id, key) = data[ID..].split_at_checked(length)?;
    Some((id, Key::read(key)?))
}

/// attestation object。attested でなければ、認証器の種類を明かす証明を外す
fn attestation(format: &str, data: &[u8], statement: &[u8], attested: bool) -> Vec<u8> {
    // 自分の鍵で署名しただけの証明は、外さなくてよい
    let own = || format == "packed" && data[AAGUID..ID - 2].iter().all(|&byte| byte == 0) && !statement.windows(4).any(|name| name == b"\x63x5c");
    let (format, statement) = if attested || own() { (format, statement) } else { ("none", &[0xA0][..]) };
    [&[0xA3], &cbor(3, b"fmt")[..], &cbor(3, format.as_bytes()), &cbor(3, b"attStmt"), statement, &cbor(3, b"authData"), &cbor(2, data)].concat()
}

/// CBOR のバイト列（2）か文字列（3）
fn cbor(kind: u8, body: &[u8]) -> Vec<u8> {
    let (first, length) = (kind << 5, body.len());
    let mut out = match length {
        0..=23 => alloc::vec![first | length as u8],
        24..=255 => alloc::vec![first | 24, length as u8],
        _ => alloc::vec![first | 25, (length >> 8) as u8, length as u8],
    };
    out.extend(body);
    out
}

// ---- 答え ----

/// 頼んだ要求が終わった。中止したか、知らない id なら何もしない
pub fn finished(vm: &mut Vm, id: u32, result: Result<Answer, Refusal>) {
    vm.note_stack();
    let state = &mut page(vm).credentials;
    let Some(hook) = state.hook else { return };
    let Some(waiting) = state.waiting.take_if(|waiting| waiting.id == id) else { return };
    let base = vm.roots.len();
    let parts = result.and_then(|answer| parts(vm, &waiting, answer).ok_or(Refusal::Declined));
    vm.roots.truncate(base);
    let mut args = alloc::vec![Value::smi(id as i32), Value::NULL];
    match parts {
        Ok(parts) => args.extend(parts),
        Err(refusal) => args[1] = vm.new_str(match refusal {
            Refusal::Excluded => "InvalidStateError",
            Refusal::Unsupported => "NotSupportedError",
            Refusal::Declined => "NotAllowedError",
        }),
    }
    vm.roots.extend(&args);
    crate::window::call_callback(vm, hook, &args);
    vm.roots.truncate(base);
}

/// JS に渡す値。正しくない答えなら None
fn parts(vm: &mut Vm, waiting: &Waiting, answer: Answer) -> Option<Vec<Value>> {
    let bytes = |vm: &mut Vm, data: &[u8]| {
        let value = new_u8(vm, data).ok()?;
        vm.roots.push(value);
        Some(value)
    };
    let client_data = bytes(vm, &waiting.client_data)?;
    Some(match answer {
        Answer::Created { format, authenticator_data: data, statement } => {
            let (id, key) = attested(&data)?;
            let object = attestation(&format, &data, &statement, waiting.attested);
            let spki = match key.spki() {
                Some(spki) => bytes(vm, &spki)?,
                None => Value::NULL,
            };
            alloc::vec![client_data, bytes(vm, id)?, bytes(vm, &data)?, bytes(vm, &object)?, spki, Value::smi(key.algorithm as i32)]
        }
        Answer::Used { credential, authenticator_data, signature, user } => {
            let user = match user {
                Some(user) => bytes(vm, &user)?,
                None => Value::NULL,
            };
            alloc::vec![client_data, bytes(vm, &credential)?, bytes(vm, &authenticator_data)?, bytes(vm, &signature)?, user]
        }
    })
}

// ---- JS から ----

fn set_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).credentials.hook = Some(f);
    Ok(Value::UNDEFINED)
}

fn has(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(page(vm).embedder.has_credentials()))
}

fn abort(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    if page(vm).credentials.waiting.take_if(|waiting| waiting.id == id).is_some() {
        page(vm).embedder.credential_abort(id);
    }
    Ok(Value::UNDEFINED)
}

// 組み込みをページが差し替えると、js/credentials.js からも思わぬ値が届く。型を確かめ、途中で JS を動かさずに読む

fn wrong(vm: &mut Vm) -> Value {
    vm.type_error("The provided value is not of the expected type.")
}

fn text(vm: &mut Vm, value: Value) -> R<String> {
    if vm.is_string(value) { Ok(vm.to_rust(value)) } else { Err(wrong(vm)) }
}

fn number(vm: &mut Vm, value: Value) -> R<f64> {
    if vm.is_number(value) { Ok(vm.num(value)) } else { Err(wrong(vm)) }
}

fn bytes(vm: &mut Vm, value: Value) -> R<Vec<u8>> {
    match bytes_of(vm, value) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => Err(wrong(vm)),
    }
}

fn list<T>(vm: &mut Vm, value: Value, read: fn(&mut Vm, Value) -> R<T>) -> R<Vec<T>> {
    if !vm.is_array(value) || vm.elem_dict(value) {
        return Err(wrong(vm));
    }
    let elements = vm.elems(value);
    if vm.array_length(value) > if elements.0 == 0 { 0 } else { vm.array_len(elements) } {
        return Err(wrong(vm));
    }
    vm.array_values(value).into_iter().map(|item| read(vm, item)).collect()
}

/// N.credentialStart(id, RP ID, challenge, 本人の確認, 番号の配列[, RP の名前, 利用者の番号, 利用者の名前, 見せる名前, 署名の種類の配列, 名前なしで使えるか, 証明を渡すか])
fn start(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = number(vm, arg(args, 0))? as u32;
    let create = args.len() > 5;
    let origin = security::origin(vm);
    let (name, feature) = if create { ("create", Feature::CredentialsCreate) } else { ("get", Feature::CredentialsGet) };
    let refused = |vm: &mut Vm, kind: &str, why: &str| Err(dom_error(vm, &format!("Failed to execute '{name}' on 'CredentialsContainer': {why}"), kind));
    if origin == "null" {
        return refused(vm, "NotAllowedError", "The origin of the document is opaque.");
    }
    if !security::context(vm).permissions.allows(feature) {
        return refused(vm, "NotAllowedError", &format!("The 'publickey-credentials-{name}' feature is not enabled in this document."));
    }
    // 途中の iframe が安全でも、外側が書き換えられるなら使わせない（[SecureContext]）
    let safe = |origin: &str| Url::parse(origin, None).is_some_and(|url| security::trustworthy(&url));
    if !safe(&origin) || !page(vm).frames.outer().iter().all(|outer| safe(outer)) {
        return refused(vm, "NotAllowedError", "The document is not in a secure context.");
    }
    if page(vm).credentials.waiting.is_some() {
        return refused(vm, "NotAllowedError", "A request is already pending.");
    }
    let activated = crate::input::active(vm);
    let top = page(vm).frames.other_origin(&origin).map(String::from);
    if create && top.is_some() && !crate::input::consume(vm) {
        return refused(vm, "NotAllowedError", "A user activation is required to create a credential in a cross-origin iframe.");
    }
    let host = Url::parse(&origin, None).and_then(|url| url.host).filter(|host| domain(host));
    let Some(host) = host else { return refused(vm, "SecurityError", "This is an invalid domain.") };
    let rp_id = match arg(args, 1) {
        Value::UNDEFINED => host,
        given => {
            let given = text(vm, given)?;
            match domain_to_ascii(&given).filter(|wanted| covers(wanted, &host, |wanted| page(vm).embedder.public_suffix(wanted))) {
                Some(wanted) => wanted,
                None => return refused(vm, "SecurityError", "The relying party ID is not a registrable domain suffix of, nor equal to the current domain."),
            }
        }
    };
    let client_data = client_data(create, &bytes(vm, arg(args, 2))?, &origin, top.as_deref()).into_bytes();
    let request = Request {
        origin,
        rp_id,
        client_data_hash: Sha256::digest(&client_data).into(),
        verification: match number(vm, arg(args, 3))? as u32 {
            0 => Verification::Discouraged,
            1 => Verification::Preferred,
            _ => Verification::Required,
        },
        credentials: list(vm, arg(args, 4), bytes)?,
        create: if create {
            Some(Create {
                rp_name: text(vm, arg(args, 5))?,
                user_id: bytes(vm, arg(args, 6))?,
                user_name: text(vm, arg(args, 7))?,
                user_display_name: text(vm, arg(args, 8))?,
                algorithms: list(vm, arg(args, 9), number)?.into_iter().map(|n| n as i32).collect(),
                discoverable: vm.to_boolean(arg(args, 10)),
            })
        } else {
            None
        },
        activated,
    };
    page(vm).credentials.waiting = Some(Waiting { id, client_data, attested: arg(args, 11) == Value::TRUE });
    page(vm).embedder.credential_start(id, request);
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "setCredentialHook", 1, set_hook);
    builtins::method(vm, n, "hasCredentials", 0, has);
    builtins::method(vm, n, "credentialStart", 5, start);
    builtins::method(vm, n, "credentialAbort", 1, abort);
}
