// animation-* と transition-* の値の解釈

use alloc::string::String;
use alloc::vec::Vec;

use super::complex::Cx;
use super::math::{Math, Type};
use super::props::{DeclParser, Names, Val};
use super::props_gen::Prop;
use super::style::{AnimationDirection, Easing, FillMode, PlayState, StepPosition, TransitionBehavior};
use super::syntax::{next, skip_ws, trim};
use super::token::Tk;
use super::value::{ONE, lower_atom};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

pub(crate) const NO_NAME: u32 = u32::MAX;
pub(crate) const INFINITE: i32 = i32::MAX;

/// 覚えてある時間（f32 のビット）を 1/1000 秒にする。大小の向きと 0 は、ビットのまま比べても同じ
pub(crate) fn ms(v: i32) -> f64 {
    f32::from_bits(v as u32) as f64
}

const ANIMATION: [(Prop, &str); 8] = [
    (Prop::AnimationDuration, "0s"),
    (Prop::AnimationTimingFunction, "ease"),
    (Prop::AnimationDelay, "0s"),
    (Prop::AnimationIterationCount, "1"),
    (Prop::AnimationDirection, "normal"),
    (Prop::AnimationFillMode, "none"),
    (Prop::AnimationPlayState, "running"),
    (Prop::AnimationName, "none"),
];
const TRANSITION: [(Prop, &str); 5] = [
    (Prop::TransitionDuration, "0s"),
    (Prop::TransitionTimingFunction, "ease"),
    (Prop::TransitionDelay, "0s"),
    (Prop::TransitionBehavior, "normal"),
    (Prop::TransitionProperty, "all"),
];

