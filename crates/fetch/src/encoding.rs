//! 文字コードの判定と、UTF-8 への変換（WHATWG Encoding Standard）

use alloc::vec::Vec;

use crate::encoding_gen::{
    BIG5, BIG5_PLANE2, EUC_KR, GB18030, GB18030_RANGES, SINGLE_BYTE, SINGLE_BYTE_NAMES, JIS0208, JIS0208_EXT, JIS0208_EXT_START, JIS0208_MAIN_END, JIS0212, JIS0212_START, LABEL_TEXT, LABELS, NAMES,
    WINDOWS_1252,
};

/// 変換できる文字コード
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    ShiftJis,
    EucJp,
    Iso2022Jp,
    Windows1252,
    /// windows-125x・ISO-8859-x・KOI8 など 1 バイトの文字コード（SINGLE_BYTE の番号）
    SingleByte(u8),
    EucKr,
    Big5,
    Gbk,
    Gb18030,
    XUserDefined,
}

/// ラベルから文字コードが決まらなかった理由
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LabelError {
    /// 仕様にある文字コードだが、変換を持っていない（名前つき）
    Unsupported(&'static str),
    /// 仕様にないラベル
    Unknown,
}

fn is_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
            Encoding::ShiftJis => "Shift_JIS",
            Encoding::EucJp => "EUC-JP",
            Encoding::Iso2022Jp => "ISO-2022-JP",
            Encoding::Windows1252 => "windows-1252",
            Encoding::SingleByte(i) => SINGLE_BYTE_NAMES[i as usize],
            Encoding::EucKr => "EUC-KR",
            Encoding::Big5 => "Big5",
            Encoding::Gbk => "GBK",
            Encoding::Gb18030 => "gb18030",
            Encoding::XUserDefined => "x-user-defined",
        }
    }

    /// ラベル（`charset=` の値など）から文字コードを得る。前後の空白と大文字小文字は無視する
    pub fn for_label(label: &[u8]) -> Result<Encoding, LabelError> {
        let name = label_name(label).ok_or(LabelError::Unknown)?;
        Ok(match name {
            "UTF-8" => Encoding::Utf8,
            "UTF-16LE" => Encoding::Utf16Le,
            "UTF-16BE" => Encoding::Utf16Be,
            "Shift_JIS" => Encoding::ShiftJis,
            "EUC-JP" => Encoding::EucJp,
            "ISO-2022-JP" => Encoding::Iso2022Jp,
            "windows-1252" => Encoding::Windows1252,
            "EUC-KR" => Encoding::EucKr,
            "Big5" => Encoding::Big5,
            "GBK" => Encoding::Gbk,
            "gb18030" => Encoding::Gb18030,
            "x-user-defined" => Encoding::XUserDefined,
            _ => match SINGLE_BYTE_NAMES.iter().position(|&n| n == name) {
                Some(i) => Encoding::SingleByte(i as u8),
                None => return Err(LabelError::Unsupported(name)),
            },
        })
    }
}

/// ラベルが指す文字コードの、仕様上の名前
pub fn label_name(label: &[u8]) -> Option<&'static str> {
    let start = label.iter().position(|&b| !is_space(b))?;
    let end = label.iter().rposition(|&b| !is_space(b))? + 1;
    let label = &label[start..end];
    let mut key = [0u8; 32];
    let key = key.get_mut(..label.len())?;
    for (k, b) in key.iter_mut().zip(label) {
        *k = b.to_ascii_lowercase();
    }
    let text = LABEL_TEXT.as_bytes();
    let found =
        LABELS.binary_search_by(|&(pos, len, _)| text[pos as usize..pos as usize + len as usize].cmp(key)).ok()?;
    Some(NAMES[LABELS[found].2 as usize])
}

/// 先頭の BOM が示す文字コードと、BOM の長さ
pub fn bom(bytes: &[u8]) -> Option<(Encoding, usize)> {
    match bytes {
        [0xEF, 0xBB, 0xBF, ..] => Some((Encoding::Utf8, 3)),
        [0xFE, 0xFF, ..] => Some((Encoding::Utf16Be, 2)),
        [0xFF, 0xFE, ..] => Some((Encoding::Utf16Le, 2)),
        _ => None,
    }
}

// ---- 変換 ----

/// 1 文字分を読んだ結果
enum Seq {
    /// 文字と、使ったバイト数
    Char(u32, usize),
    /// 2 文字（Big5 の一部の番号）と、使ったバイト数
    Pair(u32, u32, usize),
    /// 誤り。捨てるバイト数
    Bad(usize),
    /// 続きのバイトが要る
    More,
}

#[inline]
fn jis0208(pointer: usize) -> u32 {
    if pointer < JIS0208_MAIN_END {
        JIS0208[pointer] as u32
    } else {
        pointer.checked_sub(JIS0208_EXT_START).and_then(|i| JIS0208_EXT.get(i)).copied().unwrap_or(0) as u32
    }
}

#[inline]
fn jis0212(pointer: usize) -> u32 {
    pointer.checked_sub(JIS0212_START).and_then(|i| JIS0212.get(i)).copied().unwrap_or(0) as u32
}

