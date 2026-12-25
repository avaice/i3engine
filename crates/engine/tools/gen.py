#!/usr/bin/env python3
# src/atoms_gen.rs と src/entities_gen.rs を作る
#   python3 tools/gen.py   （entities.json は tools/fetch-testdata.sh で取得しておく）
import json, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

HTML_TAGS = """
a abbr acronym address applet area article aside audio b base basefont bdi bdo bgsound big blink
blockquote body br button canvas caption center cite code col colgroup data datalist dd del details
dfn dialog dir div dl dt em embed fieldset figcaption figure font footer form frame frameset
h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe image img input ins isindex kbd keygen label
legend li link listing main map mark marquee menu menuitem meta meter multicol nav nextid nobr
noembed noframes noscript object ol optgroup option output p param picture plaintext pre progress
q rb rp rt rtc ruby s samp script search section select selectedcontent slot small source spacer
span strike strong style sub summary sup table tbody td template textarea tfoot th thead time
title tr track tt u ul var video wbr xmp
""".split()

MATHML_TAGS = """
math mi mo mn ms mtext annotation-xml mglyph malignmark annotation semantics mrow mfrac msqrt
mroot mstyle merror mpadded mphantom mfenced menclose msub msup msubsup munder mover munderover
mmultiscripts mtable mtr mtd mspace maction none mprescripts
""".split()

SVG_TAGS = """
svg g defs symbol use path rect circle ellipse line polyline polygon text tspan tref switch desc
metadata stop pattern mask marker filter animate set mpath view cursor glyph
""".split()

# SVG のタグ名の大文字小文字の直し（仕様の表）
SVG_TAG_ADJUST = """
altGlyph altGlyphDef altGlyphItem animateColor animateMotion animateTransform clipPath feBlend
feColorMatrix feComponentTransfer feComposite feConvolveMatrix feDiffuseLighting feDisplacementMap
feDistantLight feDropShadow feFlood feFuncA feFuncB feFuncG feFuncR feGaussianBlur feImage feMerge
feMergeNode feMorphology feOffset fePointLight feSpecularLighting feSpotLight feTile feTurbulence
foreignObject glyphRef linearGradient radialGradient textPath
""".split()

# SVG の属性名の大文字小文字の直し（仕様の表）
SVG_ATTR_ADJUST = """
attributeName attributeType baseFrequency baseProfile calcMode clipPathUnits diffuseConstant
edgeMode filterUnits glyphRef gradientTransform gradientUnits kernelMatrix kernelUnitLength
keyPoints keySplines keyTimes lengthAdjust limitingConeAngle markerHeight markerUnits markerWidth
maskContentUnits maskUnits numOctaves pathLength patternContentUnits patternTransform patternUnits
pointsAtX pointsAtY pointsAtZ preserveAlpha preserveAspectRatio primitiveUnits refX refY
repeatCount repeatDur requiredExtensions requiredFeatures specularConstant specularExponent
spreadMethod startOffset stdDeviation stitchTiles surfaceScale systemLanguage tableValues targetX
targetY textLength viewBox viewTarget xChannelSelector yChannelSelector zoomAndPan
""".split()

# 名前空間つきの属性（仕様の表）。1: XLink 2: XML 3: XMLNS
FOREIGN_ATTRS = [
    ("xlink:actuate", 1), ("xlink:arcrole", 1), ("xlink:href", 1), ("xlink:role", 1),
    ("xlink:show", 1), ("xlink:title", 1), ("xlink:type", 1), ("xml:lang", 2), ("xml:space", 2),
    ("xmlns", 3), ("xmlns:xlink", 3),
]

