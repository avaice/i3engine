#!/bin/sh
# テストとベンチの画像を image/testdata に取得し、正解の画素（sips の BMP、ImageMagick・dwebp の PAM）を作る
set -eu
cd "$(dirname "$0")/.."

OUT=testdata
mkdir -p "$OUT/pngsuite" "$OUT/photo" "$OUT/jpeg" "$OUT/png" "$OUT/gif" "$OUT/webp" "$OUT/web"

get() { [ -s "$2" ] || curl -fsSL --retry 3 -A 'Kingy/0.1' "$1" -o "$2"; }
has() { command -v "$1" >/dev/null 2>&1; }

# PngSuite
if [ ! -f "$OUT/pngsuite/basn0g01.png" ]; then
  get http://www.schaik.com/pngsuite/PngSuite-2017jul19.tgz "$OUT/pngsuite.tgz"
  tar xzf "$OUT/pngsuite.tgz" -C "$OUT/pngsuite"
fi

# 元にする写真（Google の WebP の見本）と、同じ絵の WebP
for n in 1 2 3 4 5; do
  get "https://www.gstatic.com/webp/gallery/$n.jpg" "$OUT/photo/$n.jpg"
  get "https://www.gstatic.com/webp/gallery/$n.webp" "$OUT/webp/gallery-$n.webp"
done
for n in 1 2 3 4 5; do
  get "https://www.gstatic.com/webp/gallery3/${n}_webp_ll.webp" "$OUT/webp/gallery3-$n-ll.webp"
  get "https://www.gstatic.com/webp/gallery3/${n}_webp_a.webp" "$OUT/webp/gallery3-$n-a.webp"
  get "https://www.gstatic.com/webp/gallery3/$n.png" "$OUT/png/gallery3-$n.png"
done

# 実物のページの画像
get https://upload.wikimedia.org/wikipedia/commons/thumb/a/a9/Example.jpg/330px-Example.jpg "$OUT/web/wikipedia-thumb.jpg"
get https://upload.wikimedia.org/wikipedia/commons/thumb/4/47/PNG_transparency_demonstration_1.png/330px-PNG_transparency_demonstration_1.png "$OUT/web/wikipedia-dice.png"
get https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif "$OUT/web/wikipedia-earth.gif"
get https://www.wikipedia.org/portal/wikipedia.org/assets/img/Wikipedia-logo-v2.png "$OUT/web/wikipedia-logo.png"
get https://www.google.com/images/branding/googlelogo/2x/googlelogo_color_272x92dp.png "$OUT/web/google-logo.png"
get https://www.gstatic.com/webp/gallery/1.sm.webp "$OUT/web/gallery-small.webp"

# libwebp の試験用の画像
if [ ! -d "$OUT/libwebp" ]; then
  mkdir -p "$OUT/libwebp"
  get https://chromium.googlesource.com/webm/libwebp-test-data/+archive/refs/heads/main.tar.gz "$OUT/libwebp.tar.gz"
  tar xzf "$OUT/libwebp.tar.gz" -C "$OUT/libwebp"
fi

# 各種の JPEG・PNG・GIF・WebP を作る
P="$OUT/photo/1.jpg"
make() { [ -s "$1" ] || { shift; "$@"; }; }
if has sips; then
  make "$OUT/jpeg/sips-q80.jpg" sips -s format jpeg -s formatOptions 80 "$P" --out "$OUT/jpeg/sips-q80.jpg" >/dev/null
  make "$OUT/jpeg/sips-q30.jpg" sips -s format jpeg -s formatOptions 30 "$P" --out "$OUT/jpeg/sips-q30.jpg" >/dev/null
  make "$OUT/png/sips-photo.png" sips -s format png -Z 400 "$P" --out "$OUT/png/sips-photo.png" >/dev/null
  make "$OUT/gif/sips-photo.gif" sips -s format gif -Z 400 "$P" --out "$OUT/gif/sips-photo.gif" >/dev/null
