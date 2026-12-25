// CSS アニメーションとトランジション: 実行中のものを覚え、時刻に応じた途中の値を計算済みスタイルに重ねる

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::vec::Vec;

use super::super::motion::{INFINITE, NO_NAME, ms};
use super::super::props::{longhands, property_code, sided};
use super::super::props_gen::{PROP_NAMES, SHORTHANDS};
use super::super::timeline::{self, RANGE, STRIDE, Span, Timeline};
use super::lerp::lerp;
use super::*;

/// `Styles::take_motion_events` で受け取る、起きたこと
#[derive(Clone, PartialEq, Debug)]
pub struct MotionEvent {
    pub node: NodeId,
    pub pseudo: Option<Pseudo>,
    pub kind: MotionEventKind,
    /// アニメーションの名前か、プロパティの名前
    pub name: String,
    /// 秒
    pub elapsed: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MotionEventKind {
    AnimationStart,
    AnimationIteration,
    AnimationEnd,
    AnimationCancel,
    TransitionRun,
    TransitionStart,
    TransitionEnd,
    TransitionCancel,
}

use MotionEventKind as Ev;

/// 実行中のアニメーションとトランジション。時刻は 1/1000 秒
#[derive(Default)]
pub(super) struct Motions {
    pub(super) now: f64,
    /// 最後にスタイルに入れた時刻
    pub(super) shown: Option<f64>,
    list: BTreeMap<(u32, u8), Motion>,
    events: Vec<MotionEvent>,
}

impl Motions {
    /// @keyframes が変わったかもしれないので、次の計算で、元のスタイルが同じ要素のキーフレームも引き直す
    pub(super) fn refresh(&mut self) {
        self.list.values_mut().for_each(|m| m.parent = NONE - 1);
    }
}

// 要素か擬似要素 1 つの分
struct Motion {
    /// 重ねる前のスタイル
    base: u32,
    /// base を決めたときの、親のスタイル
    parent: u32,
    anims: Vec<Anim>,
    trans: Vec<Trans>,
    /// スクリプトのもの（いちばん上に重ねる）
    effects: Vec<Anim>,
}

impl Motion {
    fn is_still(&self) -> bool {
        self.anims.is_empty() && self.trans.is_empty() && self.effects.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Phase {
    /// まだ一度も調べていない
    Idle,
    Before,
    Active,
    After,
}

struct Anim {
    name: Box<str>,
    start: f64,
    /// 止まっているなら、そのときの経過時間
    paused: Option<f64>,
    duration: f64,
    delay: f64,
    /// 繰り返しの数。無限なら INFINITY
    count: f64,
    direction: AnimationDirection,
    fill: FillMode,
    phase: Phase,
    iteration: f64,
    /// キーフレームが決めていない区間の加速のしかた
    easing: Easing,
    frames: Vec<Frame>,
    /// 時刻ではなくスクロールで進む
    drive: Option<Drive>,
    script: Option<Script>,
}

// スクリプトのアニメーションだけにあるもの
struct Script {
    rate: f64,
    /// これより前の時刻では進まない
    since: f64,
    end_delay: f64,
    iteration_start: f64,
    /// 繰り返し全体の加速のしかた
    easing: Easing,
}

// スクロールで進むものの様子
#[derive(Clone)]
struct Drive {
    line: [i32; STRIDE],
    start: [i32; RANGE],
    end: [i32; RANGE],
    /// 経過時間（全体が WHOLE）と、スクロールの端にいるか。まだ分からないか、スクロールしないなら None
    at: Option<(f64, bool)>,
    /// 最後にスタイルに入れたときの at
    shown: Option<(f64, bool)>,
}

const WHOLE: f64 = 1000.0;

// キーフレーム 1 つ。style は、その宣言を当てたときのスタイル
struct Frame {
    at: f64,
    /// 決めているプロパティ（番号の順）
    props: Vec<u16>,
    style: u32,
    easing: Easing,
}

struct Trans {
    prop: Prop,
    from: u32,
    to: u32,
    start: f64,
    duration: f64,
    delay: f64,
    easing: Easing,
    /// 逆向きに変わったときに、かかる時間を縮めるための割合と、戻り先のスタイル
    shortening: f64,
    origin: u32,
    phase: Phase,
}

impl Anim {
    fn local(&self, now: f64) -> f64 {
        match &self.script {
            _ if self.paused.is_some() => self.paused.unwrap_or(0.0),
            Some(s) => (now.max(s.since) - self.start) * s.rate,
            None => now - self.start,
        }
    }

    // 経過時間が local になる時刻
    fn when(&self, local: f64) -> f64 {
        self.start + local / self.script.as_ref().map_or(1.0, |s| s.rate)
    }

    fn active_duration(&self) -> f64 {
        if self.duration == 0.0 || self.count == 0.0 { 0.0 } else { self.duration * self.count }
    }

    // (段階, 繰り返しの番号, 進み具合（効果がなければ None）)
    fn at(&self, now: f64) -> (Phase, f64, Option<f64>) {
        let total = self.active_duration();
        let (local, edge) = match (&self.drive, &self.script) {
            (Some(Drive { at: Some(at), .. }), _) => *at,
            (Some(_), _) => return (Phase::Idle, 0.0, None),
            // 終わったことはスクリプトが伝えてくる。それまでは端の値を見せ続ける
            (_, Some(s)) if self.paused.is_none() => match self.local(now) {
                t if s.rate < 0.0 => (t.max(0.0), true),
                t if t >= self.delay + total && s.end_delay == 0.0 => (self.delay + total, true),
                t => (t, false),
            },
            _ => (self.local(now), false),
        };
        let back = self.script.as_ref().is_some_and(|s| s.rate < 0.0);
        let phase = if local < self.delay.min((self.delay + total).max(0.0)) {
            Phase::Before
        } else if local >= self.delay + total && !((edge || back) && local == self.delay + total) {
            Phase::After
        } else {
            Phase::Active
        };
        let mut active = match phase {
            Phase::Before => 0.0,
            Phase::After => total,
            _ => local - self.delay,
        };
        if self.count.is_infinite() && phase == Phase::Active {
            // いつまでも続くものは、時刻を 1/120 秒ごとに区切って、同じスタイルを使い回せるようにする
            active = libm::floor(active * 0.12 + 1e-6) / 0.12;
        }
        let overall = match phase {
            _ if self.duration > 0.0 => active / self.duration,
            Phase::Before => 0.0,
            _ => self.count,
        } + self.script.as_ref().map_or(0.0, |s| s.iteration_start);
        let mut simple = if overall.is_infinite() { 0.0 } else { overall - libm::floor(overall) };
        if simple == 0.0 && (phase == Phase::After || edge && active == total) && self.count != 0.0 {
            simple = 1.0;
        }
        let iteration = if overall.is_infinite() {
            f64::INFINITY
        } else if simple == 1.0 {
            (libm::floor(overall) - 1.0).max(0.0)
        } else {
            libm::floor(overall)
        };
        let odd = iteration.is_finite() && libm::fmod(iteration, 2.0) == 1.0;
        let back = match self.direction {
            AnimationDirection::Normal => false,
            AnimationDirection::Reverse => true,
            AnimationDirection::Alternate => odd,
            AnimationDirection::AlternateReverse => !odd,
        };
        let shown = match phase {
            Phase::Before => matches!(self.fill, FillMode::Backwards | FillMode::Both),
            Phase::After => matches!(self.fill, FillMode::Forwards | FillMode::Both),
            _ => true,
        };
        (phase, iteration, shown.then(|| if back { 1.0 - simple } else { simple }))
    }

    // 進み具合に、繰り返し全体の加速のしかたを当てる
    fn eased(&self, x: f64, ar: &Arena) -> f64 {
        self.script.as_ref().map_or(x, |s| ease(s.easing, x, ar))
    }
}

impl Trans {
    fn phase_at(&self, now: f64) -> Phase {
        let local = now - self.start;
        if local < self.delay {
            Phase::Before
        } else if local >= self.delay + self.duration {
            Phase::After
        } else {
            Phase::Active
        }
    }

    fn progress(&self, now: f64, ar: &Arena) -> f64 {
        match self.phase_at(now) {
            Phase::Before => 0.0,
            Phase::Active => ease(self.easing, (now - self.start - self.delay) / self.duration, ar),
            _ => 1.0,
        }
    }
}

impl Motions {
    pub(super) fn due(&self) -> bool {
        let timed = self.shown != Some(self.now);
        self.list.values().any(|m| m.due(self.now, timed))
    }
}

impl Motion {
    fn all(&self) -> impl Iterator<Item = &Anim> {
        self.anims.iter().chain(&self.effects)
    }

    // 次に見直す時刻（動いている間は今すぐ）
    fn next(&self, now: f64) -> f64 {
        let anims = self.all().map(|a| match a.at(now).0 {
            p if p != a.phase || a.drive.as_ref().is_some_and(|d| d.at != d.shown) => now,
            _ if a.drive.is_some() => f64::INFINITY,
            _ if a.paused.is_some() => f64::INFINITY,
            Phase::Before if a.when(a.delay) > now => a.when(a.delay),
            Phase::After if a.when(a.delay + a.active_duration()) > now => a.when(a.delay + a.active_duration()),
            Phase::Active => now,
            _ => f64::INFINITY,
        });
        let trans = self.trans.iter().map(|t| match t.phase_at(now) {
            Phase::Before => t.start + t.delay,
            _ => now,
        });
        anims.chain(trans).fold(f64::INFINITY, f64::min)
    }

    // 前に調べてから変わりうるか。timed は、時刻が進んだ
    fn due(&self, now: f64, timed: bool) -> bool {
        timed && self.trans.iter().any(|t| t.phase_at(now) != Phase::Before || t.phase != Phase::Before)
            || self.all().any(|a| match &a.drive {
                Some(d) => d.at != d.shown || a.at(now).0 != a.phase,
                None if !timed => false,
                None => {
                    let phase = a.at(now).0;
                    phase != a.phase || (phase == Phase::Active && a.paused.is_none())
                }
            })
    }
}

// 進み具合 x を、加速のしかたに合わせて変える
fn ease(e: Easing, x: f64, ar: &Arena) -> f64 {
    let f = |v: i32| v as f64 / ONE as f64;
    match e {
        Easing::Linear => x,
        Easing::Cubic(v) => {
            let [x1, y1, x2, y2] = v.map(f);
            let curve = |a: f64, b: f64, t: f64| ((1.0 - 3.0 * b + 3.0 * a) * t + (3.0 * b - 6.0 * a)) * t * t + 3.0 * a * t;
            if x <= 0.0 {
                let slope = if x1 > 0.0 { y1 / x1 } else if y1 == 0.0 && x2 > 0.0 { y2 / x2 } else { 0.0 };
                return slope * x;
            }
            if x >= 1.0 {
                let slope = if x2 < 1.0 { (y2 - 1.0) / (x2 - 1.0) } else if y2 == 1.0 && x1 < 1.0 { (y1 - 1.0) / (x1 - 1.0) } else { 0.0 };
                return 1.0 + slope * (x - 1.0);
            }
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if curve(x1, x2, mid) < x { lo = mid } else { hi = mid }
            }
            curve(y1, y2, (lo + hi) / 2.0)
        }
        Easing::Steps(n, pos) => {
            let n = n as f64;
            let mut step = libm::floor(x * n + 1e-9);
            if matches!(pos, StepPosition::JumpStart | StepPosition::JumpBoth) {
                step += 1.0;
            }
            let jumps = match pos {
                StepPosition::JumpNone => n - 1.0,
                StepPosition::JumpBoth => n + 1.0,
                _ => n,
            };
            if x >= 0.0 {
                step = step.max(0.0);
            }
            if x <= 1.0 {
                step = step.min(jumps);
            }
            step / jumps
        }
        Easing::Points(id) => {
            let p = ar.nums.get(id);
            let n = p.len() / 2;
            if n < 2 {
                return p.get(1).map_or(x, |&v| f(v));
            }
            let mut i = (0..n).rev().find(|&i| f(p[i * 2]) <= x).unwrap_or(0);
            i = i.min(n - 2);
            let (x0, y0, x1, y1) = (f(p[i * 2]), f(p[i * 2 + 1]), f(p[i * 2 + 2]), f(p[i * 2 + 3]));
            if x0 == x1 { y1 } else { y0 + (y1 - y0) * (x - x0) / (x1 - x0) }
        }
    }
}

fn pick<T: Copy>(list: &[T], i: usize, initial: T) -> T {
    if list.is_empty() { initial } else { list[i % list.len()] }
}

// 動かせるプロパティか
fn animatable(p: Prop) -> bool {
    (p as u16) < Prop::AnimationName as u16 && !matches!(p, Prop::Contain | Prop::Direction | Prop::WritingMode | Prop::TextOrientation | Prop::TextCombineUpright | Prop::ContainerType | Prop::ContainerName)
}

impl Styles {
    /// 時刻（1/1000 秒）を伝える。次の `Cascade::update` がその時刻のスタイルにする
    pub fn set_time(&mut self, now: f64) {
        if let Some(m) = self.motions.as_mut() {
            m.now = now;
        }
    }

