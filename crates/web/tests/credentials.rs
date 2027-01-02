//! navigator.credentials と Web Authentication
use std::cell::RefCell;
use std::rc::Rc;
use web::credentials::{Answer, Refusal, Request, Verification, finished};

#[derive(Default)]
struct Seen {
    log: Vec<String>,
    started: Vec<(u32, Request)>,
    aborted: Vec<u32>,
}
struct Host {
    seen: Rc<RefCell<Seen>>,
    now: Rc<RefCell<f64>>,
    supported: bool,
}
impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.seen.borrow_mut().log.push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        *self.now.borrow()
    }
    fn has_credentials(&mut self) -> bool {
        self.supported
    }
    fn public_suffix(&mut self, domain: &str) -> bool {
        matches!(domain, "test" | "pages.test") || domain.strip_suffix(".wild.test").is_some_and(|below| !below.contains('.'))
    }
    fn credential_start(&mut self, id: u32, request: Request) {
        self.seen.borrow_mut().started.push((id, request));
    }
    fn credential_abort(&mut self, id: u32) {
        self.seen.borrow_mut().aborted.push(id);
    }
}

struct Run {
    seen: Rc<RefCell<Seen>>,
    now: Rc<RefCell<f64>>,
    _page: Box<web::Page>,
    vm: Box<i3engine_js::Vm>,
}

const SETUP: &str = "
    const bytes = (...list) => new Uint8Array(list), show = (...list) => console.log(...list);
    const ask = (name, options) => navigator.credentials[name](options).then((c) => { globalThis.got = c; show(c && JSON.stringify(c)); }, (e) => show(e && e.name || e));
    const use = (publicKey, rest) => ask('get', { publicKey: { challenge: bytes(251, 255, 1), ...publicKey }, ...rest });
    const make = (publicKey, rest) => ask('create', { publicKey: { rp: { name: 'RP' }, user: { id: bytes(7), name: 'n', displayName: 'd' }, challenge: bytes(1), pubKeyCredParams: [], ...publicKey }, ...rest });
";

impl Run {
    fn new(url: &str, supported: bool) -> Run {
        Run::within(url, supported, &[], web::security::Context::default())
    }
    fn within(url: &str, supported: bool, outer: &[&str], context: web::security::Context) -> Run {
        let (seen, now) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(0.0)));
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let page = web::Page::new(&mut vm, engine::parse(b"<body>"), Box::new(Host { seen: seen.clone(), now: now.clone(), supported }));
        web::Page::set_security(&mut vm, context);
        web::Page::set_url(&mut vm, url);
        if !outer.is_empty() {
            web::frames::set_parent(&mut vm, "", "", &outer.iter().map(|origin| origin.to_string()).collect::<Vec<_>>());
        }
        let mut run = Run { seen, now, _page: page, vm };
        run.js(SETUP);
        run
    }
    /// 動かして、書き出したものを返す
    fn js(&mut self, code: &str) -> String {
        web::Page::run_script(&mut self.vm, code, "t");
        web::Page::run_timers(&mut self.vm);
        self.take()
    }
    fn take(&mut self) -> String {
        self.seen.borrow_mut().log.drain(..).collect::<Vec<_>>().join(" ")
    }
    fn started(&mut self) -> Option<(u32, Request)> {
        self.seen.borrow_mut().started.pop()
    }
    fn answer(&mut self, result: Result<Answer, Refusal>) -> String {
        let (id, _) = self.started().unwrap();
        finished(&mut self.vm, id, result);
        web::Page::run_timers(&mut self.vm);
        self.take()
    }
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn credentials() {
    exposure();
    creation();
    algorithms();
    request();
    refusals();
    arguments();
    rp_ids();
    frames();
    replaced();
}

fn exposure() {
    for (url, supported, want) in [
        ("https://a.test/", true, "true function function"),
        ("http://localhost/", true, "true function function"),
        ("http://a.test/", true, "false undefined undefined"),
        ("https://a.test/", false, "false undefined undefined"),
    ] {
        assert_eq!(Run::new(url, supported).js("show('credentials' in navigator, typeof PublicKeyCredential, typeof Credential)"), want, "{url}");
    }
    let mut run = Run::new("https://a.test/", true);
    assert_eq!(run.js("Promise.all([PublicKeyCredential.isConditionalMediationAvailable(), PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable(), navigator.credentials.preventSilentAccess()]).then((all) => show(String(all)))"), "false,false,");
    assert_eq!(run.js("try { new PublicKeyCredential() } catch (e) { show(e.name) }"), "TypeError");
}

