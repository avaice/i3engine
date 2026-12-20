#!/usr/bin/env python3
"""CSS の中の url("data:image/svg+xml,...") を SVG のファイルにする

  tools/css-icons.py <CSS> <出力フォルダ>
"""
import base64
import hashlib
import re
import sys
import urllib.parse
from pathlib import Path

css = Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
out = Path(sys.argv[2])
seen = set()
for match in re.finditer(r"""url\("data:image/svg\+xml([^,"]*),((?:[^"\\]|\\.)*)"\)""", css):
    params, body = match.group(1), match.group(2)
    data = base64.b64decode(body) if "base64" in params else urllib.parse.unquote_to_bytes(body.replace('\\"', '"'))
    name = hashlib.sha1(data).hexdigest()[:10]
    if name not in seen:
        seen.add(name)
        (out / f"{name}.svg").write_bytes(data)
print(f"{len(seen)} 個のアイコン")

# 別に取りに行くアイコン（元の SVG を返す URL）の一覧
urls = sorted(set(re.findall(r"url\((https://[^)]*format=original[^)]*)\)", css)))
(out / "urls.txt").write_text("".join(url + "\n" for url in urls))