fi
if has magick; then
  j() { out="$OUT/jpeg/$1.jpg"; shift; [ -s "$out" ] || magick "$P" "$@" "$out"; }
  j baseline-444 -sampling-factor 1x1 -quality 90
  j baseline-422 -sampling-factor 2x1 -quality 85
  j baseline-420 -sampling-factor 2x2 -quality 75
  j baseline-440 -sampling-factor 1x2 -quality 75
  j baseline-411 -sampling-factor 4x1 -quality 75
  j progressive-420 -interlace JPEG -sampling-factor 2x2 -quality 80
  j progressive-444 -interlace JPEG -sampling-factor 1x1 -quality 80
  j gray -colorspace Gray -quality 85
  j gray-progressive -colorspace Gray -interlace JPEG -quality 85
  j cmyk -colorspace CMYK -quality 90
  j restart -define jpeg:restart-interval=7 -quality 80
  j odd -crop 301x203+10+10 +repage -quality 85
  j tiny -resize 1x1! -quality 85
  j optimized -define jpeg:optimize-coding=true -quality 60
  j big -resize 4000x3000! -quality 85
  # 向きの印（EXIF）だけをつける。画素は回さない
  j plain -resize 160x120! -quality 90
  for n in 1 2 3 4 5 6 7 8; do
    [ -s "$OUT/jpeg/orient-$n.jpg" ] || python3 -c '
import struct, sys
src, dst, n = sys.argv[1], sys.argv[2], int(sys.argv[3])
order = "<" if n % 2 else ">"  # 両方のバイト順を試す
tiff = (b"II*\0" if n % 2 else b"MM\0*") + struct.pack(order + "IHHHIHHI", 8, 1, 0x0112, 3, 1, n, 0, 0)
body = b"Exif\0\0" + tiff
data = open(src, "rb").read()
open(dst, "wb").write(data[:2] + b"\xff\xe1" + struct.pack(">H", len(body) + 2) + body + data[2:])
' "$OUT/jpeg/plain.jpg" "$OUT/jpeg/orient-$n.jpg" "$n"
  done

  g() { out="$OUT/gif/$1.gif"; shift; [ -s "$out" ] || magick "$@" "$out"; }
  g photo "$P" -resize 300x200
  g interlaced "$P" -resize 300x200 -interlace GIF
  g transparent "$OUT/png/gallery3-1.png" -resize 200x200
  g colors-2 "$P" -resize 100x80 -colors 2
  g colors-16 "$P" -resize 100x80 -colors 16
  g gray "$P" -resize 100x80 -colorspace Gray
  g anim -delay 10 "$P" -resize 120x80 \( +clone -negate \) \( +clone -flip \) -loop 0
  g anim-offset -size 100x80 xc:red \( -size 30x20 xc:blue -repage +40+30 \) -loop 0
  # 最初の 1 枚が画面より小さい
  g first-small -page 100x80+40+30 -size 30x20 xc:blue -page 100x80+0+0 -size 100x80 xc:red -loop 0

  p() { out="$OUT/png/$1.png"; shift; [ -s "$out" ] || magick "$@" "$out"; }
  p photo-interlaced "$P" -resize 400x300 -interlace PNG
  p photo-16 "$P" -resize 200x150 -depth 16
  p big "$P" -resize 2000x1500!
fi
if has ffmpeg && [ -s "$OUT/gif/anim.gif" ] && [ ! -s "$OUT/png/apng.png" ]; then
  ffmpeg -loglevel error -y -i "$OUT/gif/anim.gif" -plays 0 -f apng "$OUT/png/apng.png"