ATTRS = """
abbr accept accept-charset accesskey action align alink allow allowfullscreen alt archive as async
autocapitalize autocomplete autocorrect autofocus autoplay axis background behavior bgcolor border
bordercolor cellpadding cellspacing char charoff charset checked cite class classid clear closedby
code codebase codetype color cols colspan command commandfor compact content contenteditable
controls coords crossorigin data datetime declare decoding default defer dir direction dirname
disabled download draggable encoding enctype enterkeyhint face fetchpriority for form formaction
formenctype formmethod formnovalidate formtarget frame frameborder headers height hidden high href
hreflang hspace http-equiv id imagesizes imagesrcset inert inputmode integrity is ismap itemid
itemprop itemref itemscope itemtype kind label lang language link list loading longdesc loop low
marginheight marginwidth max maxlength media method min minlength multiple muted name nohref
nomodule nonce noresize noshade novalidate nowrap object open optimum pattern ping placeholder
playsinline popover popovertarget popovertargetaction poster preload profile prompt property
readonly referrerpolicy rel required rev reversed role rows rowspan rules sandbox scheme scope
scrolling selected shadowrootclonable shadowrootdelegatesfocus shadowrootmode
shadowrootserializable shape size sizes slot span spellcheck src srcdoc srclang srcset standby
start step style summary tabindex target text title translate type usemap valign value valuetype
version vlink vspace width wrap
leftmargin topmargin rightmargin bottommargin
texttop absmiddle abscenter groups
onclick onload onerror onsubmit onchange oninput onfocus onblur onkeydown onkeyup onmouseover
onmouseout
aria-activedescendant aria-atomic aria-autocomplete aria-busy aria-checked aria-controls
aria-current aria-describedby aria-details aria-disabled aria-expanded aria-haspopup aria-hidden
aria-invalid aria-label aria-labelledby aria-level aria-live aria-modal aria-multiline
aria-multiselectable aria-orientation aria-owns aria-placeholder aria-posinset aria-pressed
aria-readonly aria-required aria-roledescription aria-selected aria-setsize aria-sort
aria-valuemax aria-valuemin aria-valuenow aria-valuetext
d fill stroke stroke-width stroke-linecap stroke-linejoin stroke-dasharray stroke-dashoffset
stroke-miterlimit stroke-opacity fill-opacity fill-rule clip-rule clip-path opacity transform x y
x1 y1 x2 y2 cx cy r rx ry dx dy fx fy points offset stop-color stop-opacity font-family font-size
font-weight font-style text-anchor dominant-baseline in in2 result mode values operator from to by
begin dur end display visibility overflow marker-start marker-mid marker-end
definitionurl definitionURL mathvariant displaystyle
""".split()

# ツリー構築で使う分類
SPECIAL = """
address applet area article aside base basefont bgsound blockquote body br button caption center
col colgroup dd details dir div dl dt embed fieldset figcaption figure footer form frame frameset
h1 h2 h3 h4 h5 h6 head header hgroup hr html iframe img input keygen li link listing main marquee
menu meta nav noembed noframes noscript object ol p param plaintext pre script search section
select source style summary table tbody td template textarea tfoot th thead title tr track ul wbr
xmp
""".split()
FORMATTING = "a b big code em font i nobr s small strike strong tt u".split()
SCOPE = "applet caption html table td th marquee object select template".split()
SCOPE_LIST = "ol ul".split()
SCOPE_BUTTON = ["button"]
SCOPE_TABLE = "html table template".split()
IMPLIED = "dd dt li optgroup option p rb rp rt rtc".split()
IMPLIED_ALL = IMPLIED + "caption colgroup tbody td tfoot th thead tr".split()
HEADING = "h1 h2 h3 h4 h5 h6".split()
# 外来要素の中に現れたら HTML に戻る開始タグ（font は属性しだいなので別扱い）
BREAKOUT = """
b big blockquote body br center code dd div dl dt em embed h1 h2 h3 h4 h5 h6 head hr i img li
listing menu meta nobr ol p pre ruby s small span strong strike sub sup table tt u ul var
""".split()
# </p> を補ってから入れるブロック要素
BLOCK = """
address article aside blockquote center details dialog dir div dl fieldset figcaption figure
footer header hgroup main menu nav ol p search section summary ul
""".split()
# 終了タグで「スコープにあれば閉じる」要素
BLOCK_END = """
address article aside blockquote button center details dialog dir div dl fieldset figcaption
figure footer header hgroup listing main menu nav ol pre search section select summary ul
""".split()

