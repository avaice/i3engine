// 正解（PAM・BMP）と違う画素の場所を表示する（調べる用）
//   cargo run --release --example diff -- <画像> <正解>

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).unwrap();
    let reference = std::fs::read(&args[2]).unwrap();
    let reference =
        if args[2].ends_with(".bmp") { common::read_bmp(&reference) } else { common::read_pam(&reference) }.unwrap();
    let image = image::decode(&bytes, None).unwrap();
    assert_eq!((image.width, image.height), (reference.width, reference.height));
    let mut count = 0;
    for (i, (&p, &q)) in image.pixels.iter().zip(&reference.pixels).enumerate() {
        if p != q && !(p >> 24 == 0 && q >> 24 == 0) {
            if count < 40 {
                println!("({}, {}): {p:08x} != {q:08x}", i as u32 % image.width, i as u32 / image.width);
            }
            count += 1;
        }
    }
    println!("{count} of {} pixels differ", image.pixels.len());
}