    /// アニメーションかトランジションのために、次にスタイルを更新する時刻。動いている間は今の時刻、なければ None
    pub fn next_frame(&self) -> Option<f64> {
        let m = self.motions.as_ref()?;
        let t = m.list.values().map(|x| x.next(m.now)).fold(f64::INFINITY, f64::min);
        t.is_finite().then_some(t)
    }

    /// DOM が変わっていなくても、次の `Cascade::update` で変わりうるか
    pub fn due(&self) -> bool {
        self.motions.as_ref().is_some_and(|m| m.due())
    }

    // 今の時刻のスタイルになった
    pub(super) fn arrive(&mut self) {
        if let Some(m) = self.motions.as_mut() {
            m.shown = Some(m.now);
        }
    }

    /// スクロールで進むアニメーションがあるか
    pub fn scroll_driven(&self) -> bool {
        self.motions.as_ref().is_some_and(|m| m.list.values().any(|x| x.anims.iter().any(|a| a.drive.is_some())))
    }

    /// スクロールで進むアニメーションを、今のスクロールの様子に合わせる。span は、要素の進み方ごとの様子（スクロールしないなら None）。
    /// 次の `Cascade::update` で変わるものがあれば true
    pub fn set_spans(&mut self, span: impl Fn(NodeId, Timeline) -> Option<Span>) -> bool {
        let Some(mut ms) = self.motions.take() else { return false };
        let mut moved = false;
        for (key, m) in ms.list.iter_mut() {
            for a in m.anims.iter_mut().filter(|a| a.paused.is_none()) {
                let Some(d) = &mut a.drive else { continue };
                d.at = timeline::timeline(&d.line)
                    .and_then(|t| span(NodeId(key.0), t))
                    .and_then(|s| timeline::progress(self, &d.line, &d.start, &d.end, &s))
                    .map(|(x, edge)| (x * WHOLE, edge));
                moved |= d.at != d.shown;
            }
        }
        self.motions = Some(ms);
        moved
    }

