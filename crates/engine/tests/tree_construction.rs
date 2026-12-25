// html5lib-tests の tree-construction（いまは WPT の html/syntax/parsing/resources にある）を回す

use engine::Parser;

// 通らないと分かっているケース。<selectedcontent> へ選択中の option を複製する処理（フォーム部品の DOM 側の動作）が要る
const KNOWN_FAILURES: [(&str, usize); 4] =
    [("webkit02.dat", 692), ("webkit02.dat", 706), ("webkit02.dat", 732), ("webkit02.dat", 748)];

struct Case {
    data: String,
    document: String,
    fragment: bool,
    script_on: bool,
    line: usize,
}

fn cases(src: &str) -> Vec<Case> {
    let mut out = Vec::new();
    let mut section = "";
    let mut cur: Option<Case> = None;
    let mut prev_blank = true;
    for (i, line) in src.split('\n').enumerate() {
        // 空行の次の #data / #description から新しいテストが始まる
        if (line == "#data" || line == "#description") && prev_blank && section != "#description" {
            out.extend(cur.take());
            cur = Some(Case {
                data: String::new(),
                document: String::new(),
                fragment: false,
                script_on: false,
                line: i + 1,
            });
        }
        prev_blank = line.is_empty();
        let Some(c) = cur.as_mut() else { continue };
        match line {
            "#data" | "#description" | "#errors" | "#new-errors" | "#document" | "#document-fragment" => {
                section = line;
                c.fragment |= line == "#document-fragment";
            }
            "#script-on" => c.script_on = true,
            "#script-off" => {}
            _ => {
                let target = match section {
                    "#data" => &mut c.data,
                    "#document" => &mut c.document,
                    _ => continue,
                };
                target.push_str(line);
                target.push('\n');
            }
        }
    }
    out.extend(cur);
    for c in &mut out {
        c.data.pop(); // 最後の改行は区切り
        c.document.truncate(c.document.trim_end_matches('\n').len());
    }
    out
}

fn run(data: &[u8], step: usize, scripting: bool) -> String {
    let mut p = Parser::new();
    p.set_scripting(scripting);
    for chunk in data.chunks(step.max(1)) {
        p.feed(chunk);
    }
    let mut dump = p.finish().dump();
    dump.truncate(dump.trim_end_matches('\n').len());
    dump
}

#[test]
fn html5lib_tree_construction() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tree-construction");
    let Ok(entries) = std::fs::read_dir(dir) else {
        {
            use std::io::Write;
            // 通ったテストの出力は隠されるので、直接書く
            let _ = writeln!(std::io::stderr(), "skipped: no test data (run tools/fetch-testdata.sh)");
        }
        return;
    };
    let mut files: Vec<_> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "dat")).collect();
    files.sort();
    let only = std::env::var("ONLY").ok();
    let (mut pass, mut fail, mut skip_fragment, mut split_diff) = (0, 0, 0, 0);
    let mut unexpected = 0;
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        // スクリプトを実行しないと通らない
        if name.starts_with("scripted_") {
            continue;
        }
        let src = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).to_string();
        let (mut file_pass, mut file_fail) = (0, 0);
        for c in cases(&src) {
            if c.fragment {
                skip_fragment += 1;
                continue;
            }
            let whole = run(c.data.as_bytes(), usize::MAX, c.script_on);
            // 1 バイトずつ渡しても同じ木になること
            if run(c.data.as_bytes(), 1, c.script_on) != whole {
                split_diff += 1;
                eprintln!("SPLIT DIFF {name}:{} {:?}", c.line, c.data);
            }
            if whole == c.document {
                file_pass += 1;
            } else {
                file_fail += 1;
                if KNOWN_FAILURES.contains(&(name.as_str(), c.line)) {
                    eprintln!("known failure {name}:{}", c.line);
                } else {
                    unexpected += 1;
                    eprintln!("FAIL {name}:{}\n{}\n--- want\n{}\n--- got\n{}\n", c.line, c.data, c.document, whole);
                }
            }
        }
        eprintln!("{name:44} pass {file_pass:4} fail {file_fail:3}");
        pass += file_pass;
        fail += file_fail;
    }
    eprintln!(
        "tree-construction: pass {pass} fail {fail} (skipped: fragment {skip_fragment}), split diff {split_diff}"
    );
    assert_eq!(split_diff, 0);
    assert_eq!(unexpected, 0);
}
