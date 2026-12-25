// UA スタイルシート（HTML の Rendering の節に沿った既定のスタイル）。
// 論理プロパティ（margin-block など）は、横書き・左から右の前提で物理プロパティに読み替えられる

pub(crate) static UA_CSS: &str = r#"
[hidden], area, base, basefont, datalist, head, link, meta, noembed, noframes, param, rp, script,
style, template, title { display: none; }

html, body, address, blockquote, center, dialog, div, figure, figcaption, footer, form, header, hr,
legend, listing, main, p, plaintext, pre, search, xmp, article, aside, h1, h2, h3, h4, h5, h6,
hgroup, nav, section, dir, dd, dl, dt, menu, ol, ul, fieldset, details, summary, optgroup, option {
  display: block;
}
body { margin: 8px; }
slot { display: contents; }

blockquote, figure, listing, p, plaintext, pre, xmp { margin-block: 1em; }
blockquote, figure { margin-inline: 40px; }
address { font-style: italic; }
listing, plaintext, pre, xmp { font-family: monospace; white-space: pre; }
pre[wrap] { white-space: pre-wrap; }
center { text-align: -webkit-center; }

dialog { position: absolute; inset-inline: 0; margin: auto; padding: 1em; border: solid; background: canvas;
  color: canvastext; width: fit-content; height: fit-content; }
dialog:not([open]) { display: none; }
dialog:modal { position: fixed; overflow: auto; inset-block: 0; max-width: calc(100% - 6px - 2em); max-height: calc(100% - 6px - 2em); }
dialog::backdrop, [popover]::backdrop { display: block; position: fixed; inset: 0; }
dialog:modal::backdrop { background: rgba(0, 0, 0, 0.1); }
[popover]:not(:popover-open):not(dialog[open]) { display: none; }
[popover] { position: fixed; inset: 0; width: fit-content; height: fit-content; margin: auto; border: solid; padding: 0.25em;
  overflow: auto; color: canvastext; background-color: canvas; }
dialog:popover-open { display: block; }
[popover]::backdrop { pointer-events: none !important; }

cite, dfn, em, i, var { font-style: italic; }
b, strong { font-weight: bolder; }
code, kbd, samp, tt { font-family: monospace; }
big { font-size: larger; }
small { font-size: smaller; }
sub { vertical-align: sub; }
sup { vertical-align: super; }
sub, sup { line-height: normal; font-size: smaller; }
ruby { display: ruby; }
rt { display: ruby-text; font-size: 50%; line-height: 1; white-space: nowrap; text-emphasis: none; text-align: start; }
:link { color: #0000ee; }
:link { text-decoration: underline; cursor: pointer; }
mark { background: mark; color: marktext; }
abbr[title], acronym[title] { text-decoration: dotted underline; }
ins, u { text-decoration: underline; }
del, s, strike { text-decoration: line-through; }
q::before { content: open-quote; }
q::after { content: close-quote; }
nobr { white-space: nowrap; }
[dir=rtl i] { direction: rtl; }
[dir=ltr i] { direction: ltr; }

h1 { margin-block: 0.67em; font-size: 2em; font-weight: bold; }
h2 { margin-block: 0.83em; font-size: 1.5em; font-weight: bold; }
h3 { margin-block: 1em; font-size: 1.17em; font-weight: bold; }
h4 { margin-block: 1.33em; font-size: 1em; font-weight: bold; }
h5 { margin-block: 1.67em; font-size: 0.83em; font-weight: bold; }
h6 { margin-block: 2.33em; font-size: 0.67em; font-weight: bold; }

li { display: list-item; text-align: match-parent; }
dir, dl, menu, ol, ul { margin-block: 1em; }
:is(dir, dl, menu, ol, ul) :is(dir, dl, menu, ol, ul) { margin-block: 0; }
dd { margin-inline-start: 40px; }
dir, menu, ol, ul { padding-inline-start: 40px; }
ol { list-style-type: decimal; }
dir, menu, ul { list-style-type: disc; }
:is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: circle; }
:is(dir, menu, ol, ul) :is(dir, menu, ol, ul) :is(dir, menu, ul) { list-style-type: square; }

table { display: table; box-sizing: border-box; border-spacing: 2px; border-collapse: separate;
  text-indent: initial; }
caption { display: table-caption; text-align: center; }
colgroup { display: table-column-group; }
col { display: table-column; }
thead { display: table-header-group; vertical-align: middle; }
tbody { display: table-row-group; vertical-align: middle; }
tfoot { display: table-footer-group; vertical-align: middle; }
tr { display: table-row; vertical-align: inherit; }
td, th { display: table-cell; vertical-align: inherit; padding: 1px; }
th { font-weight: bold; }
table[align=center i] { margin-inline: auto; }
table[align=left i] { float: left; }
table[align=right i] { float: right; }
table[rules=none i], table[rules=groups i], table[rules=rows i], table[rules=cols i], table[rules=all i] {
  border-style: hidden; border-collapse: collapse; }
