//! DEFLATE（RFC 1951）、zlib（RFC 1950）、gzip（RFC 1952）の逐次展開

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

/// 圧縮データの包み方
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    /// 包みのない DEFLATE
    Raw,
    Zlib,
    Gzip,
    /// zlib か生の DEFLATE かを先頭 2 バイトで見分ける（`Content-Encoding: deflate` はどちらも実在する）
    Auto,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InflateError {
    /// zlib・gzip のヘッダが正しくない
    Header,
    /// ブロックの種類か、無圧縮ブロックの長さが正しくない
    Block,
    /// ハフマン符号の定義か、符号そのものが正しくない
    Code,
    /// まだ出力していない位置を参照している
    Distance,
    /// 検査値（CRC32・Adler-32・長さ）が合わない
    Checksum,
    /// データが途中で終わっている
    Truncated,
}

const WINDOW: usize = 32 * 1024;
/// 1 回に出す最大のバイト数。窓のうしろにこの分を足して確保する
const CHUNK: usize = 32 * 1024;

// 表の 1 要素: 上位 16 ビット = 値、次の 8 ビット = 種類、下位 8 ビット = 読み進めるビット数
const LIT_BITS: u32 = 11;
const DIST_BITS: u32 = 9;
const CODE_BITS: u32 = 7;
// 下位表は、長い符号 1 つにつき多くて 1 つ（大きさは 2^(15 - 上位のビット数)）
const LIT_SIZE: usize = (1 << LIT_BITS) + 288 * (1 << (15 - LIT_BITS));
const DIST_SIZE: usize = (1 << DIST_BITS) + 32 * (1 << (15 - DIST_BITS));
const CODE_SIZE: usize = 1 << CODE_BITS;

const OP_LITERAL: u32 = 0;
/// 長さ・距離。下位 4 ビットが追加で読むビット数
const OP_BASE: u32 = 0x10;
const OP_END: u32 = 0x20;
/// 下位表への案内。値が下位表の位置、ビット数が下位表の添字の幅
const OP_SUB: u32 = 0x40;
const OP_BAD: u32 = 0x80;

const fn entry(value: u32, op: u32, bits: u32) -> u32 {
    value << 16 | op << 8 | bits
}

// 割り当てのない符号。1 ビットも持っていないときに誤りと決めつけないよう、長さは 1 にしておく
const BAD: u32 = entry(0, OP_BAD, 1);