#[inline]
fn shift_jis_seq(s: &[u8]) -> Seq {
    let b = s[0];
    match b {
        0..=0x80 => Seq::Char(b as u32, 1),
        0xA1..=0xDF => Seq::Char(0xFF61 - 0xA1 + b as u32, 1),
        0x81..=0x9F | 0xE0..=0xFC => {
            let Some(&t) = s.get(1) else { return Seq::More };
            if matches!(t, 0x40..=0x7E | 0x80..=0xFC) {
                let lead = (b - if b < 0xA0 { 0x81 } else { 0xC1 }) as usize;
                let pointer = lead * 188 + (t - if t < 0x7F { 0x40 } else { 0x41 }) as usize;
                // 外字の領域は私用領域に割り当てる
                if (8836..=10715).contains(&pointer) {
                    return Seq::Char(0xE000 - 8836 + pointer as u32, 2);
                }
                let c = jis0208(pointer);
                if c != 0 {
                    return Seq::Char(c, 2);
                }
            }
            // 2 バイト目が ASCII なら、それは次の文字として読み直す
            Seq::Bad(if t < 0x80 { 1 } else { 2 })
        }
        _ => Seq::Bad(1),
    }
}

#[inline]
fn euc_jp_seq(s: &[u8]) -> Seq {
    let b = s[0];
    if b < 0x80 {
        return Seq::Char(b as u32, 1);
    }
    if !matches!(b, 0x8E | 0x8F | 0xA1..=0xFE) {
        return Seq::Bad(1);
    }
    let Some(&t) = s.get(1) else { return Seq::More };
    // 最後に見たバイトが ASCII なら、それは次の文字として読み直す
    let bad = |last: u8, len: usize| Seq::Bad(if last < 0x80 { len - 1 } else { len });
    match b {
        0x8E => match t {
            0xA1..=0xDF => Seq::Char(0xFF61 - 0xA1 + t as u32, 2),
            _ => bad(t, 2),
        },
        0x8F => {
            if !(0xA1..=0xFE).contains(&t) {
                return bad(t, 2);
            }
            let Some(&u) = s.get(2) else { return Seq::More };
            if (0xA1..=0xFE).contains(&u) {
                let c = jis0212((t - 0xA1) as usize * 94 + (u - 0xA1) as usize);
                if c != 0 {
                    return Seq::Char(c, 3);
                }
            }
            bad(u, 3)
        }
        _ => {
            if (0xA1..=0xFE).contains(&t) {
                let c = jis0208((b - 0xA1) as usize * 94 + (t - 0xA1) as usize);
                if c != 0 {
                    return Seq::Char(c, 2);
                }
            }
            bad(t, 2)
        }
    }
}

#[inline]
fn windows_1252_seq(s: &[u8]) -> Seq {
    let b = s[0];
    Seq::Char(if (0x80..0xA0).contains(&b) { WINDOWS_1252[(b - 0x80) as usize] as u32 } else { b as u32 }, 1)
}

#[inline]
fn single_byte_seq(s: &[u8], table: &[u16; 128]) -> Seq {
    let b = s[0];
    if b < 0x80 {
        return Seq::Char(b as u32, 1);
    }
    match table[(b - 0x80) as usize] {
        0 => Seq::Bad(1),
        c => Seq::Char(c as u32, 1),
    }
}

#[inline]
fn x_user_defined_seq(s: &[u8]) -> Seq {
    let b = s[0];
    Seq::Char(if b < 0x80 { b as u32 } else { 0xF780 + b as u32 - 0x80 }, 1)
}

#[inline]
fn euc_kr_seq(s: &[u8]) -> Seq {
    let b = s[0];
    if b < 0x80 {
        return Seq::Char(b as u32, 1);
    }
    if !(0x81..=0xFE).contains(&b) {
        return Seq::Bad(1);
    }
    let Some(&t) = s.get(1) else { return Seq::More };
    if (0x41..=0xFE).contains(&t) {
        let c = EUC_KR.get((b - 0x81) as usize * 190 + (t - 0x41) as usize).copied().unwrap_or(0);
        if c != 0 {
            return Seq::Char(c as u32, 2);
        }
    }
    // 2 バイト目が ASCII なら、それは次の文字として読み直す
    Seq::Bad(if t < 0x80 { 1 } else { 2 })
}

#[inline]
fn big5_seq(s: &[u8]) -> Seq {
    let b = s[0];
    if b < 0x80 {
        return Seq::Char(b as u32, 1);
    }
    if !(0x81..=0xFE).contains(&b) {
        return Seq::Bad(1);
    }
    let Some(&t) = s.get(1) else { return Seq::More };
    if matches!(t, 0x40..=0x7E | 0xA1..=0xFE) {
        let off = if t < 0x7F { 0x40 } else { 0x62 };
        let p = (b - 0x81) as usize * 157 + (t - off) as usize;
        match p {
            1133 => return Seq::Pair(0xCA, 0x304, 2),
            1135 => return Seq::Pair(0xCA, 0x30C, 2),
            1164 => return Seq::Pair(0xEA, 0x304, 2),
            1166 => return Seq::Pair(0xEA, 0x30C, 2),
            _ => {}
        }
        let c = BIG5.get(p).copied().unwrap_or(0) as u32;
        if c != 0 {
            let plane2 = BIG5_PLANE2.get(p / 32).is_some_and(|w| w >> (p % 32) & 1 != 0);
            return Seq::Char(if plane2 { 0x20000 | c } else { c }, 2);
        }
    }
    Seq::Bad(if t < 0x80 { 1 } else { 2 })
}