fi
if has cwebp; then
  w() { out="$OUT/webp/$1.webp"; shift; [ -s "$out" ] || cwebp -quiet "$@" -o "$out"; }
  w lossy-q75 -q 75 "$P"
  w lossy-q10 -q 10 "$P"
  w lossy-q100 -q 100 "$P"
  w lossy-sharp -q 60 -sharpness 7 -f 60 "$P"
  w lossy-simple -q 60 -strong -f 40 "$P"
  w lossy-nostrong -q 60 -nostrong -f 40 "$P"
  w lossy-segments-1 -q 60 -segments 1 "$P"
  w lossy-sns -q 40 -sns 100 -segments 4 "$P"
  w lossy-odd -q 70 -crop 3 5 301 203 "$P"
  w lossy-tiny -q 70 -resize 1 1 "$P"
  w lossy-big -q 80 -resize 4000 3000 "$P"
  w lossless -lossless "$P"
  w lossless-z0 -lossless -z 0 "$P"
  w lossless-z9 -lossless -z 9 -resize 300 200 "$P"
  w lossless-near -near_lossless 40 -resize 300 200 "$P"
  w lossless-alpha -lossless "$OUT/png/gallery3-1.png"
  w lossless-exact -lossless -exact "$OUT/png/gallery3-1.png"
  w alpha-lossy -q 70 "$OUT/png/gallery3-1.png"
  w alpha-lossy-q -q 70 -alpha_q 50 "$OUT/png/gallery3-2.png"
  w alpha-filter-none -q 70 -alpha_filter none "$OUT/png/gallery3-3.png"
  w alpha-filter-best -q 70 -alpha_filter best "$OUT/png/gallery3-4.png"
  w alpha-raw -q 70 -alpha_method 0 "$OUT/png/gallery3-5.png"
  for f in basn3p01 basn3p02 basn3p04 basn3p08 basn0g08 basn2c08 basn6a08 tbbn3p08; do
    w "lossless-$f" -lossless "$OUT/pngsuite/$f.png"
  done
fi
if has gif2webp; then
  [ -s "$OUT/webp/anim.webp" ] || gif2webp -quiet "$OUT/gif/anim.gif" -o "$OUT/webp/anim.webp"
  [ -s "$OUT/webp/anim-lossy.webp" ] || gif2webp -quiet -lossy "$OUT/gif/anim.gif" -o "$OUT/webp/anim-lossy.webp"
  [ -s "$OUT/webp/anim-first-small.webp" ] || gif2webp -quiet "$OUT/gif/first-small.gif" -o "$OUT/webp/anim-first-small.webp"
fi

# 正解の画素
for f in "$OUT"/pngsuite/*.png "$OUT"/png/*.png "$OUT"/jpeg/*.jpg "$OUT"/photo/*.jpg "$OUT"/gif/*.gif \
  "$OUT"/webp/*.webp "$OUT"/web/* "$OUT"/libwebp/*.webp; do
  case "$f" in *.bmp | *.pam) continue ;; esac
  [ -f "$f" ] || continue
  if has sips && [ ! -f "$f.bmp" ]; then
    sips -s format bmp "$f" --out "$f.bmp" >/dev/null 2>&1 || : >"$f.bmp"
  fi
  if [ ! -f "$f.pam" ]; then
    case "$f" in
    */anim-first-small.webp | */first-small.gif) ;; # テストの中で画素を確かめる
    */anim*.webp)
      # アニメーションは最初の 1 枚を取り出して比べる
      has webpmux && has dwebp && webpmux -get frame 1 "$f" -o "$f.frame" >/dev/null 2>&1 &&
        dwebp -quiet -nodither -pam "$f.frame" -o "$f.pam"
      rm -f "$f.frame"
      ;;
    *.webp) has dwebp && { dwebp -quiet -nodither -pam "$f" -o "$f.pam" 2>/dev/null || : >"$f.pam"; } ;;
    *.jpg) has magick && { magick "$f" -auto-orient -colorspace sRGB -depth 8 -type TrueColorAlpha "pam:$f.pam" 2>/dev/null || : >"$f.pam"; } ;;
    # ガンマは当てない（画素の値をそのまま比べる）
    *) has magick && { magick "${f}[0]" -set colorspace sRGB -depth 8 -type TrueColorAlpha "pam:$f.pam" 2>/dev/null || : >"$f.pam"; } ;;
    esac
  fi
done
exit 0 # 道具がなくて作らなかったものがあっても、失敗にしない
