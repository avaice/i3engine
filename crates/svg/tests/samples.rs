// 取得した見本（tools/fetch-testdata.sh）をすべて描く。なければ飛ばす

use std::path::Path;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata");

#[test]
fn samples_draw() {
    if !Path::new(DIR).is_dir() {
        eprintln!("skip: no {DIR} (run tools/fetch-testdata.sh)");
        return;
    }
    let mut groups: Vec<_> = std::fs::read_dir(DIR).unwrap().map(|entry| entry.unwrap().path()).collect();
    groups.sort();
    let mut total = 0;
    for group in groups.iter().filter(|path| path.is_dir()) {
        let mut files: Vec<_> = std::fs::read_dir(group).unwrap().map(|entry| entry.unwrap().path()).collect();
        files.sort();
        let (mut count, mut sums) = (0, [0u32; 13]);
        for file in files.iter().filter(|file| file.extension().is_some_and(|ext| ext == "svg")) {
            let name = file.file_name().unwrap().to_string_lossy();
            let bytes = std::fs::read(file).unwrap();
            assert!(svg::is_svg(&bytes), "{name}");
            let image = svg::Svg::parse(&bytes).unwrap_or_else(|| panic!("{name}"));
            let (width, height) = image.size();
            // 長い辺を 256 画素までにする
            let scale = (256.0 / width.max(height) as f32).min(1.0);
            let (out_width, out_height) =
                (((width as f32 * scale) as u32).max(1), ((height as f32 * scale) as u32).max(1));
            let (pixels, skipped) =
                image.render(out_width, out_height, 0xFF00_0000).unwrap_or_else(|| panic!("{name}"));
            assert!(pixels.iter().any(|&pixel| pixel >> 24 != 0), "{name}: nothing drawn");
            for (sum, (_, value)) in sums.iter_mut().zip(skipped.fields()) {
                *sum += value;
            }
            count += 1;
        }
        let names = svg::Skipped::default().fields();
        let notes: String = sums
            .iter()
            .zip(names)
            .filter(|(sum, _)| **sum > 0)
            .map(|(sum, (name, _))| format!(" {name}={sum}"))
            .collect();
        eprintln!("{}: {count} files, skipped:{notes}", group.file_name().unwrap().to_string_lossy());
        total += count;
    }
    assert!(total > 0);
}
