// Web フォント（@font-face）とインストール済みフォント。名前から面を選び（CSS Fonts の font matching）、
// 字ごとに次の候補へ落ちる並び（font::Link）にする
use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use font::{Font, Fonts, Link, Missing, OutlineId, Slant, Style};
use layout::{FaceStyle, FontDisplay, FontFaceRule, FontSpec, FontSrc};

const MAX_FAMILIES: usize = 4000;
const MAX_TOUCHED: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// まだ使われていない
    Idle,
    /// src の番号の URL を読み込んでいる
    Loading(usize),
    Loaded(OutlineId),
    Failed,
}

struct Rule {
    rule: FontFaceRule,
    state: State,
    started: Option<u64>, // 読み込みを始めた時刻（ms）
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// 代わりのフォントで、字は見えない
    Block,
    /// 代わりのフォントで見せ、届いたら入れ替える
    Swap,
    /// あきらめた（あとで届いても、このページでは使わない）
    Failed,
}

// font-display の (block 期間, swap 期間)（ms）
fn periods(d: FontDisplay) -> (u64, u64) {
    match d {
        FontDisplay::Auto | FontDisplay::Block => (3000, u64::MAX),
        FontDisplay::Swap => (0, u64::MAX),
        FontDisplay::Fallback => (100, 3000),
        FontDisplay::Optional => (100, 0),
    }
}

struct Installed {
    outline: OutlineId,
    families: Vec<String>,
    names: Vec<String>,
    weight: (u16, u16),
    italic: bool,
}

#[derive(Default)]
pub(crate) struct WebFonts {
    variations: Vec<Vec<(u32, i32)>>, // FontSpec::vary - 1 → 軸の指定
    families: Vec<Vec<String>>, // FontSpec::family - 1 → 名前（小文字）の並び
    installed: Vec<Installed>,
    rules: Vec<Rule>,
    scripts: Vec<FontFaceRule>,                // スクリプトが足した面（set_rules で残す）
    fetched: Vec<(String, Option<OutlineId>)>, // 読み終えた URL（読めなかったものは None）
    wanted: Vec<String>,                       // 読み込みを頼んだ URL
    touched: BTreeSet<(u16, u16, bool, u32)>,  // もう調べた (family, weight, italic, 字)
    now: u64,                                  // 今の時刻（ms）。set_time で進める
}

// 読めない形式の format() は、読み込まずに次の src へ進む
fn supported(format: &Option<String>) -> bool {
    match format.as_deref() {
        None => true,
        Some(f) => matches!(f, "truetype" | "opentype" | "woff" | "woff2" | "collection" | "truetype-variations" | "opentype-variations"),
    }
}

impl WebFonts {
    pub(crate) fn family(&mut self, names: &[&str]) -> u16 {
        let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
        if let Some(i) = self.families.iter().position(|f| *f == lower) {
            return i as u16 + 1;
        }
        if self.families.len() >= MAX_FAMILIES {
            return 0;
        }
        self.families.push(lower);
        self.families.len() as u16
    }

    pub(crate) fn variation(&mut self, axes: &[(u32, i32)]) -> u16 {
        if let Some(i) = self.variations.iter().position(|v| v == axes) {
            return i as u16 + 1;
        }
        if self.variations.len() >= MAX_FAMILIES {
            return 0;
        }
        self.variations.push(axes.to_vec());
        self.variations.len() as u16
    }

    pub(crate) fn install(&mut self, fonts: &mut Fonts, data: &[u8]) -> bool {
        let Ok(id) = fonts.add_outline(data) else { return false };
        let Some(info) = fonts.outline_info(id) else { return false };
        self.installed.push(Installed {
            outline: id,
            families: info.families.to_vec(),
            names: info.names.to_vec(),
            weight: info.weights.unwrap_or((info.weight, info.weight)),
            italic: info.italic,
        });
        self.touched.clear();
        true
    }

