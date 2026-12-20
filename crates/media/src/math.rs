//! no_std 用の小さな数学関数

/// 0 方向への切り捨てで足りない所の floor
pub fn floor(x: f64) -> f64 {
    if !x.is_finite() || x.abs() >= 4.5e15 {
        return x;
    }
    let t = x as i64 as f64;
    if t > x { t - 1.0 } else { t }
}

/// 四捨五入（0.5 は 0 から離れる側）
pub fn round(x: f64) -> f64 {
    if x >= 0.0 { floor(x + 0.5) } else { -floor(-x + 0.5) }
}
