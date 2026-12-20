// CFF・CFF2 のアウトライン。Type 2 charstring を 3 次ベジェの並びにする
use alloc::vec::Vec;

const MAX_DEPTH: u32 = 10;
const MAX_STEPS: u32 = 200_000;
const MAX_STACK: usize = 513;

/// 輪郭の線分。座標は、フォント単位の 64 倍
#[derive(Clone, Copy, Debug)]
pub enum Seg {
    Move(i32, i32),
    Line(i32, i32),
    Cubic([i32; 6]),
    Close,
}

#[derive(Clone, Copy, Default)]
struct Index {
    count: usize,
    off_size: usize,
    offsets: usize, // オフセット配列の位置
    data: usize,    // 1 つめの中身の 1 つ前（オフセットは 1 から数える）
    end: usize,
}

fn be(d: &[u8], at: usize, n: usize) -> Option<usize> {
    let s = d.get(at..at.checked_add(n)?)?;
    Some(s.iter().fold(0usize, |a, &b| a << 8 | b as usize))
}

fn index(d: &[u8], at: usize, v2: bool) -> Option<Index> {
    let (count, head) = if v2 { (be(d, at, 4)?, 4) } else { (be(d, at, 2)?, 2) };
    if count == 0 {
        return Some(Index { end: at + head, ..Index::default() });
    }
    let off_size = be(d, at + head, 1)?;
    if !(1..=4).contains(&off_size) {
        return None;
    }
    let offsets = at + head + 1;
    let data = offsets + (count + 1) * off_size - 1;
    let last = be(d, offsets + count * off_size, off_size)?;
    let end = data.checked_add(last)?;
    d.get(..end)?;
    Some(Index { count, off_size, offsets, data, end })
}

impl Index {
    fn get<'a>(&self, d: &'a [u8], i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let a = be(d, self.offsets + i * self.off_size, self.off_size)?;
        let b = be(d, self.offsets + (i + 1) * self.off_size, self.off_size)?;
        d.get(self.data + a..self.data + b)
    }
}

// DICT を (演算子, 最初のオペランドたち) の並びにする
fn dict(d: &[u8]) -> Vec<(u16, Vec<i32>)> {
    let mut out = Vec::new();
    let mut args: Vec<i32> = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let b = d[i];
        i += 1;
        match b {
            0..=21 => {
                let op = if b == 12 {
                    let n = d.get(i).copied().unwrap_or(0);
                    i += 1;
                    0x0C00 | n as u16
                } else {
                    b as u16
                };
                out.push((op, core::mem::take(&mut args)));
            }
            28 => {
                if let Some(v) = be(d, i, 2) {
                    args.push(v as u16 as i16 as i32);
                }
                i += 2;
            }
            29 => {
                if let Some(v) = be(d, i, 4) {
                    args.push(v as u32 as i32);
                }
                i += 4;
            }
            30 => {
                // 実数。値は使わない
                while i < d.len() {
                    let n = d[i];
                    i += 1;
                    if n & 15 == 15 || n >> 4 == 15 {
                        break;
                    }
                }
                args.push(0);
            }
            32..=246 => args.push(b as i32 - 139),
            247..=250 => {
                args.push((b as i32 - 247) * 256 + d.get(i).copied().unwrap_or(0) as i32 + 108);
                i += 1;
            }
            251..=254 => {
                args.push(-(b as i32 - 251) * 256 - d.get(i).copied().unwrap_or(0) as i32 - 108);
                i += 1;
            }
            _ => {}
        }
    }
    out
}

struct Fd {
    subrs: Option<Index>,
    vsindex: usize,
}

pub struct Cff {
    at: usize,
    v2: bool,
    charstrings: Index,
    gsubrs: Index,
    fds: Vec<Fd>,
    /// CFF2 の変化量の表（表の先頭から）
    vstore: Option<usize>,
    select: Option<usize>, // FDSelect の位置（表の先頭から）
    select_format: u8,
}

fn private_subrs(d: &[u8], table: usize, v2: bool, ops: &[(u16, Vec<i32>)]) -> Option<Fd> {
    let Some((_, p)) = ops.iter().find(|o| o.0 == 18) else { return Some(Fd { subrs: None, vsindex: 0 }) };
    let (size, off) = (*p.first()? as usize, *p.get(1)? as usize);
    let private = d.get(table + off..table + off + size)?;
    let vsindex = dict(private).iter().find(|o| o.0 == 22).and_then(|o| o.1.first().copied()).unwrap_or(0).max(0) as usize;
    let subrs = dict(private).iter().find(|o| o.0 == 19).and_then(|o| o.1.first().copied()).and_then(|o| index(d, table + off + o as usize, v2));
    Some(Fd { subrs, vsindex })
}

