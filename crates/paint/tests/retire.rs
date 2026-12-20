use paint::{Image, Painter};

#[test]
fn drops_the_drawings_that_left_the_page() {
    let drawing = |body: &str| format!("data:image/svg+xml;base64,PHN2ZyB4bWxucz0i{body}");
    let image = || Image { pixels: vec![0xFF00_0000], width: 1, height: 1, natural: (1, 1), opaque: true };
    let mut painter = Painter::new();
    let (old, now) = (drawing("b2xk"), drawing("bm93"));
    for src in [old.as_str(), now.as_str(), "photo.png"] {
        assert!(painter.add_image(src, image()));
    }
    let list = layout::DisplayList { images: vec![now], ..Default::default() };
    painter.set_page(list);
    assert_eq!(painter.retire_drawings(), [old]); // 写真は、また出るかもしれないので残す
    assert_eq!(painter.retire_drawings(), [""; 0]);
}
