// 画像を読んで PNG に書き出す（目で確かめる用）
//   cargo run --release --example view -- <画像> <出力.png> [幅 高さ]

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(output)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: view <image> <out.png> [width height]");
        std::process::exit(2);
    };
    let fit = args.get(3).zip(args.get(4)).map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap()));
    let bytes = std::fs::read(input).unwrap();
    println!("{:?} {:?}", image::kind(&bytes), image::size(&bytes));
    match image::decode(&bytes, fit) {
        Ok(image) => {
            println!(
                "{}x{} (full {}x{}) opaque={}",
                image.width, image.height, image.full_width, image.full_height, image.opaque
            );
            std::fs::write(output, common::png(image.width, image.height, &image.pixels)).unwrap();
        }
        Err(error) => println!("{error:?}"),
    }
}
