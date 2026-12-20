#!/usr/bin/env python3
# ベンチ用に、実物のページと、そのページが読み込むスタイルシートを target/testdata/pages に取得する
#   python3 tools/fetch-pages.py
import os, re, subprocess, urllib.parse

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "target/testdata/pages")
PAGES = {
    "whatwg": "https://html.spec.whatwg.org/",
    "ecma262": "https://tc39.es/ecma262/",
    "wikipedia-ja": "https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC",
    "wikipedia-en": "https://en.wikipedia.org/wiki/HTML",
    "css-flexbox": "https://www.w3.org/TR/css-flexbox-1/",
    "mdn-grid": "https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_grid_layout",
    "github": "https://github.com/whatwg/html",
}


def get(url):
    # 証明書の検証を含めて curl に任せる
    r = subprocess.run(["curl", "-fsSL", "--compressed", "--max-time", "120", "-A", "html-parser-dev", url],
                       capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(r.stderr.decode("utf-8", "replace").strip())
    return r.stdout


for name, url in PAGES.items():
    d = os.path.join(OUT, name)
    if os.path.exists(os.path.join(d, "page.html")):
        continue
    os.makedirs(d, exist_ok=True)
    try:
        html = get(url)
    except Exception as e:
        print(name, "failed:", e)
        continue
    # <link rel=stylesheet> を文書順に。エンジンの列挙（style_sources）と同じ順になる
    n = 0
    for tag in re.findall(rb"<link\b[^>]*>", html, re.I):
        rel = re.search(rb"""\brel\s*=\s*["']?([^"'>]*)""", tag, re.I)
        href = re.search(rb"""\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]*))""", tag, re.I)
        if not rel or not href:
            continue
        rels = rel.group(1).decode("latin1").lower().split()
        if "stylesheet" not in rels or "alternate" in rels:
            continue
        h = next(g for g in href.groups() if g is not None).decode("utf-8", "replace")
        h = h.replace("&amp;", "&")
        try:
            css = get(urllib.parse.urljoin(url, h))
        except Exception as e:
            print(name, "stylesheet failed:", h, e)
            css = b""
        open(os.path.join(d, f"{n}.css"), "wb").write(css)
        n += 1
    open(os.path.join(d, "page.html"), "wb").write(html)
    print(name, len(html), "bytes,", n, "stylesheets")
