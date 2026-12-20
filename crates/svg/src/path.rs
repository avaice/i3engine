//! パスの文法（d 属性）と基本図形を tiny-skia のパスにする

use core::f32::consts::PI;

use tiny_skia::{Path, PathBuilder, PathSegment, Point, Rect};

use crate::value::Scanner;

const KAPPA: f32 = 0.552_284_8; // 円の 1/4 を 3 次ベジェで近似するときの制御点の位置

/// d 属性。文法の誤りがあれば、その手前までを描く
pub fn data(text: &str) -> Option<Path> {
    let mut scanner = Scanner::new(text);
    let mut builder = PathBuilder::new();
    let (mut x, mut y) = (0.0f32, 0.0f32); // 今の点
    let (mut start_x, mut start_y) = (0.0f32, 0.0f32); // 部分パスの始点
    let (mut ctrl_x, mut ctrl_y) = (0.0f32, 0.0f32); // 直前の制御点（S と T が使う）
    let mut command = 0u8;
    let mut previous = 0u8;
    let mut started = false; // 最初の M を見た
    let mut need_move = false; // Z の後で、M なしに続きを描く

    'outer: loop {
        scanner.skip_space();
        let Some(byte) = scanner.peek() else { break };
        let mut explicit = false;
        if byte.is_ascii_alphabetic() {
            command = byte;
            explicit = true;
            scanner.pos += 1;
        } else if !started || matches!(command, b'Z' | b'z') {
            break;
        } else {
            scanner.eat(b',');
            // M の後に続く座標は L になる
            command = match command {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            };
        }
        if !started && !matches!(command, b'M' | b'm') {
            break;
        }
        let relative = command.is_ascii_lowercase();
        let (base_x, base_y) = if relative { (x, y) } else { (0.0, 0.0) };
        let mut args = [0.0f32; 7];
        let count = match command.to_ascii_uppercase() {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            b'Z' => 0,
            _ => break,
        };
        for (index, arg) in args.iter_mut().enumerate().take(count) {
            if index > 0 || !explicit {
                scanner.skip_separator();
            } else {
                scanner.skip_space();
            }
            // 円弧のフラグは 0 か 1 の 1 文字で、次の数と続けて書ける
            let value = if command.eq_ignore_ascii_case(&b'A') && (index == 3 || index == 4) {
                match scanner.peek() {
                    Some(flag @ (b'0' | b'1')) => {
                        scanner.pos += 1;
                        Some((flag - b'0') as f32)
                    }
                    _ => None,
                }
            } else {
                scanner.number()
            };
            let Some(value) = value else { break 'outer };
            *arg = value;
        }
        if need_move && !matches!(command, b'M' | b'm' | b'Z' | b'z') {
            builder.move_to(x, y);
            need_move = false;
        }
        match command.to_ascii_uppercase() {
            b'M' => {
                (x, y) = (base_x + args[0], base_y + args[1]);
                (start_x, start_y) = (x, y);
                builder.move_to(x, y);
                started = true;
                need_move = false;
            }
            b'L' => {
                (x, y) = (base_x + args[0], base_y + args[1]);
                builder.line_to(x, y);
            }
            b'H' => {
                x = base_x + args[0];
                builder.line_to(x, y);
            }
            b'V' => {
                y = base_y + args[0];
                builder.line_to(x, y);
            }
            b'C' => {
                let (x1, y1) = (base_x + args[0], base_y + args[1]);
                (ctrl_x, ctrl_y) = (base_x + args[2], base_y + args[3]);
                (x, y) = (base_x + args[4], base_y + args[5]);
                builder.cubic_to(x1, y1, ctrl_x, ctrl_y, x, y);
            }
            b'S' => {
                // 直前が C か S なら、その制御点を今の点で折り返す
                let (x1, y1) = if matches!(previous, b'C' | b'c' | b'S' | b's') {
                    (2.0 * x - ctrl_x, 2.0 * y - ctrl_y)
                } else {
                    (x, y)
                };
                (ctrl_x, ctrl_y) = (base_x + args[0], base_y + args[1]);
                (x, y) = (base_x + args[2], base_y + args[3]);
                builder.cubic_to(x1, y1, ctrl_x, ctrl_y, x, y);
            }
            b'Q' => {
                (ctrl_x, ctrl_y) = (base_x + args[0], base_y + args[1]);
                (x, y) = (base_x + args[2], base_y + args[3]);
                builder.quad_to(ctrl_x, ctrl_y, x, y);
            }
            b'T' => {
                (ctrl_x, ctrl_y) = if matches!(previous, b'Q' | b'q' | b'T' | b't') {
                    (2.0 * x - ctrl_x, 2.0 * y - ctrl_y)
                } else {
                    (x, y)
                };
                (x, y) = (base_x + args[0], base_y + args[1]);
                builder.quad_to(ctrl_x, ctrl_y, x, y);
            }
            b'A' => {
                let (end_x, end_y) = (base_x + args[5], base_y + args[6]);
                arc(&mut builder, x, y, args[0], args[1], args[2], args[3] != 0.0, args[4] != 0.0, end_x, end_y);
                (x, y) = (end_x, end_y);
            }
            _ => {
                builder.close();
                (x, y) = (start_x, start_y);
                need_move = true;
            }
        }
        previous = command;
    }
    builder.finish()
}

