use mp4::is_type_supported as ok;

#[test]
fn mime() {
    assert!(ok(r#"video/mp4; codecs="avc1.4d401f, mp4a.40.2""#));
    assert!(ok(r#"video/mp4; codecs="avc1.640029""#));
    assert!(ok(r#"video/mp4; codecs="avc1.42E01E""#));
    assert!(ok(r#"audio/mp4; codecs="mp4a.40.5""#));
    assert!(ok(r#"audio/mp4; codecs=mp4a.40.29"#));
    assert!(ok("video/mp4"));
    assert!(!ok(r#"video/mp4; codecs="avc1.640032""#)); // level 5.0
    assert!(!ok(r#"video/mp4; codecs="avc1.4d401f, vp09.00.10.08""#));
    assert!(!ok(r#"video/mp4; codecs="avc1.f4001f""#)); // profile 244
    assert!(!ok(r#"audio/mp4; codecs="avc1.4d401f""#));
    assert!(!ok(r#"audio/mp4; codecs="mp4a.40.34""#));
    assert!(!ok(r#"video/webm; codecs="vp9""#));
    assert!(!ok("garbage"));
    let m = mp4::parse_mime(r#"Video/MP4;Codecs='avc1.4d401f,mp4a.40.2'"#).unwrap();
    assert_eq!(m.essence, "video/mp4");
    assert_eq!(m.codecs, ["avc1.4d401f", "mp4a.40.2"]);
}