    pub fn take_motion_events(&mut self) -> Vec<MotionEvent> {
        self.motions.as_mut().map_or_else(Vec::new, |m| core::mem::take(&mut m.events))
    }

    // スタイルの番号が変わる作り直しに引き継ぐ。トランジションは終わらせる
    pub(super) fn carry_motions(&mut self) -> Option<Box<Motions>> {
        let mut m = self.motions.take()?;
        let Motions { now, list, events, .. } = &mut *m;
        for (&(node, pseudo), x) in list.iter_mut() {
            for t in x.trans.drain(..) {
                events.push(event(node, pseudo, Ev::TransitionEnd, PROP_NAMES[t.prop as usize], (now_or(t.phase_at(*now), t.duration)) / 1000.0));
            }
            x.base = NONE;
            x.parent = NONE;
            for a in x.anims.iter_mut().chain(&mut x.effects) {
                a.frames.clear();
            }
        }
        list.retain(|_, x| !x.is_still());
        Some(m)
    }

    // a と b のどちらを親にしても、子の継承する値が同じか
    pub(super) fn inherits_same(&self, a: u32, b: u32, explicit: &[u16]) -> bool {
        if a == b {
            return true;
        }
        if a == NONE || b == NONE {
            return false;
        }
        let (x, y) = (self.ids.items[a as usize], self.ids.items[b as usize]);
        let (p, q) = (&self.boxs.items[x.boxs as usize], &self.boxs.items[y.boxs as usize]);
        if x.text != y.text || p.display != q.display || (p.container_type, p.container_name) != (q.container_type, q.container_name) {
            return false;
        }
        if explicit.is_empty() {
            return true;
        }
        let (x, y) = (self.work(a), self.work(b));
        explicit.iter().all(|&p| same_field(PROPS[p as usize], &x, &y))
    }