impl Cff {
    pub fn open(d: &[u8], at: usize, len: usize, v2: bool) -> Option<Cff> {
        let t = d.get(at..at + len)?;
        let hdr = *t.get(2)? as usize;
        let (top_ops, gsub_at) = if v2 {
            let top_len = be(t, 3, 2)?;
            (dict(t.get(hdr..hdr + top_len)?), hdr + top_len)
        } else {
            let name = index(t, hdr, false)?;
            let top = index(t, name.end, false)?;
            let strings = index(t, top.end, false)?;
            (dict(top.get(t, 0)?), strings.end)
        };
        let gsubrs = index(t, gsub_at, v2)?;
        let cs_at = top_ops.iter().find(|o| o.0 == 17)?.1.first().copied()? as usize;
        let charstrings = index(t, cs_at, v2)?;
        let mut fds = Vec::new();
        let fd_array = top_ops.iter().find(|o| o.0 == 0x0C24).and_then(|o| o.1.first().copied());
        match fd_array {
            Some(a) => {
                let arr = index(t, a as usize, v2)?;
                for i in 0..arr.count.min(256) {
                    fds.push(private_subrs(t, 0, v2, &dict(arr.get(t, i)?))?);
                }
            }
            None => fds.push(private_subrs(t, 0, v2, &top_ops)?),
        }
        let select = top_ops.iter().find(|o| o.0 == 0x0C25).and_then(|o| o.1.first().copied()).map(|v| v as usize);
        let select_format = match select {
            Some(s) => *t.get(s)?,
            None => 0,
        };
        // 以降は表の先頭からの位置で引く。表の外を読まないよう、持ち主が表の範囲を渡す
        let vstore = top_ops.iter().find(|o| o.0 == 24 && v2).and_then(|o| o.1.first().copied()).map(|v| v as usize + 2);
        Some(Cff { at, v2, charstrings, gsubrs, fds, vstore, select, select_format })
    }

    pub fn glyphs(&self) -> usize {
        self.charstrings.count
    }

    fn fd_of(&self, t: &[u8], gid: usize) -> usize {
        let Some(s) = self.select else { return 0 };
        let fd = match self.select_format {
            0 => t.get(s + 1 + gid).map(|&b| b as usize),
            3 => (|| {
                let n = be(t, s + 1, 2)?;
                for r in 0..n {
                    let first = be(t, s + 3 + r * 3, 2)?;
                    let next = be(t, s + 3 + (r + 1) * 3, 2)?;
                    if gid >= first && gid < next {
                        return be(t, s + 5 + r * 3, 1);
                    }
                }
                None
            })(),
            4 => (|| {
                let n = be(t, s + 1, 4)?;
                for r in 0..n {
                    let first = be(t, s + 5 + r * 6, 4)?;
                    let next = be(t, s + 5 + (r + 1) * 6, 4)?;
                    if gid >= first && gid < next {
                        return be(t, s + 9 + r * 6, 2);
                    }
                }
                None
            })(),
            _ => None,
        };
        fd.unwrap_or(0).min(self.fds.len().saturating_sub(1))
    }

    /// gid の輪郭を segs に足す。coords は可変フォントの軸の位置
    pub fn outline(&self, data: &[u8], gid: usize, coords: &[i16], segs: &mut Vec<Seg>) -> Option<()> {
        let t = data.get(self.at..)?;
        let code = self.charstrings.get(t, gid)?;
        let fd = &self.fds[self.fd_of(t, gid)];
        let mut run = Run {
            t,
            cff: self,
            local: fd.subrs,
            store: self.vstore.and_then(|at| crate::var::Store::read(t, at, coords)),
            set: fd.vsindex,
            stack: Vec::new(),
            x: 0,
            y: 0,
            stems: 0,
            open: false,
            first: true,
            steps: 0,
            segs,
            done: false,
        };
        run.exec(code, 0)?;
        run.close();
        Some(())
    }
}