/// 円弧を 3 次ベジェにして足す（SVG の仕様の付録「円弧の実装」のやり方）
#[allow(clippy::too_many_arguments)]
fn arc(
    builder: &mut PathBuilder,
    x0: f32,
    y0: f32,
    rx: f32,
    ry: f32,
    rotation: f32,
    large: bool,
    sweep: bool,
    x: f32,
    y: f32,
) {
    if x0 == x && y0 == y {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if !(rx > 0.0 && ry > 0.0) || !rx.is_finite() || !ry.is_finite() {
        builder.line_to(x, y);
        return;
    }
    let phi = rotation * (PI / 180.0);
    let (sin_phi, cos_phi) = (libm::sinf(phi), libm::cosf(phi));
    // 中点を原点にして、楕円の傾きを戻した座標
    let (dx, dy) = ((x0 - x) / 2.0, (y0 - y) / 2.0);
    let (x1, y1) = (cos_phi * dx + sin_phi * dy, -sin_phi * dx + cos_phi * dy);
    // 半径が足りなければ届くまで大きくする
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        let scale = libm::sqrtf(lambda);
        rx *= scale;
        ry *= scale;
    }
    let numerator = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut factor = if denominator > 0.0 { libm::sqrtf((numerator / denominator).max(0.0)) } else { 0.0 };
    if large == sweep {
        factor = -factor;
    }
    let (cx1, cy1) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
    let (cx, cy) = (cos_phi * cx1 - sin_phi * cy1 + (x0 + x) / 2.0, sin_phi * cx1 + cos_phi * cy1 + (y0 + y) / 2.0);
    let start = libm::atan2f((y1 - cy1) / ry, (x1 - cx1) / rx);
    let end = libm::atan2f((-y1 - cy1) / ry, (-x1 - cx1) / rx);
    let mut delta = end - start;
    if sweep && delta < 0.0 {
        delta += 2.0 * PI;
    } else if !sweep && delta > 0.0 {
        delta -= 2.0 * PI;
    }
    if !delta.is_finite() || !cx.is_finite() || !cy.is_finite() {
        builder.line_to(x, y);
        return;
    }
    // 90 度以下に分けて、それぞれを 1 本のベジェにする
    let pieces = (libm::ceilf(delta.abs() / (PI / 2.0) - 0.001) as usize).clamp(1, 4);
    let step = delta / pieces as f32;
    let handle = 4.0 / 3.0 * libm::tanf(step / 4.0);
    let point = |angle: f32| {
        let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
        // 点と、その点での接線の向き
        let (px, py) = (rx * cos, ry * sin);
        let (tx, ty) = (-rx * sin, ry * cos);
        (
            (cos_phi * px - sin_phi * py + cx, sin_phi * px + cos_phi * py + cy),
            (cos_phi * tx - sin_phi * ty, sin_phi * tx + cos_phi * ty),
        )
    };
    let (mut from, mut from_tangent) = point(start);
    for index in 1..=pieces {
        let (mut to, to_tangent) = point(start + step * index as f32);
        if index == pieces {
            to = (x, y); // 終点は誤差なしで合わせる
        }
        builder.cubic_to(
            from.0 + handle * from_tangent.0,
            from.1 + handle * from_tangent.1,
            to.0 - handle * to_tangent.0,
            to.1 - handle * to_tangent.1,
            to.0,
            to.1,
        );
        (from, from_tangent) = (to, to_tangent);
    }
}