FLAGS = [
    ("SPECIAL", SPECIAL), ("FORMATTING", FORMATTING), ("SCOPE", SCOPE), ("SCOPE_LIST", SCOPE_LIST),
    ("SCOPE_BUTTON", SCOPE_BUTTON), ("SCOPE_TABLE", SCOPE_TABLE), ("IMPLIED", IMPLIED),
    ("IMPLIED_ALL", IMPLIED_ALL), ("HEADING", HEADING), ("BREAKOUT", BREAKOUT), ("BLOCK", BLOCK),
    ("BLOCK_END", BLOCK_END),
]



# ---- CSS ----

# 個別のプロパティ（名前, 継承するか）。並び順が Prop の番号になる
LONGHANDS = [(n, True) for n in """
color font-family font-size font-weight font-style line-height text-align text-transform white-space-collapse
text-wrap-mode text-wrap-style font-variation-settings font-feature-settings font-kerning font-variant-ligatures font-variant-numeric font-variant-caps
word-break overflow-wrap letter-spacing word-spacing text-indent list-style-type list-style-position
visibility direction cursor border-collapse border-spacing-x border-spacing-y caption-side empty-cells
fill stroke stroke-width fill-opacity stroke-opacity stroke-linecap stroke-linejoin stroke-miterlimit stroke-dasharray
stroke-dashoffset fill-rule clip-rule text-anchor dominant-baseline image-rendering font-synthesis-weight font-synthesis-style block-ellipsis
quotes tab-size text-shadow list-style-image pointer-events -webkit-text-fill-color text-underline-offset text-spacing-trim hyphens text-align-last line-break text-justify writing-mode text-orientation text-combine-upright text-decoration-skip-ink
""".split()] + [(n, False) for n in """
display stop-color stop-opacity position float clear box-sizing overflow-x overflow-y z-index opacity vertical-align
text-decoration-line text-decoration-style text-decoration-color text-decoration-thickness table-layout text-overflow content
aspect-ratio counter-reset counter-increment counter-set user-select scrollbar-width contain container-type container-name isolation mix-blend-mode appearance max-lines continue -webkit-box-orient content-visibility zoom
width height min-width min-height max-width max-height
margin-top margin-right margin-bottom margin-left
padding-top padding-right padding-bottom padding-left
top right bottom left contain-intrinsic-width contain-intrinsic-height
border-top-width border-right-width border-bottom-width border-left-width
border-top-style border-right-style border-bottom-style border-left-style
border-top-color border-right-color border-bottom-color border-left-color
border-top-left-radius border-top-right-radius border-bottom-right-radius border-bottom-left-radius
background-color background-image background-position-x background-position-y background-size background-repeat
background-origin background-clip background-attachment
mask-image mask-position mask-size mask-repeat mask-origin mask-clip mask-composite clip-path clip box-shadow transform transform-origin transform-box translate rotate scale
perspective perspective-origin transform-style backface-visibility filter backdrop-filter
outline-width outline-style outline-color outline-offset object-fit object-position
border-image-source border-image-slice border-image-width border-image-outset border-image-repeat
flex-direction flex-wrap flex-grow flex-shrink flex-basis justify-content align-items align-self
align-content justify-items justify-self order row-gap column-gap
column-count column-width column-rule-width column-rule-style column-rule-color column-span column-fill break-inside scrollbar-color scrollbar-gutter overflow-clip-margin
grid-template-columns grid-template-rows grid-template-areas grid-auto-columns grid-auto-rows
grid-auto-flow grid-row-start grid-row-end grid-column-start grid-column-end
grid-lanes-direction grid-lanes-pack fit-tolerance
animation-name animation-duration animation-timing-function animation-delay animation-iteration-count animation-direction
animation-fill-mode animation-play-state animation-timeline animation-range-start animation-range-end
transition-property transition-duration transition-timing-function transition-delay transition-behavior
""".split()]

SHORTHANDS = """
margin padding inset border border-top border-right border-bottom border-left border-width
border-style border-color border-radius background background-position font font-variant flex flex-flow gap grid-template grid grid-lanes
grid-row grid-column grid-area place-content place-items place-self overflow text-decoration
list-style border-spacing all mask white-space text-wrap font-synthesis line-clamp -webkit-line-clamp
margin-inline margin-block padding-inline padding-block inset-inline inset-block
border-inline border-block border-inline-width border-block-width border-inline-style
border-block-style border-inline-color border-block-color border-image outline animation animation-range transition container columns column-rule contain-intrinsic-size
""".split()

