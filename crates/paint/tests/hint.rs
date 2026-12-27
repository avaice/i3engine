use layout::Measure;
use paint::Painter;

// data: URL の SVG の大きさは、読む前でも、読んだ後と同じに答える
#[test]
fn embedded_drawings_tell_their_size_before_they_load() {
    let sources = [
        ("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' height='20'/%3E", true),
        ("data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20viewBox%3D%220%200%2010%2030%22/%3E", true),
        ("data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI3Ii8+", true),
        ("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'%3E%3Cview id='v' viewBox='0 0 4 1'/%3E%3C/svg%3E#v", true),
        ("data:image/svg+xml,text", false),
        ("data:image/svg+xml,<!DOCTYPE svg [<!ENTITY a '<g/>'>]><svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'>%26a;</svg>", false),
        ("data:image/svg+xml,%3C!DOCTYPE svg [%3C!%45NTITY a '<g/>'>]><svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'/>", false),
        ("data:image/png;base64,iVBORw0KGgo=", false),
        ("a.svg", false),
    ];
    let mut painter = Painter::new();
    for (src, known) in sources {
        let hint = painter.measure().image_hint(src);
        assert_eq!(hint.is_some(), known, "{src}");
        // 読めたかどうかで表示の変わる所には、まだ答えない
        assert_eq!(painter.measure().image_intrinsic(src), None);
        if known {
            let bytes = fetch::data_url::decode(&fetch::Url::parse(src, None).unwrap()).unwrap().body;
            let plan = paint::vector::plan(&bytes, src.split_once('#').map_or("", |p| p.1), None, 64, 800).unwrap();
            assert_eq!(painter.add_svg(src, &bytes, &plan, 0xFF00_0000), Some(true));
            assert_eq!(painter.measure().image_intrinsic(src), hint, "{src}");
        }
    }
}
