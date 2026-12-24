//! AudioSpecificConfig
use crate::bits::Bits;
use crate::tables::SAMPLE_RATES;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// コアの audioObjectType（2 = LC）
    pub object_type: u8,
    /// コアの標本化周波数
    pub sample_rate: u32,
    pub sample_rate_index: u8,
    pub channel_config: u8,
    pub channels: u8,
    /// HE-AAC
    pub sbr: bool,
    /// SBR がないと明示されている
    pub no_sbr: bool,
    pub ps: bool,
    /// SBR の出力周波数（なければ 0）
    pub ext_sample_rate: u32,
    /// 1 なら 960 標本のフレーム（未対応）
    pub frame_length_flag: bool,
    pub depends_on_core_coder: bool,
}

/// ISO/IEC 14496-3 表 4.82 の対応（明示された周波数を近い番号に寄せる）
fn rate_index(rate: u32) -> u8 {
    const LIM: [u32; 12] = [92017, 75132, 55426, 46009, 37566, 27713, 23004, 18783, 13856, 11502, 9391, 0];
    LIM.iter().position(|&l| rate >= l).unwrap_or(11) as u8
}

fn aot(b: &mut Bits) -> u8 {
    let a = b.read(5);
    if a == 31 { (32 + b.read(6)) as u8 } else { a as u8 }
}

fn rate(b: &mut Bits) -> (u32, u8) {
    let i = b.read(4);
    if i == 15 {
        let r = b.read(24);
        (r, rate_index(r))
    } else if (i as usize) < SAMPLE_RATES.len() {
        (SAMPLE_RATES[i as usize], i as u8)
    } else {
        (0, 0xff)
    }
}

pub fn parse_asc(asc: &[u8]) -> Result<Config> {
    let mut b = Bits::new(asc);
    let mut c = Config {
        object_type: aot(&mut b),
        sample_rate: 0,
        sample_rate_index: 0,
        channel_config: 0,
        channels: 0,
        sbr: false,
        no_sbr: false,
        ps: false,
        ext_sample_rate: 0,
        frame_length_flag: false,
        depends_on_core_coder: false,
    };
    (c.sample_rate, c.sample_rate_index) = rate(&mut b);
    c.channel_config = b.read(4) as u8;
    if c.object_type == 5 || c.object_type == 29 {
        c.sbr = true;
        c.ps = c.object_type == 29;
        c.ext_sample_rate = rate(&mut b).0;
        c.object_type = aot(&mut b);
    }
    if matches!(c.object_type, 1..=4 | 6 | 7 | 17 | 19..=23) {
        c.frame_length_flag = b.bit();
        c.depends_on_core_coder = b.bit();
        if c.depends_on_core_coder {
            b.skip(14);
        }
        b.skip(1); // extensionFlag
        // 後ろに付く SBR の表明（0x2b7）
        if !c.sbr && b.bits_left() >= 16 && b.read(11) == 0x2b7 && aot(&mut b) == 5 {
            c.sbr = b.bit();
            c.no_sbr = !c.sbr;
        }
        if c.sbr && c.ext_sample_rate == 0 {
            c.ext_sample_rate = rate(&mut b).0;
            if b.bits_left() >= 12 && b.read(11) == 0x548 {
                c.ps = b.bit();
            }
        }
    }
    if b.overrun() {
        return Err(Error::Malformed("asc"));
    }
    c.channels = match c.channel_config {
        1..=6 => c.channel_config,
        7 => 8,
        _ => 0,
    };
    if c.sample_rate_index > 12 {
        return Err(Error::Malformed("sample rate"));
    }
    Ok(c)
}