    pub(super) fn work(&self, id: u32) -> Work {
        let ids = self.ids.items[id as usize];
        Work {
            text: self.text.items[ids.text as usize].clone(),
            boxs: self.boxs.items[ids.boxs as usize].clone(),
            size: self.size.items[ids.size as usize].clone(),
            border: self.border.items[ids.border as usize].clone(),
            flex: self.flex.items[ids.flex as usize].clone(),
            grid: self.grid.items[ids.grid as usize].clone(),
            motion: self.motion.items[ids.motion as usize].clone(),
        }
    }

    fn intern_work(&mut self, w: &Work) -> u32 {
        let ids = StyleIds {
            text: self.text.intern(&w.text),
            boxs: self.boxs.intern(&w.boxs),
            size: self.size.intern(&w.size),
            border: self.border.intern(&w.border),
            flex: self.flex.intern(&w.flex),
            grid: self.grid.intern(&w.grid),
            motion: self.motion.intern(&w.motion),
        };
        let id = self.ids.intern(&ids);
        self.apply_zoom();
        self.apply_axes();
        id
    }
}

fn now_or(phase: Phase, duration: f64) -> f64 {
    if phase == Phase::Before { 0.0 } else { duration }
}

fn event(node: u32, pseudo: u8, kind: Ev, name: &str, elapsed: f64) -> MotionEvent {
    let pseudo = KEPT_PSEUDO.into_iter().find(|&p| p as u8 == pseudo);
    MotionEvent { node: NodeId(node), pseudo, kind, name: name.into(), elapsed: elapsed.max(0.0) }
}

impl<'a> Computer<'a> {
    // el のスタイルが base になるとき、動きを調べる必要があるか。old は前のスタイル（表示していなければ NONE）
    pub(super) fn moves(&self, el: u32, pseudo: u8, old: u32, base: u32) -> bool {
        let Some(m) = &self.styles.motions else { return false };
        if m.list.contains_key(&(el, pseudo)) || self.scripted(el) {
            return true;
        }
        let id = self.styles.ids.items[base as usize].motion;
        if id == 0 {
            return false;
        }
        let x = &self.styles.motion.items[id as usize];
        x.names != 0 || (old != NONE && old != base && self.has_transition(x))
    }

    // スタイルを使い回してはいけないか
    pub(super) fn moves_any(&self, el: u32, old: u32, base: u32, pseudo: &[u32; KEPT]) -> bool {
        self.styles.motions.is_some()
            && (self.moving(el)
                || self.moves(el, 0, old, base)
                || KEPT_PSEUDO.iter().zip(pseudo).any(|(&p, &id)| id != NONE && self.moves(el, p as u8, self.before_pseudo(el, old, p as u8), id)))
    }

    // el かその擬似要素に、動いているものがあるか
    pub(super) fn moving(&self, el: u32) -> bool {
        self.styles.motions.as_ref().is_some_and(|m| self.scripted(el) || m.list.range((el, 0)..=(el, u8::MAX)).next().is_some())
    }

    fn scripted(&self, el: u32) -> bool {
        !self.doc.effects.is_empty() && self.doc.effects.contains_key(&el)
    }

    fn has_transition(&self, m: &MotionStyle) -> bool {
        let nums = |id: u32| self.styles.arena.nums.get(id);
        nums(m.prop_durations).iter().any(|&d| d > 0) || nums(m.prop_delays).iter().any(|&d| d > 0)
    }

    // 更新の前のスタイル（表示していなかったら NONE）
    pub(super) fn before(&self, el: u32) -> u32 {
        let nodes = match &self.prev {
            Some((nodes, _)) => nodes,
            None if self.resume => &self.styles.node_style,
            None => return NONE,
        };
        nodes.get(el as usize).copied().unwrap_or(NONE)
    }

    // 擬似要素の、更新の前のスタイル。own は要素の分
    pub(super) fn before_pseudo(&self, el: u32, own: u32, pseudo: u8) -> u32 {
        if own == NONE || self.styles.motions.is_none() {
            return NONE;
        }
        let pseudos = self.prev.as_ref().map_or(&self.old_pseudo, |p| &p.1);
        pseudos.binary_search_by(|e| (e.0, e.1).cmp(&(el, pseudo))).map_or(NONE, |i| pseudos[i].2)
    }