# 別名（横書き・左から右の前提で、論理プロパティを物理プロパティに読み替える）
ALIASES = {
    "word-wrap": "overflow-wrap", "grid-gap": "gap", "grid-row-gap": "row-gap",
    "grid-column-gap": "column-gap",
    "inline-size": "width", "block-size": "height", "min-inline-size": "min-width",
    "min-block-size": "min-height", "max-inline-size": "max-width", "max-block-size": "max-height",
    "margin-inline-start": "margin-left", "margin-inline-end": "margin-right",
    "margin-block-start": "margin-top", "margin-block-end": "margin-bottom",
    "padding-inline-start": "padding-left", "padding-inline-end": "padding-right",
    "padding-block-start": "padding-top", "padding-block-end": "padding-bottom",
    "inset-inline-start": "left", "inset-inline-end": "right",
    "inset-block-start": "top", "inset-block-end": "bottom",
    "border-inline-start": "border-left", "border-inline-end": "border-right",
    "border-block-start": "border-top", "border-block-end": "border-bottom",
    "border-inline-start-width": "border-left-width", "border-inline-end-width": "border-right-width",
    "border-block-start-width": "border-top-width", "border-block-end-width": "border-bottom-width",
    "border-inline-start-style": "border-left-style", "border-inline-end-style": "border-right-style",
    "border-block-start-style": "border-top-style", "border-block-end-style": "border-bottom-style",
    "border-inline-start-color": "border-left-color", "border-inline-end-color": "border-right-color",
    "border-block-start-color": "border-top-color", "border-block-end-color": "border-bottom-color",
    "border-start-start-radius": "border-top-left-radius", "border-start-end-radius": "border-top-right-radius",
    "border-end-end-radius": "border-bottom-right-radius", "border-end-start-radius": "border-bottom-left-radius",
    "overflow-inline": "overflow-x", "overflow-block": "overflow-y",
    "page-break-inside": "break-inside", "-webkit-column-break-inside": "break-inside",
}
for _n in "columns column-count column-width column-gap column-rule column-rule-width column-rule-style column-rule-color column-span column-fill".split():
    ALIASES["-webkit-" + _n] = _n
    ALIASES["-moz-" + _n] = _n
# 接頭辞つきでも受け付けるもの
for _n in """box-sizing border-radius border-top-left-radius border-top-right-radius
border-bottom-right-radius border-bottom-left-radius flex flex-direction flex-wrap flex-flow
flex-grow flex-shrink flex-basis justify-content align-items align-self align-content order
opacity background-size background-origin background-clip mask mask-image mask-position mask-size mask-repeat mask-origin mask-clip mask-composite clip-path box-shadow user-select appearance
animation animation-name animation-duration animation-timing-function animation-delay animation-iteration-count animation-direction
animation-fill-mode animation-play-state transition transition-property transition-duration transition-timing-function transition-delay
transform transform-origin transform-style perspective perspective-origin backface-visibility filter writing-mode text-orientation""".split():
    ALIASES["-webkit-" + _n] = _n
for _n in "box-sizing border-radius opacity box-shadow user-select appearance".split():
    ALIASES["-moz-" + _n] = _n

COLORS = """
aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc
bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a
burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50
cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b
darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b
darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000
darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f
darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff
dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0
forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520
gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4
indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5
lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff
lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1
lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899
lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32
linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd
mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee
mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970
mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6
olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa
palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9
peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 663399
red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460
seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd
slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c
teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3
white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32
canvas ffffff canvastext 000000 linktext 0000ee visitedtext 551a8b activetext ff0000
buttonface efefef buttontext 000000 buttonborder 767676 field ffffff fieldtext 000000
highlight 3367d6 highlighttext ffffff selecteditem 3367d6 selecteditemtext ffffff
mark ffff00 marktext 000000 graytext 6d6d6d accentcolor 3367d6 accentcolortext ffffff
""".split()


def camel(name):
    return "".join(w.capitalize() for w in name.split("-"))