table[frame=void i] { border-style: hidden; }
table[frame=above i] { border-style: outset hidden hidden hidden; }
table[frame=below i] { border-style: hidden hidden outset hidden; }
table[frame=hsides i] { border-style: outset hidden outset hidden; }
table[frame=lhs i] { border-style: hidden hidden hidden outset; }
table[frame=rhs i] { border-style: hidden outset hidden hidden; }
table[frame=vsides i] { border-style: hidden outset; }
table[frame=box i], table[frame=border i] { border-style: outset; }
table[rules=groups i] > colgroup { border-left: 1px solid; border-right: 1px solid; }
table[rules=groups i] > thead, table[rules=groups i] > tbody, table[rules=groups i] > tfoot,
table[rules=rows i] > tr, table[rules=rows i] > thead > tr, table[rules=rows i] > tbody > tr, table[rules=rows i] > tfoot > tr,
table[rules=all i] > tr, table[rules=all i] > thead > tr, table[rules=all i] > tbody > tr, table[rules=all i] > tfoot > tr {
  border-top: 1px solid; border-bottom: 1px solid; }
br[clear=left i] { clear: left; }
br[clear=right i] { clear: right; }
br[clear=all i], br[clear=both i] { clear: both; }
ol[type="1"], li[type="1"] { list-style-type: decimal; }
ol[type=a s], li[type=a s] { list-style-type: lower-alpha; }
ol[type=A s], li[type=A s] { list-style-type: upper-alpha; }
ol[type=i s], li[type=i s] { list-style-type: lower-roman; }
ol[type=I s], li[type=I s] { list-style-type: upper-roman; }
ul[type=none i], li[type=none i] { list-style-type: none; }
ul[type=disc i], li[type=disc i] { list-style-type: disc; }
ul[type=circle i], li[type=circle i] { list-style-type: circle; }
ul[type=square i], li[type=square i] { list-style-type: square; }

hr { color: gray; border-style: inset; border-width: 1px; margin-block: 0.5em; margin-inline: auto;
  overflow: hidden; }
fieldset { margin-inline: 2px; border: groove 2px #c0c0c0; padding-block: 0.35em 0.625em;
  padding-inline: 0.75em; min-inline-size: min-content; }
legend { padding-inline: 2px; }
iframe { border: 2px inset; }
video { object-fit: contain; }

input, select, button, textarea { display: inline-block; margin: 0; font: 13.3333px sans-serif; color: fieldtext;
  letter-spacing: normal; word-spacing: normal; text-transform: none; text-indent: 0; text-align: start; appearance: auto; }
input { padding: 1px 2px; border: 2px inset buttonborder; background-color: field; cursor: text; }
textarea { padding: 2px; border: 1px solid buttonborder; background-color: field; cursor: text;
  font-family: monospace; white-space: pre-wrap; overflow-wrap: break-word; vertical-align: text-bottom; }
select { border: 1px solid buttonborder; background-color: field; white-space: pre; box-sizing: border-box; cursor: default; }
select[multiple], select[size]:not([size=""], [size="0"], [size="1"]) { box-sizing: content-box; overflow-x: hidden;
  overflow-y: scroll; vertical-align: text-bottom; }
option { padding: 0 2px 1px; min-height: 1.2em; white-space: nowrap; }
optgroup { font-weight: bolder; }
optgroup > option { font-weight: normal; padding-left: 20px; }
optgroup::before { content: attr(label); }
option:checked { background-color: #cecece; color: #101010; }
option:disabled { color: graytext; }
input[type=hidden i] { display: none; }
input[type=checkbox i], input[type=radio i] { margin: 3px 3px 3px 4px; padding: 0; border: 0; background: none;
  box-sizing: border-box; cursor: default; }
input[type=radio i] { margin: 3px 3px 0 5px; }
input[type=range i] { margin: 2px; padding: 0; border: 0; background: none; color: #101010; cursor: default; }
input[type=image i] { padding: 0; border: 0; background: none; cursor: pointer; }
input[type=file i] { padding: 0; border: 0; background: none; cursor: default; }
input[type=color i] { width: 50px; height: 27px; padding: 1px 2px; border: 1px solid buttonborder; background: buttonface;
  box-sizing: border-box; cursor: default; }
input[type=search i] { box-sizing: border-box; }
button, input[type=submit i], input[type=button i], input[type=reset i] { padding: 1px 6px; border: 2px outset buttonborder;
  background-color: buttonface; color: buttontext; box-sizing: border-box; text-align: center; cursor: default;
  user-select: none; }
input[type=submit i], input[type=button i], input[type=reset i] { white-space: pre; }
input:disabled, textarea:disabled { color: #545454; background-color: #efefef4d; border-color: #7676764d; }
select:disabled { opacity: 0.7; }
button:disabled, input[type=submit i]:disabled, input[type=button i]:disabled, input[type=reset i]:disabled {
  color: #1010104d; background-color: #efefef4d; border-color: #7676764d; }
input[type=checkbox i]:disabled, input[type=radio i]:disabled, input[type=range i]:disabled { background: none; }
input::placeholder, textarea::placeholder { color: #757575; }
meter, progress { display: inline-block; box-sizing: border-box; width: 10em; height: 1em; vertical-align: -0.2em; appearance: auto; }
meter { width: 5em; }
details > summary:first-of-type { display: list-item; counter-increment: list-item 0; list-style: disclosure-closed inside; }
details[open] > summary:first-of-type { list-style-type: disclosure-open; }
details:not([open]) > :not(summary:first-of-type) { display: none; }
"#;

// quirks モードの文書に足す規則
pub(crate) static QUIRKS_CSS: &str = r#"
table { font-weight: initial; font-style: initial; font-variant: initial; font-size: initial;
  line-height: initial; white-space: initial; text-align: initial; }
form { margin-block-end: 1em; }
input:not([type=image i]), textarea { box-sizing: border-box; }
img[align=left i] { margin-right: 3px; }
img[align=right i] { margin-left: 3px; }
"#;