impl<'a> Cx<'a> {
    pub(super) fn word(&self, lo: usize, hi: usize) -> Option<Atom> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        let t = self.tk.toks.get(lo).filter(|t| lo + 1 == hi && t.kind == Tk::Ident)?;
        Some(lower_atom(self.tk.text(self.src, t)))
    }

    /// 時間（`ms` で読む）
    fn time(&mut self, lo: usize, hi: usize, negative: bool) -> Option<i32> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        let v = Math { src: self.src, tk: self.tk, units: self.units, names: &|_| None }.value(lo, hi, 0)?;
        let calc = self.tk.toks[lo].kind == Tk::Function;
        (v.ty == Type::Ms && (negative || calc || v.v >= 0.0)).then(|| ((if negative { v.v } else { v.v.max(0.0) }) as f32 + 0.0).to_bits() as i32)
    }

    fn real(&mut self, lo: usize, hi: usize) -> Option<i32> {
        self.number(lo, hi)
    }

    pub fn easing(&mut self, lo: usize, hi: usize) -> Option<Easing> {
        let tk = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if let Some(a) = self.word(lo, hi) {
            return Some(match a {
                k::EASE => Easing::EASE,
                k::LINEAR => Easing::Linear,
                k::EASE_IN => Easing::IN,
                k::EASE_OUT => Easing::OUT,
                k::EASE_IN_OUT => Easing::IN_OUT,
                k::STEP_START => Easing::Steps(1, StepPosition::JumpStart),
                k::STEP_END => Easing::Steps(1, StepPosition::JumpEnd),
                _ => return None,
            });
        }
        if lo >= hi || toks[lo].kind != Tk::Function || next(toks, lo, hi) != hi {
            return None;
        }
        let close = (toks[lo].c as usize).min(hi);
        // 引数をコンマで分ける
        let mut args: Vec<(usize, usize)> = Vec::new();
        let mut a = lo + 1;
        loop {
            let e = super::complex::comma_end(toks, a, close);
            args.push((a, e));
            if e >= close {
                break;
            }
            a = e + 1;
        }
        match lower_atom(tk.text(self.src, &toks[lo])) {
            k::CUBIC_BEZIER => {
                let mut v = [0; 4];
                if args.len() != 4 {
                    return None;
                }
                for (v, &(a, b)) in v.iter_mut().zip(&args) {
                    *v = self.real(a, b)?;
                }
                let unit = 0..=ONE;
                (unit.contains(&v[0]) && unit.contains(&v[2])).then_some(Easing::Cubic(v))
            }
            k::STEPS => {
                let pos = match args.get(1) {
                    Some(&(a, b)) => {
                        let w = self.word(a, b)?;
                        StepPosition::from_u8(StepPosition::TABLE.iter().find(|e| e.0 == w)?.1)
                    }
                    None => StepPosition::JumpEnd,
                };
                let n = self.integer(args[0].0, args[0].1)?;
                (args.len() <= 2 && n >= if pos == StepPosition::JumpNone { 2 } else { 1 }).then_some(Easing::Steps(n, pos))
            }
            k::LINEAR => {
                // 「出力 [入力%]{0,2}」の並び。書かれていない入力は、前後を等分する
                let mut pts: Vec<(Option<i32>, i32)> = Vec::new();
                for &(a, b) in &args {
                    let mut out = None;
                    let mut at: Vec<i32> = Vec::new();
                    let mut i = skip_ws(toks, a, b);
                    while i < b {
                        let e = next(toks, i, b);
                        if toks[i].kind == Tk::Percentage {
                            at.push(self.number_or_percent(i, e)?);
                        } else if out.is_none() {
                            out = Some(self.real(i, e)?);
                        } else {
                            return None;
                        }
                        i = skip_ws(toks, e, b);
                    }
                    let out = out?;
                    match at[..] {
                        [] => pts.push((None, out)),
                        [x] => pts.push((Some(x), out)),
                        [x, y] => pts.extend([(Some(x), out), (Some(y), out)]),
                        _ => return None,
                    }
                }
                let n = pts.len();
                pts[0].0.get_or_insert(0);
                pts[n - 1].0.get_or_insert(ONE);
                let mut flat: Vec<i32> = Vec::with_capacity(n * 2);
                let mut max = i32::MIN;
                for i in 0..n {
                    let x = match pts[i].0 {
                        Some(x) => x,
                        None => {
                            let end = (i..n).find(|&j| pts[j].0.is_some())?;
                            let to = pts[end].0?.max(max);
                            max + ((to - max) as i64 / (end - i + 1) as i64) as i32
                        }
                    };
                    max = max.max(x);
                    flat.extend([max, pts[i].1]);
                }
                Some(Easing::Points(self.arena.nums.intern(&flat)))
            }
            _ => None,
        }
    }

    fn keyword_of(&self, table: &[(Atom, u8)], lo: usize, hi: usize) -> Option<i32> {
        let a = self.word(lo, hi)?;
        table.iter().find(|e| e.0 == a && a != Atom::EMPTY).map(|e| e.1 as i32)
    }

    fn motion_item(&mut self, prop: Prop, lo: usize, hi: usize) -> Option<i32> {
        Some(match prop {
            Prop::AnimationDuration if self.word(lo, hi) == Some(k::AUTO) => 0,
            Prop::AnimationDuration | Prop::TransitionDuration => self.time(lo, hi, false)?,
            Prop::AnimationDelay | Prop::TransitionDelay => self.time(lo, hi, true)?,
            Prop::AnimationIterationCount if self.word(lo, hi) == Some(k::INFINITE) => INFINITE,
            Prop::AnimationIterationCount => self.real(lo, hi).filter(|&v| v >= 0)?,
            Prop::AnimationDirection => self.keyword_of(AnimationDirection::TABLE, lo, hi)?,
            Prop::AnimationFillMode => self.keyword_of(FillMode::TABLE, lo, hi)?,
            Prop::AnimationPlayState => self.keyword_of(PlayState::TABLE, lo, hi)?,
            Prop::TransitionBehavior => self.keyword_of(TransitionBehavior::TABLE, lo, hi)?,
            _ => return None,
        })
    }

    // アニメーションかプロパティの名前。none は NO_NAME
    fn motion_name(&mut self, prop: Prop, lo: usize, hi: usize) -> Option<u32> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        if lo + 1 != hi {
            return None;
        }
        let t = &self.tk.toks[lo];
        let s = self.tk.text(self.src, t);
        match t.kind {
            Tk::Ident => match lower_atom(s) {
                k::NONE => return Some(NO_NAME),
                k::INITIAL | k::INHERIT | k::UNSET | k::REVERT | k::REVERT_LAYER | k::DEFAULT => return None,
                _ => {}
            },
            Tk::String if prop == Prop::AnimationName => {}
            _ => return None,
        }
        Some(if prop == Prop::TransitionProperty && !s.starts_with("--") {
            self.arena.strs.intern(&s.to_ascii_lowercase())
        } else {
            self.arena.strs.intern(s)
        })
    }

    /// 並びの番号
    pub fn motion(&mut self, prop: Prop, lo: usize, hi: usize) -> Option<u32> {
        Some(match prop {
            Prop::AnimationTimingFunction | Prop::TransitionTimingFunction => {
                let list = self.list_of(lo, hi, |cx, a, b| cx.easing(a, b))?;
                self.arena.easings.intern(&list)
            }
            Prop::AnimationName | Prop::TransitionProperty => {
                let list = self.list_of(lo, hi, |cx, a, b| cx.motion_name(prop, a, b))?;
                // transition-property の none は、ほかと並べられない
                if prop == Prop::TransitionProperty && list.len() > 1 && list.contains(&NO_NAME) {
                    return None;
                }
                if prop == Prop::AnimationName && list == [NO_NAME] {
                    return Some(0);
                }
                self.arena.words.intern(&list)
            }
            Prop::AnimationTimeline => {
                let list = self.list_of(lo, hi, |cx, a, b| cx.timeline(a, b))?;
                self.arena.nums.intern(&list.concat())
            }
            Prop::AnimationRangeStart | Prop::AnimationRangeEnd => {
                let end = prop == Prop::AnimationRangeEnd;
                let list = self.list_of(lo, hi, |cx, a, b| cx.range_part(a, b, end).filter(|r| r.1 == b).map(|r| r.0))?;
                self.arena.nums.intern(&list.concat())
            }
            _ => {
                let list = self.list_of(lo, hi, |cx, a, b| cx.motion_item(prop, a, b))?;
                self.arena.nums.intern(&list)
            }
        })
    }
}