/// GBK と gb18030（GBK の復号は gb18030 と同じ）
#[inline]
fn gb18030_seq(s: &[u8]) -> Seq {
    let b = s[0];
    if b < 0x80 {
        return Seq::Char(b as u32, 1);
    }
    if b == 0x80 {
        return Seq::Char(0x20AC, 1);
    }
    if b == 0xFF {
        return Seq::Bad(1);
    }
    let Some(&t) = s.get(1) else { return Seq::More };
    if (0x30..=0x39).contains(&t) {
        let Some(&c3) = s.get(2) else { return Seq::More };
        // 続きが合わなければ、先頭だけ捨てて 2 バイト目から読み直す
        if !(0x81..=0xFE).contains(&c3) {
            return Seq::Bad(1);
        }
        let Some(&c4) = s.get(3) else { return Seq::More };
        if !(0x30..=0x39).contains(&c4) {
            return Seq::Bad(1);
        }
        let p = (((b - 0x81) as u32 * 10 + (t - 0x30) as u32) * 126 + (c3 - 0x81) as u32) * 10 + (c4 - 0x30) as u32;
        let c = if (39420..189000).contains(&p) || p > 1237575 {
            0
        } else if p == 7457 {
            0xE7C7
        } else {
            let i = GB18030_RANGES.partition_point(|r| r.0 <= p);
            let r = GB18030_RANGES[i - 1];
            r.1 + p - r.0
        };
        return if c != 0 { Seq::Char(c, 4) } else { Seq::Bad(4) };
    }
    if matches!(t, 0x40..=0x7E | 0x80..=0xFE) {
        let off = if t < 0x7F { 0x40 } else { 0x41 };
        let c = GB18030.get((b - 0x81) as usize * 190 + (t - off) as usize).copied().unwrap_or(0);
        if c != 0 {
            return Seq::Char(c as u32, 2);
        }
    }
    Seq::Bad(if t < 0x80 { 1 } else { 2 })
}

#[inline]
fn utf16_seq(s: &[u8], big_endian: bool) -> Seq {
    let unit = |i: usize| {
        let pair = [s[i], s[i + 1]];
        (if big_endian { u16::from_be_bytes(pair) } else { u16::from_le_bytes(pair) }) as u32
    };
    if s.len() < 2 {
        return Seq::More;
    }
    let high = unit(0);
    match high {
        0xD800..=0xDBFF => {
            if s.len() < 4 {
                return Seq::More;
            }
            let low = unit(2);
            // 対にならなかった 2 つ目は、次の文字として読み直す
            if (0xDC00..=0xDFFF).contains(&low) {
                Seq::Char(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00), 4)
            } else {
                Seq::Bad(2)
            }
        }
        0xDC00..=0xDFFF => Seq::Bad(2),
        _ => Seq::Char(high, 2),
    }
}

/// 変換した UTF-8 をためる場所。中身に触れる手段を絞るために、モジュールを分けている
mod out {
    use alloc::vec::Vec;

    const SIZE: usize = 16 * 1024;

    /// いっぱいになるたびに呼び出し側へ渡すバッファ。`buf[..len]` はいつも正しい UTF-8
    pub struct Out {
        buf: Vec<u8>,
        len: usize,
    }

    /// 先頭から続く ASCII の長さ
    #[inline]
    fn ascii_run(s: &[u8]) -> usize {
        let mut n = 0;
        // 8 バイトずつ、最上位ビットをまとめて見る
        for chunk in s.chunks_exact(8) {
            let word =
                u64::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
            let high = word & 0x8080_8080_8080_8080;
            if high != 0 {
                return n + (high.trailing_zeros() / 8) as usize;
            }
            n += 8;
        }
        n + s[n..].iter().take_while(|&&b| b < 0x80).count()
    }

    impl Out {
        pub fn new() -> Out {
            Out { buf: Vec::new(), len: 0 }
        }

        /// 1 文字書く。空きは呼び出し側が `reserve` で確かめておく（なければ書かない）
        #[inline]
        pub fn push(&mut self, c: u32) {
            // 文字にならない値は来ないはずだが、来ても正しい UTF-8 を保つ
            let c = char::from_u32(c).unwrap_or('\u{FFFD}');
            if let Some(dst) = self.buf.get_mut(self.len..self.len + 4) {
                self.len += c.encode_utf8(dst).len();
            }
        }

        /// 先頭から続く ASCII を、空きに入るだけ写す。戻り値は写したバイト数
        #[inline]
        pub fn push_ascii_run(&mut self, input: &[u8]) -> usize {
            let n = ascii_run(input).min(self.buf.len() - self.len);
            self.buf[self.len..self.len + n].copy_from_slice(&input[..n]);
            self.len += n;
            n
        }