    // 1 つの要素か擬似要素のスタイル base に、アニメーションとトランジションを重ねる
    pub(super) fn animate(&mut self, el: u32, pseudo: u8, old: u32, base: u32, parent: u32, matched: &mut Vec<Matched>) -> u32 {
        let Some(mut ms) = self.styles.motions.take() else { return base };
        let key = (el, pseudo);
        let mut m = ms.list.remove(&key).unwrap_or(Motion { base: NONE, parent: NONE, anims: Vec::new(), trans: Vec::new(), effects: Vec::new() });
        let (now, events) = (ms.now, &mut ms.events);
        let ids = self.styles.ids.items[base as usize];
        let hidden = |s: &Styles, id: u32| id == NONE || s.boxs.items[s.ids.items[id as usize].boxs as usize].display == Display::None;
        let mut style = base;
        if hidden(&self.styles, base) {
            cancel(&m, key, now, events);
        } else {
            let before = if m.base != NONE { m.base } else { old };
            if m.base != base || m.parent != parent {
                let motion = self.styles.motion.items[ids.motion as usize].clone();
                self.start_animations(&mut m, key, &motion, now, parent, matched, events);
                if !hidden(&self.styles, before) && !hidden(&self.styles, old) && before != base && !(self.still && m.trans.is_empty()) {
                    self.start_transitions(&mut m, key, &motion, now, (before, old, base), events);
                }
            }
            (m.base, m.parent) = (base, parent);
            m.effects = self.effects(el, pseudo, parent, matched);
            style = self.overlay(&mut m, key, now, events);
            if !m.is_still() {
                ms.list.insert(key, m);
            }
        }
        self.styles.motions = Some(ms);
        style
    }

    fn start_animations(&mut self, m: &mut Motion, key: (u32, u8), motion: &MotionStyle, now: f64, parent: u32, matched: &mut Vec<Matched>, events: &mut Vec<MotionEvent>) {
        let mut rest = core::mem::take(&mut m.anims);
        let names = self.styles.arena.words.get(motion.names).to_vec();
        let (own, shadow, _) = self.scope_key(key.0);
        for (i, &name) in names.iter().enumerate() {
            if name == NO_NAME {
                continue;
            }
            let name: Box<str> = self.styles.arena.strs.get(name).into();
            let found = [own, shadow, 0].into_iter().find_map(|s| self.c.keyframes.get(&(s, &*name)).copied());
            let Some(rule) = found else { continue };
            let ar = &self.styles.arena;
            let num = |id: u32, initial: i32| pick(ar.nums.get(id), i, initial);
            let mut duration = ms(num(motion.durations, 0));
            let mut delay = ms(num(motion.delays, 0));
            let count = match num(motion.counts, ONE) {
                INFINITE => f64::INFINITY,
                n => n as f64 / ONE as f64,
            };
            let direction = AnimationDirection::from_u8(num(motion.directions, 0) as u8);
            let fill = FillMode::from_u8(num(motion.fills, 0) as u8);
            let play = PlayState::from_u8(num(motion.plays, 0) as u8);
            let easing = pick(ar.easings.get(motion.easings), i, Easing::EASE);
            let part = |id: u32| pick(ar.nums.get(id).as_chunks::<RANGE>().0, i, [0; RANGE]);
            let line = pick(ar.nums.get(motion.timelines).as_chunks::<STRIDE>().0, i, [0; STRIDE]);
            let mut drive = (line[0] != 0).then(|| Drive { line, start: part(motion.range_starts), end: part(motion.range_ends), at: None, shown: None });
            if drive.is_some() {
                // 範囲の全体を WHOLE とする
                let total = delay + duration * count;
                if count.is_infinite() || count == 0.0 {
                    (duration, delay) = (0.0, 0.0);
                } else if duration == 0.0 || total <= 0.0 {
                    (duration, delay) = (WHOLE / count, 0.0);
                } else {
                    (duration, delay) = (duration * WHOLE / total, delay * WHOLE / total);
                }
            }
            // 同じ名前のものが動いていれば、続ける
            let mut a = match rest.iter().position(|a| a.name == name) {
                Some(at) => rest.remove(at),
                None => Anim {
                    name,
                    start: now,
                    paused: None,
                    duration,
                    delay,
                    count,
                    direction,
                    fill,
                    phase: Phase::Idle,
                    iteration: 0.0,
                    easing,
                    frames: Vec::new(),
                    drive: None,
                    script: None,
                },
            };
            if let (Some(new), Some(old)) = (&mut drive, &a.drive) {
                (new.at, new.shown) = (old.at, old.shown);
            }
            a.drive = drive;
            (a.duration, a.delay, a.count, a.direction, a.fill, a.easing) = (duration, delay, count, direction, fill, easing);
            match (play, a.paused) {
                (PlayState::Paused, None) => a.paused = Some(now - a.start),
                (PlayState::Running, Some(t)) => {
                    a.start = now - t;
                    a.paused = None;
                }
                _ => {}
            }
            a.frames = self.frames(rule, easing, parent, key.1, matched);
            m.anims.push(a);
        }
        for a in rest {
            cancel_animation(&a, key, now, events);
        }
    }