# src/css/*.rs が k::NAME の形で使っている名前を集める（NAME → 小文字・ハイフン区切り）
def css_idents():
    found = set()
    d = os.path.join(ROOT, "src/css")
    for f in sorted(os.listdir(d)):
        if f.endswith(".rs") and not f.endswith("_gen.rs"):
            for m in re.finditer(r"\bk::(_?[A-Z][A-Z0-9_]*)\b", open(os.path.join(d, f)).read()):
                found.add(m.group(1).lower().replace("_", "-"))
    return sorted(found)


def gen_css(index):
    long_names = [n for n, _ in LONGHANDS]
    code = {}
    for i, n in enumerate(long_names):
        code[n] = i + 1
    for i, n in enumerate(SHORTHANDS):
        code[n] = 0x8000 | i
    for alias, target in ALIASES.items():
        code[alias] = code[target]
    lookup = [0] * len(index)
    for n, c in code.items():
        if n not in ("border-spacing-x", "border-spacing-y"):  # 内部用の名前
            lookup[index[n]] = c
    out = ["// tools/gen.py が生成する。手で編集しない", "",
           "/// 個別のプロパティ",
           "#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]", "#[repr(u16)]", "pub enum Prop {"]
    out += [f"    {camel(n)}," for n in long_names]
    out += ["}", "", f"pub(crate) const PROP_COUNT: usize = {len(long_names)};",
            f"pub(crate) static PROPS: [Prop; {len(long_names)}] = ["]
    out += [f"    Prop::{camel(n)}," for n in long_names]
    out += ["];", f"pub(crate) static PROP_NAMES: [&str; {len(long_names)}] = ["]
    out += [f"    {json.dumps(n)}," for n in long_names]
    out += ["];", f"pub(crate) static INHERITED: [bool; {len(long_names)}] = ["]
    out += ["    " + " ".join("true," if inh else "false," for _, inh in LONGHANDS)]
    out += ["];", "", "/// まとめて指定するプロパティ",
            "#[derive(Clone, Copy, PartialEq, Eq, Debug)]", "#[repr(u16)]", "pub(crate) enum Shorthand {"]
    out += [f"    {camel(n)}," for n in SHORTHANDS]
    out += ["}", f"pub(crate) static SHORTHANDS: [Shorthand; {len(SHORTHANDS)}] = ["]
    out += [f"    Shorthand::{camel(n)}," for n in SHORTHANDS]
    out += ["];", f"pub(crate) static SHORTHAND_NAMES: [&str; {len(SHORTHANDS)}] = ["]
    out += [f"    {json.dumps(n)}," for n in SHORTHANDS]
    out += ["];", "", "// アトムの番号 → プロパティ。0: なし / 1〜: Prop の番号 + 1 / 0x8000 以上: Shorthand の番号",
            f"pub(crate) static PROP_OF_ATOM: [u16; {len(lookup)}] = ["]
    for i in range(0, len(lookup), 20):
        out.append("    " + " ".join(f"{v}," for v in lookup[i:i + 20]))
    out += ["];", "", "// 色の名前（辞書順）と RGBA",
            f"pub(crate) static COLORS: [(&str, u32); {len(COLORS) // 2}] = ["]
    pairs = sorted(zip(COLORS[0::2], COLORS[1::2]))
    out += [f"    ({json.dumps(n)}, 0x{v}ff)," for n, v in pairs]
    out += ["];"]
    open(os.path.join(ROOT, "src/css/props_gen.rs"), "w").write("\n".join(out) + "\n")
    print("css props:", len(long_names), "shorthands:", len(SHORTHANDS))


def ident(name):
    s = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name)  # camelCase の切れ目
    s = re.sub(r"(?<=[A-Z])(?=[A-Z][a-z])", "_", s)
    s = re.sub(r"[-:]", "_", s).upper()
    # SVG の大文字入りの名前は、ハイフン入りの名前（clip-path など）とぶつかるので接頭辞をつける
    return "SVG_" + s if name in SVG_TAG_ADJUST or name in SVG_ATTR_ADJUST else s


M64 = (1 << 64) - 1