struct Run<'a, 'b> {
    t: &'a [u8],
    cff: &'a Cff,
    local: Option<Index>,
    store: Option<crate::var::Store>,
    set: usize,
    stack: Vec<i64>, // 1/64 単位
    x: i64,
    y: i64,
    stems: usize,
    open: bool,
    first: bool, // 最初の演算子（幅の引数がありうる）
    steps: u32,
    segs: &'b mut Vec<Seg>,
    done: bool,
}

fn bias(n: usize) -> i64 {
    if n < 1240 { 107 } else if n < 33900 { 1131 } else { 32768 }
}

impl Run<'_, '_> {
    fn close(&mut self) {
        if self.open {
            self.segs.push(Seg::Close);
            self.open = false;
        }
    }

    fn move_to(&mut self, dx: i64, dy: i64) {
        self.close();
        self.x += dx;
        self.y += dy;
        self.segs.push(Seg::Move(self.x as i32, self.y as i32));
        self.open = true;
    }

    fn line(&mut self, dx: i64, dy: i64) {
        self.x += dx;
        self.y += dy;
        self.segs.push(Seg::Line(self.x as i32, self.y as i32));
    }

    fn curve(&mut self, a: [i64; 6]) {
        let (x1, y1) = (self.x + a[0], self.y + a[1]);
        let (x2, y2) = (x1 + a[2], y1 + a[3]);
        self.x = x2 + a[4];
        self.y = y2 + a[5];
        self.segs.push(Seg::Cubic([x1 as i32, y1 as i32, x2 as i32, y2 as i32, self.x as i32, self.y as i32]));
    }

    // 幅の引数があれば捨てる（最初の演算子だけ）。expected は幅がないときの引数の数（None は偶数個）
    fn trim_width(&mut self, expected: Option<usize>) {
        if !self.first {
            return;
        }
        self.first = false;
        if self.cff.v2 {
            return;
        }
        let extra = match expected {
            Some(n) => self.stack.len() > n,
            None => self.stack.len() % 2 == 1,
        };
        if extra && !self.stack.is_empty() {
            self.stack.remove(0);
        }
    }

