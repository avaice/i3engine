//! Date の Local が既定のタイムゾーンに従うこと（既定のタイムゾーンはプロセス全体で 1 つなので 1 つのテストで順に）
use i3engine_js::builtins::tz;
use i3engine_js::{Host, Vm};
use std::cell::RefCell;
use std::rc::Rc;

struct Capture(Rc<RefCell<String>>);
impl Host for Capture {
    fn uncaught(&mut self, m: &str) {
        self.0.borrow_mut().push_str(&format!("Uncaught {m}\n"));
    }
    fn console(&mut self, _level: u8, m: &str) {
        let mut s = self.0.borrow_mut();
        s.push_str(m);
        s.push('\n');
    }
}

fn run(src: &str) -> Vec<String> {
    let out = Rc::new(RefCell::new(String::new()));
    let mut vm = Vm::new(16 << 20);
    vm.host = Some(Box::new(Capture(out.clone())));
    if let Err(e) = vm.eval_script(src, "t.js") {
        out.borrow_mut().push_str(&format!("Uncaught {e}\n"));
    }
    let s = out.borrow().clone();
    s.lines().map(String::from).collect()
}

fn check(zone: &str, src: &str, want: &[&str]) {
    assert!(tz::set_default(zone), "{zone}");
    assert_eq!(run(src), want, "{zone}");
}

#[test]
fn local_time() {
    check("UTC", "console.log(new Date(2026,0,1,12).toISOString(), new Date(0).getTimezoneOffset(), new Date(0).toString())",
        &["2026-01-01T12:00:00.000Z 0 Thu Jan 01 1970 00:00:00 GMT+0000"]);

    check("Asia/Tokyo", r#"
const d = new Date(Date.UTC(2026, 0, 1, 0, 0, 0));
console.log(d.getHours(), d.getDate(), d.getUTCHours(), d.getTimezoneOffset());
console.log(d.toString());
console.log(d.toDateString(), '|', d.toTimeString());
console.log(d.toLocaleString(), '|', d.toLocaleDateString(), '|', d.toLocaleTimeString());
console.log(new Date(2026, 0, 1, 12).toISOString());
console.log(Date.parse('2026-01-01T09:00:00') === Date.UTC(2026, 0, 1), Date.parse('2026-01-01') === Date.UTC(2026, 0, 1));
console.log(Date.parse('2026-01-01T09:00:00+09:00') === Date.UTC(2026, 0, 1), Date.parse(d.toString()) === d.getTime());
console.log(Date.parse('Jan 1, 2026 09:00:00') === Date.UTC(2026, 0, 1));
console.log(new Date(Date.UTC(1950, 6, 1)).getTimezoneOffset(), new Date(Date.UTC(1960, 6, 1)).getTimezoneOffset());
const e = new Date(Date.UTC(2026, 0, 1, 20)); // 現地 1/2 05:00
e.setHours(0); console.log(e.toISOString());
e.setUTCHours(0); console.log(e.toISOString());
console.log(new Date(NaN).getHours(), new Date(NaN).getTimezoneOffset(), new Date(NaN).toString());
const n = new Date(NaN); n.setFullYear(2026); console.log(n.toISOString());
console.log(Temporal.Now.timeZoneId());
"#, &[
        "9 1 0 -540",
        "Thu Jan 01 2026 09:00:00 GMT+0900",
        "Thu Jan 01 2026 | 09:00:00 GMT+0900",
        "1/1/2026, 9:00:00 AM | 1/1/2026 | 9:00:00 AM",
        "2026-01-01T03:00:00.000Z",
        "true true",
        "true true",
        "true",
        "-600 -540",
        "2026-01-01T15:00:00.000Z",
        "2026-01-01T00:00:00.000Z",
        "NaN NaN Invalid Date",
        "2025-12-31T15:00:00.000Z",
        "Asia/Tokyo",
    ]);

    check("America/New_York", r#"
console.log(new Date(2026, 2, 8, 2, 30).toISOString(), new Date(2026, 2, 8, 2, 30).getHours());
console.log(new Date(2026, 10, 1, 1, 30).toISOString());
console.log(new Date(2026, 2, 8, 3, 0).toISOString(), new Date(2026, 10, 1, 2, 0).toISOString());
let d = new Date(2026, 2, 7, 12, 0);
d.setDate(8); console.log(d.toISOString());
d.setHours(2, 30); console.log(d.toISOString());
d = new Date(2026, 2, 1, 12); d.setMonth(3); console.log(d.toISOString());
d = new Date(2026, 10, 1, 0, 30); d.setHours(d.getHours() + 1); console.log(d.toISOString());
d = new Date('2026-07-01T12:00:00Z');
console.log(d.toString(), d.getTimezoneOffset());
console.log(d.toLocaleString());
console.log(new Date('2026-01-15T12:00:00Z').getTimezoneOffset(), new Date(Date.UTC(1960, 6, 1)).getTimezoneOffset());
console.log(new Date(Date.UTC(1960, 0, 1)).getTimezoneOffset(), new Date(Date.UTC(1900, 0, 1)).getTimezoneOffset());
console.log(new Date(1900, 0, 1).toISOString(), new Date(1960, 6, 1).toISOString());
console.log(Date.parse('2026-03-08T02:30:00') === Date.UTC(2026, 2, 8, 7, 30));
console.log(Temporal.Now.timeZoneId(), Temporal.Now.zonedDateTimeISO().timeZoneId);
"#, &[
        "2026-03-08T07:30:00.000Z 3",
        "2026-11-01T05:30:00.000Z",
        "2026-03-08T07:00:00.000Z 2026-11-01T07:00:00.000Z",
        "2026-03-08T16:00:00.000Z",
        "2026-03-08T07:30:00.000Z",
        "2026-04-01T16:00:00.000Z",
        "2026-11-01T05:30:00.000Z",
        "Wed Jul 01 2026 08:00:00 GMT-0400 240",
        "7/1/2026, 8:00:00 AM",
        "300 240",
        "300 300",
        "1900-01-01T05:00:00.000Z 1960-07-01T04:00:00.000Z",
        "true",
        "America/New_York America/New_York",
    ]);

    check("asia/calcutta", "console.log(new Date(0).getTimezoneOffset(), new Date(0).toString(), Temporal.Now.timeZoneId())",
        &["-330 Thu Jan 01 1970 05:30:00 GMT+0530 Asia/Kolkata"]);

    // 不正な識別子は変えない
    assert!(!tz::set_default("Mars/Olympus"));
    assert_eq!(tz::default_id(), "Asia/Kolkata");
    assert_eq!(tz::rule(tz::default_zone()), "IST-5:30");
    assert!(tz::set_default("America/New_York"));
    assert_eq!(tz::rule(tz::default_zone()), "EST5EDT,M3.2.0,M11.1.0");

    // 区間のキャッシュが offset_at と食い違わない
    for name in ["America/New_York", "Europe/London", "Australia/Lord_Howe", "Asia/Tokyo", "America/Sao_Paulo"] {
        assert!(tz::set_default(name));
        let z = tz::default_zone();
        let mut t = -2_500_000_000i64;
        while t < 4_200_000_000 {
            assert_eq!(tz::default_offset(t), tz::offset_at(z, t), "{name} {t}");
            t += 2 * 86400 + 7;
        }
        // 後ろ向きにも
        let mut t = 4_200_000_000i64;
        while t > -2_500_000_000 {
            assert_eq!(tz::default_offset(t), tz::offset_at(z, t), "{name} {t}");
            t -= 3 * 86400 + 11;
        }
    }
    assert!(tz::set_default("UTC"));
}
