"""テストの結果を変更前と比べ、悪くなったものがあれば 1 で終わる（.github/workflows/ci.yml が使う）
python3 tools/regress.py record <wpt|reftest|test262> <ツリー> <出力>  ツリーで全部を流し、結果を出力に書く
python3 tools/regress.py compare <wpt|reftest|test262> <前の結果>     このツリーで全部を流し、前の結果と比べる
リポジトリの results.txt は、記録した環境や時期が違うので使わない"""
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SUITES = {  # クレート、結果、悪くなったものの行
    "wpt": ("web", "tests/wpt/results.txt", re.compile(r"^  - (\S+) ")),
    "reftest": ("web", "tests/reftest/results.txt", re.compile(r"^  - (\S+) ")),
    "test262": ("i3engine-js", "tests/test262/results.txt", re.compile(r"^REGRESSED (\S+) ")),
}
RETRIES = 2  # 時間切れなど、たまに落ちるものを除く
# 確かめて、項目の数が変わってよいとしたテストと、変更後の項目の数。全項目が合格のときだけ認める。
# main に入ったら、次の変更で消す
RECOUNTED = {
    "wpt": {
        # 縦書きが効くと、作られる項目が減る
        "css/css-text/text-spacing-trim/text-spacing-trim-combinations-001.html?class=vrl&test=MO:FH": 30,
    },
}
# 前は両方の画像が真っ白で合格になっていたテスト。main に入ったら、次の変更で消す
BLANK = {
    "reftest": {
        # 要素のスクロールが画像に映るようになった。CSS のアニメーションの getAnimations() がまだない
        "css/css-backgrounds/animations/background-color-scroll-into-viewport.html",
    },
}
MANY = 500  # これより多ければ、流し直さない


def run(tree, suite, *args):
    crate = SUITES[suite][0]
    command = ["cargo", "run", "--locked", "--quiet", "--profile", "fast", "--example", suite, "--", *args]
    print("$", *command[:12], flush=True)
    result = subprocess.run(command, cwd=tree / "crates" / crate, stdout=subprocess.PIPE, text=True)
    return result.returncode, result.stdout


def record(suite, tree, output):
    tree = Path(tree).resolve()
    crate, results, _ = SUITES[suite]
    code, text = run(tree, suite, *(["--update"] if suite == "test262" else []))
    print(text)
    if code:
        sys.exit(f"{suite}: {code} で終わりました")
    Path(output).parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(tree / "crates" / crate / results, output)


def allowed(suite, text):
    """悪くなったものの行が、RECOUNTED か BLANK で認めたものか"""
    match = re.match(r"^  - (\S+) PASSBLANK -> FAIL$", text)
    if match:
        return match[1] in BLANK.get(suite, ())
    match = re.match(r"^  - (\S+) OK \d+ -> OK (\d+)/(\d+)$", text)
    want = match and RECOUNTED.get(suite, {}).get(match[1])
    return bool(want) and int(match[2]) == int(match[3]) == want


def compare(suite, before):
    crate, results, line = SUITES[suite]
    shutil.copy(before, ROOT / "crates" / crate / results)
    flags = ["--compare"] + (["--no-write"] if suite != "test262" else [])
    worse = []
    for attempt in range(RETRIES + 1):
        code, text = run(ROOT, suite, *flags, *worse)
        if not attempt:
            print(text)
        if not code:
            return
        lines = [one for one in text.splitlines() if line.match(one)]
        if code != 1 or not lines:
            sys.exit(f"{suite}: {code} で終わりました\n{text if attempt else ''}")
        for one in lines:
            if allowed(suite, one):
                print(f"確かめて、変わってよいとしたもの:{one[3:]}")
        lines = [one for one in lines if not allowed(suite, one)]
        found = [line.match(one)[1] for one in lines]
        if not found:
            return
        worse = found
        if len(worse) > MANY:
            break
        print(f"悪くなったもの: {len(worse)} 件", flush=True)
    print(*lines, sep="\n")
    print(f"::error::{suite}: {len(worse)} 件が、変更前より悪くなりました")
    sys.exit(1)


if __name__ == "__main__":
    {"record": record, "compare": compare}[sys.argv[1]](*sys.argv[2:])