    /// @font-face の規則を置き換える（URL は解決済みのもの）。同じ規則の読み込み状態は残す
    pub(crate) fn set_rules(&mut self, rules: Vec<FontFaceRule>) {
        let mut old = core::mem::take(&mut self.rules);
        for rule in rules.into_iter().chain(self.scripts.iter().cloned()) {
            let (state, started) = match old.iter().position(|o| o.rule == rule) {
                Some(i) => {
                    let o = old.swap_remove(i);
                    (o.state, o.started)
                }
                None => (State::Idle, None),
            };
            self.rules.push(Rule { rule, state, started });
        }
        self.touched.clear();
    }

    /// 規則と、読み込んだ Web フォントを捨てる（インストール済みのものは残す）
    pub(crate) fn forget(&mut self, fonts: &mut Fonts) {
        self.rules.clear();
        self.scripts.clear();
        self.wanted.clear();
        self.touched.clear();
        for (_, outline) in self.fetched.drain(..) {
            if let Some(o) = outline {
                fonts.release_outline(o);
            }
        }
    }

    /// スクリプトが作った面。url（rule の src の url）の中身は data
    pub(crate) fn add_script(&mut self, fonts: &mut Fonts, rule: FontFaceRule, url: &str, data: &[u8]) -> bool {
        if self.scripts.len() >= MAX_FAMILIES {
            return false;
        }
        let outline = fonts.add_outline(data).ok();
        self.fetched.retain(|f| f.0 != url);
        self.fetched.push((url.into(), outline));
        if outline.is_none() {
            return false;
        }
        self.scripts.push(rule.clone());
        self.rules.push(Rule { rule, state: State::Idle, started: None });
        self.touched.clear();
        true
    }

    pub(crate) fn remove_script(&mut self, url: &str) {
        let same = |r: &FontFaceRule| matches!(r.src.first(), Some(FontSrc::Url { url: u, .. }) if u == url);
        self.scripts.retain(|r| !same(r));
        self.rules.retain(|r| !same(&r.rule));
        self.touched.clear();
    }

    /// family の面の読み込み状態。0 なし、1 読み込み中（か、まだ）、2 読めた、3 だめだった。force なら、まだのものを読み始める
    pub(crate) fn family_state(&mut self, fonts: &Fonts, family: &str, force: bool) -> (u8, bool) {
        let mut any = false;
        let mut changed = false;
        for i in 0..self.rules.len() {
            if self.rules[i].rule.family != family {
                continue;
            }
            any = true;
            if force && self.rules[i].state == State::Idle {
                self.advance(fonts, i, 0);
                changed = true;
            }
        }
        if !any {
            return (0, false);
        }
        let states = || self.rules.iter().filter(|r| r.rule.family == family).map(|r| r.state);
        let state = if states().any(|s| matches!(s, State::Idle | State::Loading(_))) {
            1
        } else if states().any(|s| matches!(s, State::Loaded(_))) {
            2
        } else {
            3
        };
        if changed {
            self.touched.clear();
        }
        (state, changed)
    }

    pub(crate) fn take_wanted(&mut self) -> Vec<String> {
        core::mem::take(&mut self.wanted)
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.rules.iter().any(|r| matches!(r.state, State::Loading(_)))
    }

    fn phase(&self, i: usize, now: u64) -> Phase {
        let r = &self.rules[i];
        let (block, swap) = periods(r.rule.display);
        let t = now.saturating_sub(r.started.unwrap_or(now));
        if t < block {
            Phase::Block
        } else if t - block < swap {
            Phase::Swap
        } else {
            Phase::Failed
        }
    }

    /// 時刻（ms）を進める。読み込み中の面の期間が変わって、並べ直しが要るなら true
    pub(crate) fn set_time(&mut self, now: u64) -> bool {
        let before = self.now;
        self.now = now.max(before);
        let changed = (0..self.rules.len())
            .any(|i| matches!(self.rules[i].state, State::Loading(_)) && self.phase(i, before) != self.phase(i, self.now));
        if changed {
            self.touched.clear();
        }
        changed
    }