/// 番号が [9, 8]、公開鍵が key の、作ったときの認証器のデータ
fn authenticator_data(aaguid: u8, key: &[u8]) -> Vec<u8> {
    [&[0x11; 32][..], &[0x45, 0, 0, 0, 0], &[aaguid; 16], &[0, 2, 9, 8], key].concat()
}

fn p256() -> Vec<u8> {
    [&[0xA5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 32][..], &[2; 32], &[0x22, 0x58, 32], &[3; 32]].concat()
}

fn creation() {
    let mut run = Run::new("https://www.a.test/", true);
    let created = |format: &str, aaguid, statement: &[u8]| Ok(Answer::Created { format: format.into(), authenticator_data: authenticator_data(aaguid, &p256()), statement: statement.to_vec() });
    run.js("make({ rp: { id: 'A.test', name: 'RP' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }, { type: 'other', alg: -8 }], excludeCredentials: [{ type: 'public-key', id: bytes(5) }, { type: 'x', id: bytes(6) }], authenticatorSelection: { residentKey: 'required', userVerification: 'required' }, extensions: { credProps: true } })");
    let (id, request) = run.started().unwrap();
    let create = request.create.as_ref().unwrap();
    assert_eq!((request.origin.as_str(), request.rp_id.as_str(), request.verification, &request.credentials), ("https://www.a.test", "a.test", Verification::Required, &vec![vec![5]]));
    assert_eq!((create.rp_name.as_str(), &create.user_id[..], create.user_name.as_str(), create.user_display_name.as_str(), &create.algorithms[..], create.discoverable), ("RP", &[7][..], "n", "d", &[-7][..], true));
    run.seen.borrow_mut().started.push((id, request));
    let json = run.answer(created("packed", 1, &[0xA1, 0x63, b's', b'i', b'g', 0x41, 1]));
    assert!(json.starts_with(r#"{"id":"CQg","rawId":"CQg","response":{"clientDataJSON":""#), "{json}");
    assert!(json.contains(r#""transports":["hybrid","internal"],"publicKey":""#) && json.contains(r#""publicKeyAlgorithm":-7,"attestationObject":""#), "{json}");
    assert!(json.ends_with(r#""authenticatorAttachment":"cross-platform","clientExtensionResults":{"credProps":{"rk":true}},"type":"public-key"}"#), "{json}");
    assert_eq!(run.js("show(new TextDecoder().decode(got.response.clientDataJSON))"), r#"{"type":"webauthn.create","challenge":"AQ","origin":"https://www.a.test","crossOrigin":false}"#);
    // 公開鍵は、そのまま WebCrypto などに渡せる形
    let spki: String = [&[0x30, 0x59, 0x30, 0x13, 6, 7, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 2, 1, 6, 8, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 3, 1, 7, 3, 0x42, 0, 4][..], &[2; 32], &[3; 32]].concat().iter().map(|b| format!("{b:02x}")).collect();
    let hex = "const hex = (b) => [...new Uint8Array(b)].map((n) => n.toString(16).padStart(2, '0')).join('');";
    assert_eq!(run.js(&format!("{hex} show(hex(got.response.getPublicKey()), got.response.getPublicKeyAlgorithm(), got.response.getAuthenticatorData().byteLength, got.rawId === got.rawId, String(got), got instanceof Credential)")), format!("{spki} -7 134 true [object PublicKeyCredential] true"));

    // 証明は、頼まれたときだけそのまま渡す（自分の鍵で署名しただけのものは、いつも渡す）
    let statement = [0xA1, 0x63, b's', b'i', b'g', 0x41, 1];
    let object = |format: &str, statement: &[u8], aaguid| {
        let data = authenticator_data(aaguid, &p256());
        let all = [&[0xA3, 0x63][..], b"fmt", &[0x60 | format.len() as u8], format.as_bytes(), &[0x67], b"attStmt", statement, &[0x68], b"authData", &[0x58, data.len() as u8], &data].concat();
        all.iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    for (attestation, aaguid, want) in [("none", 1, object("none", &[0xA0], 1)), ("direct", 1, object("packed", &statement, 1)), ("none", 0, object("packed", &statement, 0)), ("unknown", 1, object("none", &[0xA0], 1))] {
        run.js(&format!("make({{ attestation: '{attestation}' }})"));
        run.answer(created("packed", aaguid, &statement));
        assert_eq!(run.js("show(hex(got.response.attestationObject))"), want, "{attestation} {aaguid}");
    }
}

// openssl で作った 512 bit の鍵
const MODULUS: &str = "ba3e79e064d49fd7177d28fa85c6277722d84c07ba4e5bcffa906c8fa65da3aaa592a1f21d0d19bd7cd2ca21444b747c7e119197778f681fd9e9b5af0a436c2d";
const SPKI: &str = "305c300d06092a864886f70d0101010500034b003048024100ba3e79e064d49fd7177d28fa85c6277722d84c07ba4e5bcffa906c8fa65da3aaa592a1f21d0d19bd7cd2ca21444b747c7e119197778f681fd9e9b5af0a436c2d0203010001";

fn algorithms() {
    let mut run = Run::new("https://a.test/", true);
    run.js("const hex = (b) => b && [...new Uint8Array(b)].map((n) => n.toString(16).padStart(2, '0')).join('')");
    let unhex = |text: &str| (0..text.len() / 2).map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>();
    let rsa = [&[0xA4, 1, 3, 3, 0x39, 1, 0, 0x20, 0x58, 64][..], &unhex(MODULUS), &[0x21, 0x43, 1, 0, 1]].concat();
    let ed25519 = [&[0xA4, 1, 1, 3, 0x27, 0x20, 6, 0x21, 0x58, 32][..], &[2; 32]].concat();
    let unknown = [&[0xA4, 1, 1, 3, 0x38, 0x2E, 0x20, 8, 0x21, 0x41][..], &[2]].concat();
    for (key, want) in [(rsa, format!("-257 {SPKI}")), (ed25519, format!("-8 302a300506032b6570032100{}", "02".repeat(32))), (unknown, "-47 null".into())] {
        run.js("make({})");
        assert_eq!(run.started().map(|(id, request)| (request.create.as_ref().unwrap().algorithms.clone(), run.seen.borrow_mut().started.push((id, request)))).unwrap().0, [-7, -257]);
        run.answer(Ok(Answer::Created { format: "none".into(), authenticator_data: authenticator_data(0, &key), statement: vec![0xA0] }));
        assert_eq!(run.js("show(got.response.getPublicKeyAlgorithm(), hex(got.response.getPublicKey()))"), want);
    }
    // 読めない答えは、渡さない
    for data in [vec![], authenticator_data(0, &[]), authenticator_data(0, &[0xA1, 1])] {
        run.js("make({})");
        assert_eq!(run.answer(Ok(Answer::Created { format: "none".into(), authenticator_data: data, statement: vec![0xA0] })), "NotAllowedError");
    }
}

fn request() {
    let mut run = Run::new("https://a.test:8443/", true);
    for (user, handle) in [(Some(vec![7]), r#","userHandle":"Bw""#), (None, "")] {
        run.js("use({ allowCredentials: [{ type: 'public-key', id: bytes(9, 8) }] })");
        let (id, request) = run.started().unwrap();
        assert_eq!((request.rp_id.as_str(), request.verification, &request.credentials, request.create.is_none()), ("a.test", Verification::Preferred, &vec![vec![9, 8]], true));
        run.seen.borrow_mut().started.push((id, request));
        let json = run.answer(Ok(Answer::Used { credential: vec![9, 8], authenticator_data: vec![1], signature: vec![2], user }));
        assert!(json.ends_with(&format!(r#""authenticatorData":"AQ","signature":"Ag"{handle}}},"authenticatorAttachment":"cross-platform","clientExtensionResults":{{}},"type":"public-key"}}"#)), "{json}");
    }
    assert_eq!(run.js("show(new TextDecoder().decode(got.response.clientDataJSON), got.response.userHandle)"), r#"{"type":"webauthn.get","challenge":"-_8B","origin":"https://a.test:8443","crossOrigin":false} null"#);
    assert_eq!(run.js("use({}, { mediation: 'silent' })"), "null");
    assert!(run.started().is_none());
}

fn refusals() {
    let mut run = Run::new("https://a.test/", true);
    for (refusal, want) in [(Refusal::Excluded, "InvalidStateError"), (Refusal::Unsupported, "NotSupportedError"), (Refusal::Declined, "NotAllowedError")] {
        run.js("make({})");
        assert_eq!(run.answer(Err(refusal)), want);
    }
    // 1 度に 1 つだけ。中止した後は、また頼める
    assert_eq!(run.js("const stop = new AbortController(); use({}, { signal: stop.signal }); use({})"), "NotAllowedError");
    let (id, _) = run.started().unwrap();
    assert_eq!(run.js("stop.abort('why')"), "why");
    assert_eq!(run.seen.borrow().aborted, [id]);
    finished(&mut run.vm, id, Err(Refusal::Excluded));
    assert_eq!(run.take(), "");
    assert_eq!(run.js("const empty = new AbortController(); use({}, { signal: empty.signal }); empty.abort(null)"), "null");
    assert!(run.started().is_some());
    assert_eq!(run.js("use({}, { signal: stop.signal })"), "why");
    assert!(run.started().is_none());
    // 利用者の操作のすぐあとかどうかを、アプリに伝える
    for (wait, activated) in [(0.0, true), (6000.0, false)] {
        web::input::activate(&mut run.vm);
        *run.now.borrow_mut() += wait;
        run.js("use({})");
        let (id, request) = run.started().unwrap();
        assert_eq!(request.activated, activated);
        finished(&mut run.vm, id, Err(Refusal::Declined));
        run.take();
    }
    *run.now.borrow_mut() = 0.0;
    // 短すぎる時間は、5 分まで延ばす
    run.js("use({ timeout: 1 })");
    *run.now.borrow_mut() = 299_000.0;
    assert_eq!(run.js(""), "");
    *run.now.borrow_mut() = 300_001.0;
    assert_eq!(run.js(""), "NotAllowedError");
    assert_eq!(run.seen.borrow().aborted.len(), 3);
}

fn arguments() {
    let mut run = Run::new("https://a.test/", true);
    for (code, want) in [
        ("ask('create')", "NotSupportedError"),
        ("ask('get', {})", "NotSupportedError"),
        ("ask('get', { publicKey: 1 })", "TypeError"),
        ("ask('get', { publicKey: {} })", "TypeError"),
        ("use({ challenge: 'text' })", "TypeError"),
        ("use({}, { mediation: 'x' })", "TypeError"),
        ("use({}, { mediation: 'conditional' })", "TypeError"),
        ("use({}, { signal: {} })", "TypeError"),
        ("make({ rp: {} })", "TypeError"),
        ("make({ user: { id: bytes(), name: '', displayName: '' } })", "TypeError"),
        ("make({ user: { id: new Uint8Array(65), name: '', displayName: '' } })", "TypeError"),
        ("make({ pubKeyCredParams: [{ type: 'other', alg: -7 }] })", "NotSupportedError"),
        ("make({ authenticatorSelection: { authenticatorAttachment: 'platform' } })", "NotAllowedError"),
        ("use({ allowCredentials: [{ type: 'other', id: bytes(1) }] })", "NotAllowedError"),
        ("navigator.credentials.store({}).catch((e) => show(e.name))", "TypeError"),
        ("try { PublicKeyCredential.parseRequestOptionsFromJSON({ challenge: '+' }) } catch (e) { show(e.name) }", "EncodingError"),
        ("show(String(new Uint8Array(PublicKeyCredential.parseRequestOptionsFromJSON({ challenge: '-_8B' }).challenge)))", "251,255,1"),
    ] {
        assert_eq!(run.js(code), want, "{code}");
        assert!(run.started().is_none(), "{code}");
    }
}

fn rp_ids() {
    for (url, id, want) in [
        ("https://www.a.test/", "www.a.test", true),
        ("https://www.a.test/", "a.test", true),
        ("https://www.a.test/", "test", false),
        ("https://www.a.test/", "b.a.test", false),
        ("https://www.a.test/", "w.a.test", false),
        ("https://x.bar.wild.test/", "x.bar.wild.test", true),
        ("https://w.x.bar.wild.test/", "x.bar.wild.test", true),
        ("https://x.bar.wild.test/", "bar.wild.test", false),
        ("https://x.bar.wild.test/", "wild.test", false),
        ("https://www.a.test/", "", false),
        ("https://www.a.test/", "www.a.test:443", false),
        ("https://aa.test/", "a.test", false),
        ("https://me.pages.test/", "pages.test", false),
        ("https://me.pages.test/", "me.pages.test", true),
        ("http://localhost/", "localhost", true),
        ("https://127.0.0.1/", "127.0.0.1", false),
        ("https://[::1]/", "[::1]", false),
        ("https://10.1.2.3/", "2.3", false),
    ] {
        let mut run = Run::new(url, true);
        let out = run.js(&format!("use({{ rpId: '{id}' }})"));
        assert_eq!((out.as_str(), run.started().is_some()), if want { ("", true) } else { ("SecurityError", false) }, "{url} {id}");
    }
}

fn frames() {
    let permissions = |allow: &str| web::security::Context {
        permissions: web::permissions::Permissions::inherit(&web::permissions::Container { origin: "https://top.test".into(), allow: allow.into(), src: "https://a.test".into(), initial: true, ..Default::default() }, "https://a.test"),
        ..Default::default()
    };
    let run = |outer: &[&str], allow| Run::within("https://a.test/", true, outer, permissions(allow));
    // 別のサイトの iframe は、許されたときだけ
    assert_eq!(run(&["https://top.test"], "").js("use({})"), "NotAllowedError");
    let mut inner = run(&["https://top.test"], "publickey-credentials-get");
    assert_eq!(inner.js("use({})"), "");
    inner.answer(Ok(Answer::Used { credential: vec![9], authenticator_data: vec![1], signature: vec![2], user: None }));
    assert_eq!(inner.js("show(new TextDecoder().decode(got.response.clientDataJSON))"), r#"{"type":"webauthn.get","challenge":"-_8B","origin":"https://a.test","crossOrigin":true,"topOrigin":"https://top.test"}"#);
    // 作るには、利用者の操作も要る
    assert_eq!(inner.js("make({})"), "NotAllowedError");
    assert_eq!(run(&["https://top.test"], "publickey-credentials-create").js("make({})"), "NotAllowedError");
    // 外側のどこかが安全でなければ使えない
    for outer in [&["http://top.test"][..], &["https://b.test", "http://top.test"], &["null"]] {
        assert_eq!(run(outer, "publickey-credentials-get *").js("use({})"), "NotAllowedError", "{outer:?}");
    }
    // 出どころの引用符は、client data を壊さない
    let mut odd = run(&["https://a\"b.test"], "publickey-credentials-get");
    odd.js("use({})");
    odd.answer(Ok(Answer::Used { credential: vec![9], authenticator_data: vec![1], signature: vec![2], user: None }));
    assert_eq!(odd.js("show(JSON.parse(new TextDecoder().decode(got.response.clientDataJSON)).topOrigin)"), "https://a\"b.test");
    // 間に別のサイトがあるだけでも、そう伝える
    let mut nested = run(&["https://b.test", "https://a.test"], "publickey-credentials-get *");
    nested.js("use({})");
    nested.answer(Ok(Answer::Used { credential: vec![9], authenticator_data: vec![1], signature: vec![2], user: None }));
    assert!(nested.js("show(new TextDecoder().decode(got.response.clientDataJSON))").ends_with(r#""crossOrigin":true,"topOrigin":"https://a.test"}"#));
}

/// 組み込みをページが差し替えても、型の違う値を読まず、2 つ目の要求も始めない
fn replaced() {
    for code in [
        "globalThis.String = () => 7; make({})",
        "globalThis.String = () => ({}); use({ rpId: 'a.test' })",
        "Array.prototype.map = () => 7; use({})",
        "Array.prototype.map = () => [7, {}, 'x']; use({ allowCredentials: [{ type: 'public-key', id: bytes(1) }] })",
        "Array.prototype.map = () => { const list = []; list[1e6] = 1; return list; }; use({ allowCredentials: [{ type: 'public-key', id: bytes(1) }] })",
        "Array.prototype.map = () => [{ valueOf() { show('ran'); return 1; } }]; make({ pubKeyCredParams: [{ type: 'public-key', alg: -7 }] })",
    ] {
        let mut run = Run::new("https://a.test/", true);
        assert_eq!(run.js(code), "TypeError", "{code}");
        assert!(run.started().is_none(), "{code}");
    }
    let mut run = Run::new("https://a.test/", true);
    assert_eq!(run.js("globalThis.setTimeout = () => { throw 1; }; use({}); use({})"), "NotAllowedError");
    assert!(run.started().is_some() && run.started().is_none());
    // 本人の確認の値に、オブジェクトが初めから持つ名前を渡しても、ふつうの値になる
    let mut run = Run::new("https://a.test/", true);
    run.js("use({ userVerification: 'constructor' })");
    assert_eq!(run.started().unwrap().1.verification, Verification::Preferred);
}