impl<'a, N: Names> DeclParser<'a, N> {
    // container: 名前 [/ 種類]
    pub(super) fn container(&mut self, lo: usize, hi: usize) -> bool {
        let tk = self.tk;
        let cut = (lo..hi).find(|&i| tk.toks[i].is_delim(b'/'));
        let name = cut.unwrap_or(hi);
        let kind = match cut {
            Some(i) => self.cx().container_type(i + 1, hi),
            None => Some(0),
        };
        let Some(kind) = kind.filter(|_| self.cx().container_name(lo, name).is_some()) else { return false };
        let (a, b) = trim(&tk.toks, lo, name);
        let v = self.raw_str(self.src.get(tk.toks[a].start as usize..tk.toks[b - 1].end as usize).unwrap_or("none"));
        self.push(Prop::ContainerName, v);
        self.push(Prop::ContainerType, Val::int(kind as i32));
        true
    }

    pub(super) fn motion(&mut self, animation: bool, lo: usize, hi: usize) -> bool {
        let parts: &[(Prop, &str)] = if animation { &ANIMATION } else { &TRANSITION };
        let tk = self.tk;
        let toks = &tk.toks;
        let mut texts: Vec<String> = parts.iter().map(|_| String::new()).collect();
        let mut a = lo;
        let mut first = true;
        loop {
            let e = super::complex::comma_end(toks, a, hi);
            let mut found: Vec<Option<(usize, usize)>> = parts.iter().map(|_| None).collect();
            let mut i = skip_ws(toks, a, e);
            if i >= e {
                return false;
            }
            while i < e {
                let b = next(toks, i, e);
                // 先にあるものほど優先して当てはめる。名前は最後
                let at = (0..parts.len()).find(|&n| {
                    found[n].is_none() && {
                        let mut cx = self.cx();
                        match parts[n].0 {
                            Prop::AnimationDuration if cx.word(i, b).is_some() => false,
                            p => cx.motion(p, i, b).is_some(),
                        }
                    }
                });
                let Some(at) = at else { return false };
                found[at] = Some((i, b));
                i = skip_ws(toks, b, e);
            }
            for (n, &(_, initial)) in parts.iter().enumerate() {
                if !first {
                    texts[n].push(',');
                }
                texts[n].push_str(match found[n] {
                    Some((a, b)) => self.src.get(toks[a].start as usize..toks[b - 1].end as usize).unwrap_or(initial),
                    None => initial,
                });
            }
            first = false;
            if e >= hi {
                break;
            }
            a = e + 1;
        }
        for (n, &(prop, _)) in parts.iter().enumerate() {
            let v = self.raw_str(&texts[n]);
            self.push(prop, v);
        }
        if animation {
            for (prop, initial) in [(Prop::AnimationTimeline, "auto"), (Prop::AnimationRangeStart, "normal"), (Prop::AnimationRangeEnd, "normal")] {
                let v = self.raw_str(initial);
                self.push(prop, v);
            }
        }
        true
    }
}
