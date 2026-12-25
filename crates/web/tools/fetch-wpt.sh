#!/bin/sh
# web-platform-tests の一部を testdata/wpt に取ってくる（版は固定）
set -eu
cd "$(dirname "$0")/.."

WPT=c9d94e6d524849876b44601154fb674b3f62915f

DIRS="
resources
common
dom
domparsing
html/dom
html/webappapis
html/semantics
html/browsers/history
html/browsers/the-window-object
html/canvas/element
html/canvas/resources
html/resources
custom-elements
shadow-dom
url
encoding
webstorage
uievents
css/cssom
css/cssom-view
# reftest（examples/reftest.rs）
images
fonts
css/reference
css/support
css/CSS2/support
css/CSS2/reference
css/CSS2/borders
css/CSS2/box-display
css/CSS2/floats
css/CSS2/floats-clear
css/CSS2/margin-padding-clear
css/CSS2/normal-flow
css/CSS2/positioning
css/CSS2/linebox
css/CSS2/backgrounds
css/CSS2/colors
css/CSS2/text
css/css-backgrounds
css/css-transforms
css/compositing
css/filter-effects
css/css-flexbox
css/css-overflow
css/css-position
css/CSS2/abspos
css/CSS2/bidi-text
css/CSS2/box
css/CSS2/cascade
css/CSS2/fonts
css/CSS2/generated-content
css/CSS2/lists
css/CSS2/selectors
css/CSS2/syndata
css/CSS2/tables
css/CSS2/ui
css/CSS2/values
css/CSS2/visudet
css/CSS2/visufx
css/CSS2/visuren
css/CSS2/zindex
css/css-align
css/css-animations
css/css-transitions
css/css-box
css/css-cascade
css/css-color
css/css-conditional
css/css-contain
css/css-display
css/css-fonts
css/css-grid
css/css-images
css/css-inline
css/css-lists
css/css-masking
css/css-multicol
css/css-pseudo
css/css-sizing
css/css-tables
css/css-text
css/css-text-decor
css/css-ui
css/css-values
css/css-variables
css/css-writing-modes
css/selectors
svg/painting
svg/shapes
svg/path
svg/support
FileAPI
web-animations
fetch/api
xhr
websockets
"

OUT=testdata/wpt
if [ ! -d "$OUT/.git" ]; then
  mkdir -p "$OUT"
  git -C "$OUT" init -q
  git -C "$OUT" remote add origin https://github.com/web-platform-tests/wpt.git
fi
git -C "$OUT" sparse-checkout set --no-cone $(printf '/%s/\n' $DIRS)
git -C "$OUT" fetch -q --depth 1 --filter=blob:none origin "$WPT"
git -C "$OUT" checkout -q FETCH_HEAD