# src/atom.rs の hash_name と同じ計算にすること
def name_hash(b):
    x = int.from_bytes(b[:8], "little") ^ ((len(b) * 0xA24BAED4963EE407) & M64)
    for c in b[8:]:
        x = ((x ^ c) * 0x100000001B3) & M64
    return ((x * 0x9E3779B97F4A7C15) & M64) >> 32


def slot_of(h, d, bits):
    return (((h ^ ((d * 0x9E3779B1) & 0xFFFFFFFF)) * 0x85EBCA6B) & 0xFFFFFFFF) >> (32 - bits)


def gen_atoms():
    names = [""]
    seen = {""}
    lists = [HTML_TAGS, MATHML_TAGS, SVG_TAGS, SVG_TAG_ADJUST, [n.lower() for n in SVG_TAG_ADJUST],
             ATTRS, SVG_ATTR_ADJUST, [n.lower() for n in SVG_ATTR_ADJUST],
             [n for n, _ in FOREIGN_ATTRS],
             [n for n, _ in LONGHANDS], SHORTHANDS, list(ALIASES), css_idents()]
    for l in lists:
        for n in l:
            if n not in seen:
                seen.add(n)
                names.append(n)
    idents = {}
    for n in names[1:]:
        i = ident(n)
        assert i not in idents, (n, idents.get(i))
        idents[i] = n
    index = {n: i for i, n in enumerate(names)}

    # 完全ハッシュ: バケツごとにずらし値を決めて、衝突のない置き場所を探す
    BUCKET_BITS, SLOT_BITS = 10, 12
    buckets = [[] for _ in range(1 << BUCKET_BITS)]
    for n in names[1:]:
        h = name_hash(n.encode())
        buckets[h & ((1 << BUCKET_BITS) - 1)].append((h, n))
    slots = [0] * (1 << SLOT_BITS)
    disp = [0] * (1 << BUCKET_BITS)
    for bi in sorted(range(len(buckets)), key=lambda i: -len(buckets[i])):
        b = buckets[bi]
        if not b:
            continue
        for d in range(1 << 16):
            pos = [slot_of(h, d, SLOT_BITS) for h, _ in b]
            if len(set(pos)) == len(pos) and all(slots[p] == 0 for p in pos):
                for p, (_, n) in zip(pos, b):
                    slots[p] = index[n]
                disp[bi] = d
                break
        else:
            sys.exit("perfect hash not found")

    out = ["// tools/gen.py が生成する。手で編集しない", "",
           "use crate::atom::Atom;", "",
           f"pub(crate) const STATIC_COUNT: u32 = {len(names)};",
           f"pub(crate) const BUCKET_BITS: u32 = {BUCKET_BITS};",
           f"pub(crate) const SLOT_BITS: u32 = {SLOT_BITS};", ""]
    out.append(f"pub(crate) static NAMES: [&str; {len(names)}] = [")
    for i in range(0, len(names), 8):
        out.append("    " + " ".join(json.dumps(n) + "," for n in names[i:i + 8]))
    out.append("];")
    out.append("// 名前の先頭 8 バイトを詰めたものと、名前の長さ")
    out.append(f"pub(crate) static KEYS: [u64; {len(names)}] = [")
    for i in range(0, len(names), 6):
        out.append("    " + " ".join(f"0x{int.from_bytes(n.encode()[:8], 'little'):x}," for n in names[i:i + 6]))
    out.append("];")
    out.append(f"pub(crate) static LENS: [u8; {len(names)}] = [")
    for i in range(0, len(names), 24):
        out.append("    " + " ".join(f"{len(n)}," for n in names[i:i + 24]))
    out.append("];")
    for nm, arr in (("DISP", disp), ("SLOTS", slots)):
        out.append(f"pub(crate) static {nm}: [u16; {len(arr)}] = [")
        for i in range(0, len(arr), 16):
            out.append("    " + " ".join(f"{v}," for v in arr[i:i + 16]))
        out.append("];")
    out.append("")
    for bit, (nm, _) in enumerate(FLAGS):
        out.append(f"pub(crate) const F_{nm}: u16 = 1 << {bit};")
    flags = [0] * len(names)
    for bit, (_, l) in enumerate(FLAGS):
        for n in l:
            flags[index[n]] |= 1 << bit
    out.append(f"pub(crate) static FLAGS: [u16; {len(names)}] = [")
    for i in range(0, len(flags), 16):
        out.append("    " + " ".join(f"{v}," for v in flags[i:i + 16]))
    out.append("];")
    out.append("")
    out.append("// (小文字の名前, 直した名前)")
    for nm, l in (("SVG_TAG_ADJUST", SVG_TAG_ADJUST), ("SVG_ATTR_ADJUST", SVG_ATTR_ADJUST)):
        out.append(f"pub(crate) static {nm}: [(u32, u32); {len(l)}] = [")
        for n in sorted(l, key=lambda n: index[n.lower()]):
            out.append(f"    ({index[n.lower()]}, {index[n]}), // {n}")
        out.append("];")
    out.append("// (属性名, 名前空間)")
    out.append(f"pub(crate) static FOREIGN_ATTRS: [(u32, u8); {len(FOREIGN_ATTRS)}] = [")
    for n, ns in FOREIGN_ATTRS:
        out.append(f"    ({index[n]}, {ns}), // {n}")
    out.append("];")
    out.append("")
    out.append("/// あらかじめ番号が決まっている名前")
    out.append("pub mod atom {")
    out.append("    use super::Atom;")
    for i, n in enumerate(names[1:], 1):
        out.append(f"    pub const {ident(n)}: Atom = Atom({i});")
    out.append("}")
    open(os.path.join(ROOT, "src/atoms_gen.rs"), "w").write("\n".join(out) + "\n")
    print("atoms:", len(names))
    gen_css(index)