    fn exec(&mut self, code: &[u8], depth: u32) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut i = 0;
        while i < code.len() && !self.done {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return None;
            }
            let b = code[i];
            i += 1;
            if self.stack.len() > MAX_STACK {
                return None;
            }
            match b {
                32..=246 => self.stack.push((b as i64 - 139) << 6),
                247..=250 => {
                    self.stack.push(((b as i64 - 247) * 256 + *code.get(i)? as i64 + 108) << 6);
                    i += 1;
                }
                251..=254 => {
                    self.stack.push((-(b as i64 - 251) * 256 - *code.get(i)? as i64 - 108) << 6);
                    i += 1;
                }
                255 => {
                    let v = be(code, i, 4)? as u32 as i32 as i64;
                    self.stack.push((v * 64) >> 16);
                    i += 4;
                }
                28 => {
                    self.stack.push((be(code, i, 2)? as u16 as i16 as i64) << 6);
                    i += 2;
                }
                1 | 3 | 18 | 23 => {
                    self.trim_width(None);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    self.trim_width(None);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    i += self.stems.div_ceil(8);
                }
                21 => {
                    self.trim_width(Some(2));
                    let n = self.stack.len();
                    if n < 2 {
                        return None;
                    }
                    let (dx, dy) = (self.stack[n - 2], self.stack[n - 1]);
                    self.move_to(dx, dy);
                    self.stack.clear();
                }
                22 => {
                    self.trim_width(Some(1));
                    let dx = *self.stack.last()?;
                    self.move_to(dx, 0);
                    self.stack.clear();
                }
                4 => {
                    self.trim_width(Some(1));
                    let dy = *self.stack.last()?;
                    self.move_to(0, dy);
                    self.stack.clear();
                }
                5 => {
                    let s = core::mem::take(&mut self.stack);
                    for p in s.chunks_exact(2) {
                        self.line(p[0], p[1]);
                    }
                }
                6 | 7 => {
                    let s = core::mem::take(&mut self.stack);
                    let mut horizontal = b == 6;
                    for &v in &s {
                        if horizontal { self.line(v, 0) } else { self.line(0, v) }
                        horizontal = !horizontal;
                    }
                }
                8 => {
                    let s = core::mem::take(&mut self.stack);
                    for c in s.chunks_exact(6) {
                        self.curve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    }
                }
                24 => {
                    let s = core::mem::take(&mut self.stack);
                    let n = s.len().checked_sub(2)?;
                    for c in s[..n].chunks_exact(6) {
                        self.curve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    }
                    self.line(s[n], s[n + 1]);
                }
                25 => {
                    let s = core::mem::take(&mut self.stack);
                    let n = s.len().checked_sub(6)?;
                    for p in s[..n].chunks_exact(2) {
                        self.line(p[0], p[1]);
                    }
                    self.curve([s[n], s[n + 1], s[n + 2], s[n + 3], s[n + 4], s[n + 5]]);
                }
                26 => {
                    let s = core::mem::take(&mut self.stack);
                    let (mut dx1, rest) = if s.len() % 4 == 1 { (s[0], &s[1..]) } else { (0, &s[..]) };
                    for c in rest.chunks_exact(4) {
                        self.curve([dx1, c[0], c[1], c[2], 0, c[3]]);
                        dx1 = 0;
                    }
                }
                27 => {
                    let s = core::mem::take(&mut self.stack);
                    let (mut dy1, rest) = if s.len() % 4 == 1 { (s[0], &s[1..]) } else { (0, &s[..]) };
                    for c in rest.chunks_exact(4) {
                        self.curve([c[0], dy1, c[1], c[2], c[3], 0]);
                        dy1 = 0;
                    }
                }
                30 | 31 => {
                    let s = core::mem::take(&mut self.stack);
                    let mut horizontal = b == 31;
                    let mut k = 0;
                    while k + 4 <= s.len() {
                        let last = s.len() - k == 5;
                        let extra = if last { s[k + 4] } else { 0 };
                        if horizontal {
                            self.curve([s[k], 0, s[k + 1], s[k + 2], extra, s[k + 3]]);
                        } else {
                            self.curve([0, s[k], s[k + 1], s[k + 2], s[k + 3], extra]);
                        }
                        horizontal = !horizontal;
                        k += 4;
                    }
                }
                10 | 29 => {
                    let n = self.stack.pop()?;
                    let (index, bias) = if b == 10 {
                        let l = self.local?;
                        (l, bias(l.count))
                    } else {
                        (self.cff.gsubrs, bias(self.cff.gsubrs.count))
                    };
                    let sub = index.get(self.t, ((n >> 6) + bias) as usize)?;
                    self.exec(sub, depth + 1)?;
                }
                11 => return Some(()),
                15 if self.cff.v2 => self.set = (self.stack.pop()? >> 6) as usize,
                16 if self.cff.v2 => {
                    let n = (self.stack.pop()? >> 6) as usize;
                    let set = self.store.as_ref()?.sets.get(self.set)?;
                    let base = self.stack.len().checked_sub(n.checked_mul(set.len() + 1)?)?;
                    for i in 0..n {
                        let from = base + n + i * set.len();
                        let add: f32 = set.iter().zip(&self.stack[from..]).map(|(s, &v)| s * v as f32).sum();
                        self.stack[base + i] += add as i64;
                    }
                    self.stack.truncate(base + n);
                }
                14 => {
                    self.trim_width(Some(0));
                    self.close();
                    self.done = true;
                    return Some(());
                }
                12 => {
                    let op = *code.get(i)?;
                    i += 1;
                    let s = core::mem::take(&mut self.stack);
                    match op {
                        34 if s.len() >= 7 => {
                            self.curve([s[0], 0, s[1], s[2], s[3], 0]);
                            self.curve([s[4], 0, s[5], -s[2], s[6], 0]);
                        }
                        35 if s.len() >= 12 => {
                            self.curve([s[0], s[1], s[2], s[3], s[4], s[5]]);
                            self.curve([s[6], s[7], s[8], s[9], s[10], s[11]]);
                        }
                        36 if s.len() >= 9 => {
                            self.curve([s[0], s[1], s[2], s[3], s[4], 0]);
                            self.curve([s[5], 0, s[6], s[7], s[8], -(s[1] + s[3] + s[7])]);
                        }
                        37 if s.len() >= 11 => {
                            let dx = s[0] + s[2] + s[4] + s[6] + s[8];
                            let dy = s[1] + s[3] + s[5] + s[7] + s[9];
                            self.curve([s[0], s[1], s[2], s[3], s[4], s[5]]);
                            let last = if dx.abs() > dy.abs() { [s[10], -dy] } else { [-dx, s[10]] };
                            self.curve([s[6], s[7], s[8], s[9], last[0], last[1]]);
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }
}
