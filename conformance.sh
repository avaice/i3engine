#!/bin/sh
# HTML・CSS・JS の仕様への対応度を、各テストの結果（results.txt）から HTML にまとめる
#   ./conformance.sh [出力先]
# 分野の合格率はファイルごとの合格率の平均（WPT の testharness はサブテストの割合、それ以外は 0 か 1）。
# 全体は分野の合格率の平均。
set -eu
case "${1:-}" in
    '') OUT=build/conformance.html ;;
    /*) OUT="$1" ;;
    *) OUT="$PWD/$1" ;;
esac
cd "$(dirname "$0")"

WEB=crates/web
WPT_TREE="${WPT_ROOT:-$WEB/target/testdata/wpt}"
# テストではないフォルダ
NOT_AREA=" resources common support reference tools META.yml WEB_FEATURES.yml "

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# fetch-wpt.sh で取っているフォルダ
sed -n '/^DIRS="/,/^"/p' "$WEB/tools/fetch-wpt.sh" | sed '1d;$d' | while read -r d; do
    case "$d" in ''|'#'*) continue ;; esac
    case "$NOT_AREA" in *" ${d##*/} "*) continue ;; esac
    echo "$d"
done >"$tmp/dirs"

# 取っているフォルダと同じ階層にあって、取っていないフォルダ（WPT を取ってあるときだけ）
: >"$tmp/missing"
if [ -e "$WPT_TREE/.git" ]; then
    grep / "$tmp/dirs" | sed 's|/[^/]*$||' | sort -u | while read -r parent; do
        git -C "$WPT_TREE" ls-tree -d --name-only HEAD "$parent/"
    done | while read -r name; do
        case "$NOT_AREA" in *" ${name##*/} "*) continue ;; esac
        grep -qx -e "$name" -e "$name/.*" "$tmp/dirs" || echo "$name"
    done >"$tmp/missing"
fi

# 分野ごとに「区分 分野 合格率の合計 ファイル数」
awk -v OFS='\t' '
function section(p) { split(p, a, "/"); return a[1] == "css" ? "CSS" : a[1] == "svg" ? "SVG" : "HTML・DOM" }
function top2(p) { n = split(p, a, "/"); return n > 1 ? a[1] "/" a[2] : a[1] }
function area(p,   i, best) {
    best = ""
    for (i = 0; i < nd; i++)
        if (index(p, dirs[i] "/") == 1 && length(dirs[i]) > length(best)) best = dirs[i]
    return best != "" ? best : top2(p)
}
function add(sec, ar, s) { k = sec OFS ar; score[k] += s; files[k]++ }
FILENAME == ARGV[1] { dirs[nd++] = $1; next }
FILENAME == ARGV[2] { print section($1), $1, "-", 0; next }
FILENAME == ARGV[3] && NF >= 2 { add("JS", top2($1), $2 == "PASS"); next }
FILENAME == ARGV[4] && NF >= 3 {
    split($3, t, "/")
    add(section($1), area($1), t[2] > 0 ? t[1] / t[2] : ($2 == "OK"))
    next
}
FILENAME == ARGV[5] && NF >= 2 { add(section($1), area($1), $2 ~ /^PASS/); next }
END { for (k in score) printf "%s\t%.17g\t%d\n", k, score[k], files[k] }
' "$tmp/dirs" "$tmp/missing" crates/i3engine-js/tests/test262/results.txt \
    "$WEB/tests/wpt/results.txt" "$WEB/tests/reftest/results.txt" |
    LC_ALL=C sort -t "$(printf '\t')" -k2,2 >"$tmp/areas"

mkdir -p "$(dirname "$OUT")"
awk -F '\t' -v rev="$(git rev-parse --short HEAD)" -v today="$(date +%F)" '
function comma(n,   s) { s = sprintf("%d", n); while (s ~ /[0-9][0-9][0-9][0-9]/) sub(/[0-9][0-9][0-9]($|,)/, ",&", s); return s }
function esc(s) { gsub(/&/, "\\&amp;", s); gsub(/</, "\\&lt;", s); gsub(/>/, "\\&gt;", s); return s }
function bar(r) { return sprintf("<div class=\"bar\"><i style=\"width:%.1f%%\"></i></div>", r * 100) }
{
    sec = $1
    if ($3 == "-") {
        rows[sec] = rows[sec] sprintf("<tr class=\"na\"><td>%s</td><td>%s</td><td>—</td><td>未計測</td></tr>", esc($2), bar(0))
    } else {
        r = $3 / $4
        rows[sec] = rows[sec] sprintf("<tr><td>%s</td><td>%s</td><td>%.1f%%</td><td>%s</td></tr>", esc($2), bar(r), r * 100, comma($4))
        sum[sec] += r; areas[sec]++; files[sec] += $4
    }
}
END {
    n = split("HTML・DOM CSS SVG JS", order, " ")
    for (i = 1; i <= n; i++) {
        s = order[i]
        cards = cards sprintf("<div class=\"card\"><div>%s</div><b>%.1f%%</b><small>%s</small></div>", s, areas[s] ? sum[s] / areas[s] * 100 : 0, comma(files[s]))
        tables = tables sprintf("<h2>%s</h2><table>%s</table>", s, rows[s])
    }
    print "<!DOCTYPE html>"
    print "<html lang=\"ja\">"
    print "<head>"
    print "<meta charset=\"utf-8\">"
    print "<title>Kingy 仕様対応度</title>"
    print "<style>"
    print "body { font-family: sans-serif; margin: 24px; color: #222; max-width: 860px; }"
    print "h1 { font-size: 20px; margin: 0 0 4px; }"
    print "h2 { font-size: 16px; margin: 28px 0 8px; }"
    print ".meta { color: #777; font-size: 12px; }"
    print ".cards { display: flex; gap: 12px; margin-top: 16px; }"
    print ".card { flex: 1; background: #f2f2f2; border-radius: 8px; padding: 12px; font-size: 13px; color: #555; }"
    print ".card b { display: block; font-size: 24px; color: #222; font-weight: 500; }"
    print ".card small { color: #777; }"
    print "table { border-collapse: collapse; width: 100%; font-size: 13px; }"
    print "td { padding: 3px 6px; }"
    print "td:first-child { width: 240px; }"
    print "td:nth-child(3), td:nth-child(4) { width: 70px; text-align: right; }"
    print "td:nth-child(4) { color: #777; }"
    print ".bar { height: 8px; background: #e6e6e6; border-radius: 4px; overflow: hidden; }"
    print ".bar i { display: block; height: 100%; background: #3b7dd8; }"
    print ".na { color: #999; }"
    print "</style>"
    print "</head>"
    print "<body>"
    print "<h1>Kingy 仕様対応度</h1>"
    print "<div class=\"meta\">" rev " · " today "</div>"
    print "<div class=\"cards\">" cards "</div>"
    print tables
    print "</body>"
    print "</html>"
}
' "$tmp/areas" >"$OUT"
open "$OUT"