const LEN_BASE: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] =
    [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const CODE_ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

#[derive(Clone, Copy)]
enum Kind {
    /// 符号長の符号
    Code,
    /// リテラルと長さ
    Lit,
    Dist,
}

/// 符号長の並びから、ビット列で引く表を作る
fn build(lens: &[u8], table: &mut [u32], primary: u32, kind: Kind) -> Result<(), InflateError> {
    let mut count = [0u16; 16];
    for &len in lens {
        count[len as usize & 15] += 1;
    }
    count[0] = 0;
    let max = (1..16).rev().find(|&len| count[len] != 0).unwrap_or(0) as u32;
    // 符号の割り当てが多すぎないか、余っていないかを確かめる
    let mut left = 1i32;
    for &n in &count[1..] {
        left = (left << 1) - n as i32;
        if left < 0 {
            return Err(InflateError::Code);
        }
    }
    // 余りを許すのは、符号がないときと、長さ 1 の符号が 1 つだけのとき（距離を 1 種類しか使わないデータ）
    if left > 0 && (matches!(kind, Kind::Code) || max > 1) {
        return Err(InflateError::Code);
    }
    // 符号長の短い順、同じ長さなら記号の小さい順に並べる
    let mut next = [0u16; 16];
    for len in 1..15 {
        next[len + 1] = next[len] + count[len];
    }
    let mut sorted = [0u16; 320];
    for (symbol, &len) in lens.iter().enumerate() {
        if len != 0 {
            sorted[next[len as usize & 15] as usize] = symbol as u16;
            next[len as usize & 15] += 1;
        }
    }

    let size = 1usize << primary;
    table[..size].fill(BAD);
    let sub_bits = max.saturating_sub(primary);
    let mut sub_end = size;
    let mut sub_start = 0;
    let mut sub_prefix = usize::MAX;
    let mut code = 0u32;
    let mut index = 0;
    for len in 1..=max {
        for _ in 0..count[len as usize] {
            let symbol = sorted[index] as u32;
            index += 1;
            let (value, op) = match kind {
                Kind::Code => (symbol, OP_LITERAL),
                Kind::Lit => match symbol {
                    0..=255 => (symbol, OP_LITERAL),
                    256 => (0, OP_END),
                    257..=285 => {
                        (LEN_BASE[symbol as usize - 257] as u32, OP_BASE | LEN_EXTRA[symbol as usize - 257] as u32)
                    }
                    _ => (0, OP_BAD),
                },
                Kind::Dist => match symbol {
                    0..=29 => (DIST_BASE[symbol as usize] as u32, OP_BASE | DIST_EXTRA[symbol as usize] as u32),
                    _ => (0, OP_BAD),
                },
            };
            // 符号は上位ビットから並ぶが、ビット列は下位から読むので反転する
            let reversed = (code.reverse_bits() >> (32 - len)) as usize;
            if len <= primary {
                let e = entry(value, op, len);
                let mut i = reversed;
                while i < size {
                    table[i] = e;
                    i += 1 << len;
                }
            } else {
                let prefix = reversed & (size - 1);
                if prefix != sub_prefix {
                    // 同じ上位ビットを持つ符号は続けて現れる
                    sub_prefix = prefix;
                    sub_start = sub_end;
                    sub_end += 1 << sub_bits;
                    let Some(sub) = table.get_mut(sub_start..sub_end) else { return Err(InflateError::Code) };
                    sub.fill(BAD);
                    table[prefix] = entry(sub_start as u32, OP_SUB, sub_bits);
                }
                let e = entry(value, op, len - primary);
                let mut i = reversed >> primary;
                while i < 1 << sub_bits {
                    table[sub_start + i] = e;
                    i += 1 << (len - primary);
                }
            }
            code += 1;
        }
        code <<= 1;
    }
    Ok(())
}

/// 表を引く。手持ちのビットで符号が確定しなければ None
#[inline]
fn peek(table: &[u32], primary: u32, bitbuf: u64, bitcnt: u32) -> Option<(u32, u32)> {
    let mut e = table[bitbuf as usize & ((1 << primary) - 1)];
    let mut used = 0;
    if e >> 8 & OP_SUB != 0 {
        if bitcnt < primary {
            return None;
        }
        used = primary;
        e = *table.get((e >> 16) as usize + ((bitbuf >> primary) as usize & ((1 << (e & 0xFF)) - 1)))?;
    }
    used += e & 0xFF;
    if used > bitcnt { None } else { Some((e, used)) }
}

struct Tables {
    lit: Box<[u32; LIT_SIZE]>,
    dist: Box<[u32; DIST_SIZE]>,
    code: [u32; CODE_SIZE],
}

/// 0 で埋めた配列を、スタックを経由せずにヒープへ作る
fn zeroed<const N: usize>() -> Box<[u32; N]> {
    match vec![0u32; N].into_boxed_slice().try_into() {
        Ok(array) => array,
        Err(_) => unreachable!(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Header,
    Gzip,
    BlockHead,
    StoredLen,
    Stored,
    DynHead,
    DynCodes,
    DynLens,
    Codes,
    LenExtra,
    Dist,
    DistExtra,
    Copy,
    Trailer,
    Done,
    Failed(InflateError),
}

/// 逐次展開。入力をどこで区切って渡しても同じ結果になる
pub struct Inflate {
    format: Format,
    state: State,
    /// 最後のブロックを読んでいる
    last: bool,
    bitbuf: u64,
    bitcnt: u32,
    // 読みかけの一致。無圧縮ブロックの残りにも len を使う
    len: usize,
    dist: usize,
    extra: u32,
    // 動的ハフマンのヘッダ
    nlen: usize,
    ndist: usize,
    ncode: usize,
    have: usize,
    lens: [u8; 320],
    /// 表が固定ハフマンのものになっている
    fixed: bool,
    // ヘッダとトレーラの読みかけ
    scratch: [u8; 8],
    count: usize,
    stage: u8,
    flags: u8,
    // 出力の検査値と長さ
    check: u32,
    total: u32,
    tables: Tables,
    /// 直近 32KB（参照される窓）と、そのうしろの出力
    buf: Vec<u8>,
    pos: usize,
    /// 検査値に入れ終えた位置
    summed: usize,
}

impl Inflate {
    pub fn new(format: Format) -> Inflate {
        let tables = Tables { lit: zeroed(), dist: zeroed(), code: [0; CODE_SIZE] };
        Inflate {
            format,
            state: if format == Format::Raw { State::BlockHead } else { State::Header },
            last: false,
            bitbuf: 0,
            bitcnt: 0,
            len: 0,
            dist: 0,
            extra: 0,
            nlen: 0,
            ndist: 0,
            ncode: 0,
            have: 0,
            lens: [0; 320],
            fixed: false,
            scratch: [0; 8],
            count: 0,
            stage: 0,
            flags: 0,
            check: 0,
            total: 0,
            tables,
            buf: vec![0; WINDOW + CHUNK],
            pos: 0,
            summed: 0,
        }
    }

    /// 最後まで展開し終えた（検査値も合っていた）
    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// 入力を読めるだけ読み、展開できた分を返す。戻り値は（読んだバイト数、展開した分）。
    /// どちらも 0 になるまで、残りの入力で繰り返し呼ぶ。展開が終わったあとの入力は読まない。
    /// データに誤りがあっても、その手前までの分は先に返る
    pub fn step(&mut self, input: &[u8]) -> Result<(usize, &[u8]), InflateError> {
        let (used, out) = self.advance(input, CHUNK)?;
        Ok((used, &self.buf[out]))
    }

    /// 入力をすべて読み、展開できた分を順に `sink` へ渡す。戻り値は読んだバイト数
    pub fn feed(&mut self, mut input: &[u8], sink: &mut dyn FnMut(&[u8])) -> Result<usize, InflateError> {
        let mut total = 0;
        loop {
            let (used, out) = self.step(input)?;
            if used == 0 && out.is_empty() {
                return Ok(total);
            }
            if !out.is_empty() {
                sink(out);
            }
            total += used;
            input = &input[used..];
        }
    }

    /// 呼び出し側のバッファへ展開する。戻り値は（読んだバイト数、書いたバイト数）
    pub fn read(&mut self, input: &[u8], output: &mut [u8]) -> Result<(usize, usize), InflateError> {
        let (used, out) = self.advance(input, output.len())?;
        let len = out.len();
        output[..len].copy_from_slice(&self.buf[out]);
        Ok((used, len))
    }

    /// 入力の終わり。展開が終わっていなければ誤り
    pub fn finish(&self) -> Result<(), InflateError> {
        match self.state {
            State::Done => Ok(()),
            State::Failed(e) => Err(e),
            _ => Err(InflateError::Truncated),
        }
    }

    fn advance(&mut self, input: &[u8], limit: usize) -> Result<(usize, Range<usize>), InflateError> {
        if let State::Failed(e) = self.state {
            return Err(e);
        }
        // 出力の場所が尽きたら、直近 32KB を先頭へ寄せる
        if self.pos == self.buf.len() {
            self.buf.copy_within(self.pos - WINDOW.., 0);
            self.pos = WINDOW;
            self.summed = WINDOW;
        }
        let start = self.pos;
        let end = self.buf.len().min(start.saturating_add(limit));
        let mut used = 0;
        let result = self.run(input, &mut used, end);
        self.sum();
        if let Err(e) = result {
            self.state = State::Failed(e);
            // 誤りの手前までに展開できた分は先に返す。誤りは次の呼び出しで返る
            if self.pos == start {
                return Err(e);
            }
        }
        Ok((used, start..self.pos))
    }

    /// まだ入れていない出力を検査値に入れる
    fn sum(&mut self) {
        let out = &self.buf[self.summed..self.pos];
        match self.format {
            Format::Gzip => self.check = crc32(self.check, out),
            Format::Zlib => self.check = adler32(self.check, out),
            _ => {}
        }
        self.total = self.total.wrapping_add(out.len() as u32);
        self.summed = self.pos;
    }

    /// 状態を進める。入力か出力の場所が尽きたら Ok で戻る
    fn run(&mut self, input: &[u8], ip: &mut usize, end: usize) -> Result<(), InflateError> {
        // n ビットたまるまで読む。入力が尽きたら、状態を残して戻る
        macro_rules! need {
            ($n:expr) => {{
                let n: u32 = $n;
                while self.bitcnt < n {
                    let Some(&b) = input.get(*ip) else { return Ok(()) };
                    self.bitbuf |= (b as u64) << self.bitcnt;
                    self.bitcnt += 8;
                    *ip += 1;
                }
            }};
        }
        macro_rules! take {
            ($n:expr) => {{
                let n: u32 = $n;
                let value = (self.bitbuf & ((1u64 << n) - 1)) as u32;
                self.bitbuf >>= n;
                self.bitcnt -= n;
                value
            }};
        }
        // 表を引いて 1 符号読む
        macro_rules! symbol {
            ($table:expr, $primary:expr) => {
                loop {
                    if let Some((e, used)) = peek(&$table[..], $primary, self.bitbuf, self.bitcnt) {
                        self.bitbuf >>= used;
                        self.bitcnt -= used;
                        break e;
                    }
                    let Some(&b) = input.get(*ip) else { return Ok(()) };
                    self.bitbuf |= (b as u64) << self.bitcnt;
                    self.bitcnt += 8;
                    *ip += 1;
                }
            };
        }

        loop {
            match self.state {
                State::Header => {
                    while self.count < 2 {
                        let Some(&b) = input.get(*ip) else { return Ok(()) };
                        *ip += 1;
                        self.scratch[self.count] = b;
                        self.count += 1;
                    }
                    let [cmf, flg, ..] = self.scratch;
                    let zlib = cmf & 0x0F == 8 && cmf >> 4 <= 7 && (cmf as u32 * 256 + flg as u32) % 31 == 0;
                    match self.format {
                        Format::Gzip => {
                            if (cmf, flg) != (0x1F, 0x8B) {
                                return Err(InflateError::Header);
                            }
                            self.check = crc32(0, &self.scratch[..2]);
                            self.state = State::Gzip;
                        }
                        Format::Auto if !zlib => {
                            // 生の DEFLATE だった。読んだ 2 バイトはビット列の先頭として使う
                            self.format = Format::Raw;
                            self.bitbuf = cmf as u64 | (flg as u64) << 8;
                            self.bitcnt = 16;
                            self.state = State::BlockHead;
                        }
                        _ => {
                            // 辞書つき（FDICT）は扱わない
                            if !zlib || flg & 0x20 != 0 {
                                return Err(InflateError::Header);
                            }
                            self.format = Format::Zlib;
                            self.check = 1;
                            self.state = State::BlockHead;
                        }
                    }
                }
                State::Gzip => {
                    // stage 0: 固定部分 1: 追加フィールドの長さ 2: 追加フィールド 3: 名前 4: コメント 5: ヘッダの CRC
                    let Some(&b) = input.get(*ip) else { return Ok(()) };
                    let mut next = false;
                    match self.stage {
                        0 => {
                            match self.count {
                                2 if b != 8 => return Err(InflateError::Header),
                                3 if b & 0xE0 != 0 => return Err(InflateError::Header),
                                3 => self.flags = b,
                                _ => {}
                            }
                            self.count += 1;
                            if self.count == 10 {
                                (next, self.count) = (true, 0);
                            }
                        }
                        1 if self.flags & 4 != 0 => {
                            self.scratch[self.count] = b;
                            self.count += 1;
                            if self.count == 2 {
                                (next, self.count) = (true, 0);
                                self.len = u16::from_le_bytes([self.scratch[0], self.scratch[1]]) as usize;
                            }
                        }
                        2 if self.flags & 4 != 0 && self.len > 0 => {
                            self.len -= 1;
                            next = self.len == 0;
                        }
                        3 if self.flags & 8 != 0 => next = b == 0,
                        4 if self.flags & 16 != 0 => next = b == 0,
                        5 if self.flags & 2 != 0 => {
                            self.scratch[self.count] = b;
                            self.count += 1;
                            if self.count == 2 {
                                if u16::from_le_bytes([self.scratch[0], self.scratch[1]]) != self.check as u16 {
                                    return Err(InflateError::Header);
                                }
                                self.stage = 6;
                            }
                            *ip += 1;
                            continue;
                        }
                        6.. => {
                            (self.check, self.count, self.len) = (0, 0, 0);
                            self.state = State::BlockHead;
                            continue;
                        }
                        // このフィールドはない。バイトを読まずに次へ
                        _ => {
                            self.stage += 1;
                            continue;
                        }
                    }
                    *ip += 1;
                    self.check = crc32(self.check, &[b]);
                    self.stage += next as u8;
                }
                State::BlockHead => {
                    if self.last {
                        // 端数のビットを捨てて、バイトの境目に合わせる
                        take!(self.bitcnt % 8);
                        self.count = 0;
                        self.state = State::Trailer;
                        continue;
                    }
                    need!(3);
                    self.last = take!(1) != 0;
                    match take!(2) {
                        0 => {
                            take!(self.bitcnt % 8);
                            self.state = State::StoredLen;
                        }
                        1 => {
                            if !self.fixed {
                                let mut lens = [8u8; 288];
                                lens[144..256].fill(9);
                                lens[256..280].fill(7);
                                build(&lens, &mut self.tables.lit[..], LIT_BITS, Kind::Lit)?;
                                build(&[5; 32], &mut self.tables.dist[..], DIST_BITS, Kind::Dist)?;
                                self.fixed = true;
                            }
                            self.state = State::Codes;
                        }
                        2 => self.state = State::DynHead,
                        _ => return Err(InflateError::Block),
                    }
                }
                State::StoredLen => {
                    need!(32);
                    let len = take!(16);
                    if take!(16) != len ^ 0xFFFF {
                        return Err(InflateError::Block);
                    }
                    self.len = len as usize;
                    self.state = State::Stored;
                }
                State::Stored => {
                    if self.len == 0 {
                        self.state = State::BlockHead;
                        continue;
                    }
                    if self.pos == end {
                        return Ok(());
                    }
                    // ビット列として読み込み済みのバイトがあれば先に出す
                    if self.bitcnt >= 8 {
                        self.buf[self.pos] = take!(8) as u8;
                        self.pos += 1;
                        self.len -= 1;
                        continue;
                    }
                    let n = self.len.min(end - self.pos).min(input.len() - *ip);
                    if n == 0 {
                        return Ok(());
                    }
                    self.buf[self.pos..self.pos + n].copy_from_slice(&input[*ip..*ip + n]);
                    self.pos += n;
                    *ip += n;
                    self.len -= n;
                }
                State::DynHead => {
                    need!(14);
                    self.nlen = take!(5) as usize + 257;
                    self.ndist = take!(5) as usize + 1;
                    self.ncode = take!(4) as usize + 4;
                    if self.nlen > 286 || self.ndist > 30 {
                        return Err(InflateError::Code);
                    }
                    self.lens[..19].fill(0);
                    self.have = 0;
                    self.state = State::DynCodes;
                }
                State::DynCodes => {
                    while self.have < self.ncode {
                        need!(3);
                        self.lens[CODE_ORDER[self.have] as usize] = take!(3) as u8;
                        self.have += 1;
                    }
                    build(&self.lens[..19], &mut self.tables.code, CODE_BITS, Kind::Code)?;
                    self.have = 0;
                    self.state = State::DynLens;
                }
                State::DynLens => {
                    let total = self.nlen + self.ndist;
                    while self.have < total {
                        // 繰り返しの符号は、回数のビットまでそろってから読み進める
                        let Some((e, used)) = peek(&self.tables.code, CODE_BITS, self.bitbuf, self.bitcnt) else {
                            need!(self.bitcnt + 1);
                            continue;
                        };
                        if e >> 8 & 0xFF != OP_LITERAL {
                            return Err(InflateError::Code);
                        }
                        let symbol = e >> 16;
                        let (extra, base) = match symbol {
                            0..=15 => (0, 1),
                            16 => (2, 3),
                            17 => (3, 3),
                            _ => (7, 11),
                        };
                        need!(used + extra);
                        take!(used);
                        let repeat = base + take!(extra) as usize;
                        let value = match symbol {
                            0..=15 => symbol as u8,
                            16 if self.have == 0 => return Err(InflateError::Code),
                            16 => self.lens[self.have - 1],
                            _ => 0,
                        };
                        if self.have + repeat > total {
                            return Err(InflateError::Code);
                        }
                        self.lens[self.have..self.have + repeat].fill(value);
                        self.have += repeat;
                    }
                    // ブロックの終わりの符号がなければ読み終われない
                    if self.lens[256] == 0 {
                        return Err(InflateError::Code);
                    }
                    build(&self.lens[..self.nlen], &mut self.tables.lit[..], LIT_BITS, Kind::Lit)?;
                    build(&self.lens[self.nlen..total], &mut self.tables.dist[..], DIST_BITS, Kind::Dist)?;
                    self.fixed = false;
                    self.state = State::Codes;
                }
                State::Codes => {
                    // 入力と出力に余裕があるうちは、境界を気にしない速いループで読む
                    if input.len() - *ip >= FAST_INPUT && end - self.pos >= FAST_OUTPUT {
                        if self.fast(input, ip, end)? {
                            self.state = State::BlockHead;
                        }
                        continue;
                    }
                    if self.pos == end {
                        return Ok(());
                    }
                    let e = symbol!(self.tables.lit, LIT_BITS);
                    let op = e >> 8 & 0xFF;
                    if op == OP_LITERAL {
                        self.buf[self.pos] = (e >> 16) as u8;
                        self.pos += 1;
                    } else if op & OP_BASE != 0 {
                        self.len = (e >> 16) as usize;
                        self.extra = op & 0x0F;
                        self.state = State::LenExtra;
                    } else if op == OP_END {
                        self.state = State::BlockHead;
                    } else {
                        return Err(InflateError::Code);
                    }
                }
                State::LenExtra => {
                    need!(self.extra);
                    self.len += take!(self.extra) as usize;
                    self.state = State::Dist;
                }
                State::Dist => {
                    let e = symbol!(self.tables.dist, DIST_BITS);
                    let op = e >> 8 & 0xFF;
                    if op & OP_BASE == 0 {
                        return Err(InflateError::Code);
                    }
                    self.dist = (e >> 16) as usize;
                    self.extra = op & 0x0F;
                    self.state = State::DistExtra;
                }
                State::DistExtra => {
                    need!(self.extra);
                    self.dist += take!(self.extra) as usize;
                    if self.dist > self.pos {
                        return Err(InflateError::Distance);
                    }
                    self.state = State::Copy;
                }
                State::Copy => {
                    let n = self.len.min(end - self.pos);
                    for i in self.pos..self.pos + n {
                        self.buf[i] = self.buf[i - self.dist];
                    }
                    self.pos += n;
                    self.len -= n;
                    if self.len > 0 {
                        return Ok(());
                    }
                    self.state = State::Codes;
                }
                State::Trailer => {
                    let size = match self.format {
                        Format::Gzip => 8,
                        Format::Zlib => 4,
                        _ => 0,
                    };
                    while self.count < size {
                        need!(8);
                        self.scratch[self.count] = take!(8) as u8;
                        self.count += 1;
                    }
                    self.sum();
                    let [a, b, c, d, e, f, g, h] = self.scratch;
                    let ok = match self.format {
                        Format::Gzip => {
                            u32::from_le_bytes([a, b, c, d]) == self.check
                                && u32::from_le_bytes([e, f, g, h]) == self.total
                        }
                        Format::Zlib => u32::from_be_bytes([a, b, c, d]) == self.check,
                        _ => true,
                    };
                    if !ok {
                        return Err(InflateError::Checksum);
                    }
                    self.state = State::Done;
                }
                State::Done => return Ok(()),
                State::Failed(e) => return Err(e),
            }
        }
    }

    /// リテラルと一致を続けて読む。入力を 8 バイトずつ先読みし、出力もはみ出して書くので、
    /// 両方に余裕があるときだけ呼ぶ。ブロックの終わりまで読んだら true
    fn fast(&mut self, input: &[u8], ip: &mut usize, end: usize) -> Result<bool, InflateError> {
        const LIT_MASK: u64 = (1 << LIT_BITS) - 1;
        const DIST_MASK: u64 = (1 << DIST_BITS) - 1;
        let lit = &*self.tables.lit;
        let dist_table = &*self.tables.dist;
        let buf = &mut self.buf[..];
        let mut bitbuf = self.bitbuf;
        let mut bitcnt = self.bitcnt;
        let mut i = *ip;
        let mut pos = self.pos;
        let in_end = input.len() - FAST_INPUT;
        let out_end = end - FAST_OUTPUT;

        // 8 バイト読んで、入るだけ（56 ビット以上になるまで）足す
        macro_rules! refill {
            () => {
                let Some(&bytes) = input[i..].first_chunk::<8>() else { break Ok(false) };
                let word = u64::from_le_bytes(bytes);
                bitbuf |= word << bitcnt;
                i += ((63 - bitcnt) >> 3) as usize;
                bitcnt |= 56;
            };
        }
        macro_rules! drop_bits {
            ($n:expr) => {
                let n = $n;
                bitbuf >>= n;
                bitcnt -= n;
            };
        }

        let result = loop {
            if i > in_end || pos > out_end {
                break Ok(false);
            }
            refill!();
            let mut e = lit[(bitbuf & LIT_MASK) as usize];
            if e & 0xFF00 == 0 {
                // リテラルは続くことが多いので、読み足さずに 3 つまで読む
                drop_bits!(e & 0xFF);
                buf[pos] = (e >> 16) as u8;
                pos += 1;
                e = lit[(bitbuf & LIT_MASK) as usize];
                if e & 0xFF00 == 0 {
                    drop_bits!(e & 0xFF);
                    buf[pos] = (e >> 16) as u8;
                    pos += 1;
                    e = lit[(bitbuf & LIT_MASK) as usize];
                    if e & 0xFF00 == 0 {
                        drop_bits!(e & 0xFF);
                        buf[pos] = (e >> 16) as u8;
                        pos += 1;
                        continue;
                    }
                }
                // このあと長さと距離で最大 48 ビット使う
                refill!();
            }
            if e >> 8 & OP_SUB != 0 {
                let index = (e >> 16) as usize + ((bitbuf >> LIT_BITS) as usize & ((1 << (e & 0xFF)) - 1));
                drop_bits!(LIT_BITS);
                e = lit[index];
            }
            drop_bits!(e & 0xFF);
            let op = e >> 8 & 0xFF;
            if op == OP_LITERAL {
                buf[pos] = (e >> 16) as u8;
                pos += 1;
                continue;
            }
            if op & OP_BASE == 0 {
                break if op == OP_END { Ok(true) } else { Err(InflateError::Code) };
            }
            let extra = op & 0x0F;
            let len = (e >> 16) as usize + (bitbuf & ((1 << extra) - 1)) as usize;
            drop_bits!(extra);

            let mut d = dist_table[(bitbuf & DIST_MASK) as usize];
            if d >> 8 & OP_SUB != 0 {
                let index = (d >> 16) as usize + ((bitbuf >> DIST_BITS) as usize & ((1 << (d & 0xFF)) - 1));
                drop_bits!(DIST_BITS);
                d = dist_table[index];
            }
            drop_bits!(d & 0xFF);
            let op = d >> 8 & 0xFF;
            if op & OP_BASE == 0 {
                break Err(InflateError::Code);
            }
            let extra = op & 0x0F;
            let dist = (d >> 16) as usize + (bitbuf & ((1 << extra) - 1)) as usize;
            drop_bits!(extra);
            if dist > pos {
                break Err(InflateError::Distance);
            }

            let stop = pos + len;
            let mut src = pos - dist;
            if dist == 1 {
                let b = buf[src];
                buf[pos..stop].fill(b);
                pos = stop;
                continue;
            }
            if dist < 8 {
                // 短い周期の繰り返し。周期の倍数で 8 以上の距離になるまで 1 バイトずつ写せば、
                // そこから先は 8 バイトずつ写しても同じ結果になる
                let wide = dist * 8usize.div_ceil(dist);
                let head = stop.min(pos + wide);
                while pos < head {
                    buf[pos] = buf[src];
                    src += 1;
                    pos += 1;
                }
                if pos == stop {
                    continue;
                }
                src = pos - wide;
            }
            // 8 バイトずつ、読んでは書く。はみ出した分は、あとで上書きされる。
            // 短い一致が多いので、最初の 16 バイトは長さを見ずに写す
            for _ in 0..2 {
                let Some(&word) = buf[src..].first_chunk::<8>() else { break };
                let Some(dst) = buf[pos..].first_chunk_mut::<8>() else { break };
                *dst = word;
                src += 8;
                pos += 8;
            }
            while pos < stop {
                let Some(&word) = buf[src..].first_chunk::<8>() else { break };
                let Some(dst) = buf[pos..].first_chunk_mut::<8>() else { break };
                *dst = word;
                src += 8;
                pos += 8;
            }
            pos = stop;
        };

        // 先読みして使わなかったバイトは入力へ戻す
        let back = ((bitcnt / 8) as usize).min(i - *ip);
        i -= back;
        bitcnt -= back as u32 * 8;
        self.bitbuf = bitbuf & ((1u64 << bitcnt) - 1);
        self.bitcnt = bitcnt;
        self.pos = pos;
        *ip = i;
        result
    }
}

/// 速いループに入るのに要る入力の残り（1 周で 8 バイトの読み込みを 2 回する）
const FAST_INPUT: usize = 16;
/// 速いループに入るのに要る出力の空き（リテラル 2 つ + 最長の一致 258 + はみ出し 16 より多く）
const FAST_OUTPUT: usize = 280;

/// 全体が手元にあるデータを一度に展開する。`max` バイトを超えたら None
pub fn decompress(format: Format, data: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut inflate = Inflate::new(format);
    let mut over = false;
    inflate
        .feed(data, &mut |chunk| {
            over |= out.len() + chunk.len() > max;
            if !over {
                out.extend_from_slice(chunk);
            }
        })
        .ok()?;
    inflate.finish().ok()?;
    (!over).then_some(out)
}

// ---- 検査値 ----

/// 16 バイトずつ進める CRC-32 の表
static CRC_TABLE: [[u32; 256]; 16] = {
    let mut table = [[0u32; 256]; 16];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[0][i] = c;
        i += 1;
    }
    let mut i = 0;
    while i < 256 {
        let mut k = 1;
        while k < 16 {
            let prev = table[k - 1][i];
            table[k][i] = table[0][(prev & 0xFF) as usize] ^ (prev >> 8);
            k += 1;
        }
        i += 1;
    }
    table
};

/// CRC-32（gzip、PNG と同じもの）。`crc` は前回の戻り値、最初は 0
// 呼び出し側へ展開されると、ループが半分ほどの速さになる（計測した）ので、展開させない
#[inline(never)]
pub fn crc32(crc: u32, data: &[u8]) -> u32 {
    let t = &CRC_TABLE;
    let mut c = !crc;
    let mut chunks = data.chunks_exact(16);
    for chunk in &mut chunks {
        let a = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) ^ c;
        let b = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let d = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        let e = u32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
        c = t[15][(a & 0xFF) as usize]
            ^ t[14][(a >> 8 & 0xFF) as usize]
            ^ t[13][(a >> 16 & 0xFF) as usize]
            ^ t[12][(a >> 24) as usize]
            ^ t[11][(b & 0xFF) as usize]
            ^ t[10][(b >> 8 & 0xFF) as usize]
            ^ t[9][(b >> 16 & 0xFF) as usize]
            ^ t[8][(b >> 24) as usize]
            ^ t[7][(d & 0xFF) as usize]
            ^ t[6][(d >> 8 & 0xFF) as usize]
            ^ t[5][(d >> 16 & 0xFF) as usize]
            ^ t[4][(d >> 24) as usize]
            ^ t[3][(e & 0xFF) as usize]
            ^ t[2][(e >> 8 & 0xFF) as usize]
            ^ t[1][(e >> 16 & 0xFF) as usize]
            ^ t[0][(e >> 24) as usize];
    }
    for &b in chunks.remainder() {
        c = t[0][((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

/// Adler-32。`adler` は前回の戻り値、最初は 1
pub fn adler32(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xFFFF, adler >> 16);
    // 5552 バイトまでなら、途中で余りを取らなくても 32 ビットに収まる
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}