        pub fn flush(&mut self, sink: &mut dyn FnMut(&str)) {
            if self.len > 0 {
                let bytes = &self.buf[..self.len];
                debug_assert!(core::str::from_utf8(bytes).is_ok());
                // SAFETY: buf[..len] に書くのは push（char を encode_utf8 したもの）と
                // push_ascii_run（0x80 未満のバイトだけ）で、どちらも文字を丸ごと書いてから len を進める。
                // フィールドはこのモジュールの外から触れない。
                // ここで検査し直すと、日本語のページの変換が 4 割ほど遅くなる（計測した）
                sink(unsafe { core::str::from_utf8_unchecked(bytes) });
                self.len = 0;
            }
        }

        /// あと 4 バイト書けるようにする
        #[inline]
        pub fn reserve(&mut self, sink: &mut dyn FnMut(&str)) {
            if self.buf.len() < SIZE {
                self.buf.resize(SIZE, 0);
            }
            if self.len + 4 > SIZE {
                self.flush(sink);
            }
        }
    }
}

use out::Out;

#[derive(Clone, Copy, PartialEq)]
enum Iso {
    Ascii,
    Roman,
    Katakana,
    Lead,
    Trail,
    EscapeStart,
    Escape,
}

/// バイト列を UTF-8 へ逐次変換する。変換できないバイトは U+FFFD になる
pub struct Decoder {
    encoding: Encoding,
    // 文字の途中で入力が切れたときの端数
    pending: [u8; 8],
    pending_len: usize,
    // ISO-2022-JP の状態
    iso: Iso,
    iso_out: Iso,
    iso_lead: u8,
    iso_output: bool,
    out: Out,
    // 変換できないバイトがあった（fatal の判定用）
    errors: bool,
}

impl Decoder {
    pub fn new(encoding: Encoding) -> Decoder {
        Decoder {
            encoding,
            pending: [0; 8],
            pending_len: 0,
            iso: Iso::Ascii,
            iso_out: Iso::Ascii,
            iso_lead: 0,
            iso_output: false,
            out: Out::new(),
            errors: false,
        }
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// 文字の途中で入力が切れたときの端数
    pub fn pending(&self) -> &[u8] {
        &self.pending[..self.pending_len]
    }

    /// ISO-2022-JP の状態を 1 つの整数にしたもの（他の文字コードでは 0）。ストリームの途中で
    /// Decoder を作り直すときに `set_state` へ渡す
    pub fn state(&self) -> u32 {
        const ALL: [Iso; 7] = [Iso::Ascii, Iso::Roman, Iso::Katakana, Iso::Lead, Iso::Trail, Iso::EscapeStart, Iso::Escape];
        let ix = |i: Iso| ALL.iter().position(|&a| a == i).unwrap_or(0) as u32;
        ix(self.iso) | ix(self.iso_out) << 3 | (self.iso_output as u32) << 6 | (self.iso_lead as u32) << 8
    }

    pub fn set_state(&mut self, v: u32) {
        const ALL: [Iso; 7] = [Iso::Ascii, Iso::Roman, Iso::Katakana, Iso::Lead, Iso::Trail, Iso::EscapeStart, Iso::Escape];
        self.iso = ALL[(v & 7).min(6) as usize];
        self.iso_out = ALL[(v >> 3 & 7).min(6) as usize];
        self.iso_output = v >> 6 & 1 != 0;
        self.iso_lead = (v >> 8) as u8;
    }

    /// U+FFFD にした誤りがあったか（読んだら戻す）
    pub fn take_error(&mut self) -> bool {
        core::mem::take(&mut self.errors)
    }

    fn bad(&mut self) {
        self.errors = true;
        self.out.push(0xFFFD);
    }

    /// 届いた分を変換して `sink` に渡す。UTF-8 で誤りのない部分は、入力をそのまま渡す
    pub fn feed(&mut self, input: &[u8], sink: &mut dyn FnMut(&str)) {
        match self.encoding {
            Encoding::Utf8 => self.utf8(input, sink),
            Encoding::ShiftJis => self.run(input, sink, true, shift_jis_seq),
            Encoding::EucJp => self.run(input, sink, true, euc_jp_seq),
            Encoding::Windows1252 => self.run(input, sink, true, windows_1252_seq),
            Encoding::SingleByte(i) => {
                let t = &SINGLE_BYTE[i as usize];
                self.run(input, sink, true, |s| single_byte_seq(s, t))
            }
            Encoding::EucKr => self.run(input, sink, true, euc_kr_seq),
            Encoding::Big5 => self.run(input, sink, true, big5_seq),
            Encoding::Gbk | Encoding::Gb18030 => self.run(input, sink, true, gb18030_seq),
            Encoding::XUserDefined => self.run(input, sink, true, x_user_defined_seq),
            Encoding::Utf16Le => self.run(input, sink, false, |s| utf16_seq(s, false)),
            Encoding::Utf16Be => self.run(input, sink, false, |s| utf16_seq(s, true)),
            Encoding::Iso2022Jp => self.iso_2022_jp(input, sink),
        }
    }

    /// 入力の終わり。文字の途中で終わっていたら U+FFFD を出す
    pub fn finish(&mut self, sink: &mut dyn FnMut(&str)) {
        if self.pending_len > 0 {
            self.pending_len = 0;
            {
            self.errors = true;
            sink("\u{FFFD}");
        }
        }
        if self.encoding == Encoding::Iso2022Jp {
            self.out.reserve(sink);
            match self.iso {
                Iso::EscapeStart | Iso::Trail => self.bad(),
                Iso::Escape => {
                    // ESC の次の 1 バイトは、ESC の前の状態で読み直す
                    self.bad();
                    self.iso = self.iso_out;
                    self.out.reserve(sink);
                    self.iso_byte(self.iso_lead);
                    if self.iso == Iso::Trail {
                        self.out.reserve(sink);
                        self.bad();
                    }
                }
                _ => {}
            }
            self.iso = self.iso_out;
            self.out.flush(sink);
        }
    }

    fn utf8(&mut self, mut input: &[u8], sink: &mut dyn FnMut(&str)) {
        // 前回の端数に 1 バイトずつ足して、1 文字を確定する
        while self.pending_len > 0 {
            let len = self.pending_len;
            let (valid, bad) = match core::str::from_utf8(&self.pending[..len]) {
                Ok(s) => {
                    sink(s);
                    (len, 0)
                }
                Err(e) => match e.error_len() {
                    Some(n) => (e.valid_up_to(), n),
                    None => {
                        let Some((&b, rest)) = input.split_first() else { return };
                        self.pending[len] = b;
                        self.pending_len = len + 1;
                        input = rest;
                        continue;
                    }
                },
            };
            if bad > 0 {
                {
            self.errors = true;
            sink("\u{FFFD}");
        }
            }
            self.pending.copy_within(valid + bad..len, 0);
            self.pending_len = len - valid - bad;
        }
        let mut chunks = input.utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            if !chunk.valid().is_empty() {
                sink(chunk.valid());
            }
            let bad = chunk.invalid();
            if bad.is_empty() {
                continue;
            }
            // 入力の終わりにかかった文字は、続きを待つ
            let incomplete = core::str::from_utf8(bad).is_err_and(|e| e.error_len().is_none());
            if chunks.peek().is_none() && incomplete {
                self.pending[..bad.len()].copy_from_slice(bad);
                self.pending_len = bad.len();
            } else {
                {
            self.errors = true;
            sink("\u{FFFD}");
        }
            }
        }
    }