def gen_entities():
    path = os.path.join(ROOT, "testdata/spec/entities.json")
    ents = json.load(open(path))
    items = sorted((k[1:].encode(), v["codepoints"]) for k, v in ents.items())
    blob = b"".join(k for k, _ in items)
    offs = [0]
    for k, _ in items:
        offs.append(offs[-1] + len(k))
    assert offs[-1] < 65536
    assert all(len(c) in (1, 2) for _, c in items)
    assert all(len(c) == 1 or c[1] < 65536 for _, c in items)
    first = {}
    for i, (k, _) in enumerate(items):
        lo, hi = first.get(k[0], (i, i))
        first[k[0]] = (lo, i + 1)
    out = ["// tools/gen.py が生成する。手で編集しない", "",
           "// 名前（& を除く）を辞書順に並べてつなげたもの",
           f"pub(crate) static NAMES: [u8; {len(blob)}] = *b\"\\"]
    for i in range(0, len(blob), 96):
        out.append(blob[i:i + 96].decode() + "\\")
    out.append("\";")
    out.append(f"pub(crate) static OFFSETS: [u16; {len(offs)}] = [")
    for i in range(0, len(offs), 16):
        out.append("    " + " ".join(f"{v}," for v in offs[i:i + 16]))
    out.append("];")
    out.append("// 1 文字目のコードポイント")
    out.append(f"pub(crate) static FIRST: [u32; {len(items)}] = [")
    for i in range(0, len(items), 12):
        out.append("    " + " ".join(f"{c[0]}," for _, c in items[i:i + 12]))
    out.append("];")
    out.append("// 2 文字目のコードポイント（なければ 0）")
    out.append(f"pub(crate) static SECOND: [u16; {len(items)}] = [")
    for i in range(0, len(items), 16):
        out.append("    " + " ".join(f"{c[1] if len(c) > 1 else 0}," for _, c in items[i:i + 16]))
    out.append("];")
    out.append("// 名前の 1 文字目（A-Z a-z）ごとの範囲")
    out.append("pub(crate) static BY_LETTER: [(u16, u16); 52] = [")
    row = []
    for c in list(range(65, 91)) + list(range(97, 123)):
        lo, hi = first.get(c, (0, 0))
        row.append(f"({lo}, {hi}),")
    for i in range(0, 52, 8):
        out.append("    " + " ".join(row[i:i + 8]))
    out.append("];")
    open(os.path.join(ROOT, "src/entities_gen.rs"), "w").write("\n".join(out) + "\n")
    print("entities:", len(items))


gen_atoms()
if os.path.exists(os.path.join(ROOT, "testdata/spec/entities.json")):
    gen_entities()