    /// 次に期間が変わる時刻（ms）
    pub(crate) fn deadline(&self) -> Option<u64> {
        let mut next: Option<u64> = None;
        for r in &self.rules {
            let (State::Loading(_), Some(start)) = (r.state, r.started) else { continue };
            let (block, swap) = periods(r.rule.display);
            for edge in [start.saturating_add(block), start.saturating_add(block).saturating_add(swap)] {
                if edge > self.now && edge != u64::MAX {
                    next = Some(next.map_or(edge, |n| n.min(edge)));
                }
            }
        }
        next
    }

    // src を前から試して、読み込み中か、読めたか、全部だめかにする
    fn advance(&mut self, fonts: &Fonts, index: usize, from: usize) {
        let _ = fonts;
        let n = self.rules[index].rule.src.len();
        let mut i = from;
        while i < n {
            match self.rules[index].rule.src[i].clone() {
                FontSrc::Local(name) => {
                    if let Some(f) = self.installed.iter().find(|f| f.names.iter().any(|n| *n == name)) {
                        self.rules[index].state = State::Loaded(f.outline);
                        return;
                    }
                }
                FontSrc::Url { url, format } => {
                    if supported(&format) {
                        match self.fetched.iter().find(|f| f.0 == url) {
                            Some((_, Some(o))) => {
                                self.rules[index].state = State::Loaded(*o);
                                return;
                            }
                            Some((_, None)) => {}
                            None => {
                                self.rules[index].state = State::Loading(i);
                                self.rules[index].started.get_or_insert(self.now);
                                if !self.wanted.contains(&url) {
                                    self.wanted.push(url);
                                }
                                return;
                            }
                        }
                    }
                }
            }
            i += 1;
        }
        self.rules[index].state = State::Failed;
    }

    /// url の中身が届いた（読めなかったら None）。状態が変わったら true
    pub(crate) fn loaded(&mut self, fonts: &mut Fonts, url: &str, data: Option<&[u8]>) -> bool {
        let outline = data.and_then(|d| fonts.add_outline(d).ok());
        self.fetched.push((url.into(), outline));
        self.wanted.retain(|w| w != url);
        let mut changed = false;
        for i in 0..self.rules.len() {
            let State::Loading(at) = self.rules[i].state else { continue };
            if !matches!(&self.rules[i].rule.src[at], FontSrc::Url { url: u, .. } if u == url) {
                continue;
            }
            match outline {
                // swap 期間を過ぎてから届いたものは、このページでは使わない
                Some(_) if self.phase(i, self.now) == Phase::Failed => self.rules[i].state = State::Failed,
                Some(o) => self.rules[i].state = State::Loaded(o),
                None => self.advance(fonts, i, at + 1),
            }
            changed = true;
        }
        if changed {
            self.touched.clear();
        }
        changed
    }

    // 規則の太さの範囲。auto は、読めた可変フォントならその範囲、ほかは 400
    fn weight(&self, fonts: &Fonts, i: usize) -> (u16, u16) {
        match (self.rules[i].rule.weight, self.rules[i].state) {
            ((0, 0), State::Loaded(o)) => fonts.outline_info(o).and_then(|o| o.weights).unwrap_or((400, 400)),
            ((0, 0), _) => (400, 400),
            (w, _) => w,
        }
    }

    // spec の family の面のうち、weight・style に一番合うものと同じ指定の規則（あとに書かれたものが先）
    fn members(&self, fonts: &Fonts, name: &str, weight: u16, italic: bool) -> Vec<usize> {
        let faces: Vec<usize> = (0..self.rules.len()).filter(|&i| self.rules[i].rule.family == name).collect();
        let best = best_face(&faces, italic, |i| self.rules[i].rule.style, |i| self.weight(fonts, i), weight);
        let Some(best) = best else { return Vec::new() };
        let key = (self.rules[best].rule.style, self.rules[best].rule.weight);
        let mut same: Vec<usize> =
            faces.into_iter().filter(|&i| (self.rules[i].rule.style, self.rules[i].rule.weight) == key).collect();
        same.reverse();
        same
    }