    /// 1 文字ずつ読む文字コードの共通部分。`ascii` なら ASCII の連続をまとめて写す
    #[inline(always)]
    fn run(&mut self, input: &[u8], sink: &mut dyn FnMut(&str), ascii: bool, seq: impl Fn(&[u8]) -> Seq) {
        let mut i = 0;
        // 前回の端数に続きを足して、1 文字を確定する
        while self.pending_len > 0 {
            let p = self.pending_len;
            let n = (input.len() - i).min(4);
            let mut tmp = [0u8; 8];
            tmp[..p].copy_from_slice(&self.pending[..p]);
            tmp[p..p + n].copy_from_slice(&input[i..i + n]);
            self.out.reserve(sink);
            let used = match seq(&tmp[..p + n]) {
                Seq::Char(c, used) => {
                    self.out.push(c);
                    used
                }
                Seq::Pair(a, b, used) => {
                    self.out.push(a);
                    self.out.push(b);
                    used
                }
                Seq::Bad(used) => {
                    self.bad();
                    used
                }
                Seq::More => {
                    // 続きを足しても足りない。端数は 3 バイトまでなので、あふれない
                    let len = (p + n).min(self.pending.len());
                    self.pending[..len].copy_from_slice(&tmp[..len]);
                    self.pending_len = len;
                    self.out.flush(sink);
                    return;
                }
            };
            if used >= p {
                i += used - p;
                self.pending_len = 0;
            } else {
                self.pending.copy_within(used..p, 0);
                self.pending_len = p - used;
            }
        }
        while i < input.len() {
            self.out.reserve(sink);
            if ascii && input[i] < 0x80 {
                i += self.out.push_ascii_run(&input[i..]);
                continue;
            }
            match seq(&input[i..]) {
                Seq::Char(c, used) => {
                    self.out.push(c);
                    i += used;
                }
                Seq::Pair(a, b, used) => {
                    self.out.push(a);
                    self.out.push(b);
                    i += used;
                }
                Seq::Bad(used) => {
                    self.bad();
                    i += used;
                }
                Seq::More => {
                    let rest = &input[i..];
                    let len = rest.len().min(self.pending.len());
                    self.pending[..len].copy_from_slice(&rest[..len]);
                    self.pending_len = len;
                    break;
                }
            }
        }
        self.out.flush(sink);
    }

    fn iso_2022_jp(&mut self, input: &[u8], sink: &mut dyn FnMut(&str)) {
        for &byte in input {
            // 読み直しになるのは多くて 2 バイト
            let mut queue = [byte, 0];
            let mut len = 1;
            while len > 0 {
                let b = queue[0];
                queue[0] = queue[1];
                len -= 1;
                self.out.reserve(sink);
                // 読み直しが出るのは ESC の途中だけで、そのとき待ちは空になっている
                let (back, n) = self.iso_byte(b);
                if n > 0 {
                    queue = back;
                    len = n;
                }
            }
        }
        self.out.flush(sink);
    }