/// 角の丸い四角。rx, ry は幅・高さの半分までに丸めてあること
pub fn rect(x: f32, y: f32, width: f32, height: f32, rx: f32, ry: f32) -> Option<Path> {
    let bounds = Rect::from_xywh(x, y, width, height)?;
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    if !(rx > 0.0 && ry > 0.0) {
        return Some(PathBuilder::from_rect(bounds));
    }
    let (right, bottom) = (x + width, y + height);
    let (kx, ky) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    let mut builder = PathBuilder::new();
    builder.move_to(x + rx, y);
    builder.line_to(right - rx, y);
    builder.cubic_to(right - kx, y, right, y + ky, right, y + ry);
    builder.line_to(right, bottom - ry);
    builder.cubic_to(right, bottom - ky, right - kx, bottom, right - rx, bottom);
    builder.line_to(x + rx, bottom);
    builder.cubic_to(x + kx, bottom, x, bottom - ky, x, bottom - ry);
    builder.line_to(x, y + ry);
    builder.cubic_to(x, y + ky, x + kx, y, x + rx, y);
    builder.close();
    builder.finish()
}

pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if !(rx > 0.0 && ry > 0.0) {
        return None;
    }
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    let mut builder = PathBuilder::new();
    builder.move_to(cx + rx, cy);
    builder.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    builder.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    builder.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    builder.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    builder.close();
    builder.finish()
}

pub fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Option<Path> {
    let mut builder = PathBuilder::new();
    builder.move_to(x1, y1);
    builder.line_to(x2, y2);
    builder.finish()
}

/// polyline と polygon の points
pub fn points(text: &str, close: bool) -> Option<Path> {
    let mut scanner = Scanner::new(text);
    let mut builder = PathBuilder::new();
    let mut first = true;
    while let Some(x) = scanner.next_number() {
        let Some(y) = scanner.next_number() else { break };
        if first {
            builder.move_to(x, y);
            first = false;
        } else {
            builder.line_to(x, y);
        }
    }
    if close {
        builder.close();
    }
    builder.finish()
}

/// 曲線を細かい線にしながらたどる。step(始まり, 終わり, 線を引くか) が false ならやめる
pub fn walk(path: &Path, step: &mut dyn FnMut(Point, Point, bool) -> bool) {
    const STEPS: usize = 32;
    let (mut from, mut first) = (Point::zero(), Point::zero());
    for segment in path.segments() {
        let to = match segment {
            PathSegment::MoveTo(p) => {
                first = p;
                if !step(from, p, false) {
                    return;
                }
                from = p;
                continue;
            }
            PathSegment::LineTo(p) => p,
            PathSegment::Close => first,
            PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => p,
        };
        let at = |t: f32| {
            let u = 1.0 - t;
            match segment {
                PathSegment::QuadTo(a, p) => {
                    let mix = |x: f32, y: f32, z: f32| u * u * x + 2.0 * u * t * y + t * t * z;
                    Point::from_xy(mix(from.x, a.x, p.x), mix(from.y, a.y, p.y))
                }
                PathSegment::CubicTo(a, b, p) => {
                    let mix = |x: f32, y: f32, z: f32, w: f32| u * u * u * x + 3.0 * u * u * t * y + 3.0 * u * t * t * z + t * t * t * w;
                    Point::from_xy(mix(from.x, a.x, b.x, p.x), mix(from.y, a.y, b.y, p.y))
                }
                _ => to,
            }
        };
        let curved = matches!(segment, PathSegment::QuadTo(..) | PathSegment::CubicTo(..));
        let mut last = from;
        for i in 1..=if curved { STEPS } else { 1 } {
            let p = if curved { at(i as f32 / STEPS as f32) } else { to };
            if !step(last, p, true) {
                return;
            }
            last = p;
        }
        from = to;
    }
}

/// パスの全長
pub fn length(path: &Path) -> f32 {
    let mut total = 0.0;
    walk(path, &mut |from, to, drawn| {
        total += if drawn { from.distance(to) } else { 0.0 };
        true
    });
    total
}

/// 曲線の制御点を含めない箱
pub fn tight(path: &Path) -> Rect {
    path.compute_tight_bounds().unwrap_or_else(|| path.bounds())
}