    fn installed_best(&self, name: &str, weight: u16, italic: bool) -> Option<usize> {
        let faces: Vec<usize> = (0..self.installed.len()).filter(|&i| self.installed[i].families.iter().any(|f| f == name)).collect();
        let style = |i: usize| if self.installed[i].italic { FaceStyle::Italic } else { FaceStyle::Normal };
        let w = |i: usize| self.installed[i].weight;
        best_face(&faces, italic, style, w, weight)
    }

    fn defined(&self, name: &str) -> bool {
        self.rules.iter().any(|r| r.rule.family == name)
    }

    /// spec の字 c が要る面を、まだ読んでいなければ読み込みを頼む。状態が変わったら true
    pub(crate) fn touch(&mut self, fonts: &Fonts, spec: FontSpec, c: char) -> bool {
        if spec.family == 0 || self.rules.is_empty() || !self.has_idle() {
            return false;
        }
        let italic = spec.italic;
        let key = (spec.family, spec.weight, italic, c as u32);
        if self.touched.contains(&key) {
            return false;
        }
        if self.touched.len() > MAX_TOUCHED {
            self.touched.clear();
        }
        self.touched.insert(key);
        let Some(names) = self.families.get(spec.family as usize - 1).cloned() else { return false };
        let mut changed = false;
        'names: for name in &names {
            if !self.defined(name) {
                if let Some(i) = self.installed_best(name, spec.weight, italic) {
                    if fonts.has_glyph(self.installed[i].outline, c) {
                        break 'names;
                    }
                }
                continue;
            }
            for i in self.members(fonts, name, spec.weight, italic) {
                let r = &self.rules[i].rule;
                if !r.ranges.is_empty() && !r.ranges.iter().any(|&(a, b)| (c as u32) >= a && (c as u32) <= b) {
                    continue;
                }
                if self.rules[i].state == State::Idle {
                    self.advance(fonts, i, 0);
                    changed = true;
                }
                match self.rules[i].state {
                    State::Loaded(o) => {
                        if fonts.has_glyph(o, c) {
                            break 'names;
                        }
                    }
                    State::Idle => break 'names,
                    State::Loading(_) if self.phase(i, self.now) == Phase::Block => break 'names,
                    State::Loading(_) | State::Failed => {}
                }
            }
        }
        if changed {
            self.touched.clear();
        }
        changed
    }

    fn has_idle(&self) -> bool {
        self.rules.iter().any(|r| r.state == State::Idle)
    }

    /// spec の並び。読み込み中の面は outline のない Link になる
    fn chain(&self, fonts: &Fonts, spec: FontSpec) -> Vec<Link> {
        let mut links = Vec::new();
        let Some(names) = (spec.family as usize).checked_sub(1).and_then(|i| self.families.get(i)) else { return links };
        let want_italic = spec.italic;
        let vary = (spec.vary as usize).checked_sub(1).and_then(|i| self.variations.get(i)).map_or(&[][..], |v| v);
        let features = (spec.features as usize).checked_sub(1).and_then(|i| self.variations.get(i)).map_or(&[][..], |v| v);
        for name in names {
            if self.defined(name) {
                for i in self.members(fonts, name, spec.weight, want_italic) {
                    let r = &self.rules[i];
                    let outline = match r.state {
                        State::Loaded(o) => Some(o),
                        State::Idle => None,
                        State::Loading(_) if self.phase(i, self.now) == Phase::Block => None,
                        State::Loading(_) | State::Failed => continue,
                    };
                    let used_weight = {
                        let (lo, hi) = self.weight(fonts, i);
                        spec.weight.clamp(lo, hi)
                    };
                    let slant = match r.rule.style {
                        FaceStyle::Italic if want_italic => Slant::Italic,
                        FaceStyle::Oblique if want_italic => Slant::Oblique,
                        _ => Slant::None,
                    };
                    // @font-face の指定に、要素の指定を重ねる
                    let mut settings = vary.to_vec();
                    settings.extend(r.rule.variations.iter().filter(|v| !vary.iter().any(|w| w.0 == v.0)));
                    links.push(Link {
                        coords: outline.map_or(Vec::new(), |o| fonts.coords(o, used_weight, spec.px as u32, slant, &settings)),
                        outline,
                        ranges: r.rule.ranges.clone(),
                        synthetic_italic: want_italic && r.rule.style == FaceStyle::Normal && spec.synth & 2 != 0,
                        synthetic_bold: spec.weight >= 600 && used_weight < 600 && spec.synth & 1 != 0,
                        features: r.rule.features.iter().chain(features).copied().collect(),
                    });
                }
            } else if let Some(i) = self.installed_best(name, spec.weight, want_italic) {
                let f = &self.installed[i];
                let used_weight = spec.weight.clamp(f.weight.0, f.weight.1);
                links.push(Link {
                    coords: fonts.coords(f.outline, used_weight, spec.px as u32, if want_italic && f.italic { Slant::Italic } else { Slant::None }, vary),
                    outline: Some(f.outline),
                    ranges: Vec::new(),
                    synthetic_italic: want_italic && !f.italic && spec.synth & 2 != 0,
                    synthetic_bold: spec.weight >= 600 && used_weight < 600 && spec.synth & 1 != 0,
                    features: features.to_vec(),
                });
            }
        }
        links
    }

    pub(crate) fn font(&self, fonts: &mut Fonts, spec: FontSpec, style: Style) -> Result<Font, Missing> {
        let links = self.chain(fonts, spec);
        fonts.web_font(style, spec.px as u32, &links)
    }
}