    /// ISO-2022-JP の 1 バイトを進める。読み直すバイトがあれば返す
    fn iso_byte(&mut self, b: u8) -> ([u8; 2], usize) {
        const NONE: ([u8; 2], usize) = ([0; 2], 0);
        match self.iso {
            Iso::EscapeStart => {
                if b == 0x24 || b == 0x28 {
                    self.iso_lead = b;
                    self.iso = Iso::Escape;
                    return NONE;
                }
                self.iso_output = false;
                self.iso = self.iso_out;
                self.bad();
                return ([b, 0], 1);
            }
            Iso::Escape => {
                let lead = core::mem::take(&mut self.iso_lead);
                let next = match (lead, b) {
                    (0x28, 0x42) => Iso::Ascii,
                    (0x28, 0x4A) => Iso::Roman,
                    (0x28, 0x49) => Iso::Katakana,
                    (0x24, 0x40 | 0x42) => Iso::Lead,
                    _ => {
                        self.iso_output = false;
                        self.iso = self.iso_out;
                        self.bad();
                        return ([lead, b], 2);
                    }
                };
                self.iso = next;
                self.iso_out = next;
                // 文字を挟まずに切り替えが続いたら誤り
                if core::mem::replace(&mut self.iso_output, true) {
                    self.bad();
                }
                return NONE;
            }
            Iso::Trail => {
                if b == 0x1B {
                    self.iso = Iso::EscapeStart;
                    self.bad();
                    return NONE;
                }
                self.iso = Iso::Lead;
                let mut c = 0;
                if (0x21..=0x7E).contains(&b) {
                    c = jis0208((self.iso_lead - 0x21) as usize * 94 + (b - 0x21) as usize);
                }
                if c == 0 {
                    self.bad();
                } else {
                    self.out.push(c);
                }
                return NONE;
            }
            _ => {}
        }
        if b == 0x1B {
            self.iso = Iso::EscapeStart;
            return NONE;
        }
        self.iso_output = false;
        let plain = b < 0x80 && b != 0x0E && b != 0x0F;
        let c = match self.iso {
            Iso::Roman if b == 0x5C => 0xA5,
            Iso::Roman if b == 0x7E => 0x203E,
            Iso::Ascii | Iso::Roman if plain => b as u32,
            Iso::Katakana if (0x21..=0x5F).contains(&b) => 0xFF61 - 0x21 + b as u32,
            Iso::Lead if (0x21..=0x7E).contains(&b) => {
                self.iso_lead = b;
                self.iso = Iso::Trail;
                return NONE;
            }
            _ => {
                self.bad();
                return NONE;
            }
        };
        self.out.push(c);
        NONE
    }
}

// ---- HTML の <meta> の事前走査 ----

/// HTML の先頭から `<meta>` の文字コード指定を探す（HTML Standard の prescan）。
/// 見つかったラベルが未対応の文字コードなら `Err(名前)`
pub fn prescan(bytes: &[u8]) -> Option<Result<Encoding, &'static str>> {
    // UTF-16 の XML 宣言
    if bytes.starts_with(&[0x3C, 0, 0x3F, 0, 0x78, 0]) {
        return Some(Ok(Encoding::Utf16Le));
    }
    if bytes.starts_with(&[0, 0x3C, 0, 0x3F, 0, 0x78]) {
        return Some(Ok(Encoding::Utf16Be));
    }
    if let Some(found) = xml_encoding(bytes) {
        return Some(found);
    }
    let mut p = Prescan { s: bytes, pos: 0 };
    while p.pos < bytes.len() {
        let rest = &bytes[p.pos..];
        if rest.starts_with(b"<!--") {
            // 開始の "--" がそのまま終了の "--" を兼ねてもよい
            let end = rest[2..].windows(3).position(|w| w == b"-->")?;
            p.pos += 2 + end + 3;
            continue;
        }
        if rest.len() >= 6 && rest[..5].eq_ignore_ascii_case(b"<meta") && (is_space(rest[5]) || rest[5] == b'/') {
            p.pos += 5;
            if let Some(found) = p.meta()? {
                return Some(found);
            }
            continue;
        }
        match rest {
            [b'<', b'/', c, ..] | [b'<', c, ..] if c.is_ascii_alphabetic() => {
                p.pos += rest.iter().position(|&b| is_space(b) || b == b'>')?;
                while p.attribute()?.is_some() {}
            }
            [b'<', b'!' | b'/' | b'?', ..] => p.pos += rest.iter().position(|&b| b == b'>')?,
            _ => {}
        }
        p.pos += 1;
    }
    None
}

