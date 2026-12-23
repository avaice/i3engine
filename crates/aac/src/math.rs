//! no_std 用の数学関数（初期化時だけ使うので速度より正確さ）
#![allow(clippy::excessive_precision)]

pub const PI: f64 = core::f64::consts::PI;

pub fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f64::from_bits((x.to_bits() >> 1) + (1023u64 << 51));
    for _ in 0..6 {
        y = 0.5 * (y + x / y);
    }
    y
}

pub fn cbrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f64::from_bits(x.to_bits() / 3 + (1023u64 << 52) / 3 * 2);
    for _ in 0..8 {
        y = y - (y * y * y - x) / (3.0 * y * y);
    }
    y
}

/// (sin, cos)
pub fn sin_cos(x: f64) -> (f64, f64) {
    let k = x / (PI / 2.0);
    let kr = if k >= 0.0 { (k + 0.5) as i64 } else { (k - 0.5) as i64 };
    let r = x - kr as f64 * (PI / 2.0);
    let r2 = r * r;
    let mut s = 0.0;
    let mut c = 0.0;
    // Taylor
    let mut ts = r;
    let mut tc = 1.0;
    for i in 0..12 {
        s += ts;
        c += tc;
        ts *= -r2 / ((2 * i + 2) * (2 * i + 3)) as f64;
        tc *= -r2 / ((2 * i + 1) * (2 * i + 2)) as f64;
    }
    match kr.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub fn sin(x: f64) -> f64 {
    sin_cos(x).0
}

/// 第 1 種変形ベッセル関数 I0
pub fn bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..60 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// 2^e（整数）
pub fn pow2i(e: i32) -> f64 {
    let e = e.clamp(-1000, 1000);
    f64::from_bits(((e + 1023) as u64) << 52)
}

/// 2^(n/4)
pub fn exp2_quarter(n: i32) -> f32 {
    const F: [f64; 4] = [1.0, 1.189207115002721, core::f64::consts::SQRT_2, 1.681792830507429];
    let e = n.div_euclid(4);
    (F[n.rem_euclid(4) as usize] * pow2i(e)) as f32
}

/// 2^(n/2)
pub fn exp2_half(n: i32) -> f32 {
    const F: [f64; 2] = [1.0, core::f64::consts::SQRT_2];
    (F[n.rem_euclid(2) as usize] * pow2i(n.div_euclid(2))) as f32
}

pub fn log2(x: f64) -> f64 {
    if x <= 0.0 {
        return -1024.0;
    }
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i64 - 1023;
    let m = f64::from_bits((bits & ((1 << 52) - 1)) | (1023 << 52));
    // ln m = 2 atanh((m - 1) / (m + 1))
    let t = (m - 1.0) / (m + 1.0);
    let mut p = t;
    let mut s = 0.0;
    for k in 0..20 {
        s += p / (2 * k + 1) as f64;
        p *= t * t;
    }
    e as f64 + 2.0 * s / core::f64::consts::LN_2
}

pub fn exp2(x: f64) -> f64 {
    let i = x as i32 - (x < 0.0) as i32;
    let r = (x - i as f64) * core::f64::consts::LN_2;
    let mut t = 1.0;
    let mut s = 0.0;
    for k in 1..20 {
        s += t;
        t *= r / k as f64;
    }
    s * pow2i(i)
}

/// 四捨五入（x >= 0）
pub fn nint(x: f64) -> i32 {
    (x + 0.5) as i32
}

/// 復号中に使う速い平方根
#[inline]
pub fn sqrtf(x: f32) -> f32 {
    if x <= f32::MIN_POSITIVE {
        return 0.0;
    }
    // 1/√x を Newton 法で
    let mut y = f32::from_bits(0x5f37_59df - (x.to_bits() >> 1));
    for _ in 0..3 {
        y *= 1.5 - 0.5 * x * y * y;
    }
    x * y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_std() {
        for i in 1..2000 {
            let x = i as f64 * 0.037;
            assert!((log2(x) - x.log2()).abs() < 1e-12, "{x}");
            assert!((exp2(x) / x.exp2() - 1.0).abs() < 1e-12, "{x}");
            assert!((exp2(-x) / (-x).exp2() - 1.0).abs() < 1e-12, "{x}");
            for e in [-90, 0, 90] {
                let y = (x * 2f64.powi(e)) as f32;
                assert!((sqrtf(y) / y.sqrt() - 1.0).abs() < 5e-7, "{y}");
            }
        }
    }
}