// font matching（CSS Fonts 4 の 5.2）で style と weight が一番合う面だけを選ぶ。同順位なら後の面を優先する。
fn best_face(
    faces: &[usize],
    italic: bool,
    style: impl Fn(usize) -> FaceStyle,
    weight: impl Fn(usize) -> (u16, u16),
    want: u16,
) -> Option<usize> {
    if faces.is_empty() {
        return None;
    }
    // italic の要求は italic → oblique → normal、normal の要求は normal → oblique → italic の順
    let order = if italic { [FaceStyle::Italic, FaceStyle::Oblique, FaceStyle::Normal] } else { [FaceStyle::Normal, FaceStyle::Oblique, FaceStyle::Italic] };
    // weight: 面の範囲に入っていればその値、なければ要求に近い端を面の weight とする
    let value = |i: usize| {
        let (lo, hi) = weight(i);
        want.clamp(lo, hi)
    };
    let rank = |i: usize| -> (u8, u32) {
        let v = value(i);
        if v == want {
            return (0, 0);
        }
        let (above, below) = (v > want, v < want);
        let dist = (v as i32 - want as i32).unsigned_abs();
        if (400..=500).contains(&want) {
            // [want, 500] を昇順、次に want より小さいものを降順、最後に 500 より大きいものを昇順
            if above && v <= 500 {
                (1, dist)
            } else if below {
                (2, dist)
            } else {
                (3, dist)
            }
        } else if want < 400 {
            if below { (1, dist) } else { (2, dist) }
        } else if above {
            (1, dist)
        } else {
            (2, dist)
        }
    };
    order.into_iter().find_map(|s| {
        let mut pool = faces.iter().copied().filter(|&i| style(i) == s);
        let first = pool.next()?;
        // 候補が一つなら、従来のソートと同じく weight を調べない。
        let Some(second) = pool.next() else { return Some(first) };
        [first, second].into_iter().chain(pool).min_by_key(|&i| (rank(i), core::cmp::Reverse(i)))
    })
}