struct Prescan<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> Prescan<'a> {
    // 入力が尽きたら None（走査をやめる）
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn skip_spaces(&mut self, slash: bool) -> Option<u8> {
        loop {
            let b = self.peek()?;
            if !(is_space(b) || slash && b == b'/') {
                return Some(b);
            }
            self.pos += 1;
        }
    }

    /// 属性を 1 つ読む。外側の None は入力切れ、内側の None は属性の終わり
    fn attribute(&mut self) -> Option<Option<(&'a [u8], &'a [u8])>> {
        if self.skip_spaces(true)? == b'>' {
            return Some(None);
        }
        let start = self.pos;
        let name = loop {
            let b = self.peek()?;
            if b == b'=' && self.pos > start {
                let name = &self.s[start..self.pos];
                self.pos += 1;
                break name;
            }
            if is_space(b) {
                let name = &self.s[start..self.pos];
                if self.skip_spaces(false)? != b'=' {
                    return Some(Some((name, b"")));
                }
                self.pos += 1;
                break name;
            }
            if b == b'/' || b == b'>' {
                return Some(Some((&self.s[start..self.pos], b"")));
            }
            self.pos += 1;
        };
        let b = self.skip_spaces(false)?;
        if b == b'"' || b == b'\'' {
            let start = self.pos + 1;
            let len = self.s[start..].iter().position(|&c| c == b)?;
            self.pos = start + len + 1;
            return Some(Some((name, &self.s[start..start + len])));
        }
        if b == b'>' {
            return Some(Some((name, b"")));
        }
        let start = self.pos;
        self.pos += self.s[start..].iter().position(|&c| is_space(c) || c == b'>')?;
        Some(Some((name, &self.s[start..self.pos])))
    }

    /// `<meta` の属性を読んで、文字コードの指定を取り出す。外側の None は入力切れ
    fn meta(&mut self) -> Option<Option<Result<Encoding, &'static str>>> {
        let (mut seen_http_equiv, mut seen_content, mut seen_charset) = (false, false, false);
        let mut got_pragma = false;
        let mut need_pragma = None;
        let mut charset: Option<&[u8]> = None;
        while let Some((name, value)) = self.attribute()? {
            if name.eq_ignore_ascii_case(b"http-equiv") && !seen_http_equiv {
                seen_http_equiv = true;
                got_pragma |= value.eq_ignore_ascii_case(b"content-type");
            } else if name.eq_ignore_ascii_case(b"content") && !seen_content {
                seen_content = true;
                if charset.is_none() {
                    if let Some(label) = charset_in_content(value) {
                        charset = Some(label);
                        need_pragma = Some(true);
                    }
                }
            } else if name.eq_ignore_ascii_case(b"charset") && !seen_charset {
                seen_charset = true;
                charset = Some(value);
                need_pragma = Some(false);
            }
        }
        let (Some(need_pragma), Some(label)) = (need_pragma, charset) else { return Some(None) };
        if need_pragma && !got_pragma {
            return Some(None);
        }
        Some(meta_encoding(label))
    }
}

/// `<meta>` で指定されたラベルを文字コードにする。知らないラベルは指定がなかったものとして扱う
fn meta_encoding(label: &[u8]) -> Option<Result<Encoding, &'static str>> {
    match Encoding::for_label(label) {
        // バイト列を ASCII として読めている以上、UTF-16 ではない
        Ok(Encoding::Utf16Le | Encoding::Utf16Be) => Some(Ok(Encoding::Utf8)),
        // HTML Standard: x-user-defined は windows-1252 として扱う
        Ok(Encoding::XUserDefined) => Some(Ok(Encoding::Windows1252)),
        Ok(encoding) => Some(Ok(encoding)),
        Err(LabelError::Unsupported("x-user-defined")) => Some(Ok(Encoding::Windows1252)),
        Err(LabelError::Unsupported(name)) => Some(Err(name)),
        Err(LabelError::Unknown) => None,
    }
}

/// `content="text/html; charset=..."` からラベルを取り出す
fn charset_in_content(s: &[u8]) -> Option<&[u8]> {
    let mut pos = 0;
    loop {
        pos += s[pos..].windows(7).position(|w| w.eq_ignore_ascii_case(b"charset"))? + 7;
        while s.get(pos).is_some_and(|&b| is_space(b)) {
            pos += 1;
        }
        if s.get(pos) == Some(&b'=') {
            pos += 1;
            break;
        }
    }
    while s.get(pos).is_some_and(|&b| is_space(b)) {
        pos += 1;
    }
    let rest = &s[pos..];
    match *rest.first()? {
        q @ (b'"' | b'\'') => {
            let len = rest[1..].iter().position(|&b| b == q)?;
            Some(&rest[1..1 + len])
        }
        _ => {
            let len = rest.iter().position(|&b| is_space(b) || b == b';').unwrap_or(rest.len());
            Some(&rest[..len])
        }
    }
}

/// 先頭の `<?xml ... encoding="..."?>` の文字コード
fn xml_encoding(s: &[u8]) -> Option<Result<Encoding, &'static str>> {
    if !s.starts_with(b"<?xml") {
        return None;
    }
    let s = &s[..s.iter().position(|&b| b == b'>')?];
    let mut pos = s.windows(8).position(|w| w == b"encoding")? + 8;
    let skip = |pos: &mut usize| {
        while s.get(*pos).is_some_and(|&b| b <= 0x20) {
            *pos += 1;
        }
    };
    skip(&mut pos);
    if s.get(pos) != Some(&b'=') {
        return None;
    }
    pos += 1;
    skip(&mut pos);
    let quote = *s.get(pos).filter(|&&b| b == b'"' || b == b'\'')?;
    let len = s[pos + 1..].iter().position(|&b| b == quote)?;
    let label = &s[pos + 1..pos + 1 + len];
    if label.iter().any(|&b| b <= 0x20) {
        return None;
    }
    meta_encoding(label)
}