    // キーフレームごとに、その宣言を当てたスタイルを求める（作成者のふつうの宣言より強く、!important より弱い）
    fn frames(&mut self, rule: u32, easing: Easing, parent: u32, pseudo: u8, matched: &mut Vec<Matched>) -> Vec<Frame> {
        let sheets = self.sheets;
        let (start, n) = sheets.keyframes[rule as usize].frames;
        let level = CTXS * (self.c.layers + 1);
        let mut out = Vec::with_capacity(n as usize);
        for at in &sheets.frames[start as usize..(start + n) as usize] {
            out.push(self.frame(at.offset as f64 / ONE as f64, at.block, level, easing, parent, pseudo, matched));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(&mut self, at: f64, block: u32, level: u32, easing: Easing, parent: u32, pseudo: u8, matched: &[Matched]) -> Frame {
        let mut m = matched.to_vec();
        m.push(Matched { level, spec: u32::MAX, near: 0, order: u32::MAX, block, important: false, ua: false });
        let style = self.style_for(&mut m, parent, pseudo);
        let flow = self.flow_of(style);
        let mut props: Vec<u16> = self.block(block).0.iter().map(|&d| if d.prop == super::PROP_CUSTOM { d.prop } else { super::physical(d, flow).prop & !super::LOGICAL }).collect();
        props.sort_unstable();
        props.dedup();
        let easing = if props.contains(&(Prop::AnimationTimingFunction as u16)) {
            let motion = self.styles.ids.items[style as usize].motion;
            pick(self.styles.arena.easings.get(self.styles.motion.items[motion as usize].easings), 0, easing)
        } else {
            easing
        };
        props.retain(|&p| (p as usize) < PROP_COUNT && animatable(PROPS[p as usize]));
        Frame { at, props, style, easing }
    }

    // スクリプトのアニメーションを、文書にあるとおりにする
    fn effects(&mut self, el: u32, pseudo: u8, parent: u32, matched: &[Matched]) -> Vec<Anim> {
        let doc = self.doc;
        let Some(list) = doc.effects.get(&el) else { return Vec::new() };
        let name = KEPT_PSEUDO.into_iter().find(|&p| p as u8 == pseudo).filter(|_| pseudo != 0);
        let level = CTXS * (self.c.layers + 1);
        let mut out = Vec::new();
        for e in list.iter().filter(|e| pseudo_named(&e.pseudo) == name) {
            let easing = |c: &mut Self, text: &str| {
                if text == "linear" {
                    return Easing::Linear;
                }
                let block = c.text_block(&format!("animation-timing-function:{text}"));
                c.frame(0.0, block, level, Easing::Linear, parent, pseudo, matched).easing
            };
            let whole = easing(self, &e.easing);
            let mut frames = Vec::with_capacity(e.frames.len());
            for f in &e.frames {
                let block = self.text_block(&f.css);
                let easing = easing(self, &f.easing);
                frames.push(self.frame(f.offset, block, level, easing, parent, pseudo, matched));
            }
            out.push(Anim {
                name: "".into(),
                start: if e.rate == 0.0 { 0.0 } else { e.since - e.local / e.rate },
                paused: (e.rate == 0.0).then_some(e.local),
                duration: e.duration,
                delay: e.delay,
                count: e.count,
                direction: e.direction,
                fill: e.fill,
                phase: Phase::Idle,
                iteration: 0.0,
                easing: Easing::Linear,
                frames,
                drive: None,
                script: Some(Script { rate: e.rate, since: e.since, end_delay: e.end_delay, iteration_start: e.iteration_start, easing: whole }),
            });
        }
        out
    }

    // スタイル id の、書く向き
    fn flow_of(&self, id: u32) -> Flow {
        let text = &self.styles.text.items[self.styles.ids.items[id as usize].text as usize];
        Flow { axes: text.writing_mode.axes(), rtl: text.direction == Direction::Rtl }
    }

    // プロパティ → (かかる時間, 遅れ, 加速のしかた, 離散も)。transition-property の後ろのものが勝つ
    fn transition_table(&self, motion: &MotionStyle, flow: Flow) -> Vec<Option<(f64, f64, Easing, bool)>> {
        let mut table = alloc::vec![None; PROP_COUNT];
        let ar = &self.styles.arena;
        let mut set = |i: usize, name: &str| {
            let num = |id: u32| pick(ar.nums.get(id), i, 0);
            let (duration, delay) = (ms(num(motion.prop_durations)), ms(num(motion.prop_delays)));
            let easing = pick(ar.easings.get(motion.prop_easings), i, Easing::EASE);
            let v = (duration + delay > 0.0 && duration.max(0.0) + delay > 0.0)
                .then_some((duration, delay, easing, num(motion.behaviors) == TransitionBehavior::AllowDiscrete as i32));
            if name == "all" {
                table.fill(v);
                return;
            }
            let code = property_code(name);
            let mut props = Vec::new();
            if code & 0x8000 != 0 {
                longhands(SHORTHANDS[(code & 0x7FFF) as usize], &mut props);
            } else if code != 0 {
                props.push(PROPS[code as usize - 1]);
            }
            let logical = !flow.plain() && sided(name);
            for p in props {
                let p = p as u16;
                let p = if logical { flow.physical(p).unwrap_or(p) } else { p };
                table[p as usize] = v;
            }
        };
        match ar.words.get(motion.props) {
            [] => set(0, "all"),
            list => {
                for (i, &n) in list.iter().enumerate() {
                    if n != NO_NAME {
                        set(i, ar.strs.get(n));
                    }
                }
            }
        }
        table
    }

    // (変わる前の基準のスタイル, 変わる前に見えていたスタイル, 新しい基準のスタイル) を比べて、トランジションを始める
    fn start_transitions(&mut self, m: &mut Motion, key: (u32, u8), motion: &MotionStyle, now: f64, (before, old, base): (u32, u32, u32), events: &mut Vec<MotionEvent>) {
        if m.trans.is_empty() && !self.has_transition(motion) {
            return;
        }
        let table = self.transition_table(motion, self.flow_of(base));
        let (a, b, shown) = (self.styles.work(before), self.styles.work(base), self.styles.work(old));
        for i in 0..PROP_COUNT {
            let p = PROPS[i];
            if !animatable(p) {
                continue;
            }
            let running = m.trans.iter().position(|t| t.prop == p);
            if let Some(at) = running {
                if table[i].is_some() && same_field(p, &self.styles.work(m.trans[at].to), &b) {
                    m.trans[at].to = base;
                    continue;
                }
            } else if same_field(p, &a, &b) {
                continue;
            }
            let replaced = running.map(|at| m.trans.remove(at));
            let mut started = None;
            let animated = || m.anims.iter().any(|x| x.frames.iter().any(|f| f.props.binary_search(&(i as u16)).is_ok()));
            if let Some((mut duration, mut delay, easing, discrete)) = table[i]
                && !same_field(p, &shown, &b)
                && !animated()
            {
                let smooth = lerp(p, &mut b.clone(), &shown, &b, 0.5, &mut self.styles.arena);
                let (mut shortening, mut origin) = (1.0, old);
                if let Some(r) = &replaced
                    && same_field(p, &self.styles.work(r.origin), &b)
                {
                    let t = r.progress(now, &self.styles.arena);
                    shortening = (t * r.shortening + (1.0 - r.shortening)).abs().clamp(0.0, 1.0);
                    origin = r.to;
                    duration *= shortening;
                    if delay < 0.0 {
                        delay *= shortening;
                    }
                }
                if smooth || discrete {
                    started = Some(Trans { prop: p, from: old, to: base, start: now, duration, delay, easing, shortening, origin, phase: Phase::Idle });
                }
            }
            if let Some(r) = replaced {
                events.push(event(key.0, key.1, Ev::TransitionCancel, PROP_NAMES[i], (now - r.start - r.delay) / 1000.0));
            }
            m.trans.extend(started);
        }
    }

    // 今の時刻の値を重ねたスタイル。段階が変わったらイベントも積む
    fn overlay(&mut self, m: &mut Motion, key: (u32, u8), now: f64, events: &mut Vec<MotionEvent>) -> u32 {
        let Computer { styles, .. } = self;
        let mut cache: Vec<(u32, Work)> = Vec::new();
        let mut work = styles.work(m.base);
        let mut changed = false;
        // 番号 a と b のスタイルの間の、進み具合 t の値を書き込む
        let mut mix = |styles: &mut Styles, p: Prop, a: u32, b: u32, t: f64| {
            for id in [a, b] {
                if !cache.iter().any(|c| c.0 == id) {
                    cache.push((id, styles.work(id)));
                }
            }
            let find = |id: u32| cache.iter().find(|c| c.0 == id).map(|c| &c.1);
            let (Some(a), Some(b)) = (find(a), find(b)) else { return };
            changed = true;
            if !same_field(p, a, b) && lerp(p, &mut work, a, b, t, &mut styles.arena) {
                return;
            }
            // 混ぜられない値は、真ん中で切り替える。display: none とそれ以外の間では、ずっと見せる
            let late = if p == Prop::Display && (a.boxs.display == Display::None) != (b.boxs.display == Display::None) {
                if a.boxs.display == Display::None { t > 0.0 } else { t >= 1.0 }
            } else {
                t >= 0.5
            };
            copy_field(p, &mut work, if late { b } else { a });
        };
        for a in &mut m.anims {
            let (phase, iteration, progress) = a.at(now);
            if let Some(d) = &mut a.drive {
                d.shown = d.at;
            }
            let name = &*a.name;
            let mut tell = |kind: Ev, elapsed: f64| events.push(event(key.0, key.1, kind, name, elapsed / 1000.0));
            let lead = (-a.delay).max(0.0).min(a.active_duration());
            if phase > a.phase {
                if a.phase <= Phase::Before && phase >= Phase::Active {
                    tell(Ev::AnimationStart, lead);
                }
                if phase == Phase::After {
                    tell(Ev::AnimationEnd, a.active_duration());
                }
            } else if phase < a.phase {
                // 遅れや長さが変わって、時間が戻った
                if a.phase == Phase::After {
                    tell(Ev::AnimationStart, a.active_duration());
                }
                if phase == Phase::Before {
                    tell(Ev::AnimationEnd, 0.0);
                }
            } else if phase == Phase::Active && iteration != a.iteration {
                tell(Ev::AnimationIteration, iteration * a.duration);
            }
            (a.phase, a.iteration) = (phase, iteration);
            if let Some(x) = progress {
                Self::blend(a, x, m.base, styles, &mut mix);
            }
        }
        m.trans.retain_mut(|t| {
            let phase = t.phase_at(now);
            let mut tell = |kind: Ev, elapsed: f64| events.push(event(key.0, key.1, kind, PROP_NAMES[t.prop as usize], elapsed / 1000.0));
            let lead = (-t.delay).max(0.0).min(t.duration);
            if t.phase == Phase::Idle {
                tell(Ev::TransitionRun, lead);
            }
            if t.phase <= Phase::Before && phase >= Phase::Active {
                tell(Ev::TransitionStart, lead);
            }
            t.phase = phase;
            if phase == Phase::After {
                tell(Ev::TransitionEnd, t.duration);
                return false;
            }
            let x = t.progress(now, &styles.arena);
            mix(styles, t.prop, t.from, t.to, x);
            true
        });
        for a in &mut m.effects {
            let (phase, _, progress) = a.at(now);
            a.phase = phase;
            if let Some(x) = progress {
                Self::blend(a, a.eased(x, &styles.arena), m.base, styles, &mut mix);
            }
        }
        if changed { styles.intern_work(&work) } else { m.base }
    }

    // a の今の値を mix で書き込む。base は、書かれていない端の値
    fn blend(a: &Anim, x: f64, base: u32, styles: &mut Styles, mix: &mut impl FnMut(&mut Styles, Prop, u32, u32, f64)) {
        let mut props: Vec<u16> = a.frames.iter().flat_map(|f| f.props.iter().copied()).collect();
        props.sort_unstable();
        props.dedup();
        for p in props {
            let mut with = a.frames.iter().filter(|f| f.props.binary_search(&p).is_ok());
            // 今いる区間の両端。書かれていない端は、もとの値
            let (mut from, mut to) = ((0.0, base, a.easing), (1.0, base));
            let mut open = true;
            for f in with.by_ref() {
                if (f.at <= x && (f.at < 1.0 || x == 1.0)) || (f.at == 0.0 && x < 0.0) {
                    from = (f.at, f.style, f.easing);
                    if f.at == 1.0 {
                        to = (1.0, f.style);
                        open = false;
                    }
                } else {
                    to = (f.at, f.style);
                    open = false;
                    // 同じ位置に続くものは、後ろのものが勝つ
                    break;
                }
            }
            if !open && to.0 < 1.0 {
                for f in with {
                    if f.at != to.0 {
                        break;
                    }
                    to.1 = f.style;
                }
            }
            let span = to.0 - from.0;
            let t = if span > 0.0 { ease(from.2, (x - from.0) / span, &styles.arena) } else { 1.0 };
            mix(styles, PROPS[p as usize], if span > 0.0 { from.1 } else { to.1 }, to.1, t);
        }
    }

    /// 時刻だけで変わるものを進める。子孫も計算し直す要素を soft に、変わったスタイルを changed に (要素, 変化) で足す
    pub(super) fn advance(&mut self, explicit: &[u16], soft: &mut Vec<u32>, changed: &mut Vec<(u32, u32, u32)>) {
        let Some(mut ms) = self.styles.motions.take() else { return };
        let Motions { now, list, events, .. } = &mut *ms;
        let mut over: Vec<(u32, u8)> = Vec::new();
        for (&key, m) in list.iter_mut() {
            if !m.due(*now, true) {
                continue;
            }
            let (el, pseudo) = key;
            let own = self.styles.node_style.get(el as usize).copied().unwrap_or(NONE);
            let parent = if pseudo == 0 {
                let p = self.doc.flat_parent_raw(el);
                if p == crate::dom::NONE { NONE } else { self.styles.node_style.get(p as usize).copied().unwrap_or(NONE) }
            } else {
                own
            };
            if own == NONE || m.base == NONE || !self.styles.inherits_same(m.parent, parent, explicit) {
                soft.push(el);
                continue;
            }
            m.parent = parent;
            let new = self.overlay(m, key, *now, events);
            if m.is_still() {
                over.push(key);
            }
            if pseudo == 0 {
                let has_pseudo = {
                    let i = self.styles.pseudo.partition_point(|e| e.0 < el);
                    self.styles.pseudo.get(i).is_some_and(|e| e.0 == el)
                };
                if !self.styles.inherits_same(own, new, explicit) || (has_pseudo && own != new) {
                    soft.push(el);
                } else if own != new {
                    self.styles.node_style[el as usize] = new;
                    changed.push((el, own, new));
                }
            } else {
                match self.styles.pseudo.binary_search_by(|e| (e.0, e.1).cmp(&key)) {
                    Ok(i) => {
                        let old = core::mem::replace(&mut self.styles.pseudo[i].2, new);
                        if old != new {
                            changed.push((el, old, new));
                        }
                    }
                    Err(_) => soft.push(el),
                }
            }
        }
        for key in over {
            // 計算し直すものは、そのときに前のスタイルとして使うので残す
            if !soft.contains(&key.0) {
                list.remove(&key);
            }
        }
        self.styles.motions = Some(ms);
    }

    // 表示されなくなった要素の分を捨てる
    pub(super) fn settle(&mut self) {
        let Some(mut ms) = self.styles.motions.take() else { return };
        let Motions { now, list, events, .. } = &mut *ms;
        let (doc, styles) = (self.doc, &self.styles);
        list.retain(|&(el, pseudo), m| {
            let shown = doc.is_alive(NodeId(el))
                && styles.node_style.get(el as usize).is_some_and(|&s| s != NONE)
                && (pseudo == 0 || styles.pseudo.binary_search_by(|e| (e.0, e.1).cmp(&(el, pseudo))).is_ok());
            if !shown {
                cancel(m, (el, pseudo), *now, events);
            }
            shown && !m.is_still()
        });
        self.styles.motions = Some(ms);
    }
}

// 擬似要素の名前（"::before" など）
fn pseudo_named(name: &str) -> Option<Pseudo> {
    let name = name.trim_start_matches(':');
    KEPT_PSEUDO.into_iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(name))
}

fn cancel_animation(a: &Anim, key: (u32, u8), now: f64, events: &mut Vec<MotionEvent>) {
    if matches!(a.phase, Phase::Before | Phase::Active) {
        events.push(event(key.0, key.1, Ev::AnimationCancel, &a.name, (a.local(now) - a.delay) / 1000.0));
    }
}

fn cancel(m: &Motion, key: (u32, u8), now: f64, events: &mut Vec<MotionEvent>) {
    for a in &m.anims {
        cancel_animation(a, key, now, events);
    }
    for t in &m.trans {
        events.push(event(key.0, key.1, Ev::TransitionCancel, PROP_NAMES[t.prop as usize], (now - t.start - t.delay) / 1000.0));
    }
}