// ---- 判定と変換をまとめたもの ----

/// 文字コードを何から決めたか
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Bom,
    /// 呼び出し側の指定（`Content-Type` の charset）
    Label,
    Meta,
    /// 先頭が UTF-8 として読めた
    Detected,
    Fallback,
}

/// 判定に使う先頭のバイト数
const SNIFF_LEN: usize = 1024;

/// 文字コードを判定してから UTF-8 へ変換する。
/// 優先順は BOM、`label`（`Content-Type` の charset）、HTML の `<meta>`、UTF-8 らしさ、既定値
pub struct TextDecoder {
    decoder: Option<Decoder>,
    head: Vec<u8>,
    label: Option<Encoding>,
    html: bool,
    fallback: Encoding,
    source: Source,
    unsupported: Option<&'static str>,
}

impl TextDecoder {
    /// `label` は `Content-Type` の charset。`html` なら先頭 1024 バイトの `<meta>` も見る
    pub fn new(label: Option<&[u8]>, html: bool) -> TextDecoder {
        let mut unsupported = None;
        let label = label.and_then(|l| match Encoding::for_label(l) {
            Ok(encoding) => Some(encoding),
            Err(LabelError::Unsupported(name)) => {
                unsupported = Some(name);
                None
            }
            Err(LabelError::Unknown) => None,
        });
        TextDecoder {
            decoder: None,
            head: Vec::new(),
            label,
            html,
            fallback: Encoding::Windows1252,
            source: Source::Fallback,
            unsupported,
        }
    }

    /// 何も手がかりがないときの文字コード（初期値は windows-1252）
    pub fn set_fallback(&mut self, encoding: Encoding) {
        self.fallback = encoding;
    }

    /// 決まった文字コード。先頭をためている間は None
    pub fn encoding(&self) -> Option<Encoding> {
        self.decoder.as_ref().map(|d| d.encoding)
    }

    pub fn source(&self) -> Source {
        self.source
    }

    /// 指定された文字コードが未対応だったときの名前（既定値で読んでいる）
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }

    pub fn feed(&mut self, input: &[u8], sink: &mut dyn FnMut(&str)) {
        if let Some(decoder) = &mut self.decoder {
            return decoder.feed(input, sink);
        }
        // 指定があれば BOM の 3 バイト、なければ先頭 1024 バイトを見てから決める
        let want = if self.label.is_some() || self.unsupported.is_some() { 3 } else { SNIFF_LEN };
        let take = want.saturating_sub(self.head.len()).min(input.len());
        self.head.extend_from_slice(&input[..take]);
        if self.head.len() < want {
            return;
        }
        self.decide(sink).feed(&input[take..], sink);
    }

    pub fn finish(&mut self, sink: &mut dyn FnMut(&str)) {
        if self.decoder.is_none() {
            self.decide(sink);
        }
        if let Some(decoder) = &mut self.decoder {
            decoder.finish(sink);
        }
    }

    /// ためた先頭から文字コードを決めて、ためた分を変換する
    fn decide(&mut self, sink: &mut dyn FnMut(&str)) -> &mut Decoder {
        let head = core::mem::take(&mut self.head);
        let mut skip = 0;
        let mut encoding = self.fallback;
        if let Some((found, len)) = bom(&head) {
            (encoding, skip, self.source) = (found, len, Source::Bom);
            self.unsupported = None;
        } else if let Some(label) = self.label {
            (encoding, self.source) = (label, Source::Label);
        } else if self.unsupported.is_none() {
            match if self.html { prescan(&head) } else { at_charset(&head) } {
                Some(Ok(found)) => (encoding, self.source) = (found, Source::Meta),
                Some(Err(name)) => self.unsupported = Some(name),
                None if looks_utf8(&head) => (encoding, self.source) = (Encoding::Utf8, Source::Detected),
                None => {}
            }
        }
        let decoder = self.decoder.insert(Decoder::new(encoding));
        decoder.feed(&head[skip..], sink);
        decoder
    }
}

/// CSS の先頭の `@charset "名前";`（CSS Syntax 3 の 3.2）
fn at_charset(head: &[u8]) -> Option<Result<Encoding, &'static str>> {
    let rest = head.strip_prefix(b"@charset \"")?;
    let len = rest.iter().position(|&b| b == b'"')?;
    (rest.get(len + 1) == Some(&b';')).then(|| meta_encoding(&rest[..len]))?
}

/// ASCII でない文字を含み、UTF-8 として読める（末尾が文字の途中で切れているのは許す）
fn looks_utf8(head: &[u8]) -> bool {
    match core::str::from_utf8(head) {
        Ok(s) => !s.is_ascii(),
        Err(e) => e.error_len().is_none() && !head[..e.valid_up_to()].is_ascii(),
    }
}
