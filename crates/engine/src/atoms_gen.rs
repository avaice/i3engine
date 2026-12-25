// tools/gen.py が生成する。手で編集しない

use crate::atom::Atom;

pub(crate) const STATIC_COUNT: u32 = 1707;
pub(crate) const BUCKET_BITS: u32 = 10;
pub(crate) const SLOT_BITS: u32 = 12;

pub(crate) static NAMES: [&str; 1707] = [
    "", "a", "abbr", "acronym", "address", "applet", "area", "article",
    "aside", "audio", "b", "base", "basefont", "bdi", "bdo", "bgsound",
    "big", "blink", "blockquote", "body", "br", "button", "canvas", "caption",
    "center", "cite", "code", "col", "colgroup", "data", "datalist", "dd",
    "del", "details", "dfn", "dialog", "dir", "div", "dl", "dt",
    "em", "embed", "fieldset", "figcaption", "figure", "font", "footer", "form",
    "frame", "frameset", "h1", "h2", "h3", "h4", "h5", "h6",
    "head", "header", "hgroup", "hr", "html", "i", "iframe", "image",
    "img", "input", "ins", "isindex", "kbd", "keygen", "label", "legend",
    "li", "link", "listing", "main", "map", "mark", "marquee", "menu",
    "menuitem", "meta", "meter", "multicol", "nav", "nextid", "nobr", "noembed",
    "noframes", "noscript", "object", "ol", "optgroup", "option", "output", "p",
    "param", "picture", "plaintext", "pre", "progress", "q", "rb", "rp",
    "rt", "rtc", "ruby", "s", "samp", "script", "search", "section",
    "select", "selectedcontent", "slot", "small", "source", "spacer", "span", "strike",
    "strong", "style", "sub", "summary", "sup", "table", "tbody", "td",
    "template", "textarea", "tfoot", "th", "thead", "time", "title", "tr",
    "track", "tt", "u", "ul", "var", "video", "wbr", "xmp",
    "math", "mi", "mo", "mn", "ms", "mtext", "annotation-xml", "mglyph",
    "malignmark", "annotation", "semantics", "mrow", "mfrac", "msqrt", "mroot", "mstyle",
    "merror", "mpadded", "mphantom", "mfenced", "menclose", "msub", "msup", "msubsup",
    "munder", "mover", "munderover", "mmultiscripts", "mtable", "mtr", "mtd", "mspace",
    "maction", "none", "mprescripts", "svg", "g", "defs", "symbol", "use",
    "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "text",
    "tspan", "tref", "switch", "desc", "metadata", "stop", "pattern", "mask",
    "marker", "filter", "animate", "set", "mpath", "view", "cursor", "glyph",
    "altGlyph", "altGlyphDef", "altGlyphItem", "animateColor", "animateMotion", "animateTransform", "clipPath", "feBlend",
    "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow",
    "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feImage", "feMerge",
    "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence",
    "foreignObject", "glyphRef", "linearGradient", "radialGradient", "textPath", "altglyph", "altglyphdef", "altglyphitem",
    "animatecolor", "animatemotion", "animatetransform", "clippath", "feblend", "fecolormatrix", "fecomponenttransfer", "fecomposite",
    "feconvolvematrix", "fediffuselighting", "fedisplacementmap", "fedistantlight", "fedropshadow", "feflood", "fefunca", "fefuncb",
    "fefuncg", "fefuncr", "fegaussianblur", "feimage", "femerge", "femergenode", "femorphology", "feoffset",
    "fepointlight", "fespecularlighting", "fespotlight", "fetile", "feturbulence", "foreignobject", "glyphref", "lineargradient",
    "radialgradient", "textpath", "accept", "accept-charset", "accesskey", "action", "align", "alink",
    "allow", "allowfullscreen", "alt", "archive", "as", "async", "autocapitalize", "autocomplete",
    "autocorrect", "autofocus", "autoplay", "axis", "background", "behavior", "bgcolor", "border",
    "bordercolor", "cellpadding", "cellspacing", "char", "charoff", "charset", "checked", "class",
    "classid", "clear", "closedby", "codebase", "codetype", "color", "cols", "colspan",
    "command", "commandfor", "compact", "content", "contenteditable", "controls", "coords", "crossorigin",
    "datetime", "declare", "decoding", "default", "defer", "direction", "dirname", "disabled",
    "download", "draggable", "encoding", "enctype", "enterkeyhint", "face", "fetchpriority", "for",
    "formaction", "formenctype", "formmethod", "formnovalidate", "formtarget", "frameborder", "headers", "height",
    "hidden", "high", "href", "hreflang", "hspace", "http-equiv", "id", "imagesizes",
    "imagesrcset", "inert", "inputmode", "integrity", "is", "ismap", "itemid", "itemprop",
    "itemref", "itemscope", "itemtype", "kind", "lang", "language", "list", "loading",
    "longdesc", "loop", "low", "marginheight", "marginwidth", "max", "maxlength", "media",
    "method", "min", "minlength", "multiple", "muted", "name", "nohref", "nomodule",
    "nonce", "noresize", "noshade", "novalidate", "nowrap", "open", "optimum", "ping",
    "placeholder", "playsinline", "popover", "popovertarget", "popovertargetaction", "poster", "preload", "profile",
    "prompt", "property", "readonly", "referrerpolicy", "rel", "required", "rev", "reversed",
    "role", "rows", "rowspan", "rules", "sandbox", "scheme", "scope", "scrolling",
    "selected", "shadowrootclonable", "shadowrootdelegatesfocus", "shadowrootmode", "shadowrootserializable", "shape", "size", "sizes",
    "spellcheck", "src", "srcdoc", "srclang", "srcset", "standby", "start", "step",
    "tabindex", "target", "translate", "type", "usemap", "valign", "value", "valuetype",
    "version", "vlink", "vspace", "width", "wrap", "leftmargin", "topmargin", "rightmargin",
    "bottommargin", "texttop", "absmiddle", "abscenter", "groups", "onclick", "onload", "onerror",
    "onsubmit", "onchange", "oninput", "onfocus", "onblur", "onkeydown", "onkeyup", "onmouseover",
    "onmouseout", "aria-activedescendant", "aria-atomic", "aria-autocomplete", "aria-busy", "aria-checked", "aria-controls", "aria-current",
    "aria-describedby", "aria-details", "aria-disabled", "aria-expanded", "aria-haspopup", "aria-hidden", "aria-invalid", "aria-label",
    "aria-labelledby", "aria-level", "aria-live", "aria-modal", "aria-multiline", "aria-multiselectable", "aria-orientation", "aria-owns",
    "aria-placeholder", "aria-posinset", "aria-pressed", "aria-readonly", "aria-required", "aria-roledescription", "aria-selected", "aria-setsize",
    "aria-sort", "aria-valuemax", "aria-valuemin", "aria-valuenow", "aria-valuetext", "d", "fill", "stroke",
    "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-dasharray", "stroke-dashoffset", "stroke-miterlimit", "stroke-opacity", "fill-opacity",
    "fill-rule", "clip-rule", "clip-path", "opacity", "transform", "x", "y", "x1",
    "y1", "x2", "y2", "cx", "cy", "r", "rx", "ry",
    "dx", "dy", "fx", "fy", "points", "offset", "stop-color", "stop-opacity",
    "font-family", "font-size", "font-weight", "font-style", "text-anchor", "dominant-baseline", "in", "in2",
    "result", "mode", "values", "operator", "from", "to", "by", "begin",
    "dur", "end", "display", "visibility", "overflow", "marker-start", "marker-mid", "marker-end",
    "definitionurl", "definitionURL", "mathvariant", "displaystyle", "attributeName", "attributeType", "baseFrequency", "baseProfile",
    "calcMode", "clipPathUnits", "diffuseConstant", "edgeMode", "filterUnits", "gradientTransform", "gradientUnits", "kernelMatrix",
    "kernelUnitLength", "keyPoints", "keySplines", "keyTimes", "lengthAdjust", "limitingConeAngle", "markerHeight", "markerUnits",
    "markerWidth", "maskContentUnits", "maskUnits", "numOctaves", "pathLength", "patternContentUnits", "patternTransform", "patternUnits",
    "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "refX", "refY",
    "repeatCount", "repeatDur", "requiredExtensions", "requiredFeatures", "specularConstant", "specularExponent", "spreadMethod", "startOffset",
    "stdDeviation", "stitchTiles", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength",
    "viewBox", "viewTarget", "xChannelSelector", "yChannelSelector", "zoomAndPan", "attributename", "attributetype", "basefrequency",
    "baseprofile", "calcmode", "clippathunits", "diffuseconstant", "edgemode", "filterunits", "gradienttransform", "gradientunits",
    "kernelmatrix", "kernelunitlength", "keypoints", "keysplines", "keytimes", "lengthadjust", "limitingconeangle", "markerheight",
    "markerunits", "markerwidth", "maskcontentunits", "maskunits", "numoctaves", "pathlength", "patterncontentunits", "patterntransform",
    "patternunits", "pointsatx", "pointsaty", "pointsatz", "preservealpha", "preserveaspectratio", "primitiveunits", "refx",
    "refy", "repeatcount", "repeatdur", "requiredextensions", "requiredfeatures", "specularconstant", "specularexponent", "spreadmethod",
    "startoffset", "stddeviation", "stitchtiles", "surfacescale", "systemlanguage", "tablevalues", "targetx", "targety",
    "textlength", "viewbox", "viewtarget", "xchannelselector", "ychannelselector", "zoomandpan", "xlink:actuate", "xlink:arcrole",
    "xlink:href", "xlink:role", "xlink:show", "xlink:title", "xlink:type", "xml:lang", "xml:space", "xmlns",
    "xmlns:xlink", "line-height", "text-align", "text-transform", "white-space-collapse", "text-wrap-mode", "text-wrap-style", "font-variation-settings",
    "font-feature-settings", "font-kerning", "font-variant-ligatures", "font-variant-numeric", "font-variant-caps", "word-break", "overflow-wrap", "letter-spacing",
    "word-spacing", "text-indent", "list-style-type", "list-style-position", "border-collapse", "border-spacing-x", "border-spacing-y", "caption-side",
    "empty-cells", "image-rendering", "font-synthesis-weight", "font-synthesis-style", "block-ellipsis", "quotes", "tab-size", "text-shadow",
    "list-style-image", "pointer-events", "-webkit-text-fill-color", "text-underline-offset", "text-spacing-trim", "hyphens", "text-align-last", "line-break",
    "text-justify", "writing-mode", "text-orientation", "text-combine-upright", "text-decoration-skip-ink", "position", "float", "box-sizing",
    "overflow-x", "overflow-y", "z-index", "vertical-align", "text-decoration-line", "text-decoration-style", "text-decoration-color", "text-decoration-thickness",
    "table-layout", "text-overflow", "aspect-ratio", "counter-reset", "counter-increment", "counter-set", "user-select", "scrollbar-width",
    "contain", "container-type", "container-name", "isolation", "mix-blend-mode", "appearance", "max-lines", "continue",
    "-webkit-box-orient", "content-visibility", "zoom", "min-width", "min-height", "max-width", "max-height", "margin-top",
    "margin-right", "margin-bottom", "margin-left", "padding-top", "padding-right", "padding-bottom", "padding-left", "top",
    "right", "bottom", "left", "contain-intrinsic-width", "contain-intrinsic-height", "border-top-width", "border-right-width", "border-bottom-width",
    "border-left-width", "border-top-style", "border-right-style", "border-bottom-style", "border-left-style", "border-top-color", "border-right-color", "border-bottom-color",
    "border-left-color", "border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius", "background-color", "background-image", "background-position-x",
    "background-position-y", "background-size", "background-repeat", "background-origin", "background-clip", "background-attachment", "mask-image", "mask-position",
    "mask-size", "mask-repeat", "mask-origin", "mask-clip", "mask-composite", "clip", "box-shadow", "transform-origin",
    "transform-box", "rotate", "scale", "perspective", "perspective-origin", "transform-style", "backface-visibility", "backdrop-filter",
    "outline-width", "outline-style", "outline-color", "outline-offset", "object-fit", "object-position", "border-image-source", "border-image-slice",
    "border-image-width", "border-image-outset", "border-image-repeat", "flex-direction", "flex-wrap", "flex-grow", "flex-shrink", "flex-basis",
    "justify-content", "align-items", "align-self", "align-content", "justify-items", "justify-self", "order", "row-gap",
    "column-gap", "column-count", "column-width", "column-rule-width", "column-rule-style", "column-rule-color", "column-span", "column-fill",
    "break-inside", "scrollbar-color", "scrollbar-gutter", "overflow-clip-margin", "grid-template-columns", "grid-template-rows", "grid-template-areas", "grid-auto-columns",
    "grid-auto-rows", "grid-auto-flow", "grid-row-start", "grid-row-end", "grid-column-start", "grid-column-end", "grid-lanes-direction", "grid-lanes-pack",
    "fit-tolerance", "animation-name", "animation-duration", "animation-timing-function", "animation-delay", "animation-iteration-count", "animation-direction", "animation-fill-mode",
    "animation-play-state", "animation-timeline", "animation-range-start", "animation-range-end", "transition-property", "transition-duration", "transition-timing-function", "transition-delay",
    "transition-behavior", "margin", "padding", "inset", "border-top", "border-right", "border-bottom", "border-left",
    "border-width", "border-style", "border-color", "border-radius", "background-position", "font-variant", "flex", "flex-flow",
    "gap", "grid-template", "grid", "grid-lanes", "grid-row", "grid-column", "grid-area", "place-content",
    "place-items", "place-self", "text-decoration", "list-style", "border-spacing", "all", "white-space", "text-wrap",
    "font-synthesis", "line-clamp", "-webkit-line-clamp", "margin-inline", "margin-block", "padding-inline", "padding-block", "inset-inline",
    "inset-block", "border-inline", "border-block", "border-inline-width", "border-block-width", "border-inline-style", "border-block-style", "border-inline-color",
    "border-block-color", "border-image", "outline", "animation", "animation-range", "transition", "container", "columns",
    "column-rule", "contain-intrinsic-size", "word-wrap", "grid-gap", "grid-row-gap", "grid-column-gap", "inline-size", "block-size",
    "min-inline-size", "min-block-size", "max-inline-size", "max-block-size", "margin-inline-start", "margin-inline-end", "margin-block-start", "margin-block-end",
    "padding-inline-start", "padding-inline-end", "padding-block-start", "padding-block-end", "inset-inline-start", "inset-inline-end", "inset-block-start", "inset-block-end",
    "border-inline-start", "border-inline-end", "border-block-start", "border-block-end", "border-inline-start-width", "border-inline-end-width", "border-block-start-width", "border-block-end-width",
    "border-inline-start-style", "border-inline-end-style", "border-block-start-style", "border-block-end-style", "border-inline-start-color", "border-inline-end-color", "border-block-start-color", "border-block-end-color",
    "border-start-start-radius", "border-start-end-radius", "border-end-end-radius", "border-end-start-radius", "overflow-inline", "overflow-block", "page-break-inside", "-webkit-column-break-inside",
    "-webkit-columns", "-moz-columns", "-webkit-column-count", "-moz-column-count", "-webkit-column-width", "-moz-column-width", "-webkit-column-gap", "-moz-column-gap",
    "-webkit-column-rule", "-moz-column-rule", "-webkit-column-rule-width", "-moz-column-rule-width", "-webkit-column-rule-style", "-moz-column-rule-style", "-webkit-column-rule-color", "-moz-column-rule-color",
    "-webkit-column-span", "-moz-column-span", "-webkit-column-fill", "-moz-column-fill", "-webkit-box-sizing", "-webkit-border-radius", "-webkit-border-top-left-radius", "-webkit-border-top-right-radius",
    "-webkit-border-bottom-right-radius", "-webkit-border-bottom-left-radius", "-webkit-flex", "-webkit-flex-direction", "-webkit-flex-wrap", "-webkit-flex-flow", "-webkit-flex-grow", "-webkit-flex-shrink",
    "-webkit-flex-basis", "-webkit-justify-content", "-webkit-align-items", "-webkit-align-self", "-webkit-align-content", "-webkit-order", "-webkit-opacity", "-webkit-background-size",
    "-webkit-background-origin", "-webkit-background-clip", "-webkit-mask", "-webkit-mask-image", "-webkit-mask-position", "-webkit-mask-size", "-webkit-mask-repeat", "-webkit-mask-origin",
    "-webkit-mask-clip", "-webkit-mask-composite", "-webkit-clip-path", "-webkit-box-shadow", "-webkit-user-select", "-webkit-appearance", "-webkit-animation", "-webkit-animation-name",
    "-webkit-animation-duration", "-webkit-animation-timing-function", "-webkit-animation-delay", "-webkit-animation-iteration-count", "-webkit-animation-direction", "-webkit-animation-fill-mode", "-webkit-animation-play-state", "-webkit-transition",
    "-webkit-transition-property", "-webkit-transition-duration", "-webkit-transition-timing-function", "-webkit-transition-delay", "-webkit-transform", "-webkit-transform-origin", "-webkit-transform-style", "-webkit-perspective",
    "-webkit-perspective-origin", "-webkit-backface-visibility", "-webkit-filter", "-webkit-writing-mode", "-webkit-text-orientation", "-moz-box-sizing", "-moz-border-radius", "-moz-opacity",
    "-moz-box-shadow", "-moz-user-select", "-moz-appearance", "-apple-system", "-infinity", "-moz-any", "-moz-any-link", "-moz-center",
    "-moz-crisp-edges", "-moz-fit-content", "-moz-keyframes", "-moz-max-content", "-moz-min-content", "-moz-pre-wrap", "-moz-read-only", "-moz-read-write",
    "-webkit-any", "-webkit-any-link", "-webkit-autofill", "-webkit-baseline-middle", "-webkit-box", "-webkit-calc", "-webkit-center", "-webkit-device-pixel-ratio",
    "-webkit-fit-content", "-webkit-inline-box", "-webkit-inline-flex", "-webkit-keyframes", "-webkit-left", "-webkit-legacy", "-webkit-max-content", "-webkit-min-content",
    "-webkit-right", "-webkit-sticky", "-webkit-xxx-large", "a98-rgb", "abs", "absolute", "acos", "active",
    "active-view-transition", "add", "after", "all-petite-caps", "all-small-caps", "allow-discrete", "alpha", "alphabetic",
    "alternate", "alternate-reverse", "and", "any-hover", "any-link", "any-pointer", "anywhere", "asin",
    "atan", "atan2", "attr", "auto", "auto-fill", "auto-fit", "auto-flow", "autofill",
    "avoid", "avoid-column", "avoid-page", "backdrop", "backwards", "balance", "balance-all", "base-select",
    "baseline", "before", "bevel", "blank", "blinkmacsystemfont", "block", "block-axis", "bold",
    "bolder", "border-box", "both", "both-edges", "break-all", "break-spaces", "break-word", "browser",
    "buffering", "butt", "c", "calc", "cap", "capitalize", "central", "ch",
    "checkbox", "checkmark", "cjk-decimal", "clamp", "close-quote", "cm", "col-resize", "collapse",
    "color-burn", "color-dodge", "color-gamut", "color-index", "color-mix", "column", "column-reverse", "common-ligatures",
    "condensed", "content-box", "contents", "contextual", "cos", "counter", "counters", "cover",
    "cqb", "cqh", "cqi", "cqmax", "cqmin", "cqw", "crisp-edges", "crosshair",
    "cubic-bezier", "cue", "current", "cursive", "dark", "darken", "dashed", "decimal",
    "decimal-leading-zero", "decreasing", "defined", "deg", "dense", "details-content", "device-aspect-ratio", "device-height",
    "device-width", "diagonal-fractions", "difference", "disc", "discard", "disclosure-closed", "disclosure-open", "discretionary-ligatures",
    "display-mode", "display-p3", "distribute", "dotted", "double", "down", "dpcm", "dpi",
    "dppx", "dvb", "dvh", "dvi", "dvmax", "dvmin", "dvw", "dynamic-range",
    "e", "ease", "ease-in", "ease-in-out", "ease-out", "ellipsis", "emoji", "empty",
    "enabled", "entry", "entry-crossing", "env", "evenodd", "ew-resize", "ex", "exclude",
    "exclusion", "exit", "exit-crossing", "exp", "expanded", "extra-condensed", "extra-expanded", "false",
    "fangsong", "fantasy", "fast", "file-selector-button", "fill-box", "fill-reverse", "fine", "first",
    "first-child", "first-letter", "first-line", "first-of-type", "fit-content", "fixed", "flat", "flex-end",
    "flex-start", "flow", "flow-end", "flow-root", "flow-start", "focus", "focus-visible", "focus-within",
    "font-face", "forced-colors", "forwards", "fr", "from-font", "fullscreen", "future", "grab",
    "grabbing", "grad", "grammar-error", "groove", "h", "hanging", "hard-light", "has",
    "help", "hide", "high-quality", "highlight", "hiragana", "hiragana-iroha", "historical-ligatures", "horizontal",
    "horizontal-tb", "host", "host-context", "hover", "hsl", "hsla", "hue", "hwb",
    "hypot", "ic", "icon", "ideographic", "import", "in-range", "increasing", "indeterminate",
    "infinite", "infinity", "inherit", "inherits", "initial", "initial-value", "inline", "inline-axis",
    "inline-block", "inline-end", "inline-flex", "inline-grid", "inline-grid-lanes", "inline-start", "inline-table", "inside",
    "inter-character", "inter-word", "intersect", "invalid", "invert", "inverted-colors", "isolate", "italic",
    "jump-both", "jump-end", "jump-none", "jump-start", "justify", "katakana", "katakana-iroha", "keep-all",
    "keyframes", "l", "lab", "landscape", "large", "larger", "last", "last-child",
    "last-of-type", "layer", "layout", "lch", "legacy", "lh", "light", "light-dark",
    "lighten", "lighter", "line-through", "linear", "lining-nums", "list-item", "listbox", "local",
    "local-link", "log", "longer", "loose", "lower-alpha", "lower-greek", "lower-latin", "lower-roman",
    "lowercase", "lr", "lr-tb", "ltr", "luminance", "luminosity", "lvb", "lvh",
    "lvi", "lvmax", "lvmin", "lvw", "manual", "match-parent", "match-source", "matches",
    "mathematical", "max-content", "medium", "menulist", "menulist-button", "message-box", "middle", "min-content",
    "minmax", "miter", "mixed", "mm", "mod", "modal", "monochrome", "monospace",
    "move", "multiply", "namespace", "nan", "nearest", "no-clip", "no-close-quote", "no-common-ligatures",
    "no-contextual", "no-discretionary-ligatures", "no-ellipsis", "no-historical-ligatures", "no-open-quote", "no-preference", "no-repeat", "nonzero",
    "normal", "not", "not-allowed", "ns-resize", "nth-child", "nth-last-child", "nth-last-of-type", "nth-of-type",
    "oblique", "off", "oklab", "oklch", "oldstyle-nums", "on", "only", "only-child",
    "only-of-type", "open-quote", "optional", "or", "ordinal", "orientation", "out-of-range", "outset",
    "outside", "overlay", "overline", "padding-box", "paint", "painted", "part", "past",
    "paused", "pc", "petite-caps", "pi", "picker-icon", "picture-in-picture", "pixelated", "placeholder-shown",
    "playing", "plus-lighter", "pointer", "popover-open", "portrait", "pow", "pre-line", "pre-wrap",
    "prefers-color-scheme", "prefers-contrast", "prefers-reduced-data", "prefers-reduced-motion", "prefers-reduced-transparency", "preserve", "preserve-3d", "preserve-breaks",
    "preserve-spaces", "pretty", "progress-bar", "progressive", "prophoto-rgb", "proportional-nums", "pt", "px",
    "rad", "radio", "rcap", "rch", "read-only", "read-write", "rec2020", "reduce",
    "relative", "rem", "repeat", "repeat-x", "repeat-y", "reset", "resolution", "reverse",
    "revert", "revert-layer", "rex", "rgb", "rgba", "ric", "ridge", "rl",
    "rl-tb", "rlh", "root", "round", "row", "row-resize", "row-reverse", "rtl",
    "ruby-text", "running", "safe", "sans-serif", "saturation", "scale-down", "scan", "screen",
    "scripting", "scroll", "scroll-state", "searchfield", "seeking", "selection", "selector", "self",
    "self-end", "self-start", "semi-condensed", "semi-expanded", "separate", "serif", "shorter", "show",
    "sideways", "sideways-lr", "sideways-right", "sideways-rl", "sign", "sin", "slashed-zero", "slotted",
    "small-caps", "small-caption", "smaller", "smooth", "soft-light", "solid", "space", "space-all",
    "space-around", "space-between", "space-evenly", "space-first", "spelling-error", "sqrt", "square", "srgb",
    "srgb-linear", "stable", "stacked-fractions", "stalled", "standard", "state", "static", "status-bar",
    "step-end", "step-start", "steps", "sticky", "stretch", "strict", "stroke-box", "subgrid",
    "subtract", "super", "supports", "svb", "svh", "svi", "svmax", "svmin",
    "svw", "syntax", "system-ui", "table-caption", "table-cell", "table-column", "table-column-group", "table-footer-group",
    "table-header-group", "table-row", "table-row-group", "tabular-nums", "tan", "target-text", "target-within", "tb",
    "tb-rl", "text-before-edge", "text-bottom", "text-top", "textfield", "thick", "thin", "titling-caps",
    "to-zero", "track-reverse", "trim-all", "trim-both", "trim-start", "true", "turn", "ui-monospace",
    "ui-rounded", "ui-sans-serif", "ui-serif", "ultra-condensed", "ultra-expanded", "underline", "unicase", "unsafe",
    "unset", "up", "update", "upper-alpha", "upper-latin", "upper-roman", "uppercase", "upright",
    "url", "user-invalid", "user-valid", "valid", "vb", "vertical", "vertical-lr", "vertical-rl",
    "vh", "vi", "video-dynamic-range", "view-box", "view-transition", "view-transition-group", "view-transition-image-pair", "view-transition-new",
    "view-transition-old", "visible", "visiblefill", "visiblepainted", "visiblestroke", "visited", "vmax", "vmin",
    "volume-locked", "vw", "w", "wait", "wavy", "weight", "where", "wrap-reverse",
    "x-large", "x-small", "xx-large", "xx-small", "xxx-large", "xyz", "xyz-d50", "xyz-d65",
    "z", "zoom-in", "zoom-out",
];
// 名前の先頭 8 バイトを詰めたものと、名前の長さ
pub(crate) static KEYS: [u64; 1707] = [
    0x0, 0x61, 0x72626261, 0x6d796e6f726361, 0x73736572646461, 0x74656c707061,
    0x61657261, 0x656c6369747261, 0x6564697361, 0x6f69647561, 0x62, 0x65736162,
    0x746e6f6665736162, 0x696462, 0x6f6462, 0x646e756f736762, 0x676962, 0x6b6e696c62,
    0x6f75716b636f6c62, 0x79646f62, 0x7262, 0x6e6f74747562, 0x7361766e6163, 0x6e6f6974706163,
    0x7265746e6563, 0x65746963, 0x65646f63, 0x6c6f63, 0x70756f72676c6f63, 0x61746164,
    0x7473696c61746164, 0x6464, 0x6c6564, 0x736c6961746564, 0x6e6664, 0x676f6c616964,
    0x726964, 0x766964, 0x6c64, 0x7464, 0x6d65, 0x6465626d65,
    0x746573646c656966, 0x6974706163676966, 0x657275676966, 0x746e6f66, 0x7265746f6f66, 0x6d726f66,
    0x656d617266, 0x746573656d617266, 0x3168, 0x3268, 0x3368, 0x3468,
    0x3568, 0x3668, 0x64616568, 0x726564616568, 0x70756f726768, 0x7268,
    0x6c6d7468, 0x69, 0x656d61726669, 0x6567616d69, 0x676d69, 0x7475706e69,
    0x736e69, 0x7865646e697369, 0x64626b, 0x6e656779656b, 0x6c6562616c, 0x646e6567656c,
    0x696c, 0x6b6e696c, 0x676e697473696c, 0x6e69616d, 0x70616d, 0x6b72616d,
    0x6565757172616d, 0x756e656d, 0x6d657469756e656d, 0x6174656d, 0x726574656d, 0x6c6f6369746c756d,
    0x76616e, 0x64697478656e, 0x72626f6e, 0x6465626d656f6e, 0x73656d6172666f6e, 0x7470697263736f6e,
    0x7463656a626f, 0x6c6f, 0x70756f726774706f, 0x6e6f6974706f, 0x74757074756f, 0x70,
    0x6d61726170, 0x65727574636970, 0x7865746e69616c70, 0x657270, 0x73736572676f7270, 0x71,
    0x6272, 0x7072, 0x7472, 0x637472, 0x79627572, 0x73,
    0x706d6173, 0x747069726373, 0x686372616573, 0x6e6f6974636573, 0x7463656c6573, 0x64657463656c6573,
    0x746f6c73, 0x6c6c616d73, 0x656372756f73, 0x726563617073, 0x6e617073, 0x656b69727473,
    0x676e6f727473, 0x656c797473, 0x627573, 0x7972616d6d7573, 0x707573, 0x656c626174,
    0x79646f6274, 0x6474, 0x6574616c706d6574, 0x6165726174786574, 0x746f6f6674, 0x6874,
    0x6461656874, 0x656d6974, 0x656c746974, 0x7274, 0x6b63617274, 0x7474,
    0x75, 0x6c75, 0x726176, 0x6f65646976, 0x726277, 0x706d78,
    0x6874616d, 0x696d, 0x6f6d, 0x6e6d, 0x736d, 0x747865746d,
    0x697461746f6e6e61, 0x6870796c676d, 0x616d6e67696c616d, 0x697461746f6e6e61, 0x6369746e616d6573, 0x776f726d,
    0x636172666d, 0x747271736d, 0x746f6f726d, 0x656c7974736d, 0x726f7272656d, 0x6465646461706d,
    0x6d6f746e6168706d, 0x6465636e65666d, 0x65736f6c636e656d, 0x6275736d, 0x7075736d, 0x7075736275736d,
    0x7265646e756d, 0x7265766f6d, 0x766f7265646e756d, 0x637369746c756d6d, 0x656c6261746d, 0x72746d,
    0x64746d, 0x65636170736d, 0x6e6f697463616d, 0x656e6f6e, 0x697263736572706d, 0x677673,
    0x67, 0x73666564, 0x6c6f626d7973, 0x657375, 0x68746170, 0x74636572,
    0x656c63726963, 0x657370696c6c65, 0x656e696c, 0x656e696c796c6f70, 0x6e6f67796c6f70, 0x74786574,
    0x6e61707374, 0x66657274, 0x686374697773, 0x63736564, 0x617461646174656d, 0x706f7473,
    0x6e726574746170, 0x6b73616d, 0x72656b72616d, 0x7265746c6966, 0x6574616d696e61, 0x746573,
    0x687461706d, 0x77656976, 0x726f73727563, 0x6870796c67, 0x6870796c47746c61, 0x6870796c47746c61,
    0x6870796c47746c61, 0x436574616d696e61, 0x4d6574616d696e61, 0x546574616d696e61, 0x6874615070696c63, 0x646e656c426566,
    0x4d726f6c6f436566, 0x6e6f706d6f436566, 0x736f706d6f436566, 0x6c6f766e6f436566, 0x7375666669446566, 0x616c707369446566,
    0x6e61747369446566, 0x6853706f72446566, 0x646f6f6c466566, 0x41636e75466566, 0x42636e75466566, 0x47636e75466566,
    0x52636e75466566, 0x6973737561476566, 0x6567616d496566, 0x656772654d6566, 0x4e656772654d6566, 0x6f6870726f4d6566,
    0x74657366664f6566, 0x4c746e696f506566, 0x6c75636570536566, 0x694c746f70536566, 0x656c69546566, 0x6c75627275546566,
    0x4f6e676965726f66, 0x6665526870796c67, 0x72477261656e696c, 0x72476c6169646172, 0x6874615074786574, 0x6870796c67746c61,
    0x6870796c67746c61, 0x6870796c67746c61, 0x636574616d696e61, 0x6d6574616d696e61, 0x746574616d696e61, 0x6874617070696c63,
    0x646e656c626566, 0x6d726f6c6f636566, 0x6e6f706d6f636566, 0x736f706d6f636566, 0x6c6f766e6f636566, 0x7375666669646566,
    0x616c707369646566, 0x6e61747369646566, 0x6873706f72646566, 0x646f6f6c666566, 0x61636e75666566, 0x62636e75666566,
    0x67636e75666566, 0x72636e75666566, 0x6973737561676566, 0x6567616d696566, 0x656772656d6566, 0x6e656772656d6566,
    0x6f6870726f6d6566, 0x74657366666f6566, 0x6c746e696f706566, 0x6c75636570736566, 0x696c746f70736566, 0x656c69746566,
    0x6c75627275746566, 0x6f6e676965726f66, 0x6665726870796c67, 0x72677261656e696c, 0x72676c6169646172, 0x6874617074786574,
    0x747065636361, 0x632d747065636361, 0x656b737365636361, 0x6e6f69746361, 0x6e67696c61, 0x6b6e696c61,
    0x776f6c6c61, 0x6c7566776f6c6c61, 0x746c61, 0x65766968637261, 0x7361, 0x636e797361,
    0x697061636f747561, 0x706d6f636f747561, 0x72726f636f747561, 0x75636f666f747561, 0x79616c706f747561, 0x73697861,
    0x756f72676b636162, 0x726f697661686562, 0x726f6c6f636762, 0x726564726f62, 0x6f63726564726f62, 0x646461706c6c6563,
    0x636170736c6c6563, 0x72616863, 0x66666f72616863, 0x74657372616863, 0x64656b63656863, 0x7373616c63,
    0x64697373616c63, 0x7261656c63, 0x79626465736f6c63, 0x6573616265646f63, 0x6570797465646f63, 0x726f6c6f63,
    0x736c6f63, 0x6e6170736c6f63, 0x646e616d6d6f63, 0x66646e616d6d6f63, 0x746361706d6f63, 0x746e65746e6f63,
    0x65746e65746e6f63, 0x736c6f72746e6f63, 0x7364726f6f63, 0x69726f73736f7263, 0x656d697465746164, 0x6572616c636564,
    0x676e69646f636564, 0x746c7561666564, 0x7265666564, 0x6f69746365726964, 0x656d616e726964, 0x64656c6261736964,
    0x64616f6c6e776f64, 0x6c62616767617264, 0x676e69646f636e65, 0x65707974636e65, 0x79656b7265746e65, 0x65636166,
    0x6972706863746566, 0x726f66, 0x697463616d726f66, 0x74636e656d726f66, 0x6874656d6d726f66, 0x61766f6e6d726f66,
    0x677261746d726f66, 0x726f62656d617266, 0x73726564616568, 0x746867696568, 0x6e6564646968, 0x68676968,
    0x66657268, 0x676e616c66657268, 0x656361707368, 0x7571652d70747468, 0x6469, 0x7a69736567616d69,
    0x6372736567616d69, 0x7472656e69, 0x646f6d7475706e69, 0x7469726765746e69, 0x7369, 0x70616d7369,
    0x64696d657469, 0x706f72706d657469, 0x6665726d657469, 0x706f63736d657469, 0x657079746d657469, 0x646e696b,
    0x676e616c, 0x65676175676e616c, 0x7473696c, 0x676e6964616f6c, 0x63736564676e6f6c, 0x706f6f6c,
    0x776f6c, 0x65686e696772616d, 0x69776e696772616d, 0x78616d, 0x74676e656c78616d, 0x616964656d,
    0x646f6874656d, 0x6e696d, 0x74676e656c6e696d, 0x656c7069746c756d, 0x646574756d, 0x656d616e,
    0x666572686f6e, 0x656c75646f6d6f6e, 0x65636e6f6e, 0x657a697365726f6e, 0x65646168736f6e, 0x6164696c61766f6e,
    0x706172776f6e, 0x6e65706f, 0x6d756d6974706f, 0x676e6970, 0x6c6f686563616c70, 0x6c6e697379616c70,
    0x7265766f706f70, 0x747265766f706f70, 0x747265766f706f70, 0x726574736f70, 0x64616f6c657270, 0x656c69666f7270,
    0x74706d6f7270, 0x79747265706f7270, 0x796c6e6f64616572, 0x7265727265666572, 0x6c6572, 0x6465726975716572,
    0x766572, 0x6465737265766572, 0x656c6f72, 0x73776f72, 0x6e617073776f72, 0x73656c7572,
    0x786f62646e6173, 0x656d65686373, 0x65706f6373, 0x6e696c6c6f726373, 0x64657463656c6573, 0x6f72776f64616873,
    0x6f72776f64616873, 0x6f72776f64616873, 0x6f72776f64616873, 0x6570616873, 0x657a6973, 0x73657a6973,
    0x6568636c6c657073, 0x637273, 0x636f64637273, 0x676e616c637273, 0x746573637273, 0x7962646e617473,
    0x7472617473, 0x70657473, 0x7865646e69626174, 0x746567726174, 0x74616c736e617274, 0x65707974,
    0x70616d657375, 0x6e67696c6176, 0x65756c6176, 0x70797465756c6176, 0x6e6f6973726576, 0x6b6e696c76,
    0x656361707376, 0x6874646977, 0x70617277, 0x6772616d7466656c, 0x696772616d706f74, 0x72616d7468676972,
    0x616d6d6f74746f62, 0x706f7474786574, 0x6c6464696d736261, 0x65746e6563736261, 0x7370756f7267, 0x6b63696c636e6f,
    0x64616f6c6e6f, 0x726f7272656e6f, 0x74696d6275736e6f, 0x65676e6168636e6f, 0x7475706e696e6f, 0x7375636f666e6f,
    0x72756c626e6f, 0x776f6479656b6e6f, 0x707579656b6e6f, 0x6f6573756f6d6e6f, 0x6f6573756f6d6e6f, 0x7463612d61697261,
    0x6f74612d61697261, 0x7475612d61697261, 0x7375622d61697261, 0x6568632d61697261, 0x6e6f632d61697261, 0x7275632d61697261,
    0x7365642d61697261, 0x7465642d61697261, 0x7369642d61697261, 0x7078652d61697261, 0x7361682d61697261, 0x6469682d61697261,
    0x766e692d61697261, 0x62616c2d61697261, 0x62616c2d61697261, 0x76656c2d61697261, 0x76696c2d61697261, 0x646f6d2d61697261,
    0x6c756d2d61697261, 0x6c756d2d61697261, 0x69726f2d61697261, 0x6e776f2d61697261, 0x616c702d61697261, 0x736f702d61697261,
    0x6572702d61697261, 0x6165722d61697261, 0x7165722d61697261, 0x6c6f722d61697261, 0x6c65732d61697261, 0x7465732d61697261,
    0x726f732d61697261, 0x6c61762d61697261, 0x6c61762d61697261, 0x6c61762d61697261, 0x6c61762d61697261, 0x64,
    0x6c6c6966, 0x656b6f727473, 0x772d656b6f727473, 0x6c2d656b6f727473, 0x6c2d656b6f727473, 0x642d656b6f727473,
    0x642d656b6f727473, 0x6d2d656b6f727473, 0x6f2d656b6f727473, 0x61706f2d6c6c6966, 0x6c75722d6c6c6966, 0x6c75722d70696c63,
    0x7461702d70696c63, 0x7974696361706f, 0x726f66736e617274, 0x78, 0x79, 0x3178,
    0x3179, 0x3278, 0x3279, 0x7863, 0x7963, 0x72,
    0x7872, 0x7972, 0x7864, 0x7964, 0x7866, 0x7966,
    0x73746e696f70, 0x74657366666f, 0x6c6f632d706f7473, 0x61706f2d706f7473, 0x6d61662d746e6f66, 0x7a69732d746e6f66,
    0x6965772d746e6f66, 0x7974732d746e6f66, 0x636e612d74786574, 0x746e616e696d6f64, 0x6e69, 0x326e69,
    0x746c75736572, 0x65646f6d, 0x7365756c6176, 0x726f74617265706f, 0x6d6f7266, 0x6f74,
    0x7962, 0x6e69676562, 0x727564, 0x646e65, 0x79616c70736964, 0x696c696269736976,
    0x776f6c667265766f, 0x732d72656b72616d, 0x6d2d72656b72616d, 0x652d72656b72616d, 0x6974696e69666564, 0x6974696e69666564,
    0x697261766874616d, 0x7379616c70736964, 0x7475626972747461, 0x7475626972747461, 0x7165724665736162, 0x666f725065736162,
    0x65646f4d636c6163, 0x6874615070696c63, 0x4365737566666964, 0x65646f4d65676465, 0x6e557265746c6966, 0x746e656964617267,
    0x746e656964617267, 0x614d6c656e72656b, 0x6e556c656e72656b, 0x746e696f5079656b, 0x6e696c705379656b, 0x73656d695479656b,
    0x64416874676e656c, 0x676e6974696d696c, 0x654872656b72616d, 0x6e5572656b72616d, 0x695772656b72616d, 0x746e6f436b73616d,
    0x74696e556b73616d, 0x766174634f6d756e, 0x676e654c68746170, 0x436e726574746170, 0x546e726574746170, 0x556e726574746170,
    0x744173746e696f70, 0x744173746e696f70, 0x744173746e696f70, 0x6576726573657270, 0x6576726573657270, 0x766974696d697270,
    0x58666572, 0x59666572, 0x6f43746165706572, 0x7544746165706572, 0x6465726975716572, 0x6465726975716572,
    0x72616c7563657073, 0x72616c7563657073, 0x654d646165727073, 0x66664f7472617473, 0x6169766544647473, 0x6954686374697473,
    0x5365636166727573, 0x614c6d6574737973, 0x6c6156656c626174, 0x58746567726174, 0x59746567726174, 0x676e654c74786574,
    0x786f4277656976, 0x6772615477656976, 0x6c656e6e61684378, 0x6c656e6e61684379, 0x50646e416d6f6f7a, 0x7475626972747461,
    0x7475626972747461, 0x7165726665736162, 0x666f727065736162, 0x65646f6d636c6163, 0x6874617070696c63, 0x6365737566666964,
    0x65646f6d65676465, 0x6e757265746c6966, 0x746e656964617267, 0x746e656964617267, 0x616d6c656e72656b, 0x6e756c656e72656b,
    0x746e696f7079656b, 0x6e696c707379656b, 0x73656d697479656b, 0x64616874676e656c, 0x676e6974696d696c, 0x656872656b72616d,
    0x6e7572656b72616d, 0x697772656b72616d, 0x746e6f636b73616d, 0x74696e756b73616d, 0x766174636f6d756e, 0x676e656c68746170,
    0x636e726574746170, 0x746e726574746170, 0x756e726574746170, 0x746173746e696f70, 0x746173746e696f70, 0x746173746e696f70,
    0x6576726573657270, 0x6576726573657270, 0x766974696d697270, 0x78666572, 0x79666572, 0x6f63746165706572,
    0x7564746165706572, 0x6465726975716572, 0x6465726975716572, 0x72616c7563657073, 0x72616c7563657073, 0x656d646165727073,
    0x66666f7472617473, 0x6169766564647473, 0x6974686374697473, 0x7365636166727573, 0x616c6d6574737973, 0x6c6176656c626174,
    0x78746567726174, 0x79746567726174, 0x676e656c74786574, 0x786f6277656976, 0x6772617477656976, 0x6c656e6e61686378,
    0x6c656e6e61686379, 0x70646e616d6f6f7a, 0x63613a6b6e696c78, 0x72613a6b6e696c78, 0x72683a6b6e696c78, 0x6f723a6b6e696c78,
    0x68733a6b6e696c78, 0x69743a6b6e696c78, 0x79743a6b6e696c78, 0x676e616c3a6c6d78, 0x636170733a6c6d78, 0x736e6c6d78,
    0x6c783a736e6c6d78, 0x6965682d656e696c, 0x696c612d74786574, 0x6172742d74786574, 0x70732d6574696877, 0x6172772d74786574,
    0x6172772d74786574, 0x7261762d746e6f66, 0x6165662d746e6f66, 0x72656b2d746e6f66, 0x7261762d746e6f66, 0x7261762d746e6f66,
    0x7261762d746e6f66, 0x6572622d64726f77, 0x776f6c667265766f, 0x732d72657474656c, 0x6170732d64726f77, 0x646e692d74786574,
    0x7974732d7473696c, 0x7974732d7473696c, 0x632d726564726f62, 0x732d726564726f62, 0x732d726564726f62, 0x2d6e6f6974706163,
    0x65632d7974706d65, 0x65722d6567616d69, 0x6e79732d746e6f66, 0x6e79732d746e6f66, 0x6c652d6b636f6c62, 0x7365746f7571,
    0x657a69732d626174, 0x6168732d74786574, 0x7974732d7473696c, 0x2d7265746e696f70, 0x2d74696b6265772d, 0x646e752d74786574,
    0x6170732d74786574, 0x736e6568707968, 0x696c612d74786574, 0x6572622d656e696c, 0x73756a2d74786574, 0x2d676e6974697277,
    0x69726f2d74786574, 0x6d6f632d74786574, 0x6365642d74786574, 0x6e6f697469736f70, 0x74616f6c66, 0x697a69732d786f62,
    0x776f6c667265766f, 0x776f6c667265766f, 0x7865646e692d7a, 0x6c61636974726576, 0x6365642d74786574, 0x6365642d74786574,
    0x6365642d74786574, 0x6365642d74786574, 0x616c2d656c626174, 0x65766f2d74786574, 0x722d746365707361, 0x2d7265746e756f63,
    0x2d7265746e756f63, 0x2d7265746e756f63, 0x6c65732d72657375, 0x61626c6c6f726373, 0x6e6961746e6f63, 0x656e6961746e6f63,
    0x656e6961746e6f63, 0x6f6974616c6f7369, 0x6e656c622d78696d, 0x6e61726165707061, 0x656e696c2d78616d, 0x65756e69746e6f63,
    0x2d74696b6265772d, 0x2d746e65746e6f63, 0x6d6f6f7a, 0x746469772d6e696d, 0x676965682d6e696d, 0x746469772d78616d,
    0x676965682d78616d, 0x742d6e696772616d, 0x722d6e696772616d, 0x622d6e696772616d, 0x6c2d6e696772616d, 0x2d676e6964646170,
    0x2d676e6964646170, 0x2d676e6964646170, 0x2d676e6964646170, 0x706f74, 0x7468676972, 0x6d6f74746f62,
    0x7466656c, 0x2d6e6961746e6f63, 0x2d6e6961746e6f63, 0x742d726564726f62, 0x722d726564726f62, 0x622d726564726f62,
    0x6c2d726564726f62, 0x742d726564726f62, 0x722d726564726f62, 0x622d726564726f62, 0x6c2d726564726f62, 0x742d726564726f62,
    0x722d726564726f62, 0x622d726564726f62, 0x6c2d726564726f62, 0x742d726564726f62, 0x742d726564726f62, 0x622d726564726f62,
    0x622d726564726f62, 0x756f72676b636162, 0x756f72676b636162, 0x756f72676b636162, 0x756f72676b636162, 0x756f72676b636162,
    0x756f72676b636162, 0x756f72676b636162, 0x756f72676b636162, 0x756f72676b636162, 0x616d692d6b73616d, 0x736f702d6b73616d,
    0x7a69732d6b73616d, 0x7065722d6b73616d, 0x69726f2d6b73616d, 0x696c632d6b73616d, 0x6d6f632d6b73616d, 0x70696c63,
    0x646168732d786f62, 0x726f66736e617274, 0x726f66736e617274, 0x657461746f72, 0x656c616373, 0x7463657073726570,
    0x7463657073726570, 0x726f66736e617274, 0x656361666b636162, 0x706f72646b636162, 0x2d656e696c74756f, 0x2d656e696c74756f,
    0x2d656e696c74756f, 0x2d656e696c74756f, 0x662d7463656a626f, 0x702d7463656a626f, 0x692d726564726f62, 0x692d726564726f62,
    0x692d726564726f62, 0x692d726564726f62, 0x692d726564726f62, 0x7269642d78656c66, 0x6172772d78656c66, 0x6f72672d78656c66,
    0x7268732d78656c66, 0x7361622d78656c66, 0x2d7966697473756a, 0x74692d6e67696c61, 0x65732d6e67696c61, 0x6f632d6e67696c61,
    0x2d7966697473756a, 0x2d7966697473756a, 0x726564726f, 0x7061672d776f72, 0x672d6e6d756c6f63, 0x632d6e6d756c6f63,
    0x772d6e6d756c6f63, 0x722d6e6d756c6f63, 0x722d6e6d756c6f63, 0x722d6e6d756c6f63, 0x732d6e6d756c6f63, 0x662d6e6d756c6f63,
    0x6e692d6b61657262, 0x61626c6c6f726373, 0x61626c6c6f726373, 0x776f6c667265766f, 0x6d65742d64697267, 0x6d65742d64697267,
    0x6d65742d64697267, 0x7475612d64697267, 0x7475612d64697267, 0x7475612d64697267, 0x776f722d64697267, 0x776f722d64697267,
    0x6c6f632d64697267, 0x6c6f632d64697267, 0x6e616c2d64697267, 0x6e616c2d64697267, 0x656c6f742d746966, 0x6f6974616d696e61,
    0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61,
    0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61, 0x6f6974616d696e61, 0x697469736e617274, 0x697469736e617274,
    0x697469736e617274, 0x697469736e617274, 0x697469736e617274, 0x6e696772616d, 0x676e6964646170, 0x7465736e69,
    0x742d726564726f62, 0x722d726564726f62, 0x622d726564726f62, 0x6c2d726564726f62, 0x772d726564726f62, 0x732d726564726f62,
    0x632d726564726f62, 0x722d726564726f62, 0x756f72676b636162, 0x7261762d746e6f66, 0x78656c66, 0x6f6c662d78656c66,
    0x706167, 0x6d65742d64697267, 0x64697267, 0x6e616c2d64697267, 0x776f722d64697267, 0x6c6f632d64697267,
    0x6572612d64697267, 0x6f632d6563616c70, 0x74692d6563616c70, 0x65732d6563616c70, 0x6365642d74786574, 0x7974732d7473696c,
    0x732d726564726f62, 0x6c6c61, 0x70732d6574696877, 0x6172772d74786574, 0x6e79732d746e6f66, 0x616c632d656e696c,
    0x2d74696b6265772d, 0x692d6e696772616d, 0x622d6e696772616d, 0x2d676e6964646170, 0x2d676e6964646170, 0x6e692d7465736e69,
    0x6c622d7465736e69, 0x692d726564726f62, 0x622d726564726f62, 0x692d726564726f62, 0x622d726564726f62, 0x692d726564726f62,
    0x622d726564726f62, 0x692d726564726f62, 0x622d726564726f62, 0x692d726564726f62, 0x656e696c74756f, 0x6f6974616d696e61,
    0x6f6974616d696e61, 0x697469736e617274, 0x656e6961746e6f63, 0x736e6d756c6f63, 0x722d6e6d756c6f63, 0x2d6e6961746e6f63,
    0x6172772d64726f77, 0x7061672d64697267, 0x776f722d64697267, 0x6c6f632d64697267, 0x732d656e696c6e69, 0x69732d6b636f6c62,
    0x696c6e692d6e696d, 0x636f6c622d6e696d, 0x696c6e692d78616d, 0x636f6c622d78616d, 0x692d6e696772616d, 0x692d6e696772616d,
    0x622d6e696772616d, 0x622d6e696772616d, 0x2d676e6964646170, 0x2d676e6964646170, 0x2d676e6964646170, 0x2d676e6964646170,
    0x6e692d7465736e69, 0x6e692d7465736e69, 0x6c622d7465736e69, 0x6c622d7465736e69, 0x692d726564726f62, 0x692d726564726f62,
    0x622d726564726f62, 0x622d726564726f62, 0x692d726564726f62, 0x692d726564726f62, 0x622d726564726f62, 0x622d726564726f62,
    0x692d726564726f62, 0x692d726564726f62, 0x622d726564726f62, 0x622d726564726f62, 0x692d726564726f62, 0x692d726564726f62,
    0x622d726564726f62, 0x622d726564726f62, 0x732d726564726f62, 0x732d726564726f62, 0x652d726564726f62, 0x652d726564726f62,
    0x776f6c667265766f, 0x776f6c667265766f, 0x6572622d65676170, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d,
    0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d,
    0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d,
    0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d, 0x2d74696b6265772d, 0x6c6f632d7a6f6d2d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x786f622d7a6f6d2d, 0x726f622d7a6f6d2d, 0x61706f2d7a6f6d2d,
    0x786f622d7a6f6d2d, 0x6573752d7a6f6d2d, 0x7070612d7a6f6d2d, 0x732d656c7070612d, 0x74696e69666e692d, 0x796e612d7a6f6d2d,
    0x796e612d7a6f6d2d, 0x6e65632d7a6f6d2d, 0x6972632d7a6f6d2d, 0x7469662d7a6f6d2d, 0x79656b2d7a6f6d2d, 0x78616d2d7a6f6d2d,
    0x6e696d2d7a6f6d2d, 0x6572702d7a6f6d2d, 0x6165722d7a6f6d2d, 0x6165722d7a6f6d2d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d,
    0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x2d74696b6265772d, 0x6267722d383961,
    0x736261, 0x6574756c6f736261, 0x736f6361, 0x657669746361, 0x762d657669746361, 0x646461,
    0x7265746661, 0x697465702d6c6c61, 0x6c616d732d6c6c61, 0x69642d776f6c6c61, 0x6168706c61, 0x7465626168706c61,
    0x74616e7265746c61, 0x74616e7265746c61, 0x646e61, 0x65766f682d796e61, 0x6b6e696c2d796e61, 0x6e696f702d796e61,
    0x6572656877796e61, 0x6e697361, 0x6e617461, 0x326e617461, 0x72747461, 0x6f747561,
    0x6c69662d6f747561, 0x7469662d6f747561, 0x6f6c662d6f747561, 0x6c6c69666f747561, 0x64696f7661, 0x6f632d64696f7661,
    0x61702d64696f7661, 0x706f72646b636162, 0x647261776b636162, 0x65636e616c6162, 0x2d65636e616c6162, 0x6c65732d65736162,
    0x656e696c65736162, 0x65726f666562, 0x6c65766562, 0x6b6e616c62, 0x63616d6b6e696c62, 0x6b636f6c62,
    0x78612d6b636f6c62, 0x646c6f62, 0x7265646c6f62, 0x622d726564726f62, 0x68746f62, 0x6764652d68746f62,
    0x6c612d6b61657262, 0x70732d6b61657262, 0x6f772d6b61657262, 0x726573776f7262, 0x6e69726566667562, 0x74747562,
    0x63, 0x636c6163, 0x706163, 0x696c617469706163, 0x6c6172746e6563, 0x6863,
    0x786f626b63656863, 0x72616d6b63656863, 0x696365642d6b6a63, 0x706d616c63, 0x75712d65736f6c63, 0x6d63,
    0x697365722d6c6f63, 0x657370616c6c6f63, 0x75622d726f6c6f63, 0x6f642d726f6c6f63, 0x61672d726f6c6f63, 0x6e692d726f6c6f63,
    0x696d2d726f6c6f63, 0x6e6d756c6f63, 0x722d6e6d756c6f63, 0x6c2d6e6f6d6d6f63, 0x65736e65646e6f63, 0x2d746e65746e6f63,
    0x73746e65746e6f63, 0x75747865746e6f63, 0x736f63, 0x7265746e756f63, 0x737265746e756f63, 0x7265766f63,
    0x627163, 0x687163, 0x697163, 0x78616d7163, 0x6e696d7163, 0x777163,
    0x64652d7073697263, 0x69616873736f7263, 0x65622d6369627563, 0x657563, 0x746e6572727563, 0x65766973727563,
    0x6b726164, 0x6e656b726164, 0x646568736164, 0x6c616d69636564, 0x2d6c616d69636564, 0x6973616572636564,
    0x64656e69666564, 0x676564, 0x65736e6564, 0x2d736c6961746564, 0x612d656369766564, 0x682d656369766564,
    0x772d656369766564, 0x6c616e6f67616964, 0x6e65726566666964, 0x63736964, 0x64726163736964, 0x75736f6c63736964,
    0x75736f6c63736964, 0x6974657263736964, 0x2d79616c70736964, 0x2d79616c70736964, 0x7562697274736964, 0x646574746f64,
    0x656c62756f64, 0x6e776f64, 0x6d637064, 0x697064, 0x78707064, 0x627664,
    0x687664, 0x697664, 0x78616d7664, 0x6e696d7664, 0x777664, 0x2d63696d616e7964,
    0x65, 0x65736165, 0x6e692d65736165, 0x2d6e692d65736165, 0x74756f2d65736165, 0x73697370696c6c65,
    0x696a6f6d65, 0x7974706d65, 0x64656c62616e65, 0x7972746e65, 0x72632d7972746e65, 0x766e65,
    0x64646f6e657665, 0x7a697365722d7765, 0x7865, 0x6564756c637865, 0x6f6973756c637865, 0x74697865,
    0x6f72632d74697865, 0x707865, 0x6465646e61707865, 0x6f632d6172747865, 0x78652d6172747865, 0x65736c6166,
    0x676e6f73676e6166, 0x797361746e6166, 0x74736166, 0x6c65732d656c6966, 0x786f622d6c6c6966, 0x7665722d6c6c6966,
    0x656e6966, 0x7473726966, 0x68632d7473726966, 0x656c2d7473726966, 0x696c2d7473726966, 0x666f2d7473726966,
    0x746e6f632d746966, 0x6465786966, 0x74616c66, 0x646e652d78656c66, 0x6174732d78656c66, 0x776f6c66,
    0x646e652d776f6c66, 0x6f6f722d776f6c66, 0x6174732d776f6c66, 0x7375636f66, 0x69762d7375636f66, 0x69772d7375636f66,
    0x6361662d746e6f66, 0x632d646563726f66, 0x7364726177726f66, 0x7266, 0x6e6f662d6d6f7266, 0x657263736c6c7566,
    0x657275747566, 0x62617267, 0x676e696262617267, 0x64617267, 0x2d72616d6d617267, 0x65766f6f7267,
    0x68, 0x676e69676e6168, 0x67696c2d64726168, 0x736168, 0x706c6568, 0x65646968,
    0x6175712d68676968, 0x6867696c68676968, 0x616e616761726968, 0x616e616761726968, 0x6369726f74736968, 0x746e6f7a69726f68,
    0x746e6f7a69726f68, 0x74736f68, 0x6e6f632d74736f68, 0x7265766f68, 0x6c7368, 0x616c7368,
    0x657568, 0x627768, 0x746f707968, 0x6369, 0x6e6f6369, 0x706172676f656469,
    0x74726f706d69, 0x65676e61722d6e69, 0x6973616572636e69, 0x6d72657465646e69, 0x6574696e69666e69, 0x7974696e69666e69,
    0x74697265686e69, 0x7374697265686e69, 0x6c616974696e69, 0x2d6c616974696e69, 0x656e696c6e69, 0x612d656e696c6e69,
    0x622d656e696c6e69, 0x652d656e696c6e69, 0x662d656e696c6e69, 0x672d656e696c6e69, 0x672d656e696c6e69, 0x732d656e696c6e69,
    0x742d656e696c6e69, 0x656469736e69, 0x68632d7265746e69, 0x6f772d7265746e69, 0x6365737265746e69, 0x64696c61766e69,
    0x747265766e69, 0x6465747265766e69, 0x6574616c6f7369, 0x63696c617469, 0x746f622d706d756a, 0x646e652d706d756a,
    0x6e6f6e2d706d756a, 0x6174732d706d756a, 0x7966697473756a, 0x616e616b6174616b, 0x616e616b6174616b, 0x6c6c612d7065656b,
    0x656d61726679656b, 0x6c, 0x62616c, 0x70616373646e616c, 0x656772616c, 0x72656772616c,
    0x7473616c, 0x6968632d7473616c, 0x2d666f2d7473616c, 0x726579616c, 0x74756f79616c, 0x68636c,
    0x79636167656c, 0x686c, 0x746867696c, 0x61642d746867696c, 0x6e65746867696c, 0x7265746867696c,
    0x7268742d656e696c, 0x7261656e696c, 0x6e2d676e696e696c, 0x6574692d7473696c, 0x786f627473696c, 0x6c61636f6c,
    0x696c2d6c61636f6c, 0x676f6c, 0x7265676e6f6c, 0x65736f6f6c, 0x6c612d7265776f6c, 0x72672d7265776f6c,
    0x616c2d7265776f6c, 0x6f722d7265776f6c, 0x7361637265776f6c, 0x726c, 0x62742d726c, 0x72746c,
    0x636e616e696d756c, 0x69736f6e696d756c, 0x62766c, 0x68766c, 0x69766c, 0x78616d766c,
    0x6e696d766c, 0x77766c, 0x6c61756e616d, 0x61702d686374616d, 0x6f732d686374616d, 0x7365686374616d,
    0x74616d656874616d, 0x746e6f632d78616d, 0x6d756964656d, 0x7473696c756e656d, 0x7473696c756e656d, 0x2d6567617373656d,
    0x656c6464696d, 0x746e6f632d6e696d, 0x78616d6e696d, 0x726574696d, 0x646578696d, 0x6d6d,
    0x646f6d, 0x6c61646f6d, 0x6f7268636f6e6f6d, 0x636170736f6e6f6d, 0x65766f6d, 0x796c7069746c756d,
    0x63617073656d616e, 0x6e616e, 0x7473657261656e, 0x70696c632d6f6e, 0x65736f6c632d6f6e, 0x6f6d6d6f632d6f6e,
    0x65746e6f632d6f6e, 0x72637369642d6f6e, 0x70696c6c652d6f6e, 0x6f747369682d6f6e, 0x2d6e65706f2d6f6e, 0x65666572702d6f6e,
    0x61657065722d6f6e, 0x6f72657a6e6f6e, 0x6c616d726f6e, 0x746f6e, 0x6f6c6c612d746f6e, 0x7a697365722d736e,
    0x6c6968632d68746e, 0x7473616c2d68746e, 0x7473616c2d68746e, 0x742d666f2d68746e, 0x657571696c626f, 0x66666f,
    0x62616c6b6f, 0x68636c6b6f, 0x656c797473646c6f, 0x6e6f, 0x796c6e6f, 0x6968632d796c6e6f,
    0x2d666f2d796c6e6f, 0x6f75712d6e65706f, 0x6c616e6f6974706f, 0x726f, 0x6c616e6964726f, 0x7461746e6569726f,
    0x722d666f2d74756f, 0x74657374756f, 0x6564697374756f, 0x79616c7265766f, 0x656e696c7265766f, 0x2d676e6964646170,
    0x746e696170, 0x6465746e696170, 0x74726170, 0x74736170, 0x646573756170, 0x6370,
    0x632d657469746570, 0x6970, 0x692d72656b636970, 0x2d65727574636970, 0x6574616c65786970, 0x6c6f686563616c70,
    0x676e6979616c70, 0x67696c2d73756c70, 0x7265746e696f70, 0x2d7265766f706f70, 0x7469617274726f70, 0x776f70,
    0x656e696c2d657270, 0x706172772d657270, 0x2d73726566657270, 0x2d73726566657270, 0x2d73726566657270, 0x2d73726566657270,
    0x2d73726566657270, 0x6576726573657270, 0x6576726573657270, 0x6576726573657270, 0x6576726573657270, 0x797474657270,
    0x73736572676f7270, 0x73736572676f7270, 0x6f746f68706f7270, 0x6974726f706f7270, 0x7470, 0x7870,
    0x646172, 0x6f69646172, 0x70616372, 0x686372, 0x6c6e6f2d64616572, 0x6972772d64616572,
    0x30323032636572, 0x656375646572, 0x65766974616c6572, 0x6d6572, 0x746165706572, 0x782d746165706572,
    0x792d746165706572, 0x7465736572, 0x6974756c6f736572, 0x65737265766572, 0x747265766572, 0x6c2d747265766572,
    0x786572, 0x626772, 0x61626772, 0x636972, 0x6567646972, 0x6c72,
    0x62742d6c72, 0x686c72, 0x746f6f72, 0x646e756f72, 0x776f72, 0x697365722d776f72,
    0x657665722d776f72, 0x6c7472, 0x7865742d79627572, 0x676e696e6e7572, 0x65666173, 0x7265732d736e6173,
    0x6974617275746173, 0x6f642d656c616373, 0x6e616373, 0x6e6565726373, 0x6e69747069726373, 0x6c6c6f726373,
    0x732d6c6c6f726373, 0x6966686372616573, 0x676e696b656573, 0x6f697463656c6573, 0x726f7463656c6573, 0x666c6573,
    0x646e652d666c6573, 0x6174732d666c6573, 0x6e6f632d696d6573, 0x7078652d696d6573, 0x6574617261706573, 0x6669726573,
    0x726574726f6873, 0x776f6873, 0x7379617765646973, 0x7379617765646973, 0x7379617765646973, 0x7379617765646973,
    0x6e676973, 0x6e6973, 0x2d64656873616c73, 0x646574746f6c73, 0x61632d6c6c616d73, 0x61632d6c6c616d73,
    0x72656c6c616d73, 0x68746f6f6d73, 0x67696c2d74666f73, 0x64696c6f73, 0x6563617073, 0x6c612d6563617073,
    0x72612d6563617073, 0x65622d6563617073, 0x76652d6563617073, 0x69662d6563617073, 0x676e696c6c657073, 0x74727173,
    0x657261757173, 0x62677273, 0x6e696c2d62677273, 0x656c62617473, 0x2d64656b63617473, 0x64656c6c617473,
    0x647261646e617473, 0x6574617473, 0x636974617473, 0x622d737574617473, 0x646e652d70657473, 0x6174732d70657473,
    0x7370657473, 0x796b63697473, 0x68637465727473, 0x746369727473, 0x622d656b6f727473, 0x64697267627573,
    0x7463617274627573, 0x7265707573, 0x7374726f70707573, 0x627673, 0x687673, 0x697673,
    0x78616d7673, 0x6e696d7673, 0x777673, 0x7861746e7973, 0x752d6d6574737973, 0x61632d656c626174,
    0x65632d656c626174, 0x6f632d656c626174, 0x6f632d656c626174, 0x6f662d656c626174, 0x65682d656c626174, 0x6f722d656c626174,
    0x6f722d656c626174, 0x2d72616c75626174, 0x6e6174, 0x742d746567726174, 0x772d746567726174, 0x6274,
    0x6c722d6274, 0x6665622d74786574, 0x746f622d74786574, 0x706f742d74786574, 0x6c65696674786574, 0x6b63696874,
    0x6e696874, 0x2d676e696c746974, 0x6f72657a2d6f74, 0x65722d6b63617274, 0x6c6c612d6d697274, 0x746f622d6d697274,
    0x6174732d6d697274, 0x65757274, 0x6e727574, 0x736f6e6f6d2d6975, 0x646e756f722d6975, 0x2d736e61732d6975,
    0x66697265732d6975, 0x6f632d6172746c75, 0x78652d6172746c75, 0x6e696c7265646e75, 0x65736163696e75, 0x656661736e75,
    0x7465736e75, 0x7075, 0x657461647075, 0x6c612d7265707075, 0x616c2d7265707075, 0x6f722d7265707075,
    0x7361637265707075, 0x74686769727075, 0x6c7275, 0x766e692d72657375, 0x6c61762d72657375, 0x64696c6176,
    0x6276, 0x6c61636974726576, 0x6c61636974726576, 0x6c61636974726576, 0x6876, 0x6976,
    0x79642d6f65646976, 0x786f622d77656976, 0x6172742d77656976, 0x6172742d77656976, 0x6172742d77656976, 0x6172742d77656976,
    0x6172742d77656976, 0x656c6269736976, 0x66656c6269736976, 0x70656c6269736976, 0x73656c6269736976, 0x64657469736976,
    0x78616d76, 0x6e696d76, 0x6c2d656d756c6f76, 0x7776, 0x77, 0x74696177,
    0x79766177, 0x746867696577, 0x6572656877, 0x7665722d70617277, 0x656772616c2d78, 0x6c6c616d732d78,
    0x656772616c2d7878, 0x6c6c616d732d7878, 0x6772616c2d787878, 0x7a7978, 0x3035642d7a7978, 0x3536642d7a7978,
    0x7a, 0x6e692d6d6f6f7a, 0x74756f2d6d6f6f7a,
];
pub(crate) static LENS: [u8; 1707] = [
    0, 1, 4, 7, 7, 6, 4, 7, 5, 5, 1, 4, 8, 3, 3, 7, 3, 5, 10, 4, 2, 6, 6, 7,
    6, 4, 4, 3, 8, 4, 8, 2, 3, 7, 3, 6, 3, 3, 2, 2, 2, 5, 8, 10, 6, 4, 6, 4,
    5, 8, 2, 2, 2, 2, 2, 2, 4, 6, 6, 2, 4, 1, 6, 5, 3, 5, 3, 7, 3, 6, 5, 6,
    2, 4, 7, 4, 3, 4, 7, 4, 8, 4, 5, 8, 3, 6, 4, 7, 8, 8, 6, 2, 8, 6, 6, 1,
    5, 7, 9, 3, 8, 1, 2, 2, 2, 3, 4, 1, 4, 6, 6, 7, 6, 15, 4, 5, 6, 6, 4, 6,
    6, 5, 3, 7, 3, 5, 5, 2, 8, 8, 5, 2, 5, 4, 5, 2, 5, 2, 1, 2, 3, 5, 3, 3,
    4, 2, 2, 2, 2, 5, 14, 6, 10, 10, 9, 4, 5, 5, 5, 6, 6, 7, 8, 7, 8, 4, 4, 7,
    6, 5, 10, 13, 6, 3, 3, 6, 7, 4, 11, 3, 1, 4, 6, 3, 4, 4, 6, 7, 4, 8, 7, 4,
    5, 4, 6, 4, 8, 4, 7, 4, 6, 6, 7, 3, 5, 4, 6, 5, 8, 11, 12, 12, 13, 16, 8, 7,
    13, 19, 11, 16, 17, 17, 14, 12, 7, 7, 7, 7, 7, 14, 7, 7, 11, 12, 8, 12, 18, 11, 6, 12,
    13, 8, 14, 14, 8, 8, 11, 12, 12, 13, 16, 8, 7, 13, 19, 11, 16, 17, 17, 14, 12, 7, 7, 7,
    7, 7, 14, 7, 7, 11, 12, 8, 12, 18, 11, 6, 12, 13, 8, 14, 14, 8, 6, 14, 9, 6, 5, 5,
    5, 15, 3, 7, 2, 5, 14, 12, 11, 9, 8, 4, 10, 8, 7, 6, 11, 11, 11, 4, 7, 7, 7, 5,
    7, 5, 8, 8, 8, 5, 4, 7, 7, 10, 7, 7, 15, 8, 6, 11, 8, 7, 8, 7, 5, 9, 7, 8,
    8, 9, 8, 7, 12, 4, 13, 3, 10, 11, 10, 14, 10, 11, 7, 6, 6, 4, 4, 8, 6, 10, 2, 10,
    11, 5, 9, 9, 2, 5, 6, 8, 7, 9, 8, 4, 4, 8, 4, 7, 8, 4, 3, 12, 11, 3, 9, 5,
    6, 3, 9, 8, 5, 4, 6, 8, 5, 8, 7, 10, 6, 4, 7, 4, 11, 11, 7, 13, 19, 6, 7, 7,
    6, 8, 8, 14, 3, 8, 3, 8, 4, 4, 7, 5, 7, 6, 5, 9, 8, 18, 24, 14, 22, 5, 4, 5,
    10, 3, 6, 7, 6, 7, 5, 4, 8, 6, 9, 4, 6, 6, 5, 9, 7, 5, 6, 5, 4, 10, 9, 11,
    12, 7, 9, 9, 6, 7, 6, 7, 8, 8, 7, 7, 6, 9, 7, 11, 10, 21, 11, 17, 9, 12, 13, 12,
    16, 12, 13, 13, 13, 11, 12, 10, 15, 10, 9, 10, 14, 20, 16, 9, 16, 13, 12, 13, 13, 20, 13, 12,
    9, 13, 13, 13, 14, 1, 4, 6, 12, 14, 15, 16, 17, 17, 14, 12, 9, 9, 9, 7, 9, 1, 1, 2,
    2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 6, 6, 10, 12, 11, 9, 11, 10, 11, 17, 2, 3,
    6, 4, 6, 8, 4, 2, 2, 5, 3, 3, 7, 10, 8, 12, 10, 10, 13, 13, 11, 12, 13, 13, 13, 11,
    8, 13, 15, 8, 11, 17, 13, 12, 16, 9, 10, 8, 12, 17, 12, 11, 11, 16, 9, 10, 10, 19, 16, 12,
    9, 9, 9, 13, 19, 14, 4, 4, 11, 9, 18, 16, 16, 16, 12, 11, 12, 11, 12, 14, 11, 7, 7, 10,
    7, 10, 16, 16, 10, 13, 13, 13, 11, 8, 13, 15, 8, 11, 17, 13, 12, 16, 9, 10, 8, 12, 17, 12,
    11, 11, 16, 9, 10, 10, 19, 16, 12, 9, 9, 9, 13, 19, 14, 4, 4, 11, 9, 18, 16, 16, 16, 12,
    11, 12, 11, 12, 14, 11, 7, 7, 10, 7, 10, 16, 16, 10, 13, 13, 10, 10, 10, 11, 10, 8, 9, 5,
    11, 11, 10, 14, 20, 14, 15, 23, 21, 12, 22, 20, 17, 10, 13, 14, 12, 11, 15, 19, 15, 16, 16, 12,
    11, 15, 21, 20, 14, 6, 8, 11, 16, 14, 23, 21, 17, 7, 15, 10, 12, 12, 16, 20, 24, 8, 5, 10,
    10, 10, 7, 14, 20, 21, 21, 25, 12, 13, 12, 13, 17, 11, 11, 15, 7, 14, 14, 9, 14, 10, 9, 8,
    18, 18, 4, 9, 10, 9, 10, 10, 12, 13, 11, 11, 13, 14, 12, 3, 5, 6, 4, 23, 24, 16, 18, 19,
    17, 16, 18, 19, 17, 16, 18, 19, 17, 22, 23, 26, 25, 16, 16, 21, 21, 15, 17, 17, 15, 21, 10, 13,
    9, 11, 11, 9, 14, 4, 10, 16, 13, 6, 5, 11, 18, 15, 19, 15, 13, 13, 13, 14, 10, 15, 19, 18,
    18, 19, 19, 14, 9, 9, 11, 10, 15, 11, 10, 13, 13, 12, 5, 7, 10, 12, 12, 17, 17, 17, 11, 11,
    12, 15, 16, 20, 21, 18, 19, 17, 14, 14, 14, 12, 17, 15, 20, 15, 13, 14, 18, 25, 15, 25, 19, 19,
    20, 18, 21, 19, 19, 19, 26, 16, 19, 6, 7, 5, 10, 12, 13, 11, 12, 12, 12, 13, 19, 12, 4, 9,
    3, 13, 4, 10, 8, 11, 9, 13, 11, 10, 15, 10, 14, 3, 11, 9, 14, 10, 18, 13, 12, 14, 13, 12,
    11, 13, 12, 19, 18, 19, 18, 19, 18, 12, 7, 9, 15, 10, 9, 7, 11, 22, 9, 8, 12, 15, 11, 10,
    15, 14, 15, 14, 19, 17, 18, 16, 20, 18, 19, 17, 18, 16, 17, 15, 19, 17, 18, 16, 25, 23, 24, 22,
    25, 23, 24, 22, 25, 23, 24, 22, 25, 23, 21, 23, 15, 14, 17, 27, 15, 12, 20, 17, 20, 17, 18, 15,
    19, 16, 25, 22, 25, 22, 25, 22, 19, 16, 19, 16, 18, 21, 30, 31, 34, 33, 12, 22, 17, 17, 17, 19,
    18, 23, 19, 18, 21, 13, 15, 23, 25, 23, 12, 18, 21, 17, 19, 19, 17, 22, 17, 18, 19, 18, 17, 22,
    26, 33, 23, 33, 27, 27, 28, 18, 27, 27, 34, 24, 17, 24, 23, 19, 26, 27, 14, 20, 24, 15, 18, 12,
    15, 16, 15, 13, 9, 8, 13, 11, 16, 16, 14, 16, 16, 13, 14, 15, 11, 16, 16, 23, 11, 12, 14, 26,
    19, 18, 19, 17, 12, 14, 19, 19, 13, 14, 17, 7, 3, 8, 4, 6, 22, 3, 5, 15, 14, 14, 5, 10,
    9, 17, 3, 9, 8, 11, 8, 4, 4, 5, 4, 4, 9, 8, 9, 8, 5, 12, 10, 8, 9, 7, 11, 11,
    8, 6, 5, 5, 18, 5, 10, 4, 6, 10, 4, 10, 9, 12, 10, 7, 9, 4, 1, 4, 3, 10, 7, 2,
    8, 9, 11, 5, 11, 2, 10, 8, 10, 11, 11, 11, 9, 6, 14, 16, 9, 11, 8, 10, 3, 7, 8, 5,
    3, 3, 3, 5, 5, 3, 11, 9, 12, 3, 7, 7, 4, 6, 6, 7, 20, 10, 7, 3, 5, 15, 19, 13,
    12, 18, 10, 4, 7, 17, 15, 23, 12, 10, 10, 6, 6, 4, 4, 3, 4, 3, 3, 3, 5, 5, 3, 13,
    1, 4, 7, 11, 8, 8, 5, 5, 7, 5, 14, 3, 7, 9, 2, 7, 9, 4, 13, 3, 8, 15, 14, 5,
    8, 7, 4, 20, 8, 12, 4, 5, 11, 12, 10, 13, 11, 5, 4, 8, 10, 4, 8, 9, 10, 5, 13, 12,
    9, 13, 8, 2, 9, 10, 6, 4, 8, 4, 13, 6, 1, 7, 10, 3, 4, 4, 12, 9, 8, 14, 20, 10,
    13, 4, 12, 5, 3, 4, 3, 3, 5, 2, 4, 11, 6, 8, 10, 13, 8, 8, 7, 8, 7, 13, 6, 11,
    12, 10, 11, 11, 17, 12, 12, 6, 15, 10, 9, 7, 6, 15, 7, 6, 9, 8, 9, 10, 7, 8, 14, 8,
    9, 1, 3, 9, 5, 6, 4, 10, 12, 5, 6, 3, 6, 2, 5, 10, 7, 7, 12, 6, 11, 9, 7, 5,
    10, 3, 6, 5, 11, 11, 11, 11, 9, 2, 5, 3, 9, 10, 3, 3, 3, 5, 5, 3, 6, 12, 12, 7,
    12, 11, 6, 8, 15, 11, 6, 11, 6, 5, 5, 2, 3, 5, 10, 9, 4, 8, 9, 3, 7, 7, 14, 19,
    13, 26, 11, 23, 13, 13, 9, 7, 6, 3, 11, 9, 9, 14, 16, 11, 7, 3, 5, 5, 13, 2, 4, 10,
    12, 10, 8, 2, 7, 11, 12, 6, 7, 7, 8, 11, 5, 7, 4, 4, 6, 2, 11, 2, 11, 18, 9, 17,
    7, 12, 7, 12, 8, 3, 8, 8, 20, 16, 20, 22, 28, 8, 11, 15, 15, 6, 12, 11, 12, 17, 2, 2,
    3, 5, 4, 3, 9, 10, 7, 6, 8, 3, 6, 8, 8, 5, 10, 7, 6, 12, 3, 3, 4, 3, 5, 2,
    5, 3, 4, 5, 3, 10, 11, 3, 9, 7, 4, 10, 10, 10, 4, 6, 9, 6, 12, 11, 7, 9, 8, 4,
    8, 10, 14, 13, 8, 5, 7, 4, 8, 11, 14, 11, 4, 3, 12, 7, 10, 13, 7, 6, 10, 5, 5, 9,
    12, 13, 12, 11, 14, 4, 6, 4, 11, 6, 17, 7, 8, 5, 6, 10, 8, 10, 5, 6, 7, 6, 10, 7,
    8, 5, 8, 3, 3, 3, 5, 5, 3, 6, 9, 13, 10, 12, 18, 18, 18, 9, 15, 12, 3, 11, 13, 2,
    5, 16, 11, 8, 9, 5, 4, 12, 7, 13, 8, 9, 10, 4, 4, 12, 10, 13, 8, 15, 14, 9, 7, 6,
    5, 2, 6, 11, 11, 11, 9, 7, 3, 12, 10, 5, 2, 8, 11, 11, 2, 2, 19, 8, 15, 21, 26, 19,
    19, 7, 11, 14, 13, 7, 4, 4, 13, 2, 1, 4, 4, 6, 5, 12, 7, 7, 8, 8, 9, 3, 7, 7,
    1, 7, 8,
];
pub(crate) static DISP: [u16; 1024] = [
    1, 0, 0, 0, 0, 1, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0,
    0, 2, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 3, 0,
    0, 0, 0, 0, 0, 2, 2, 0, 0, 0, 0, 1, 1, 0, 0, 0,
    1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, 0, 0,
    3, 2, 0, 0, 1, 1, 0, 0, 1, 0, 0, 2, 1, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 2, 1, 0, 0,
    2, 0, 2, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0,
    0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
    1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0,
    2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 1,
    0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 3, 0, 2, 0,
    0, 1, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0,
    0, 0, 0, 1, 0, 2, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0,
    0, 0, 0, 0, 0, 3, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0,
    0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 2, 0, 0, 2, 0, 0,
    1, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
    0, 1, 0, 2, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0,
    0, 1, 0, 1, 0, 2, 2, 0, 0, 0, 0, 1, 0, 2, 2, 3,
    0, 1, 0, 0, 0, 0, 1, 0, 0, 1, 0, 2, 0, 1, 1, 1,
    1, 2, 2, 0, 2, 0, 0, 0, 0, 2, 0, 1, 0, 1, 0, 0,
    0, 0, 1, 0, 0, 3, 0, 0, 0, 1, 3, 0, 0, 0, 0, 0,
    0, 0, 1, 0, 0, 3, 0, 0, 2, 0, 1, 0, 0, 0, 2, 3,
    0, 4, 1, 1, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1,
    0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0,
    0, 0, 1, 0, 0, 1, 2, 0, 0, 0, 0, 0, 2, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 3, 0, 0, 0,
    1, 2, 0, 0, 0, 1, 0, 2, 0, 2, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 0,
    0, 0, 0, 0, 2, 2, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0,
    0, 1, 1, 2, 0, 9, 4, 0, 1, 0, 1, 0, 1, 4, 1, 1,
    0, 1, 1, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 1, 1, 4,
    2, 2, 4, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2,
    0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 2,
    0, 0, 0, 0, 0, 4, 0, 4, 0, 0, 1, 3, 1, 1, 0, 0,
    0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 2,
    0, 2, 0, 0, 2, 0, 1, 3, 0, 1, 0, 0, 1, 2, 1, 1,
    0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1,
    0, 0, 0, 1, 1, 0, 0, 2, 0, 2, 0, 2, 0, 0, 1, 0,
    0, 0, 0, 3, 7, 0, 0, 0, 0, 1, 4, 0, 0, 0, 1, 0,
    0, 0, 0, 0, 1, 0, 1, 0, 4, 1, 1, 1, 1, 0, 0, 6,
    0, 0, 0, 0, 0, 9, 3, 1, 0, 0, 1, 0, 0, 1, 0, 0,
    0, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0, 2, 2, 0, 0, 3,
    3, 0, 0, 0, 0, 2, 1, 3, 1, 2, 0, 0, 0, 3, 0, 0,
    2, 0, 1, 3, 1, 0, 1, 0, 0, 0, 0, 2, 2, 0, 1, 0,
    0, 0, 1, 1, 1, 0, 2, 1, 2, 2, 0, 0, 0, 0, 0, 1,
    0, 0, 4, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0,
    1, 0, 0, 0, 0, 1, 0, 2, 0, 1, 0, 2, 0, 0, 0, 0,
    0, 1, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0, 2, 0, 1, 0,
    4, 6, 1, 0, 0, 0, 0, 0, 0, 0, 3, 1, 0, 0, 2, 0,
    0, 0, 0, 0, 0, 0, 1, 4, 0, 0, 0, 0, 2, 0, 4, 1,
    0, 1, 0, 2, 2, 2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 2, 3, 0, 0, 0, 0, 0, 1, 1, 0,
    0, 0, 2, 0, 0, 0, 5, 1, 0, 0, 0, 1, 0, 2, 0, 0,
    3, 0, 4, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 1,
    0, 4, 0, 0, 0, 0, 0, 0, 2, 0, 3, 0, 0, 1, 0, 0,
    0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 7, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 2, 0, 0, 5,
    6, 0, 0, 5, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 2,
    0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 4, 11,
    0, 2, 0, 0, 1, 2, 2, 0, 3, 2, 1, 0, 2, 0, 1, 9,
];
pub(crate) static SLOTS: [u16; 4096] = [
    170, 0, 0, 0, 0, 0, 0, 0, 0, 0, 564, 0, 308, 0, 0, 0,
    0, 668, 0, 460, 0, 0, 1261, 0, 1128, 1104, 632, 1059, 0, 0, 804, 758,
    0, 86, 438, 0, 0, 904, 0, 901, 0, 1426, 0, 276, 0, 0, 0, 0,
    1457, 0, 0, 0, 1419, 1098, 0, 1170, 139, 0, 0, 832, 0, 1299, 847, 0,
    0, 0, 0, 0, 0, 0, 466, 890, 0, 0, 537, 1430, 725, 0, 853, 0,
    0, 0, 1473, 0, 495, 1505, 0, 0, 0, 0, 1318, 0, 30, 1182, 1264, 0,
    0, 0, 754, 0, 0, 62, 0, 0, 0, 790, 1654, 0, 1546, 1319, 0, 0,
    1539, 1455, 0, 912, 0, 0, 0, 0, 424, 0, 0, 0, 0, 849, 655, 0,
    1452, 0, 0, 0, 0, 1049, 837, 1335, 0, 0, 0, 0, 1108, 0, 318, 0,
    0, 0, 1653, 313, 0, 0, 0, 0, 39, 0, 0, 0, 770, 0, 0, 1564,
    597, 0, 347, 260, 0, 1034, 166, 0, 0, 0, 1528, 342, 809, 0, 0, 0,
    0, 0, 0, 0, 206, 0, 0, 0, 1688, 867, 0, 0, 0, 0, 1596, 0,
    1142, 0, 0, 548, 0, 0, 0, 446, 0, 0, 0, 558, 181, 0, 0, 782,
    0, 0, 1102, 0, 0, 0, 0, 0, 0, 0, 0, 200, 0, 0, 996, 0,
    0, 1350, 0, 0, 0, 0, 0, 0, 0, 42, 0, 561, 0, 0, 0, 900,
    1158, 1549, 0, 0, 850, 1007, 335, 0, 0, 1576, 0, 749, 0, 0, 0, 0,
    746, 0, 0, 208, 0, 0, 0, 563, 833, 0, 0, 0, 1649, 703, 538, 0,
    1582, 1604, 0, 0, 0, 609, 0, 1518, 1278, 0, 0, 0, 0, 1069, 432, 0,
    1690, 192, 110, 0, 1705, 0, 0, 0, 585, 0, 0, 0, 0, 0, 0, 417,
    71, 0, 0, 1593, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1217, 20, 0,
    1552, 0, 721, 105, 0, 0, 0, 0, 626, 0, 264, 1344, 547, 440, 0, 0,
    83, 0, 0, 0, 0, 1595, 0, 0, 0, 0, 0, 1487, 0, 1571, 0, 0,
    0, 0, 0, 0, 421, 1107, 0, 0, 706, 0, 0, 0, 0, 216, 0, 0,
    435, 0, 406, 1586, 0, 0, 0, 0, 190, 0, 1407, 1677, 324, 0, 0, 0,
    0, 0, 0, 0, 1393, 249, 663, 0, 0, 0, 0, 0, 0, 1289, 160, 0,
    0, 683, 1614, 1456, 0, 851, 1666, 0, 0, 1085, 0, 0, 0, 1127, 0, 1056,
    1036, 162, 0, 0, 0, 0, 1693, 0, 724, 741, 1560, 1229, 0, 0, 1198, 0,
    9, 0, 0, 752, 0, 1336, 450, 710, 1163, 660, 0, 0, 1433, 0, 0, 0,
    0, 353, 0, 551, 1568, 248, 1656, 0, 87, 0, 0, 0, 0, 0, 346, 0,
    0, 1067, 1463, 0, 1280, 0, 0, 0, 408, 0, 0, 54, 8, 0, 859, 0,
    0, 944, 1602, 0, 1326, 1015, 797, 1355, 824, 1173, 0, 0, 1130, 13, 1478, 0,
    0, 638, 1063, 566, 76, 0, 0, 0, 1385, 0, 1240, 0, 0, 977, 0, 1544,
    0, 1634, 0, 0, 0, 127, 0, 0, 0, 0, 894, 1617, 1704, 1144, 0, 0,
    0, 0, 0, 888, 739, 413, 275, 757, 1436, 168, 140, 0, 1005, 0, 0, 1252,
    1068, 0, 916, 0, 508, 0, 0, 1591, 74, 0, 0, 1623, 0, 0, 0, 0,
    0, 0, 0, 0, 1541, 590, 0, 1388, 0, 1121, 0, 0, 0, 0, 0, 678,
    0, 0, 0, 0, 0, 0, 979, 0, 1587, 0, 1207, 730, 611, 1421, 178, 729,
    0, 0, 0, 0, 0, 1060, 0, 0, 0, 0, 367, 0, 23, 104, 0, 677,
    0, 0, 0, 0, 856, 1565, 0, 354, 0, 0, 0, 1177, 0, 0, 0, 0,
    0, 261, 0, 1458, 0, 0, 938, 915, 471, 0, 1232, 0, 0, 650, 332, 0,
    0, 0, 0, 0, 0, 893, 0, 0, 958, 28, 0, 573, 411, 0, 0, 1338,
    0, 0, 1226, 0, 1448, 0, 1035, 1658, 514, 941, 0, 0, 0, 0, 0, 0,
    0, 1648, 0, 0, 0, 226, 0, 0, 1058, 836, 0, 0, 0, 0, 700, 0,
    0, 1397, 0, 1424, 1106, 0, 201, 1622, 243, 148, 61, 0, 0, 0, 0, 0,
    0, 310, 520, 454, 0, 0, 0, 143, 657, 865, 0, 1402, 1607, 0, 0, 0,
    525, 826, 0, 0, 659, 1133, 1678, 680, 0, 0, 0, 0, 1317, 0, 491, 0,
    0, 0, 0, 0, 0, 1092, 1251, 0, 0, 0, 0, 0, 0, 0, 1449, 0,
    0, 0, 0, 0, 1277, 14, 0, 0, 326, 384, 0, 1070, 1238, 802, 474, 0,
    0, 0, 976, 811, 1002, 0, 0, 0, 552, 774, 838, 886, 371, 0, 0, 0,
    0, 0, 0, 0, 0, 1003, 0, 0, 0, 0, 478, 0, 1629, 0, 0, 0,
    0, 0, 734, 1573, 397, 1512, 0, 511, 0, 0, 341, 0, 0, 861, 1542, 0,
    218, 580, 0, 0, 0, 267, 0, 0, 0, 1428, 1383, 1161, 1632, 0, 0, 0,
    0, 0, 874, 0, 0, 923, 59, 0, 820, 0, 0, 1265, 0, 1362, 800, 223,
    0, 0, 1223, 1696, 0, 0, 0, 259, 340, 0, 96, 428, 715, 0, 157, 0,
    1074, 0, 220, 0, 1293, 771, 0, 1392, 0, 1470, 334, 1636, 1329, 462, 0, 0,
    992, 0, 1369, 0, 228, 959, 0, 0, 1375, 807, 0, 0, 1137, 620, 0, 0,
    952, 0, 0, 0, 486, 1219, 1432, 0, 0, 0, 222, 0, 281, 0, 0, 0,
    0, 0, 1178, 0, 113, 0, 0, 1243, 0, 0, 1286, 1281, 1498, 0, 1013, 0,
    0, 510, 246, 0, 0, 1479, 0, 0, 0, 1356, 0, 0, 1045, 0, 0, 908,
    196, 0, 0, 0, 131, 0, 0, 0, 0, 0, 364, 1360, 0, 1509, 0, 0,
    0, 0, 0, 0, 0, 211, 0, 0, 291, 0, 1057, 1214, 0, 0, 0, 0,
    765, 156, 0, 1303, 0, 0, 0, 0, 0, 0, 0, 0, 1695, 0, 0, 674,
    0, 0, 892, 1168, 436, 0, 0, 0, 1519, 980, 1538, 0, 0, 0, 1047, 0,
    0, 0, 1638, 586, 0, 518, 1358, 1184, 0, 0, 0, 0, 978, 0, 6, 512,
    46, 503, 0, 1084, 0, 293, 1612, 630, 0, 0, 0, 0, 0, 0, 0, 1611,
    975, 0, 225, 0, 1147, 0, 0, 383, 0, 1095, 0, 0, 314, 0, 0, 855,
    40, 1547, 0, 780, 0, 0, 0, 1143, 1305, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 414, 0, 0, 0, 0, 1218, 0, 955, 0, 0, 0, 1485, 682, 0,
    0, 0, 1525, 1689, 606, 0, 1051, 540, 0, 846, 0, 0, 985, 0, 0, 0,
    0, 0, 0, 5, 0, 1301, 1022, 0, 0, 0, 0, 464, 120, 0, 0, 0,
    0, 134, 0, 0, 0, 0, 0, 0, 762, 595, 0, 0, 933, 1011, 1248, 0,
    0, 0, 415, 942, 1687, 1437, 930, 472, 0, 0, 1464, 0, 1624, 1370, 0, 0,
    37, 1258, 0, 1536, 1379, 0, 1627, 0, 0, 932, 0, 0, 81, 191, 0, 1037,
    230, 0, 1171, 759, 0, 0, 646, 136, 0, 0, 0, 0, 494, 137, 816, 1050,
    490, 1181, 117, 412, 565, 38, 0, 513, 714, 0, 0, 0, 0, 0, 1255, 0,
    0, 621, 1503, 0, 0, 1204, 0, 0, 0, 1340, 1174, 317, 0, 101, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1499, 0, 303, 1442, 0, 1429, 535,
    0, 1628, 138, 0, 1119, 1160, 0, 0, 918, 0, 0, 199, 203, 0, 0, 1489,
    231, 0, 66, 116, 1093, 0, 1190, 0, 0, 0, 84, 1078, 49, 0, 531, 0,
    0, 217, 0, 1603, 736, 0, 1008, 0, 0, 1616, 0, 0, 0, 44, 1052, 0,
    0, 0, 0, 1613, 986, 604, 0, 1189, 0, 1391, 0, 1482, 533, 1028, 0, 0,
    0, 704, 0, 198, 0, 0, 0, 0, 0, 85, 51, 0, 0, 785, 469, 712,
    1691, 0, 1447, 0, 0, 271, 1246, 0, 0, 841, 0, 0, 592, 640, 0, 0,
    0, 133, 0, 0, 0, 290, 0, 0, 227, 0, 0, 0, 0, 600, 0, 468,
    0, 903, 0, 644, 635, 1399, 0, 195, 0, 0, 998, 1668, 0, 0, 1558, 0,
    0, 0, 0, 0, 0, 0, 509, 0, 0, 1681, 111, 0, 0, 0, 1651, 0,
    407, 613, 1554, 0, 0, 79, 0, 0, 1694, 320, 1276, 0, 0, 0, 0, 0,
    0, 175, 507, 0, 1420, 627, 0, 36, 0, 541, 80, 0, 0, 0, 237, 1000,
    0, 114, 0, 0, 0, 718, 0, 1126, 876, 0, 0, 0, 0, 906, 1621, 1411,
    858, 1441, 0, 760, 0, 373, 0, 301, 1091, 0, 0, 0, 0, 0, 1510, 0,
    1474, 0, 0, 0, 224, 0, 295, 607, 0, 0, 0, 0, 1134, 1154, 0, 0,
    0, 1647, 1659, 0, 924, 0, 0, 0, 0, 0, 642, 0, 801, 202, 0, 0,
    390, 0, 0, 0, 0, 256, 0, 0, 0, 210, 0, 1042, 197, 887, 0, 805,
    0, 0, 529, 0, 0, 0, 439, 0, 0, 0, 19, 0, 360, 0, 252, 0,
    1090, 0, 0, 0, 286, 0, 0, 179, 0, 0, 453, 1380, 0, 1703, 0, 0,
    125, 130, 1524, 1327, 577, 398, 129, 0, 0, 194, 0, 0, 0, 0, 0, 0,
    0, 0, 569, 0, 58, 1490, 0, 251, 1435, 1342, 0, 1520, 676, 0, 882, 0,
    0, 1625, 775, 172, 0, 1138, 0, 0, 0, 0, 355, 0, 830, 0, 636, 0,
    0, 0, 0, 0, 0, 1641, 0, 917, 860, 0, 0, 0, 213, 1640, 1477, 0,
    343, 0, 430, 0, 0, 1183, 951, 0, 560, 0, 1450, 504, 1699, 0, 0, 1702,
    584, 385, 0, 0, 744, 1094, 0, 545, 905, 0, 0, 614, 0, 1494, 304, 0,
    1557, 0, 1201, 840, 0, 852, 1346, 0, 33, 0, 0, 0, 0, 719, 0, 0,
    693, 0, 0, 0, 0, 0, 0, 716, 1290, 0, 0, 0, 0, 582, 57, 0,
    0, 0, 588, 0, 0, 0, 0, 0, 0, 0, 0, 1527, 935, 821, 0, 395,
    234, 0, 1072, 806, 0, 764, 124, 1650, 352, 1123, 929, 0, 1608, 673, 817, 0,
    623, 0, 0, 2, 0, 769, 0, 0, 0, 0, 0, 0, 1545, 1669, 0, 1462,
    98, 0, 653, 0, 0, 287, 0, 0, 399, 651, 0, 1179, 1285, 0, 404, 0,
    1471, 0, 1331, 1675, 0, 1701, 1610, 0, 0, 183, 0, 1496, 0, 0, 0, 526,
    827, 570, 1460, 1676, 777, 159, 0, 988, 0, 1310, 1508, 0, 0, 0, 810, 555,
    0, 0, 0, 0, 1522, 0, 0, 242, 0, 0, 1287, 0, 0, 0, 1466, 0,
    366, 0, 0, 0, 0, 0, 902, 0, 0, 692, 0, 1367, 1555, 1228, 1497, 0,
    0, 0, 0, 0, 0, 0, 0, 629, 672, 0, 0, 0, 387, 0, 0, 0,
    0, 0, 1089, 0, 0, 1186, 649, 0, 338, 63, 0, 56, 0, 1698, 0, 1412,
    1580, 470, 0, 0, 0, 1422, 1212, 0, 0, 0, 866, 0, 0, 0, 0, 0,
    0, 0, 0, 1062, 0, 884, 444, 0, 0, 1382, 711, 0, 0, 0, 0, 0,
    0, 1592, 0, 0, 0, 881, 0, 812, 0, 319, 0, 0, 0, 1131, 698, 0,
    0, 1561, 0, 0, 798, 0, 624, 0, 1534, 0, 0, 0, 1633, 0, 1570, 11,
    1581, 0, 0, 0, 165, 0, 667, 403, 0, 0, 0, 0, 0, 0, 1284, 0,
    0, 0, 1313, 0, 1152, 1453, 0, 1537, 1364, 0, 0, 0, 0, 0, 0, 0,
    99, 0, 1017, 1626, 369, 1300, 0, 793, 0, 0, 1026, 0, 489, 0, 0, 0,
    1083, 0, 0, 0, 357, 0, 0, 0, 0, 587, 974, 476, 389, 205, 0, 0,
    987, 1409, 0, 961, 1492, 0, 392, 0, 0, 0, 0, 302, 0, 982, 1345, 0,
    362, 0, 0, 647, 0, 0, 0, 0, 0, 288, 784, 603, 0, 0, 0, 0,
    1027, 94, 983, 0, 0, 0, 0, 456, 1562, 0, 0, 0, 0, 661, 0, 262,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1205, 1048, 0, 1159, 0, 0,
    0, 1269, 0, 0, 0, 0, 0, 0, 0, 0, 1637, 0, 232, 0, 0, 0,
    1361, 420, 0, 0, 235, 0, 0, 943, 1446, 0, 31, 0, 0, 0, 963, 108,
    0, 239, 0, 0, 461, 871, 1574, 0, 732, 0, 266, 24, 416, 1425, 0, 0,
    1493, 328, 1662, 0, 0, 0, 0, 0, 543, 381, 0, 554, 1579, 0, 0, 0,
    0, 1199, 1296, 0, 1172, 0, 615, 1266, 1600, 889, 0, 670, 738, 1635, 946, 0,
    0, 0, 0, 350, 0, 0, 0, 1515, 0, 426, 0, 361, 250, 0, 0, 244,
    0, 1371, 0, 0, 0, 927, 0, 0, 1135, 1077, 0, 1200, 0, 292, 0, 0,
    0, 815, 1012, 0, 0, 0, 0, 0, 0, 0, 1023, 0, 0, 0, 0, 0,
    0, 0, 0, 184, 0, 701, 0, 0, 1046, 0, 0, 0, 773, 536, 258, 0,
    0, 1125, 0, 0, 705, 0, 0, 0, 0, 0, 0, 639, 0, 0, 0, 1533,
    502, 0, 90, 60, 0, 0, 699, 0, 126, 0, 1071, 0, 0, 0, 0, 878,
    652, 1540, 0, 822, 0, 0, 269, 0, 0, 1273, 921, 1368, 591, 0, 427, 0,
    601, 1150, 0, 0, 0, 0, 0, 0, 608, 0, 396, 0, 0, 0, 0, 1054,
    0, 0, 0, 1155, 610, 835, 0, 0, 0, 0, 0, 434, 0, 0, 0, 34,
    0, 0, 1235, 0, 1010, 0, 0, 0, 1295, 0, 0, 0, 0, 0, 0, 0,
    544, 1041, 0, 0, 1465, 722, 0, 0, 0, 0, 0, 0, 0, 0, 0, 348,
    631, 1480, 0, 634, 0, 7, 1075, 272, 0, 0, 0, 336, 1004, 0, 854, 376,
    297, 0, 972, 0, 0, 0, 388, 0, 0, 0, 26, 238, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 748, 691, 0, 0, 0, 0, 0, 971, 167, 0,
    696, 0, 0, 949, 0, 171, 441, 0, 0, 0, 0, 149, 0, 1234, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 750, 150, 1589, 0, 0, 0, 1112, 1468, 306, 0, 1202, 0,
    0, 0, 0, 41, 0, 0, 0, 792, 953, 0, 0, 0, 0, 16, 1114, 0,
    684, 0, 0, 1081, 0, 0, 0, 1236, 0, 0, 0, 0, 401, 689, 1348, 0,
    516, 1193, 648, 152, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1516,
    965, 0, 78, 451, 0, 452, 991, 0, 1692, 0, 0, 0, 574, 0, 1454, 164,
    0, 1194, 0, 0, 0, 1263, 0, 0, 0, 0, 0, 47, 1572, 0, 0, 0,
    1535, 743, 1523, 1164, 0, 0, 473, 0, 707, 499, 1461, 0, 257, 0, 0, 1253,
    1423, 0, 0, 0, 209, 0, 0, 994, 368, 0, 879, 1403, 0, 863, 0, 1032,
    15, 776, 52, 0, 447, 594, 0, 842, 0, 0, 1445, 0, 1283, 990, 1100, 0,
    91, 0, 0, 1242, 0, 0, 0, 285, 1103, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 215, 0, 1469, 763, 50, 55, 0, 0, 1609, 0, 0, 0, 349,
    755, 1671, 0, 0, 498, 0, 0, 1679, 0, 0, 1019, 296, 783, 528, 0, 1384,
    0, 0, 1151, 0, 0, 553, 0, 0, 0, 278, 0, 0, 0, 329, 53, 0,
    182, 873, 277, 0, 0, 1663, 0, 505, 1291, 0, 0, 0, 0, 0, 726, 1025,
    799, 0, 662, 0, 0, 0, 0, 0, 517, 0, 145, 29, 727, 0, 95, 1233,
    523, 0, 0, 0, 0, 969, 950, 0, 0, 1122, 280, 0, 0, 909, 0, 0,
    0, 0, 625, 948, 0, 0, 1652, 0, 576, 530, 1630, 1700, 0, 345, 0, 0,
    448, 0, 0, 0, 559, 0, 0, 0, 897, 75, 0, 0, 0, 1394, 0, 1706,
    0, 0, 12, 0, 0, 0, 0, 0, 695, 0, 0, 1467, 337, 500, 372, 0,
    97, 1374, 0, 0, 370, 0, 0, 869, 1118, 825, 0, 365, 375, 0, 0, 0,
    284, 794, 0, 0, 931, 0, 733, 0, 1556, 0, 0, 0, 1250, 0, 0, 1282,
    0, 957, 665, 1686, 0, 1260, 187, 0, 1099, 374, 0, 0, 0, 0, 0, 467,
    423, 756, 1024, 330, 484, 358, 845, 0, 1398, 0, 481, 1166, 791, 0, 0, 0,
    43, 0, 1020, 0, 1594, 0, 0, 0, 1697, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 89, 0, 813, 0, 0, 0, 0, 455, 214, 0, 0, 1377, 316, 0,
    0, 1343, 0, 1053, 0, 0, 1136, 0, 68, 0, 391, 0, 0, 0, 0, 0,
    0, 0, 1086, 393, 0, 0, 1324, 0, 1165, 0, 0, 0, 0, 0, 0, 351,
    492, 0, 1224, 0, 0, 895, 0, 0, 910, 377, 0, 0, 0, 1408, 0, 1080,
    0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 70, 877, 0, 0, 1148, 1328,
    0, 0, 688, 487, 0, 515, 778, 0, 0, 0, 0, 981, 300, 0, 1530, 0,
    751, 0, 1414, 0, 664, 1311, 0, 0, 1153, 0, 717, 1169, 550, 864, 65, 0,
    0, 0, 0, 0, 0, 0, 1257, 786, 1569, 32, 1116, 0, 0, 0, 0, 1033,
    0, 1673, 737, 0, 0, 823, 1270, 268, 0, 0, 0, 1598, 0, 1307, 356, 0,
    1639, 1415, 0, 0, 0, 73, 0, 0, 1521, 1117, 0, 1599, 0, 0, 0, 0,
    153, 0, 0, 0, 578, 1353, 0, 0, 0, 934, 0, 928, 0, 1196, 0, 282,
    0, 1645, 679, 0, 0, 0, 522, 1192, 1484, 1101, 0, 0, 1231, 0, 0, 637,
    0, 1120, 0, 0, 0, 0, 0, 0, 1507, 0, 616, 1139, 0, 0, 0, 493,
    1315, 1029, 0, 0, 1475, 0, 0, 1237, 0, 0, 1129, 831, 0, 0, 321, 0,
    0, 0, 0, 0, 789, 212, 1187, 0, 0, 872, 0, 0, 255, 0, 0, 488,
    0, 0, 0, 0, 0, 169, 0, 1486, 656, 0, 0, 0, 0, 3, 1064, 0,
    1481, 0, 0, 925, 0, 21, 795, 380, 1222, 0, 0, 0, 0, 0, 0, 0,
    0, 617, 772, 0, 0, 0, 1500, 0, 1309, 671, 0, 323, 0, 0, 0, 0,
    0, 0, 0, 0, 1366, 0, 0, 0, 0, 0, 579, 25, 0, 0, 0, 0,
    1239, 761, 0, 1559, 1351, 0, 0, 0, 1413, 0, 0, 1140, 0, 0, 173, 315,
    645, 0, 767, 0, 0, 457, 1578, 571, 174, 891, 88, 0, 0, 4, 1363, 920,
    0, 0, 240, 1209, 0, 0, 0, 1642, 0, 283, 0, 0, 0, 896, 1321, 0,
    0, 1418, 0, 0, 681, 0, 1306, 939, 207, 0, 1606, 1254, 0, 993, 0, 1271,
    1294, 0, 1646, 0, 0, 1631, 123, 0, 0, 1039, 233, 0, 0, 221, 839, 686,
    1472, 0, 122, 0, 0, 0, 419, 1548, 0, 999, 0, 0, 0, 0, 0, 0,
    0, 0, 1674, 0, 0, 0, 731, 0, 0, 0, 0, 0, 0, 107, 0, 0,
    1619, 1175, 0, 0, 0, 0, 115, 0, 10, 475, 27, 161, 962, 687, 675, 0,
    0, 1378, 382, 312, 176, 0, 229, 273, 0, 0, 0, 829, 1517, 945, 482, 0,
    880, 0, 1298, 135, 0, 0, 0, 0, 0, 0, 1297, 0, 968, 0, 0, 0,
    0, 144, 147, 0, 1292, 1337, 0, 989, 899, 0, 995, 0, 753, 0, 0, 0,
    0, 1314, 0, 0, 0, 263, 0, 666, 1597, 0, 0, 289, 0, 155, 1247, 956,
    768, 0, 0, 0, 0, 102, 69, 568, 0, 1304, 1044, 709, 0, 1109, 0, 1427,
    1156, 1330, 1532, 1483, 0, 0, 1055, 0, 1567, 0, 0, 0, 92, 294, 1438, 907,
    742, 0, 0, 0, 0, 0, 0, 0, 1016, 628, 0, 0, 1583, 1575, 0, 0,
    1620, 141, 363, 0, 0, 0, 241, 1065, 477, 0, 0, 0, 556, 0, 0, 1096,
    82, 299, 0, 0, 1274, 1417, 0, 557, 18, 0, 1504, 0, 532, 0, 1030, 0,
    0, 0, 534, 0, 605, 1031, 1682, 1124, 0, 779, 0, 0, 1529, 848, 1502, 0,
    0, 723, 0, 0, 0, 465, 0, 926, 1245, 0, 0, 1416, 0, 0, 459, 0,
    0, 0, 862, 0, 1406, 1543, 378, 0, 0, 0, 103, 1660, 0, 1097, 0, 0,
    589, 1670, 0, 0, 0, 0, 0, 1584, 0, 735, 766, 0, 0, 0, 0, 1339,
    433, 0, 1288, 0, 1349, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 429,
    1405, 1389, 0, 0, 844, 0, 0, 633, 309, 0, 0, 1006, 0, 0, 1038, 0,
    0, 1341, 1354, 0, 0, 0, 0, 1191, 0, 0, 0, 0, 0, 1162, 1111, 0,
    0, 0, 0, 0, 0, 0, 857, 1320, 1443, 0, 0, 1227, 1585, 0, 0, 0,
    0, 0, 1211, 1511, 0, 0, 409, 0, 0, 0, 0, 0, 0, 1386, 0, 984,
    1685, 0, 0, 1113, 0, 0, 1322, 253, 0, 77, 0, 0, 0, 0, 305, 883,
    713, 0, 796, 322, 0, 0, 524, 0, 1203, 0, 0, 1588, 0, 0, 458, 0,
    0, 1506, 1256, 0, 694, 0, 1213, 1225, 599, 1230, 1332, 0, 967, 0, 0, 0,
    1563, 0, 781, 0, 0, 333, 0, 0, 0, 158, 1259, 146, 803, 1381, 0, 0,
    0, 1551, 0, 708, 0, 0, 1643, 1333, 0, 0, 914, 1488, 0, 0, 265, 0,
    0, 973, 0, 1215, 622, 0, 1684, 911, 189, 0, 0, 0, 1615, 0, 0, 1316,
    0, 1404, 0, 1009, 254, 0, 0, 0, 0, 1208, 1577, 1132, 0, 0, 0, 405,
    0, 0, 0, 0, 575, 0, 1526, 1513, 1018, 1061, 0, 72, 1359, 0, 1352, 0,
    0, 0, 0, 128, 0, 0, 0, 142, 0, 0, 0, 0, 0, 0, 997, 1262,
    0, 0, 0, 0, 0, 1365, 1372, 496, 0, 0, 0, 0, 1197, 0, 0, 0,
    0, 0, 1312, 1644, 0, 0, 1495, 612, 0, 1195, 1088, 506, 1440, 0, 1275, 0,
    0, 0, 0, 0, 410, 0, 0, 0, 1325, 298, 0, 0, 1476, 0, 602, 0,
    0, 0, 0, 0, 1040, 0, 0, 22, 0, 279, 740, 64, 0, 0, 0, 0,
    0, 0, 0, 690, 0, 445, 0, 0, 0, 0, 0, 245, 1206, 641, 618, 0,
    960, 1400, 593, 0, 0, 0, 0, 0, 1073, 0, 0, 1395, 0, 0, 1244, 685,
    658, 0, 0, 1145, 1566, 0, 0, 0, 885, 1553, 0, 1272, 0, 359, 937, 0,
    0, 0, 1347, 1185, 501, 0, 954, 0, 1618, 0, 0, 0, 0, 0, 598, 0,
    1431, 870, 527, 0, 0, 0, 0, 0, 0, 1672, 0, 940, 549, 67, 0, 0,
    331, 581, 1590, 0, 311, 188, 0, 0, 970, 154, 0, 0, 0, 0, 186, 121,
    0, 1267, 204, 497, 236, 875, 0, 344, 0, 0, 728, 583, 17, 0, 596, 442,
    0, 1683, 1249, 1451, 339, 0, 0, 0, 0, 0, 0, 1401, 0, 1188, 619, 0,
    0, 185, 1387, 0, 0, 0, 567, 0, 1396, 0, 1180, 1308, 1655, 1167, 0, 0,
    0, 0, 1149, 1667, 0, 0, 0, 0, 0, 112, 0, 0, 0, 0, 0, 180,
    964, 0, 0, 0, 0, 0, 0, 1141, 1221, 0, 0, 431, 1531, 109, 151, 0,
    1514, 0, 0, 0, 519, 479, 0, 48, 818, 0, 1410, 0, 0, 1376, 0, 702,
    1279, 0, 132, 922, 1323, 0, 0, 0, 0, 0, 808, 0, 0, 270, 1680, 0,
    1302, 0, 0, 0, 0, 819, 0, 0, 0, 0, 0, 0, 1079, 0, 118, 0,
    0, 0, 747, 0, 422, 0, 0, 1439, 0, 868, 0, 0, 1021, 0, 0, 379,
    0, 0, 1087, 0, 274, 1043, 966, 0, 0, 0, 0, 0, 521, 0, 0, 1373,
    0, 1241, 0, 0, 0, 463, 1357, 0, 0, 0, 0, 0, 0, 0, 697, 0,
    0, 0, 1066, 327, 0, 0, 0, 1434, 828, 0, 0, 0, 0, 720, 0, 0,
    0, 1491, 177, 193, 0, 0, 0, 0, 0, 745, 0, 1014, 0, 0, 654, 0,
    562, 834, 1216, 418, 1176, 0, 947, 325, 35, 1601, 0, 0, 0, 0, 0, 0,
    669, 0, 0, 0, 1157, 1268, 0, 0, 0, 0, 0, 0, 45, 788, 425, 106,
    0, 0, 0, 437, 1550, 0, 0, 843, 0, 0, 449, 0, 0, 0, 0, 0,
    394, 572, 1605, 0, 1001, 1146, 0, 0, 0, 402, 0, 643, 0, 0, 1105, 0,
    1657, 0, 0, 0, 0, 219, 0, 485, 0, 0, 386, 443, 0, 480, 0, 1664,
    0, 1076, 1334, 0, 0, 0, 0, 919, 1444, 0, 539, 0, 0, 913, 0, 400,
    0, 0, 546, 0, 0, 0, 93, 0, 898, 0, 0, 0, 1110, 100, 1661, 0,
    0, 0, 1220, 0, 0, 307, 0, 247, 1210, 0, 0, 0, 1665, 1459, 1390, 0,
    814, 1082, 163, 1115, 0, 0, 0, 542, 0, 936, 1501, 0, 119, 0, 787, 483,
];

pub(crate) const F_SPECIAL: u16 = 1 << 0;
pub(crate) const F_FORMATTING: u16 = 1 << 1;
pub(crate) const F_SCOPE: u16 = 1 << 2;
pub(crate) const F_SCOPE_LIST: u16 = 1 << 3;
pub(crate) const F_SCOPE_BUTTON: u16 = 1 << 4;
pub(crate) const F_SCOPE_TABLE: u16 = 1 << 5;
pub(crate) const F_IMPLIED: u16 = 1 << 6;
pub(crate) const F_IMPLIED_ALL: u16 = 1 << 7;
pub(crate) const F_HEADING: u16 = 1 << 8;
pub(crate) const F_BREAKOUT: u16 = 1 << 9;
pub(crate) const F_BLOCK: u16 = 1 << 10;
pub(crate) const F_BLOCK_END: u16 = 1 << 11;
pub(crate) static FLAGS: [u16; 1707] = [
    0, 2, 0, 0, 3073, 5, 1, 3073, 3073, 0, 514, 1, 1, 0, 0, 1,
    514, 0, 3585, 513, 513, 2065, 0, 133, 3585, 0, 514, 1, 129, 0, 0, 705,
    0, 3073, 0, 3072, 3073, 3585, 3585, 705, 514, 513, 3073, 3073, 3073, 2, 3073, 1,
    1, 1, 769, 769, 769, 769, 769, 769, 513, 3073, 3073, 513, 37, 514, 1, 0,
    513, 1, 0, 0, 0, 1, 0, 0, 705, 1, 2561, 3073, 0, 0, 5, 3585,
    0, 513, 0, 0, 3073, 0, 514, 1, 1, 1, 5, 3593, 192, 192, 0, 1729,
    1, 0, 1, 2561, 0, 0, 192, 192, 192, 192, 512, 514, 0, 1, 3073, 3073,
    2053, 0, 0, 514, 1, 0, 512, 514, 514, 1, 512, 3073, 512, 549, 129, 133,
    37, 1, 129, 133, 129, 0, 1, 129, 1, 514, 514, 3593, 512, 0, 1, 1,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

// (小文字の名前, 直した名前)
pub(crate) static SVG_TAG_ADJUST: [(u32, u32); 37] = [
    (245, 208), // altGlyph
    (246, 209), // altGlyphDef
    (247, 210), // altGlyphItem
    (248, 211), // animateColor
    (249, 212), // animateMotion
    (250, 213), // animateTransform
    (251, 214), // clipPath
    (252, 215), // feBlend
    (253, 216), // feColorMatrix
    (254, 217), // feComponentTransfer
    (255, 218), // feComposite
    (256, 219), // feConvolveMatrix
    (257, 220), // feDiffuseLighting
    (258, 221), // feDisplacementMap
    (259, 222), // feDistantLight
    (260, 223), // feDropShadow
    (261, 224), // feFlood
    (262, 225), // feFuncA
    (263, 226), // feFuncB
    (264, 227), // feFuncG
    (265, 228), // feFuncR
    (266, 229), // feGaussianBlur
    (267, 230), // feImage
    (268, 231), // feMerge
    (269, 232), // feMergeNode
    (270, 233), // feMorphology
    (271, 234), // feOffset
    (272, 235), // fePointLight
    (273, 236), // feSpecularLighting
    (274, 237), // feSpotLight
    (275, 238), // feTile
    (276, 239), // feTurbulence
    (277, 240), // foreignObject
    (278, 241), // glyphRef
    (279, 242), // linearGradient
    (280, 243), // radialGradient
    (281, 244), // textPath
];
pub(crate) static SVG_ATTR_ADJUST: [(u32, u32); 58] = [
    (278, 241), // glyphRef
    (629, 572), // attributeName
    (630, 573), // attributeType
    (631, 574), // baseFrequency
    (632, 575), // baseProfile
    (633, 576), // calcMode
    (634, 577), // clipPathUnits
    (635, 578), // diffuseConstant
    (636, 579), // edgeMode
    (637, 580), // filterUnits
    (638, 581), // gradientTransform
    (639, 582), // gradientUnits
    (640, 583), // kernelMatrix
    (641, 584), // kernelUnitLength
    (642, 585), // keyPoints
    (643, 586), // keySplines
    (644, 587), // keyTimes
    (645, 588), // lengthAdjust
    (646, 589), // limitingConeAngle
    (647, 590), // markerHeight
    (648, 591), // markerUnits
    (649, 592), // markerWidth
    (650, 593), // maskContentUnits
    (651, 594), // maskUnits
    (652, 595), // numOctaves
    (653, 596), // pathLength
    (654, 597), // patternContentUnits
    (655, 598), // patternTransform
    (656, 599), // patternUnits
    (657, 600), // pointsAtX
    (658, 601), // pointsAtY
    (659, 602), // pointsAtZ
    (660, 603), // preserveAlpha
    (661, 604), // preserveAspectRatio
    (662, 605), // primitiveUnits
    (663, 606), // refX
    (664, 607), // refY
    (665, 608), // repeatCount
    (666, 609), // repeatDur
    (667, 610), // requiredExtensions
    (668, 611), // requiredFeatures
    (669, 612), // specularConstant
    (670, 613), // specularExponent
    (671, 614), // spreadMethod
    (672, 615), // startOffset
    (673, 616), // stdDeviation
    (674, 617), // stitchTiles
    (675, 618), // surfaceScale
    (676, 619), // systemLanguage
    (677, 620), // tableValues
    (678, 621), // targetX
    (679, 622), // targetY
    (680, 623), // textLength
    (681, 624), // viewBox
    (682, 625), // viewTarget
    (683, 626), // xChannelSelector
    (684, 627), // yChannelSelector
    (685, 628), // zoomAndPan
];
// (属性名, 名前空間)
pub(crate) static FOREIGN_ATTRS: [(u32, u8); 11] = [
    (686, 1), // xlink:actuate
    (687, 1), // xlink:arcrole
    (688, 1), // xlink:href
    (689, 1), // xlink:role
    (690, 1), // xlink:show
    (691, 1), // xlink:title
    (692, 1), // xlink:type
    (693, 2), // xml:lang
    (694, 2), // xml:space
    (695, 3), // xmlns
    (696, 3), // xmlns:xlink
];

/// あらかじめ番号が決まっている名前
pub mod atom {
    use super::Atom;
    pub const A: Atom = Atom(1);
    pub const ABBR: Atom = Atom(2);
    pub const ACRONYM: Atom = Atom(3);
    pub const ADDRESS: Atom = Atom(4);
    pub const APPLET: Atom = Atom(5);
    pub const AREA: Atom = Atom(6);
    pub const ARTICLE: Atom = Atom(7);
    pub const ASIDE: Atom = Atom(8);
    pub const AUDIO: Atom = Atom(9);
    pub const B: Atom = Atom(10);
    pub const BASE: Atom = Atom(11);
    pub const BASEFONT: Atom = Atom(12);
    pub const BDI: Atom = Atom(13);
    pub const BDO: Atom = Atom(14);
    pub const BGSOUND: Atom = Atom(15);
    pub const BIG: Atom = Atom(16);
    pub const BLINK: Atom = Atom(17);
    pub const BLOCKQUOTE: Atom = Atom(18);
    pub const BODY: Atom = Atom(19);
    pub const BR: Atom = Atom(20);
    pub const BUTTON: Atom = Atom(21);
    pub const CANVAS: Atom = Atom(22);
    pub const CAPTION: Atom = Atom(23);
    pub const CENTER: Atom = Atom(24);
    pub const CITE: Atom = Atom(25);
    pub const CODE: Atom = Atom(26);
    pub const COL: Atom = Atom(27);
    pub const COLGROUP: Atom = Atom(28);
    pub const DATA: Atom = Atom(29);
    pub const DATALIST: Atom = Atom(30);
    pub const DD: Atom = Atom(31);
    pub const DEL: Atom = Atom(32);
    pub const DETAILS: Atom = Atom(33);
    pub const DFN: Atom = Atom(34);
    pub const DIALOG: Atom = Atom(35);
    pub const DIR: Atom = Atom(36);
    pub const DIV: Atom = Atom(37);
    pub const DL: Atom = Atom(38);
    pub const DT: Atom = Atom(39);
    pub const EM: Atom = Atom(40);
    pub const EMBED: Atom = Atom(41);
    pub const FIELDSET: Atom = Atom(42);
    pub const FIGCAPTION: Atom = Atom(43);
    pub const FIGURE: Atom = Atom(44);
    pub const FONT: Atom = Atom(45);
    pub const FOOTER: Atom = Atom(46);
    pub const FORM: Atom = Atom(47);
    pub const FRAME: Atom = Atom(48);
    pub const FRAMESET: Atom = Atom(49);
    pub const H1: Atom = Atom(50);
    pub const H2: Atom = Atom(51);
    pub const H3: Atom = Atom(52);
    pub const H4: Atom = Atom(53);
    pub const H5: Atom = Atom(54);
    pub const H6: Atom = Atom(55);
    pub const HEAD: Atom = Atom(56);
    pub const HEADER: Atom = Atom(57);
    pub const HGROUP: Atom = Atom(58);
    pub const HR: Atom = Atom(59);
    pub const HTML: Atom = Atom(60);
    pub const I: Atom = Atom(61);
    pub const IFRAME: Atom = Atom(62);
    pub const IMAGE: Atom = Atom(63);
    pub const IMG: Atom = Atom(64);
    pub const INPUT: Atom = Atom(65);
    pub const INS: Atom = Atom(66);
    pub const ISINDEX: Atom = Atom(67);
    pub const KBD: Atom = Atom(68);
    pub const KEYGEN: Atom = Atom(69);
    pub const LABEL: Atom = Atom(70);
    pub const LEGEND: Atom = Atom(71);
    pub const LI: Atom = Atom(72);
    pub const LINK: Atom = Atom(73);
    pub const LISTING: Atom = Atom(74);
    pub const MAIN: Atom = Atom(75);
    pub const MAP: Atom = Atom(76);
    pub const MARK: Atom = Atom(77);
    pub const MARQUEE: Atom = Atom(78);
    pub const MENU: Atom = Atom(79);
    pub const MENUITEM: Atom = Atom(80);
    pub const META: Atom = Atom(81);
    pub const METER: Atom = Atom(82);
    pub const MULTICOL: Atom = Atom(83);
    pub const NAV: Atom = Atom(84);
    pub const NEXTID: Atom = Atom(85);
    pub const NOBR: Atom = Atom(86);
    pub const NOEMBED: Atom = Atom(87);
    pub const NOFRAMES: Atom = Atom(88);
    pub const NOSCRIPT: Atom = Atom(89);
    pub const OBJECT: Atom = Atom(90);
    pub const OL: Atom = Atom(91);
    pub const OPTGROUP: Atom = Atom(92);
    pub const OPTION: Atom = Atom(93);
    pub const OUTPUT: Atom = Atom(94);
    pub const P: Atom = Atom(95);
    pub const PARAM: Atom = Atom(96);
    pub const PICTURE: Atom = Atom(97);
    pub const PLAINTEXT: Atom = Atom(98);
    pub const PRE: Atom = Atom(99);
    pub const PROGRESS: Atom = Atom(100);
    pub const Q: Atom = Atom(101);
    pub const RB: Atom = Atom(102);
    pub const RP: Atom = Atom(103);
    pub const RT: Atom = Atom(104);
    pub const RTC: Atom = Atom(105);
    pub const RUBY: Atom = Atom(106);
    pub const S: Atom = Atom(107);
    pub const SAMP: Atom = Atom(108);
    pub const SCRIPT: Atom = Atom(109);
    pub const SEARCH: Atom = Atom(110);
    pub const SECTION: Atom = Atom(111);
    pub const SELECT: Atom = Atom(112);
    pub const SELECTEDCONTENT: Atom = Atom(113);
    pub const SLOT: Atom = Atom(114);
    pub const SMALL: Atom = Atom(115);
    pub const SOURCE: Atom = Atom(116);
    pub const SPACER: Atom = Atom(117);
    pub const SPAN: Atom = Atom(118);
    pub const STRIKE: Atom = Atom(119);
    pub const STRONG: Atom = Atom(120);
    pub const STYLE: Atom = Atom(121);
    pub const SUB: Atom = Atom(122);
    pub const SUMMARY: Atom = Atom(123);
    pub const SUP: Atom = Atom(124);
    pub const TABLE: Atom = Atom(125);
    pub const TBODY: Atom = Atom(126);
    pub const TD: Atom = Atom(127);
    pub const TEMPLATE: Atom = Atom(128);
    pub const TEXTAREA: Atom = Atom(129);
    pub const TFOOT: Atom = Atom(130);
    pub const TH: Atom = Atom(131);
    pub const THEAD: Atom = Atom(132);
    pub const TIME: Atom = Atom(133);
    pub const TITLE: Atom = Atom(134);
    pub const TR: Atom = Atom(135);
    pub const TRACK: Atom = Atom(136);
    pub const TT: Atom = Atom(137);
    pub const U: Atom = Atom(138);
    pub const UL: Atom = Atom(139);
    pub const VAR: Atom = Atom(140);
    pub const VIDEO: Atom = Atom(141);
    pub const WBR: Atom = Atom(142);
    pub const XMP: Atom = Atom(143);
    pub const MATH: Atom = Atom(144);
    pub const MI: Atom = Atom(145);
    pub const MO: Atom = Atom(146);
    pub const MN: Atom = Atom(147);
    pub const MS: Atom = Atom(148);
    pub const MTEXT: Atom = Atom(149);
    pub const ANNOTATION_XML: Atom = Atom(150);
    pub const MGLYPH: Atom = Atom(151);
    pub const MALIGNMARK: Atom = Atom(152);
    pub const ANNOTATION: Atom = Atom(153);
    pub const SEMANTICS: Atom = Atom(154);
    pub const MROW: Atom = Atom(155);
    pub const MFRAC: Atom = Atom(156);
    pub const MSQRT: Atom = Atom(157);
    pub const MROOT: Atom = Atom(158);
    pub const MSTYLE: Atom = Atom(159);
    pub const MERROR: Atom = Atom(160);
    pub const MPADDED: Atom = Atom(161);
    pub const MPHANTOM: Atom = Atom(162);
    pub const MFENCED: Atom = Atom(163);
    pub const MENCLOSE: Atom = Atom(164);
    pub const MSUB: Atom = Atom(165);
    pub const MSUP: Atom = Atom(166);
    pub const MSUBSUP: Atom = Atom(167);
    pub const MUNDER: Atom = Atom(168);
    pub const MOVER: Atom = Atom(169);
    pub const MUNDEROVER: Atom = Atom(170);
    pub const MMULTISCRIPTS: Atom = Atom(171);
    pub const MTABLE: Atom = Atom(172);
    pub const MTR: Atom = Atom(173);
    pub const MTD: Atom = Atom(174);
    pub const MSPACE: Atom = Atom(175);
    pub const MACTION: Atom = Atom(176);
    pub const NONE: Atom = Atom(177);
    pub const MPRESCRIPTS: Atom = Atom(178);
    pub const SVG: Atom = Atom(179);
    pub const G: Atom = Atom(180);
    pub const DEFS: Atom = Atom(181);
    pub const SYMBOL: Atom = Atom(182);
    pub const USE: Atom = Atom(183);
    pub const PATH: Atom = Atom(184);
    pub const RECT: Atom = Atom(185);
    pub const CIRCLE: Atom = Atom(186);
    pub const ELLIPSE: Atom = Atom(187);
    pub const LINE: Atom = Atom(188);
    pub const POLYLINE: Atom = Atom(189);
    pub const POLYGON: Atom = Atom(190);
    pub const TEXT: Atom = Atom(191);
    pub const TSPAN: Atom = Atom(192);
    pub const TREF: Atom = Atom(193);
    pub const SWITCH: Atom = Atom(194);
    pub const DESC: Atom = Atom(195);
    pub const METADATA: Atom = Atom(196);
    pub const STOP: Atom = Atom(197);
    pub const PATTERN: Atom = Atom(198);
    pub const MASK: Atom = Atom(199);
    pub const MARKER: Atom = Atom(200);
    pub const FILTER: Atom = Atom(201);
    pub const ANIMATE: Atom = Atom(202);
    pub const SET: Atom = Atom(203);
    pub const MPATH: Atom = Atom(204);
    pub const VIEW: Atom = Atom(205);
    pub const CURSOR: Atom = Atom(206);
    pub const GLYPH: Atom = Atom(207);
    pub const SVG_ALT_GLYPH: Atom = Atom(208);
    pub const SVG_ALT_GLYPH_DEF: Atom = Atom(209);
    pub const SVG_ALT_GLYPH_ITEM: Atom = Atom(210);
    pub const SVG_ANIMATE_COLOR: Atom = Atom(211);
    pub const SVG_ANIMATE_MOTION: Atom = Atom(212);
    pub const SVG_ANIMATE_TRANSFORM: Atom = Atom(213);
    pub const SVG_CLIP_PATH: Atom = Atom(214);
    pub const SVG_FE_BLEND: Atom = Atom(215);
    pub const SVG_FE_COLOR_MATRIX: Atom = Atom(216);
    pub const SVG_FE_COMPONENT_TRANSFER: Atom = Atom(217);
    pub const SVG_FE_COMPOSITE: Atom = Atom(218);
    pub const SVG_FE_CONVOLVE_MATRIX: Atom = Atom(219);
    pub const SVG_FE_DIFFUSE_LIGHTING: Atom = Atom(220);
    pub const SVG_FE_DISPLACEMENT_MAP: Atom = Atom(221);
    pub const SVG_FE_DISTANT_LIGHT: Atom = Atom(222);
    pub const SVG_FE_DROP_SHADOW: Atom = Atom(223);
    pub const SVG_FE_FLOOD: Atom = Atom(224);
    pub const SVG_FE_FUNC_A: Atom = Atom(225);
    pub const SVG_FE_FUNC_B: Atom = Atom(226);
    pub const SVG_FE_FUNC_G: Atom = Atom(227);
    pub const SVG_FE_FUNC_R: Atom = Atom(228);
    pub const SVG_FE_GAUSSIAN_BLUR: Atom = Atom(229);
    pub const SVG_FE_IMAGE: Atom = Atom(230);
    pub const SVG_FE_MERGE: Atom = Atom(231);
    pub const SVG_FE_MERGE_NODE: Atom = Atom(232);
    pub const SVG_FE_MORPHOLOGY: Atom = Atom(233);
    pub const SVG_FE_OFFSET: Atom = Atom(234);
    pub const SVG_FE_POINT_LIGHT: Atom = Atom(235);
    pub const SVG_FE_SPECULAR_LIGHTING: Atom = Atom(236);
    pub const SVG_FE_SPOT_LIGHT: Atom = Atom(237);
    pub const SVG_FE_TILE: Atom = Atom(238);
    pub const SVG_FE_TURBULENCE: Atom = Atom(239);
    pub const SVG_FOREIGN_OBJECT: Atom = Atom(240);
    pub const SVG_GLYPH_REF: Atom = Atom(241);
    pub const SVG_LINEAR_GRADIENT: Atom = Atom(242);
    pub const SVG_RADIAL_GRADIENT: Atom = Atom(243);
    pub const SVG_TEXT_PATH: Atom = Atom(244);
    pub const ALTGLYPH: Atom = Atom(245);
    pub const ALTGLYPHDEF: Atom = Atom(246);
    pub const ALTGLYPHITEM: Atom = Atom(247);
    pub const ANIMATECOLOR: Atom = Atom(248);
    pub const ANIMATEMOTION: Atom = Atom(249);
    pub const ANIMATETRANSFORM: Atom = Atom(250);
    pub const CLIPPATH: Atom = Atom(251);
    pub const FEBLEND: Atom = Atom(252);
    pub const FECOLORMATRIX: Atom = Atom(253);
    pub const FECOMPONENTTRANSFER: Atom = Atom(254);
    pub const FECOMPOSITE: Atom = Atom(255);
    pub const FECONVOLVEMATRIX: Atom = Atom(256);
    pub const FEDIFFUSELIGHTING: Atom = Atom(257);
    pub const FEDISPLACEMENTMAP: Atom = Atom(258);
    pub const FEDISTANTLIGHT: Atom = Atom(259);
    pub const FEDROPSHADOW: Atom = Atom(260);
    pub const FEFLOOD: Atom = Atom(261);
    pub const FEFUNCA: Atom = Atom(262);
    pub const FEFUNCB: Atom = Atom(263);
    pub const FEFUNCG: Atom = Atom(264);
    pub const FEFUNCR: Atom = Atom(265);
    pub const FEGAUSSIANBLUR: Atom = Atom(266);
    pub const FEIMAGE: Atom = Atom(267);
    pub const FEMERGE: Atom = Atom(268);
    pub const FEMERGENODE: Atom = Atom(269);
    pub const FEMORPHOLOGY: Atom = Atom(270);
    pub const FEOFFSET: Atom = Atom(271);
    pub const FEPOINTLIGHT: Atom = Atom(272);
    pub const FESPECULARLIGHTING: Atom = Atom(273);
    pub const FESPOTLIGHT: Atom = Atom(274);
    pub const FETILE: Atom = Atom(275);
    pub const FETURBULENCE: Atom = Atom(276);
    pub const FOREIGNOBJECT: Atom = Atom(277);
    pub const GLYPHREF: Atom = Atom(278);
    pub const LINEARGRADIENT: Atom = Atom(279);
    pub const RADIALGRADIENT: Atom = Atom(280);
    pub const TEXTPATH: Atom = Atom(281);
    pub const ACCEPT: Atom = Atom(282);
    pub const ACCEPT_CHARSET: Atom = Atom(283);
    pub const ACCESSKEY: Atom = Atom(284);
    pub const ACTION: Atom = Atom(285);
    pub const ALIGN: Atom = Atom(286);
    pub const ALINK: Atom = Atom(287);
    pub const ALLOW: Atom = Atom(288);
    pub const ALLOWFULLSCREEN: Atom = Atom(289);
    pub const ALT: Atom = Atom(290);
    pub const ARCHIVE: Atom = Atom(291);
    pub const AS: Atom = Atom(292);
    pub const ASYNC: Atom = Atom(293);
    pub const AUTOCAPITALIZE: Atom = Atom(294);
    pub const AUTOCOMPLETE: Atom = Atom(295);
    pub const AUTOCORRECT: Atom = Atom(296);
    pub const AUTOFOCUS: Atom = Atom(297);
    pub const AUTOPLAY: Atom = Atom(298);
    pub const AXIS: Atom = Atom(299);
    pub const BACKGROUND: Atom = Atom(300);
    pub const BEHAVIOR: Atom = Atom(301);
    pub const BGCOLOR: Atom = Atom(302);
    pub const BORDER: Atom = Atom(303);
    pub const BORDERCOLOR: Atom = Atom(304);
    pub const CELLPADDING: Atom = Atom(305);
    pub const CELLSPACING: Atom = Atom(306);
    pub const CHAR: Atom = Atom(307);
    pub const CHAROFF: Atom = Atom(308);
    pub const CHARSET: Atom = Atom(309);
    pub const CHECKED: Atom = Atom(310);
    pub const CLASS: Atom = Atom(311);
    pub const CLASSID: Atom = Atom(312);
    pub const CLEAR: Atom = Atom(313);
    pub const CLOSEDBY: Atom = Atom(314);
    pub const CODEBASE: Atom = Atom(315);
    pub const CODETYPE: Atom = Atom(316);
    pub const COLOR: Atom = Atom(317);
    pub const COLS: Atom = Atom(318);
    pub const COLSPAN: Atom = Atom(319);
    pub const COMMAND: Atom = Atom(320);
    pub const COMMANDFOR: Atom = Atom(321);
    pub const COMPACT: Atom = Atom(322);
    pub const CONTENT: Atom = Atom(323);
    pub const CONTENTEDITABLE: Atom = Atom(324);
    pub const CONTROLS: Atom = Atom(325);
    pub const COORDS: Atom = Atom(326);
    pub const CROSSORIGIN: Atom = Atom(327);
    pub const DATETIME: Atom = Atom(328);
    pub const DECLARE: Atom = Atom(329);
    pub const DECODING: Atom = Atom(330);
    pub const DEFAULT: Atom = Atom(331);
    pub const DEFER: Atom = Atom(332);
    pub const DIRECTION: Atom = Atom(333);
    pub const DIRNAME: Atom = Atom(334);
    pub const DISABLED: Atom = Atom(335);
    pub const DOWNLOAD: Atom = Atom(336);
    pub const DRAGGABLE: Atom = Atom(337);
    pub const ENCODING: Atom = Atom(338);
    pub const ENCTYPE: Atom = Atom(339);
    pub const ENTERKEYHINT: Atom = Atom(340);
    pub const FACE: Atom = Atom(341);
    pub const FETCHPRIORITY: Atom = Atom(342);
    pub const FOR: Atom = Atom(343);
    pub const FORMACTION: Atom = Atom(344);
    pub const FORMENCTYPE: Atom = Atom(345);
    pub const FORMMETHOD: Atom = Atom(346);
    pub const FORMNOVALIDATE: Atom = Atom(347);
    pub const FORMTARGET: Atom = Atom(348);
    pub const FRAMEBORDER: Atom = Atom(349);
    pub const HEADERS: Atom = Atom(350);
    pub const HEIGHT: Atom = Atom(351);
    pub const HIDDEN: Atom = Atom(352);
    pub const HIGH: Atom = Atom(353);
    pub const HREF: Atom = Atom(354);
    pub const HREFLANG: Atom = Atom(355);
    pub const HSPACE: Atom = Atom(356);
    pub const HTTP_EQUIV: Atom = Atom(357);
    pub const ID: Atom = Atom(358);
    pub const IMAGESIZES: Atom = Atom(359);
    pub const IMAGESRCSET: Atom = Atom(360);
    pub const INERT: Atom = Atom(361);
    pub const INPUTMODE: Atom = Atom(362);
    pub const INTEGRITY: Atom = Atom(363);
    pub const IS: Atom = Atom(364);
    pub const ISMAP: Atom = Atom(365);
    pub const ITEMID: Atom = Atom(366);
    pub const ITEMPROP: Atom = Atom(367);
    pub const ITEMREF: Atom = Atom(368);
    pub const ITEMSCOPE: Atom = Atom(369);
    pub const ITEMTYPE: Atom = Atom(370);
    pub const KIND: Atom = Atom(371);
    pub const LANG: Atom = Atom(372);
    pub const LANGUAGE: Atom = Atom(373);
    pub const LIST: Atom = Atom(374);
    pub const LOADING: Atom = Atom(375);
    pub const LONGDESC: Atom = Atom(376);
    pub const LOOP: Atom = Atom(377);
    pub const LOW: Atom = Atom(378);
    pub const MARGINHEIGHT: Atom = Atom(379);
    pub const MARGINWIDTH: Atom = Atom(380);
    pub const MAX: Atom = Atom(381);
    pub const MAXLENGTH: Atom = Atom(382);
    pub const MEDIA: Atom = Atom(383);
    pub const METHOD: Atom = Atom(384);
    pub const MIN: Atom = Atom(385);
    pub const MINLENGTH: Atom = Atom(386);
    pub const MULTIPLE: Atom = Atom(387);
    pub const MUTED: Atom = Atom(388);
    pub const NAME: Atom = Atom(389);
    pub const NOHREF: Atom = Atom(390);
    pub const NOMODULE: Atom = Atom(391);
    pub const NONCE: Atom = Atom(392);
    pub const NORESIZE: Atom = Atom(393);
    pub const NOSHADE: Atom = Atom(394);
    pub const NOVALIDATE: Atom = Atom(395);
    pub const NOWRAP: Atom = Atom(396);
    pub const OPEN: Atom = Atom(397);
    pub const OPTIMUM: Atom = Atom(398);
    pub const PING: Atom = Atom(399);
    pub const PLACEHOLDER: Atom = Atom(400);
    pub const PLAYSINLINE: Atom = Atom(401);
    pub const POPOVER: Atom = Atom(402);
    pub const POPOVERTARGET: Atom = Atom(403);
    pub const POPOVERTARGETACTION: Atom = Atom(404);
    pub const POSTER: Atom = Atom(405);
    pub const PRELOAD: Atom = Atom(406);
    pub const PROFILE: Atom = Atom(407);
    pub const PROMPT: Atom = Atom(408);
    pub const PROPERTY: Atom = Atom(409);
    pub const READONLY: Atom = Atom(410);
    pub const REFERRERPOLICY: Atom = Atom(411);
    pub const REL: Atom = Atom(412);
    pub const REQUIRED: Atom = Atom(413);
    pub const REV: Atom = Atom(414);
    pub const REVERSED: Atom = Atom(415);
    pub const ROLE: Atom = Atom(416);
    pub const ROWS: Atom = Atom(417);
    pub const ROWSPAN: Atom = Atom(418);
    pub const RULES: Atom = Atom(419);
    pub const SANDBOX: Atom = Atom(420);
    pub const SCHEME: Atom = Atom(421);
    pub const SCOPE: Atom = Atom(422);
    pub const SCROLLING: Atom = Atom(423);
    pub const SELECTED: Atom = Atom(424);
    pub const SHADOWROOTCLONABLE: Atom = Atom(425);
    pub const SHADOWROOTDELEGATESFOCUS: Atom = Atom(426);
    pub const SHADOWROOTMODE: Atom = Atom(427);
    pub const SHADOWROOTSERIALIZABLE: Atom = Atom(428);
    pub const SHAPE: Atom = Atom(429);
    pub const SIZE: Atom = Atom(430);
    pub const SIZES: Atom = Atom(431);
    pub const SPELLCHECK: Atom = Atom(432);
    pub const SRC: Atom = Atom(433);
    pub const SRCDOC: Atom = Atom(434);
    pub const SRCLANG: Atom = Atom(435);
    pub const SRCSET: Atom = Atom(436);
    pub const STANDBY: Atom = Atom(437);
    pub const START: Atom = Atom(438);
    pub const STEP: Atom = Atom(439);
    pub const TABINDEX: Atom = Atom(440);
    pub const TARGET: Atom = Atom(441);
    pub const TRANSLATE: Atom = Atom(442);
    pub const TYPE: Atom = Atom(443);
    pub const USEMAP: Atom = Atom(444);
    pub const VALIGN: Atom = Atom(445);
    pub const VALUE: Atom = Atom(446);
    pub const VALUETYPE: Atom = Atom(447);
    pub const VERSION: Atom = Atom(448);
    pub const VLINK: Atom = Atom(449);
    pub const VSPACE: Atom = Atom(450);
    pub const WIDTH: Atom = Atom(451);
    pub const WRAP: Atom = Atom(452);
    pub const LEFTMARGIN: Atom = Atom(453);
    pub const TOPMARGIN: Atom = Atom(454);
    pub const RIGHTMARGIN: Atom = Atom(455);
    pub const BOTTOMMARGIN: Atom = Atom(456);
    pub const TEXTTOP: Atom = Atom(457);
    pub const ABSMIDDLE: Atom = Atom(458);
    pub const ABSCENTER: Atom = Atom(459);
    pub const GROUPS: Atom = Atom(460);
    pub const ONCLICK: Atom = Atom(461);
    pub const ONLOAD: Atom = Atom(462);
    pub const ONERROR: Atom = Atom(463);
    pub const ONSUBMIT: Atom = Atom(464);
    pub const ONCHANGE: Atom = Atom(465);
    pub const ONINPUT: Atom = Atom(466);
    pub const ONFOCUS: Atom = Atom(467);
    pub const ONBLUR: Atom = Atom(468);
    pub const ONKEYDOWN: Atom = Atom(469);
    pub const ONKEYUP: Atom = Atom(470);
    pub const ONMOUSEOVER: Atom = Atom(471);
    pub const ONMOUSEOUT: Atom = Atom(472);
    pub const ARIA_ACTIVEDESCENDANT: Atom = Atom(473);
    pub const ARIA_ATOMIC: Atom = Atom(474);
    pub const ARIA_AUTOCOMPLETE: Atom = Atom(475);
    pub const ARIA_BUSY: Atom = Atom(476);
    pub const ARIA_CHECKED: Atom = Atom(477);
    pub const ARIA_CONTROLS: Atom = Atom(478);
    pub const ARIA_CURRENT: Atom = Atom(479);
    pub const ARIA_DESCRIBEDBY: Atom = Atom(480);
    pub const ARIA_DETAILS: Atom = Atom(481);
    pub const ARIA_DISABLED: Atom = Atom(482);
    pub const ARIA_EXPANDED: Atom = Atom(483);
    pub const ARIA_HASPOPUP: Atom = Atom(484);
    pub const ARIA_HIDDEN: Atom = Atom(485);
    pub const ARIA_INVALID: Atom = Atom(486);
    pub const ARIA_LABEL: Atom = Atom(487);
    pub const ARIA_LABELLEDBY: Atom = Atom(488);
    pub const ARIA_LEVEL: Atom = Atom(489);
    pub const ARIA_LIVE: Atom = Atom(490);
    pub const ARIA_MODAL: Atom = Atom(491);
    pub const ARIA_MULTILINE: Atom = Atom(492);
    pub const ARIA_MULTISELECTABLE: Atom = Atom(493);
    pub const ARIA_ORIENTATION: Atom = Atom(494);
    pub const ARIA_OWNS: Atom = Atom(495);
    pub const ARIA_PLACEHOLDER: Atom = Atom(496);
    pub const ARIA_POSINSET: Atom = Atom(497);
    pub const ARIA_PRESSED: Atom = Atom(498);
    pub const ARIA_READONLY: Atom = Atom(499);
    pub const ARIA_REQUIRED: Atom = Atom(500);
    pub const ARIA_ROLEDESCRIPTION: Atom = Atom(501);
    pub const ARIA_SELECTED: Atom = Atom(502);
    pub const ARIA_SETSIZE: Atom = Atom(503);
    pub const ARIA_SORT: Atom = Atom(504);
    pub const ARIA_VALUEMAX: Atom = Atom(505);
    pub const ARIA_VALUEMIN: Atom = Atom(506);
    pub const ARIA_VALUENOW: Atom = Atom(507);
    pub const ARIA_VALUETEXT: Atom = Atom(508);
    pub const D: Atom = Atom(509);
    pub const FILL: Atom = Atom(510);
    pub const STROKE: Atom = Atom(511);
    pub const STROKE_WIDTH: Atom = Atom(512);
    pub const STROKE_LINECAP: Atom = Atom(513);
    pub const STROKE_LINEJOIN: Atom = Atom(514);
    pub const STROKE_DASHARRAY: Atom = Atom(515);
    pub const STROKE_DASHOFFSET: Atom = Atom(516);
    pub const STROKE_MITERLIMIT: Atom = Atom(517);
    pub const STROKE_OPACITY: Atom = Atom(518);
    pub const FILL_OPACITY: Atom = Atom(519);
    pub const FILL_RULE: Atom = Atom(520);
    pub const CLIP_RULE: Atom = Atom(521);
    pub const CLIP_PATH: Atom = Atom(522);
    pub const OPACITY: Atom = Atom(523);
    pub const TRANSFORM: Atom = Atom(524);
    pub const X: Atom = Atom(525);
    pub const Y: Atom = Atom(526);
    pub const X1: Atom = Atom(527);
    pub const Y1: Atom = Atom(528);
    pub const X2: Atom = Atom(529);
    pub const Y2: Atom = Atom(530);
    pub const CX: Atom = Atom(531);
    pub const CY: Atom = Atom(532);
    pub const R: Atom = Atom(533);
    pub const RX: Atom = Atom(534);
    pub const RY: Atom = Atom(535);
    pub const DX: Atom = Atom(536);
    pub const DY: Atom = Atom(537);
    pub const FX: Atom = Atom(538);
    pub const FY: Atom = Atom(539);
    pub const POINTS: Atom = Atom(540);
    pub const OFFSET: Atom = Atom(541);
    pub const STOP_COLOR: Atom = Atom(542);
    pub const STOP_OPACITY: Atom = Atom(543);
    pub const FONT_FAMILY: Atom = Atom(544);
    pub const FONT_SIZE: Atom = Atom(545);
    pub const FONT_WEIGHT: Atom = Atom(546);
    pub const FONT_STYLE: Atom = Atom(547);
    pub const TEXT_ANCHOR: Atom = Atom(548);
    pub const DOMINANT_BASELINE: Atom = Atom(549);
    pub const IN: Atom = Atom(550);
    pub const IN2: Atom = Atom(551);
    pub const RESULT: Atom = Atom(552);
    pub const MODE: Atom = Atom(553);
    pub const VALUES: Atom = Atom(554);
    pub const OPERATOR: Atom = Atom(555);
    pub const FROM: Atom = Atom(556);
    pub const TO: Atom = Atom(557);
    pub const BY: Atom = Atom(558);
    pub const BEGIN: Atom = Atom(559);
    pub const DUR: Atom = Atom(560);
    pub const END: Atom = Atom(561);
    pub const DISPLAY: Atom = Atom(562);
    pub const VISIBILITY: Atom = Atom(563);
    pub const OVERFLOW: Atom = Atom(564);
    pub const MARKER_START: Atom = Atom(565);
    pub const MARKER_MID: Atom = Atom(566);
    pub const MARKER_END: Atom = Atom(567);
    pub const DEFINITIONURL: Atom = Atom(568);
    pub const DEFINITION_URL: Atom = Atom(569);
    pub const MATHVARIANT: Atom = Atom(570);
    pub const DISPLAYSTYLE: Atom = Atom(571);
    pub const SVG_ATTRIBUTE_NAME: Atom = Atom(572);
    pub const SVG_ATTRIBUTE_TYPE: Atom = Atom(573);
    pub const SVG_BASE_FREQUENCY: Atom = Atom(574);
    pub const SVG_BASE_PROFILE: Atom = Atom(575);
    pub const SVG_CALC_MODE: Atom = Atom(576);
    pub const SVG_CLIP_PATH_UNITS: Atom = Atom(577);
    pub const SVG_DIFFUSE_CONSTANT: Atom = Atom(578);
    pub const SVG_EDGE_MODE: Atom = Atom(579);
    pub const SVG_FILTER_UNITS: Atom = Atom(580);
    pub const SVG_GRADIENT_TRANSFORM: Atom = Atom(581);
    pub const SVG_GRADIENT_UNITS: Atom = Atom(582);
    pub const SVG_KERNEL_MATRIX: Atom = Atom(583);
    pub const SVG_KERNEL_UNIT_LENGTH: Atom = Atom(584);
    pub const SVG_KEY_POINTS: Atom = Atom(585);
    pub const SVG_KEY_SPLINES: Atom = Atom(586);
    pub const SVG_KEY_TIMES: Atom = Atom(587);
    pub const SVG_LENGTH_ADJUST: Atom = Atom(588);
    pub const SVG_LIMITING_CONE_ANGLE: Atom = Atom(589);
    pub const SVG_MARKER_HEIGHT: Atom = Atom(590);
    pub const SVG_MARKER_UNITS: Atom = Atom(591);
    pub const SVG_MARKER_WIDTH: Atom = Atom(592);
    pub const SVG_MASK_CONTENT_UNITS: Atom = Atom(593);
    pub const SVG_MASK_UNITS: Atom = Atom(594);
    pub const SVG_NUM_OCTAVES: Atom = Atom(595);
    pub const SVG_PATH_LENGTH: Atom = Atom(596);
    pub const SVG_PATTERN_CONTENT_UNITS: Atom = Atom(597);
    pub const SVG_PATTERN_TRANSFORM: Atom = Atom(598);
    pub const SVG_PATTERN_UNITS: Atom = Atom(599);
    pub const SVG_POINTS_AT_X: Atom = Atom(600);
    pub const SVG_POINTS_AT_Y: Atom = Atom(601);
    pub const SVG_POINTS_AT_Z: Atom = Atom(602);
    pub const SVG_PRESERVE_ALPHA: Atom = Atom(603);
    pub const SVG_PRESERVE_ASPECT_RATIO: Atom = Atom(604);
    pub const SVG_PRIMITIVE_UNITS: Atom = Atom(605);
    pub const SVG_REF_X: Atom = Atom(606);
    pub const SVG_REF_Y: Atom = Atom(607);
    pub const SVG_REPEAT_COUNT: Atom = Atom(608);
    pub const SVG_REPEAT_DUR: Atom = Atom(609);
    pub const SVG_REQUIRED_EXTENSIONS: Atom = Atom(610);
    pub const SVG_REQUIRED_FEATURES: Atom = Atom(611);
    pub const SVG_SPECULAR_CONSTANT: Atom = Atom(612);
    pub const SVG_SPECULAR_EXPONENT: Atom = Atom(613);
    pub const SVG_SPREAD_METHOD: Atom = Atom(614);
    pub const SVG_START_OFFSET: Atom = Atom(615);
    pub const SVG_STD_DEVIATION: Atom = Atom(616);
    pub const SVG_STITCH_TILES: Atom = Atom(617);
    pub const SVG_SURFACE_SCALE: Atom = Atom(618);
    pub const SVG_SYSTEM_LANGUAGE: Atom = Atom(619);
    pub const SVG_TABLE_VALUES: Atom = Atom(620);
    pub const SVG_TARGET_X: Atom = Atom(621);
    pub const SVG_TARGET_Y: Atom = Atom(622);
    pub const SVG_TEXT_LENGTH: Atom = Atom(623);
    pub const SVG_VIEW_BOX: Atom = Atom(624);
    pub const SVG_VIEW_TARGET: Atom = Atom(625);
    pub const SVG_X_CHANNEL_SELECTOR: Atom = Atom(626);
    pub const SVG_Y_CHANNEL_SELECTOR: Atom = Atom(627);
    pub const SVG_ZOOM_AND_PAN: Atom = Atom(628);
    pub const ATTRIBUTENAME: Atom = Atom(629);
    pub const ATTRIBUTETYPE: Atom = Atom(630);
    pub const BASEFREQUENCY: Atom = Atom(631);
    pub const BASEPROFILE: Atom = Atom(632);
    pub const CALCMODE: Atom = Atom(633);
    pub const CLIPPATHUNITS: Atom = Atom(634);
    pub const DIFFUSECONSTANT: Atom = Atom(635);
    pub const EDGEMODE: Atom = Atom(636);
    pub const FILTERUNITS: Atom = Atom(637);
    pub const GRADIENTTRANSFORM: Atom = Atom(638);
    pub const GRADIENTUNITS: Atom = Atom(639);
    pub const KERNELMATRIX: Atom = Atom(640);
    pub const KERNELUNITLENGTH: Atom = Atom(641);
    pub const KEYPOINTS: Atom = Atom(642);
    pub const KEYSPLINES: Atom = Atom(643);
    pub const KEYTIMES: Atom = Atom(644);
    pub const LENGTHADJUST: Atom = Atom(645);
    pub const LIMITINGCONEANGLE: Atom = Atom(646);
    pub const MARKERHEIGHT: Atom = Atom(647);
    pub const MARKERUNITS: Atom = Atom(648);
    pub const MARKERWIDTH: Atom = Atom(649);
    pub const MASKCONTENTUNITS: Atom = Atom(650);
    pub const MASKUNITS: Atom = Atom(651);
    pub const NUMOCTAVES: Atom = Atom(652);
    pub const PATHLENGTH: Atom = Atom(653);
    pub const PATTERNCONTENTUNITS: Atom = Atom(654);
    pub const PATTERNTRANSFORM: Atom = Atom(655);
    pub const PATTERNUNITS: Atom = Atom(656);
    pub const POINTSATX: Atom = Atom(657);
    pub const POINTSATY: Atom = Atom(658);
    pub const POINTSATZ: Atom = Atom(659);
    pub const PRESERVEALPHA: Atom = Atom(660);
    pub const PRESERVEASPECTRATIO: Atom = Atom(661);
    pub const PRIMITIVEUNITS: Atom = Atom(662);
    pub const REFX: Atom = Atom(663);
    pub const REFY: Atom = Atom(664);
    pub const REPEATCOUNT: Atom = Atom(665);
    pub const REPEATDUR: Atom = Atom(666);
    pub const REQUIREDEXTENSIONS: Atom = Atom(667);
    pub const REQUIREDFEATURES: Atom = Atom(668);
    pub const SPECULARCONSTANT: Atom = Atom(669);
    pub const SPECULAREXPONENT: Atom = Atom(670);
    pub const SPREADMETHOD: Atom = Atom(671);
    pub const STARTOFFSET: Atom = Atom(672);
    pub const STDDEVIATION: Atom = Atom(673);
    pub const STITCHTILES: Atom = Atom(674);
    pub const SURFACESCALE: Atom = Atom(675);
    pub const SYSTEMLANGUAGE: Atom = Atom(676);
    pub const TABLEVALUES: Atom = Atom(677);
    pub const TARGETX: Atom = Atom(678);
    pub const TARGETY: Atom = Atom(679);
    pub const TEXTLENGTH: Atom = Atom(680);
    pub const VIEWBOX: Atom = Atom(681);
    pub const VIEWTARGET: Atom = Atom(682);
    pub const XCHANNELSELECTOR: Atom = Atom(683);
    pub const YCHANNELSELECTOR: Atom = Atom(684);
    pub const ZOOMANDPAN: Atom = Atom(685);
    pub const XLINK_ACTUATE: Atom = Atom(686);
    pub const XLINK_ARCROLE: Atom = Atom(687);
    pub const XLINK_HREF: Atom = Atom(688);
    pub const XLINK_ROLE: Atom = Atom(689);
    pub const XLINK_SHOW: Atom = Atom(690);
    pub const XLINK_TITLE: Atom = Atom(691);
    pub const XLINK_TYPE: Atom = Atom(692);
    pub const XML_LANG: Atom = Atom(693);
    pub const XML_SPACE: Atom = Atom(694);
    pub const XMLNS: Atom = Atom(695);
    pub const XMLNS_XLINK: Atom = Atom(696);
    pub const LINE_HEIGHT: Atom = Atom(697);
    pub const TEXT_ALIGN: Atom = Atom(698);
    pub const TEXT_TRANSFORM: Atom = Atom(699);
    pub const WHITE_SPACE_COLLAPSE: Atom = Atom(700);
    pub const TEXT_WRAP_MODE: Atom = Atom(701);
    pub const TEXT_WRAP_STYLE: Atom = Atom(702);
    pub const FONT_VARIATION_SETTINGS: Atom = Atom(703);
    pub const FONT_FEATURE_SETTINGS: Atom = Atom(704);
    pub const FONT_KERNING: Atom = Atom(705);
    pub const FONT_VARIANT_LIGATURES: Atom = Atom(706);
    pub const FONT_VARIANT_NUMERIC: Atom = Atom(707);
    pub const FONT_VARIANT_CAPS: Atom = Atom(708);
    pub const WORD_BREAK: Atom = Atom(709);
    pub const OVERFLOW_WRAP: Atom = Atom(710);
    pub const LETTER_SPACING: Atom = Atom(711);
    pub const WORD_SPACING: Atom = Atom(712);
    pub const TEXT_INDENT: Atom = Atom(713);
    pub const LIST_STYLE_TYPE: Atom = Atom(714);
    pub const LIST_STYLE_POSITION: Atom = Atom(715);
    pub const BORDER_COLLAPSE: Atom = Atom(716);
    pub const BORDER_SPACING_X: Atom = Atom(717);
    pub const BORDER_SPACING_Y: Atom = Atom(718);
    pub const CAPTION_SIDE: Atom = Atom(719);
    pub const EMPTY_CELLS: Atom = Atom(720);
    pub const IMAGE_RENDERING: Atom = Atom(721);
    pub const FONT_SYNTHESIS_WEIGHT: Atom = Atom(722);
    pub const FONT_SYNTHESIS_STYLE: Atom = Atom(723);
    pub const BLOCK_ELLIPSIS: Atom = Atom(724);
    pub const QUOTES: Atom = Atom(725);
    pub const TAB_SIZE: Atom = Atom(726);
    pub const TEXT_SHADOW: Atom = Atom(727);
    pub const LIST_STYLE_IMAGE: Atom = Atom(728);
    pub const POINTER_EVENTS: Atom = Atom(729);
    pub const _WEBKIT_TEXT_FILL_COLOR: Atom = Atom(730);
    pub const TEXT_UNDERLINE_OFFSET: Atom = Atom(731);
    pub const TEXT_SPACING_TRIM: Atom = Atom(732);
    pub const HYPHENS: Atom = Atom(733);
    pub const TEXT_ALIGN_LAST: Atom = Atom(734);
    pub const LINE_BREAK: Atom = Atom(735);
    pub const TEXT_JUSTIFY: Atom = Atom(736);
    pub const WRITING_MODE: Atom = Atom(737);
    pub const TEXT_ORIENTATION: Atom = Atom(738);
    pub const TEXT_COMBINE_UPRIGHT: Atom = Atom(739);
    pub const TEXT_DECORATION_SKIP_INK: Atom = Atom(740);
    pub const POSITION: Atom = Atom(741);
    pub const FLOAT: Atom = Atom(742);
    pub const BOX_SIZING: Atom = Atom(743);
    pub const OVERFLOW_X: Atom = Atom(744);
    pub const OVERFLOW_Y: Atom = Atom(745);
    pub const Z_INDEX: Atom = Atom(746);
    pub const VERTICAL_ALIGN: Atom = Atom(747);
    pub const TEXT_DECORATION_LINE: Atom = Atom(748);
    pub const TEXT_DECORATION_STYLE: Atom = Atom(749);
    pub const TEXT_DECORATION_COLOR: Atom = Atom(750);
    pub const TEXT_DECORATION_THICKNESS: Atom = Atom(751);
    pub const TABLE_LAYOUT: Atom = Atom(752);
    pub const TEXT_OVERFLOW: Atom = Atom(753);
    pub const ASPECT_RATIO: Atom = Atom(754);
    pub const COUNTER_RESET: Atom = Atom(755);
    pub const COUNTER_INCREMENT: Atom = Atom(756);
    pub const COUNTER_SET: Atom = Atom(757);
    pub const USER_SELECT: Atom = Atom(758);
    pub const SCROLLBAR_WIDTH: Atom = Atom(759);
    pub const CONTAIN: Atom = Atom(760);
    pub const CONTAINER_TYPE: Atom = Atom(761);
    pub const CONTAINER_NAME: Atom = Atom(762);
    pub const ISOLATION: Atom = Atom(763);
    pub const MIX_BLEND_MODE: Atom = Atom(764);
    pub const APPEARANCE: Atom = Atom(765);
    pub const MAX_LINES: Atom = Atom(766);
    pub const CONTINUE: Atom = Atom(767);
    pub const _WEBKIT_BOX_ORIENT: Atom = Atom(768);
    pub const CONTENT_VISIBILITY: Atom = Atom(769);
    pub const ZOOM: Atom = Atom(770);
    pub const MIN_WIDTH: Atom = Atom(771);
    pub const MIN_HEIGHT: Atom = Atom(772);
    pub const MAX_WIDTH: Atom = Atom(773);
    pub const MAX_HEIGHT: Atom = Atom(774);
    pub const MARGIN_TOP: Atom = Atom(775);
    pub const MARGIN_RIGHT: Atom = Atom(776);
    pub const MARGIN_BOTTOM: Atom = Atom(777);
    pub const MARGIN_LEFT: Atom = Atom(778);
    pub const PADDING_TOP: Atom = Atom(779);
    pub const PADDING_RIGHT: Atom = Atom(780);
    pub const PADDING_BOTTOM: Atom = Atom(781);
    pub const PADDING_LEFT: Atom = Atom(782);
    pub const TOP: Atom = Atom(783);
    pub const RIGHT: Atom = Atom(784);
    pub const BOTTOM: Atom = Atom(785);
    pub const LEFT: Atom = Atom(786);
    pub const CONTAIN_INTRINSIC_WIDTH: Atom = Atom(787);
    pub const CONTAIN_INTRINSIC_HEIGHT: Atom = Atom(788);
    pub const BORDER_TOP_WIDTH: Atom = Atom(789);
    pub const BORDER_RIGHT_WIDTH: Atom = Atom(790);
    pub const BORDER_BOTTOM_WIDTH: Atom = Atom(791);
    pub const BORDER_LEFT_WIDTH: Atom = Atom(792);
    pub const BORDER_TOP_STYLE: Atom = Atom(793);
    pub const BORDER_RIGHT_STYLE: Atom = Atom(794);
    pub const BORDER_BOTTOM_STYLE: Atom = Atom(795);
    pub const BORDER_LEFT_STYLE: Atom = Atom(796);
    pub const BORDER_TOP_COLOR: Atom = Atom(797);
    pub const BORDER_RIGHT_COLOR: Atom = Atom(798);
    pub const BORDER_BOTTOM_COLOR: Atom = Atom(799);
    pub const BORDER_LEFT_COLOR: Atom = Atom(800);
    pub const BORDER_TOP_LEFT_RADIUS: Atom = Atom(801);
    pub const BORDER_TOP_RIGHT_RADIUS: Atom = Atom(802);
    pub const BORDER_BOTTOM_RIGHT_RADIUS: Atom = Atom(803);
    pub const BORDER_BOTTOM_LEFT_RADIUS: Atom = Atom(804);
    pub const BACKGROUND_COLOR: Atom = Atom(805);
    pub const BACKGROUND_IMAGE: Atom = Atom(806);
    pub const BACKGROUND_POSITION_X: Atom = Atom(807);
    pub const BACKGROUND_POSITION_Y: Atom = Atom(808);
    pub const BACKGROUND_SIZE: Atom = Atom(809);
    pub const BACKGROUND_REPEAT: Atom = Atom(810);
    pub const BACKGROUND_ORIGIN: Atom = Atom(811);
    pub const BACKGROUND_CLIP: Atom = Atom(812);
    pub const BACKGROUND_ATTACHMENT: Atom = Atom(813);
    pub const MASK_IMAGE: Atom = Atom(814);
    pub const MASK_POSITION: Atom = Atom(815);
    pub const MASK_SIZE: Atom = Atom(816);
    pub const MASK_REPEAT: Atom = Atom(817);
    pub const MASK_ORIGIN: Atom = Atom(818);
    pub const MASK_CLIP: Atom = Atom(819);
    pub const MASK_COMPOSITE: Atom = Atom(820);
    pub const CLIP: Atom = Atom(821);
    pub const BOX_SHADOW: Atom = Atom(822);
    pub const TRANSFORM_ORIGIN: Atom = Atom(823);
    pub const TRANSFORM_BOX: Atom = Atom(824);
    pub const ROTATE: Atom = Atom(825);
    pub const SCALE: Atom = Atom(826);
    pub const PERSPECTIVE: Atom = Atom(827);
    pub const PERSPECTIVE_ORIGIN: Atom = Atom(828);
    pub const TRANSFORM_STYLE: Atom = Atom(829);
    pub const BACKFACE_VISIBILITY: Atom = Atom(830);
    pub const BACKDROP_FILTER: Atom = Atom(831);
    pub const OUTLINE_WIDTH: Atom = Atom(832);
    pub const OUTLINE_STYLE: Atom = Atom(833);
    pub const OUTLINE_COLOR: Atom = Atom(834);
    pub const OUTLINE_OFFSET: Atom = Atom(835);
    pub const OBJECT_FIT: Atom = Atom(836);
    pub const OBJECT_POSITION: Atom = Atom(837);
    pub const BORDER_IMAGE_SOURCE: Atom = Atom(838);
    pub const BORDER_IMAGE_SLICE: Atom = Atom(839);
    pub const BORDER_IMAGE_WIDTH: Atom = Atom(840);
    pub const BORDER_IMAGE_OUTSET: Atom = Atom(841);
    pub const BORDER_IMAGE_REPEAT: Atom = Atom(842);
    pub const FLEX_DIRECTION: Atom = Atom(843);
    pub const FLEX_WRAP: Atom = Atom(844);
    pub const FLEX_GROW: Atom = Atom(845);
    pub const FLEX_SHRINK: Atom = Atom(846);
    pub const FLEX_BASIS: Atom = Atom(847);
    pub const JUSTIFY_CONTENT: Atom = Atom(848);
    pub const ALIGN_ITEMS: Atom = Atom(849);
    pub const ALIGN_SELF: Atom = Atom(850);
    pub const ALIGN_CONTENT: Atom = Atom(851);
    pub const JUSTIFY_ITEMS: Atom = Atom(852);
    pub const JUSTIFY_SELF: Atom = Atom(853);
    pub const ORDER: Atom = Atom(854);
    pub const ROW_GAP: Atom = Atom(855);
    pub const COLUMN_GAP: Atom = Atom(856);
    pub const COLUMN_COUNT: Atom = Atom(857);
    pub const COLUMN_WIDTH: Atom = Atom(858);
    pub const COLUMN_RULE_WIDTH: Atom = Atom(859);
    pub const COLUMN_RULE_STYLE: Atom = Atom(860);
    pub const COLUMN_RULE_COLOR: Atom = Atom(861);
    pub const COLUMN_SPAN: Atom = Atom(862);
    pub const COLUMN_FILL: Atom = Atom(863);
    pub const BREAK_INSIDE: Atom = Atom(864);
    pub const SCROLLBAR_COLOR: Atom = Atom(865);
    pub const SCROLLBAR_GUTTER: Atom = Atom(866);
    pub const OVERFLOW_CLIP_MARGIN: Atom = Atom(867);
    pub const GRID_TEMPLATE_COLUMNS: Atom = Atom(868);
    pub const GRID_TEMPLATE_ROWS: Atom = Atom(869);
    pub const GRID_TEMPLATE_AREAS: Atom = Atom(870);
    pub const GRID_AUTO_COLUMNS: Atom = Atom(871);
    pub const GRID_AUTO_ROWS: Atom = Atom(872);
    pub const GRID_AUTO_FLOW: Atom = Atom(873);
    pub const GRID_ROW_START: Atom = Atom(874);
    pub const GRID_ROW_END: Atom = Atom(875);
    pub const GRID_COLUMN_START: Atom = Atom(876);
    pub const GRID_COLUMN_END: Atom = Atom(877);
    pub const GRID_LANES_DIRECTION: Atom = Atom(878);
    pub const GRID_LANES_PACK: Atom = Atom(879);
    pub const FIT_TOLERANCE: Atom = Atom(880);
    pub const ANIMATION_NAME: Atom = Atom(881);
    pub const ANIMATION_DURATION: Atom = Atom(882);
    pub const ANIMATION_TIMING_FUNCTION: Atom = Atom(883);
    pub const ANIMATION_DELAY: Atom = Atom(884);
    pub const ANIMATION_ITERATION_COUNT: Atom = Atom(885);
    pub const ANIMATION_DIRECTION: Atom = Atom(886);
    pub const ANIMATION_FILL_MODE: Atom = Atom(887);
    pub const ANIMATION_PLAY_STATE: Atom = Atom(888);
    pub const ANIMATION_TIMELINE: Atom = Atom(889);
    pub const ANIMATION_RANGE_START: Atom = Atom(890);
    pub const ANIMATION_RANGE_END: Atom = Atom(891);
    pub const TRANSITION_PROPERTY: Atom = Atom(892);
    pub const TRANSITION_DURATION: Atom = Atom(893);
    pub const TRANSITION_TIMING_FUNCTION: Atom = Atom(894);
    pub const TRANSITION_DELAY: Atom = Atom(895);
    pub const TRANSITION_BEHAVIOR: Atom = Atom(896);
    pub const MARGIN: Atom = Atom(897);
    pub const PADDING: Atom = Atom(898);
    pub const INSET: Atom = Atom(899);
    pub const BORDER_TOP: Atom = Atom(900);
    pub const BORDER_RIGHT: Atom = Atom(901);
    pub const BORDER_BOTTOM: Atom = Atom(902);
    pub const BORDER_LEFT: Atom = Atom(903);
    pub const BORDER_WIDTH: Atom = Atom(904);
    pub const BORDER_STYLE: Atom = Atom(905);
    pub const BORDER_COLOR: Atom = Atom(906);
    pub const BORDER_RADIUS: Atom = Atom(907);
    pub const BACKGROUND_POSITION: Atom = Atom(908);
    pub const FONT_VARIANT: Atom = Atom(909);
    pub const FLEX: Atom = Atom(910);
    pub const FLEX_FLOW: Atom = Atom(911);
    pub const GAP: Atom = Atom(912);
    pub const GRID_TEMPLATE: Atom = Atom(913);
    pub const GRID: Atom = Atom(914);
    pub const GRID_LANES: Atom = Atom(915);
    pub const GRID_ROW: Atom = Atom(916);
    pub const GRID_COLUMN: Atom = Atom(917);
    pub const GRID_AREA: Atom = Atom(918);
    pub const PLACE_CONTENT: Atom = Atom(919);
    pub const PLACE_ITEMS: Atom = Atom(920);
    pub const PLACE_SELF: Atom = Atom(921);
    pub const TEXT_DECORATION: Atom = Atom(922);
    pub const LIST_STYLE: Atom = Atom(923);
    pub const BORDER_SPACING: Atom = Atom(924);
    pub const ALL: Atom = Atom(925);
    pub const WHITE_SPACE: Atom = Atom(926);
    pub const TEXT_WRAP: Atom = Atom(927);
    pub const FONT_SYNTHESIS: Atom = Atom(928);
    pub const LINE_CLAMP: Atom = Atom(929);
    pub const _WEBKIT_LINE_CLAMP: Atom = Atom(930);
    pub const MARGIN_INLINE: Atom = Atom(931);
    pub const MARGIN_BLOCK: Atom = Atom(932);
    pub const PADDING_INLINE: Atom = Atom(933);
    pub const PADDING_BLOCK: Atom = Atom(934);
    pub const INSET_INLINE: Atom = Atom(935);
    pub const INSET_BLOCK: Atom = Atom(936);
    pub const BORDER_INLINE: Atom = Atom(937);
    pub const BORDER_BLOCK: Atom = Atom(938);
    pub const BORDER_INLINE_WIDTH: Atom = Atom(939);
    pub const BORDER_BLOCK_WIDTH: Atom = Atom(940);
    pub const BORDER_INLINE_STYLE: Atom = Atom(941);
    pub const BORDER_BLOCK_STYLE: Atom = Atom(942);
    pub const BORDER_INLINE_COLOR: Atom = Atom(943);
    pub const BORDER_BLOCK_COLOR: Atom = Atom(944);
    pub const BORDER_IMAGE: Atom = Atom(945);
    pub const OUTLINE: Atom = Atom(946);
    pub const ANIMATION: Atom = Atom(947);
    pub const ANIMATION_RANGE: Atom = Atom(948);
    pub const TRANSITION: Atom = Atom(949);
    pub const CONTAINER: Atom = Atom(950);
    pub const COLUMNS: Atom = Atom(951);
    pub const COLUMN_RULE: Atom = Atom(952);
    pub const CONTAIN_INTRINSIC_SIZE: Atom = Atom(953);
    pub const WORD_WRAP: Atom = Atom(954);
    pub const GRID_GAP: Atom = Atom(955);
    pub const GRID_ROW_GAP: Atom = Atom(956);
    pub const GRID_COLUMN_GAP: Atom = Atom(957);
    pub const INLINE_SIZE: Atom = Atom(958);
    pub const BLOCK_SIZE: Atom = Atom(959);
    pub const MIN_INLINE_SIZE: Atom = Atom(960);
    pub const MIN_BLOCK_SIZE: Atom = Atom(961);
    pub const MAX_INLINE_SIZE: Atom = Atom(962);
    pub const MAX_BLOCK_SIZE: Atom = Atom(963);
    pub const MARGIN_INLINE_START: Atom = Atom(964);
    pub const MARGIN_INLINE_END: Atom = Atom(965);
    pub const MARGIN_BLOCK_START: Atom = Atom(966);
    pub const MARGIN_BLOCK_END: Atom = Atom(967);
    pub const PADDING_INLINE_START: Atom = Atom(968);
    pub const PADDING_INLINE_END: Atom = Atom(969);
    pub const PADDING_BLOCK_START: Atom = Atom(970);
    pub const PADDING_BLOCK_END: Atom = Atom(971);
    pub const INSET_INLINE_START: Atom = Atom(972);
    pub const INSET_INLINE_END: Atom = Atom(973);
    pub const INSET_BLOCK_START: Atom = Atom(974);
    pub const INSET_BLOCK_END: Atom = Atom(975);
    pub const BORDER_INLINE_START: Atom = Atom(976);
    pub const BORDER_INLINE_END: Atom = Atom(977);
    pub const BORDER_BLOCK_START: Atom = Atom(978);
    pub const BORDER_BLOCK_END: Atom = Atom(979);
    pub const BORDER_INLINE_START_WIDTH: Atom = Atom(980);
    pub const BORDER_INLINE_END_WIDTH: Atom = Atom(981);
    pub const BORDER_BLOCK_START_WIDTH: Atom = Atom(982);
    pub const BORDER_BLOCK_END_WIDTH: Atom = Atom(983);
    pub const BORDER_INLINE_START_STYLE: Atom = Atom(984);
    pub const BORDER_INLINE_END_STYLE: Atom = Atom(985);
    pub const BORDER_BLOCK_START_STYLE: Atom = Atom(986);
    pub const BORDER_BLOCK_END_STYLE: Atom = Atom(987);
    pub const BORDER_INLINE_START_COLOR: Atom = Atom(988);
    pub const BORDER_INLINE_END_COLOR: Atom = Atom(989);
    pub const BORDER_BLOCK_START_COLOR: Atom = Atom(990);
    pub const BORDER_BLOCK_END_COLOR: Atom = Atom(991);
    pub const BORDER_START_START_RADIUS: Atom = Atom(992);
    pub const BORDER_START_END_RADIUS: Atom = Atom(993);
    pub const BORDER_END_END_RADIUS: Atom = Atom(994);
    pub const BORDER_END_START_RADIUS: Atom = Atom(995);
    pub const OVERFLOW_INLINE: Atom = Atom(996);
    pub const OVERFLOW_BLOCK: Atom = Atom(997);
    pub const PAGE_BREAK_INSIDE: Atom = Atom(998);
    pub const _WEBKIT_COLUMN_BREAK_INSIDE: Atom = Atom(999);
    pub const _WEBKIT_COLUMNS: Atom = Atom(1000);
    pub const _MOZ_COLUMNS: Atom = Atom(1001);
    pub const _WEBKIT_COLUMN_COUNT: Atom = Atom(1002);
    pub const _MOZ_COLUMN_COUNT: Atom = Atom(1003);
    pub const _WEBKIT_COLUMN_WIDTH: Atom = Atom(1004);
    pub const _MOZ_COLUMN_WIDTH: Atom = Atom(1005);
    pub const _WEBKIT_COLUMN_GAP: Atom = Atom(1006);
    pub const _MOZ_COLUMN_GAP: Atom = Atom(1007);
    pub const _WEBKIT_COLUMN_RULE: Atom = Atom(1008);
    pub const _MOZ_COLUMN_RULE: Atom = Atom(1009);
    pub const _WEBKIT_COLUMN_RULE_WIDTH: Atom = Atom(1010);
    pub const _MOZ_COLUMN_RULE_WIDTH: Atom = Atom(1011);
    pub const _WEBKIT_COLUMN_RULE_STYLE: Atom = Atom(1012);
    pub const _MOZ_COLUMN_RULE_STYLE: Atom = Atom(1013);
    pub const _WEBKIT_COLUMN_RULE_COLOR: Atom = Atom(1014);
    pub const _MOZ_COLUMN_RULE_COLOR: Atom = Atom(1015);
    pub const _WEBKIT_COLUMN_SPAN: Atom = Atom(1016);
    pub const _MOZ_COLUMN_SPAN: Atom = Atom(1017);
    pub const _WEBKIT_COLUMN_FILL: Atom = Atom(1018);
    pub const _MOZ_COLUMN_FILL: Atom = Atom(1019);
    pub const _WEBKIT_BOX_SIZING: Atom = Atom(1020);
    pub const _WEBKIT_BORDER_RADIUS: Atom = Atom(1021);
    pub const _WEBKIT_BORDER_TOP_LEFT_RADIUS: Atom = Atom(1022);
    pub const _WEBKIT_BORDER_TOP_RIGHT_RADIUS: Atom = Atom(1023);
    pub const _WEBKIT_BORDER_BOTTOM_RIGHT_RADIUS: Atom = Atom(1024);
    pub const _WEBKIT_BORDER_BOTTOM_LEFT_RADIUS: Atom = Atom(1025);
    pub const _WEBKIT_FLEX: Atom = Atom(1026);
    pub const _WEBKIT_FLEX_DIRECTION: Atom = Atom(1027);
    pub const _WEBKIT_FLEX_WRAP: Atom = Atom(1028);
    pub const _WEBKIT_FLEX_FLOW: Atom = Atom(1029);
    pub const _WEBKIT_FLEX_GROW: Atom = Atom(1030);
    pub const _WEBKIT_FLEX_SHRINK: Atom = Atom(1031);
    pub const _WEBKIT_FLEX_BASIS: Atom = Atom(1032);
    pub const _WEBKIT_JUSTIFY_CONTENT: Atom = Atom(1033);
    pub const _WEBKIT_ALIGN_ITEMS: Atom = Atom(1034);
    pub const _WEBKIT_ALIGN_SELF: Atom = Atom(1035);
    pub const _WEBKIT_ALIGN_CONTENT: Atom = Atom(1036);
    pub const _WEBKIT_ORDER: Atom = Atom(1037);
    pub const _WEBKIT_OPACITY: Atom = Atom(1038);
    pub const _WEBKIT_BACKGROUND_SIZE: Atom = Atom(1039);
    pub const _WEBKIT_BACKGROUND_ORIGIN: Atom = Atom(1040);
    pub const _WEBKIT_BACKGROUND_CLIP: Atom = Atom(1041);
    pub const _WEBKIT_MASK: Atom = Atom(1042);
    pub const _WEBKIT_MASK_IMAGE: Atom = Atom(1043);
    pub const _WEBKIT_MASK_POSITION: Atom = Atom(1044);
    pub const _WEBKIT_MASK_SIZE: Atom = Atom(1045);
    pub const _WEBKIT_MASK_REPEAT: Atom = Atom(1046);
    pub const _WEBKIT_MASK_ORIGIN: Atom = Atom(1047);
    pub const _WEBKIT_MASK_CLIP: Atom = Atom(1048);
    pub const _WEBKIT_MASK_COMPOSITE: Atom = Atom(1049);
    pub const _WEBKIT_CLIP_PATH: Atom = Atom(1050);
    pub const _WEBKIT_BOX_SHADOW: Atom = Atom(1051);
    pub const _WEBKIT_USER_SELECT: Atom = Atom(1052);
    pub const _WEBKIT_APPEARANCE: Atom = Atom(1053);
    pub const _WEBKIT_ANIMATION: Atom = Atom(1054);
    pub const _WEBKIT_ANIMATION_NAME: Atom = Atom(1055);
    pub const _WEBKIT_ANIMATION_DURATION: Atom = Atom(1056);
    pub const _WEBKIT_ANIMATION_TIMING_FUNCTION: Atom = Atom(1057);
    pub const _WEBKIT_ANIMATION_DELAY: Atom = Atom(1058);
    pub const _WEBKIT_ANIMATION_ITERATION_COUNT: Atom = Atom(1059);
    pub const _WEBKIT_ANIMATION_DIRECTION: Atom = Atom(1060);
    pub const _WEBKIT_ANIMATION_FILL_MODE: Atom = Atom(1061);
    pub const _WEBKIT_ANIMATION_PLAY_STATE: Atom = Atom(1062);
    pub const _WEBKIT_TRANSITION: Atom = Atom(1063);
    pub const _WEBKIT_TRANSITION_PROPERTY: Atom = Atom(1064);
    pub const _WEBKIT_TRANSITION_DURATION: Atom = Atom(1065);
    pub const _WEBKIT_TRANSITION_TIMING_FUNCTION: Atom = Atom(1066);
    pub const _WEBKIT_TRANSITION_DELAY: Atom = Atom(1067);
    pub const _WEBKIT_TRANSFORM: Atom = Atom(1068);
    pub const _WEBKIT_TRANSFORM_ORIGIN: Atom = Atom(1069);
    pub const _WEBKIT_TRANSFORM_STYLE: Atom = Atom(1070);
    pub const _WEBKIT_PERSPECTIVE: Atom = Atom(1071);
    pub const _WEBKIT_PERSPECTIVE_ORIGIN: Atom = Atom(1072);
    pub const _WEBKIT_BACKFACE_VISIBILITY: Atom = Atom(1073);
    pub const _WEBKIT_FILTER: Atom = Atom(1074);
    pub const _WEBKIT_WRITING_MODE: Atom = Atom(1075);
    pub const _WEBKIT_TEXT_ORIENTATION: Atom = Atom(1076);
    pub const _MOZ_BOX_SIZING: Atom = Atom(1077);
    pub const _MOZ_BORDER_RADIUS: Atom = Atom(1078);
    pub const _MOZ_OPACITY: Atom = Atom(1079);
    pub const _MOZ_BOX_SHADOW: Atom = Atom(1080);
    pub const _MOZ_USER_SELECT: Atom = Atom(1081);
    pub const _MOZ_APPEARANCE: Atom = Atom(1082);
    pub const _APPLE_SYSTEM: Atom = Atom(1083);
    pub const _INFINITY: Atom = Atom(1084);
    pub const _MOZ_ANY: Atom = Atom(1085);
    pub const _MOZ_ANY_LINK: Atom = Atom(1086);
    pub const _MOZ_CENTER: Atom = Atom(1087);
    pub const _MOZ_CRISP_EDGES: Atom = Atom(1088);
    pub const _MOZ_FIT_CONTENT: Atom = Atom(1089);
    pub const _MOZ_KEYFRAMES: Atom = Atom(1090);
    pub const _MOZ_MAX_CONTENT: Atom = Atom(1091);
    pub const _MOZ_MIN_CONTENT: Atom = Atom(1092);
    pub const _MOZ_PRE_WRAP: Atom = Atom(1093);
    pub const _MOZ_READ_ONLY: Atom = Atom(1094);
    pub const _MOZ_READ_WRITE: Atom = Atom(1095);
    pub const _WEBKIT_ANY: Atom = Atom(1096);
    pub const _WEBKIT_ANY_LINK: Atom = Atom(1097);
    pub const _WEBKIT_AUTOFILL: Atom = Atom(1098);
    pub const _WEBKIT_BASELINE_MIDDLE: Atom = Atom(1099);
    pub const _WEBKIT_BOX: Atom = Atom(1100);
    pub const _WEBKIT_CALC: Atom = Atom(1101);
    pub const _WEBKIT_CENTER: Atom = Atom(1102);
    pub const _WEBKIT_DEVICE_PIXEL_RATIO: Atom = Atom(1103);
    pub const _WEBKIT_FIT_CONTENT: Atom = Atom(1104);
    pub const _WEBKIT_INLINE_BOX: Atom = Atom(1105);
    pub const _WEBKIT_INLINE_FLEX: Atom = Atom(1106);
    pub const _WEBKIT_KEYFRAMES: Atom = Atom(1107);
    pub const _WEBKIT_LEFT: Atom = Atom(1108);
    pub const _WEBKIT_LEGACY: Atom = Atom(1109);
    pub const _WEBKIT_MAX_CONTENT: Atom = Atom(1110);
    pub const _WEBKIT_MIN_CONTENT: Atom = Atom(1111);
    pub const _WEBKIT_RIGHT: Atom = Atom(1112);
    pub const _WEBKIT_STICKY: Atom = Atom(1113);
    pub const _WEBKIT_XXX_LARGE: Atom = Atom(1114);
    pub const A98_RGB: Atom = Atom(1115);
    pub const ABS: Atom = Atom(1116);
    pub const ABSOLUTE: Atom = Atom(1117);
    pub const ACOS: Atom = Atom(1118);
    pub const ACTIVE: Atom = Atom(1119);
    pub const ACTIVE_VIEW_TRANSITION: Atom = Atom(1120);
    pub const ADD: Atom = Atom(1121);
    pub const AFTER: Atom = Atom(1122);
    pub const ALL_PETITE_CAPS: Atom = Atom(1123);
    pub const ALL_SMALL_CAPS: Atom = Atom(1124);
    pub const ALLOW_DISCRETE: Atom = Atom(1125);
    pub const ALPHA: Atom = Atom(1126);
    pub const ALPHABETIC: Atom = Atom(1127);
    pub const ALTERNATE: Atom = Atom(1128);
    pub const ALTERNATE_REVERSE: Atom = Atom(1129);
    pub const AND: Atom = Atom(1130);
    pub const ANY_HOVER: Atom = Atom(1131);
    pub const ANY_LINK: Atom = Atom(1132);
    pub const ANY_POINTER: Atom = Atom(1133);
    pub const ANYWHERE: Atom = Atom(1134);
    pub const ASIN: Atom = Atom(1135);
    pub const ATAN: Atom = Atom(1136);
    pub const ATAN2: Atom = Atom(1137);
    pub const ATTR: Atom = Atom(1138);
    pub const AUTO: Atom = Atom(1139);
    pub const AUTO_FILL: Atom = Atom(1140);
    pub const AUTO_FIT: Atom = Atom(1141);
    pub const AUTO_FLOW: Atom = Atom(1142);
    pub const AUTOFILL: Atom = Atom(1143);
    pub const AVOID: Atom = Atom(1144);
    pub const AVOID_COLUMN: Atom = Atom(1145);
    pub const AVOID_PAGE: Atom = Atom(1146);
    pub const BACKDROP: Atom = Atom(1147);
    pub const BACKWARDS: Atom = Atom(1148);
    pub const BALANCE: Atom = Atom(1149);
    pub const BALANCE_ALL: Atom = Atom(1150);
    pub const BASE_SELECT: Atom = Atom(1151);
    pub const BASELINE: Atom = Atom(1152);
    pub const BEFORE: Atom = Atom(1153);
    pub const BEVEL: Atom = Atom(1154);
    pub const BLANK: Atom = Atom(1155);
    pub const BLINKMACSYSTEMFONT: Atom = Atom(1156);
    pub const BLOCK: Atom = Atom(1157);
    pub const BLOCK_AXIS: Atom = Atom(1158);
    pub const BOLD: Atom = Atom(1159);
    pub const BOLDER: Atom = Atom(1160);
    pub const BORDER_BOX: Atom = Atom(1161);
    pub const BOTH: Atom = Atom(1162);
    pub const BOTH_EDGES: Atom = Atom(1163);
    pub const BREAK_ALL: Atom = Atom(1164);
    pub const BREAK_SPACES: Atom = Atom(1165);
    pub const BREAK_WORD: Atom = Atom(1166);
    pub const BROWSER: Atom = Atom(1167);
    pub const BUFFERING: Atom = Atom(1168);
    pub const BUTT: Atom = Atom(1169);
    pub const C: Atom = Atom(1170);
    pub const CALC: Atom = Atom(1171);
    pub const CAP: Atom = Atom(1172);
    pub const CAPITALIZE: Atom = Atom(1173);
    pub const CENTRAL: Atom = Atom(1174);
    pub const CH: Atom = Atom(1175);
    pub const CHECKBOX: Atom = Atom(1176);
    pub const CHECKMARK: Atom = Atom(1177);
    pub const CJK_DECIMAL: Atom = Atom(1178);
    pub const CLAMP: Atom = Atom(1179);
    pub const CLOSE_QUOTE: Atom = Atom(1180);
    pub const CM: Atom = Atom(1181);
    pub const COL_RESIZE: Atom = Atom(1182);
    pub const COLLAPSE: Atom = Atom(1183);
    pub const COLOR_BURN: Atom = Atom(1184);
    pub const COLOR_DODGE: Atom = Atom(1185);
    pub const COLOR_GAMUT: Atom = Atom(1186);
    pub const COLOR_INDEX: Atom = Atom(1187);
    pub const COLOR_MIX: Atom = Atom(1188);
    pub const COLUMN: Atom = Atom(1189);
    pub const COLUMN_REVERSE: Atom = Atom(1190);
    pub const COMMON_LIGATURES: Atom = Atom(1191);
    pub const CONDENSED: Atom = Atom(1192);
    pub const CONTENT_BOX: Atom = Atom(1193);
    pub const CONTENTS: Atom = Atom(1194);
    pub const CONTEXTUAL: Atom = Atom(1195);
    pub const COS: Atom = Atom(1196);
    pub const COUNTER: Atom = Atom(1197);
    pub const COUNTERS: Atom = Atom(1198);
    pub const COVER: Atom = Atom(1199);
    pub const CQB: Atom = Atom(1200);
    pub const CQH: Atom = Atom(1201);
    pub const CQI: Atom = Atom(1202);
    pub const CQMAX: Atom = Atom(1203);
    pub const CQMIN: Atom = Atom(1204);
    pub const CQW: Atom = Atom(1205);
    pub const CRISP_EDGES: Atom = Atom(1206);
    pub const CROSSHAIR: Atom = Atom(1207);
    pub const CUBIC_BEZIER: Atom = Atom(1208);
    pub const CUE: Atom = Atom(1209);
    pub const CURRENT: Atom = Atom(1210);
    pub const CURSIVE: Atom = Atom(1211);
    pub const DARK: Atom = Atom(1212);
    pub const DARKEN: Atom = Atom(1213);
    pub const DASHED: Atom = Atom(1214);
    pub const DECIMAL: Atom = Atom(1215);
    pub const DECIMAL_LEADING_ZERO: Atom = Atom(1216);
    pub const DECREASING: Atom = Atom(1217);
    pub const DEFINED: Atom = Atom(1218);
    pub const DEG: Atom = Atom(1219);
    pub const DENSE: Atom = Atom(1220);
    pub const DETAILS_CONTENT: Atom = Atom(1221);
    pub const DEVICE_ASPECT_RATIO: Atom = Atom(1222);
    pub const DEVICE_HEIGHT: Atom = Atom(1223);
    pub const DEVICE_WIDTH: Atom = Atom(1224);
    pub const DIAGONAL_FRACTIONS: Atom = Atom(1225);
    pub const DIFFERENCE: Atom = Atom(1226);
    pub const DISC: Atom = Atom(1227);
    pub const DISCARD: Atom = Atom(1228);
    pub const DISCLOSURE_CLOSED: Atom = Atom(1229);
    pub const DISCLOSURE_OPEN: Atom = Atom(1230);
    pub const DISCRETIONARY_LIGATURES: Atom = Atom(1231);
    pub const DISPLAY_MODE: Atom = Atom(1232);
    pub const DISPLAY_P3: Atom = Atom(1233);
    pub const DISTRIBUTE: Atom = Atom(1234);
    pub const DOTTED: Atom = Atom(1235);
    pub const DOUBLE: Atom = Atom(1236);
    pub const DOWN: Atom = Atom(1237);
    pub const DPCM: Atom = Atom(1238);
    pub const DPI: Atom = Atom(1239);
    pub const DPPX: Atom = Atom(1240);
    pub const DVB: Atom = Atom(1241);
    pub const DVH: Atom = Atom(1242);
    pub const DVI: Atom = Atom(1243);
    pub const DVMAX: Atom = Atom(1244);
    pub const DVMIN: Atom = Atom(1245);
    pub const DVW: Atom = Atom(1246);
    pub const DYNAMIC_RANGE: Atom = Atom(1247);
    pub const E: Atom = Atom(1248);
    pub const EASE: Atom = Atom(1249);
    pub const EASE_IN: Atom = Atom(1250);
    pub const EASE_IN_OUT: Atom = Atom(1251);
    pub const EASE_OUT: Atom = Atom(1252);
    pub const ELLIPSIS: Atom = Atom(1253);
    pub const EMOJI: Atom = Atom(1254);
    pub const EMPTY: Atom = Atom(1255);
    pub const ENABLED: Atom = Atom(1256);
    pub const ENTRY: Atom = Atom(1257);
    pub const ENTRY_CROSSING: Atom = Atom(1258);
    pub const ENV: Atom = Atom(1259);
    pub const EVENODD: Atom = Atom(1260);
    pub const EW_RESIZE: Atom = Atom(1261);
    pub const EX: Atom = Atom(1262);
    pub const EXCLUDE: Atom = Atom(1263);
    pub const EXCLUSION: Atom = Atom(1264);
    pub const EXIT: Atom = Atom(1265);
    pub const EXIT_CROSSING: Atom = Atom(1266);
    pub const EXP: Atom = Atom(1267);
    pub const EXPANDED: Atom = Atom(1268);
    pub const EXTRA_CONDENSED: Atom = Atom(1269);
    pub const EXTRA_EXPANDED: Atom = Atom(1270);
    pub const FALSE: Atom = Atom(1271);
    pub const FANGSONG: Atom = Atom(1272);
    pub const FANTASY: Atom = Atom(1273);
    pub const FAST: Atom = Atom(1274);
    pub const FILE_SELECTOR_BUTTON: Atom = Atom(1275);
    pub const FILL_BOX: Atom = Atom(1276);
    pub const FILL_REVERSE: Atom = Atom(1277);
    pub const FINE: Atom = Atom(1278);
    pub const FIRST: Atom = Atom(1279);
    pub const FIRST_CHILD: Atom = Atom(1280);
    pub const FIRST_LETTER: Atom = Atom(1281);
    pub const FIRST_LINE: Atom = Atom(1282);
    pub const FIRST_OF_TYPE: Atom = Atom(1283);
    pub const FIT_CONTENT: Atom = Atom(1284);
    pub const FIXED: Atom = Atom(1285);
    pub const FLAT: Atom = Atom(1286);
    pub const FLEX_END: Atom = Atom(1287);
    pub const FLEX_START: Atom = Atom(1288);
    pub const FLOW: Atom = Atom(1289);
    pub const FLOW_END: Atom = Atom(1290);
    pub const FLOW_ROOT: Atom = Atom(1291);
    pub const FLOW_START: Atom = Atom(1292);
    pub const FOCUS: Atom = Atom(1293);
    pub const FOCUS_VISIBLE: Atom = Atom(1294);
    pub const FOCUS_WITHIN: Atom = Atom(1295);
    pub const FONT_FACE: Atom = Atom(1296);
    pub const FORCED_COLORS: Atom = Atom(1297);
    pub const FORWARDS: Atom = Atom(1298);
    pub const FR: Atom = Atom(1299);
    pub const FROM_FONT: Atom = Atom(1300);
    pub const FULLSCREEN: Atom = Atom(1301);
    pub const FUTURE: Atom = Atom(1302);
    pub const GRAB: Atom = Atom(1303);
    pub const GRABBING: Atom = Atom(1304);
    pub const GRAD: Atom = Atom(1305);
    pub const GRAMMAR_ERROR: Atom = Atom(1306);
    pub const GROOVE: Atom = Atom(1307);
    pub const H: Atom = Atom(1308);
    pub const HANGING: Atom = Atom(1309);
    pub const HARD_LIGHT: Atom = Atom(1310);
    pub const HAS: Atom = Atom(1311);
    pub const HELP: Atom = Atom(1312);
    pub const HIDE: Atom = Atom(1313);
    pub const HIGH_QUALITY: Atom = Atom(1314);
    pub const HIGHLIGHT: Atom = Atom(1315);
    pub const HIRAGANA: Atom = Atom(1316);
    pub const HIRAGANA_IROHA: Atom = Atom(1317);
    pub const HISTORICAL_LIGATURES: Atom = Atom(1318);
    pub const HORIZONTAL: Atom = Atom(1319);
    pub const HORIZONTAL_TB: Atom = Atom(1320);
    pub const HOST: Atom = Atom(1321);
    pub const HOST_CONTEXT: Atom = Atom(1322);
    pub const HOVER: Atom = Atom(1323);
    pub const HSL: Atom = Atom(1324);
    pub const HSLA: Atom = Atom(1325);
    pub const HUE: Atom = Atom(1326);
    pub const HWB: Atom = Atom(1327);
    pub const HYPOT: Atom = Atom(1328);
    pub const IC: Atom = Atom(1329);
    pub const ICON: Atom = Atom(1330);
    pub const IDEOGRAPHIC: Atom = Atom(1331);
    pub const IMPORT: Atom = Atom(1332);
    pub const IN_RANGE: Atom = Atom(1333);
    pub const INCREASING: Atom = Atom(1334);
    pub const INDETERMINATE: Atom = Atom(1335);
    pub const INFINITE: Atom = Atom(1336);
    pub const INFINITY: Atom = Atom(1337);
    pub const INHERIT: Atom = Atom(1338);
    pub const INHERITS: Atom = Atom(1339);
    pub const INITIAL: Atom = Atom(1340);
    pub const INITIAL_VALUE: Atom = Atom(1341);
    pub const INLINE: Atom = Atom(1342);
    pub const INLINE_AXIS: Atom = Atom(1343);
    pub const INLINE_BLOCK: Atom = Atom(1344);
    pub const INLINE_END: Atom = Atom(1345);
    pub const INLINE_FLEX: Atom = Atom(1346);
    pub const INLINE_GRID: Atom = Atom(1347);
    pub const INLINE_GRID_LANES: Atom = Atom(1348);
    pub const INLINE_START: Atom = Atom(1349);
    pub const INLINE_TABLE: Atom = Atom(1350);
    pub const INSIDE: Atom = Atom(1351);
    pub const INTER_CHARACTER: Atom = Atom(1352);
    pub const INTER_WORD: Atom = Atom(1353);
    pub const INTERSECT: Atom = Atom(1354);
    pub const INVALID: Atom = Atom(1355);
    pub const INVERT: Atom = Atom(1356);
    pub const INVERTED_COLORS: Atom = Atom(1357);
    pub const ISOLATE: Atom = Atom(1358);
    pub const ITALIC: Atom = Atom(1359);
    pub const JUMP_BOTH: Atom = Atom(1360);
    pub const JUMP_END: Atom = Atom(1361);
    pub const JUMP_NONE: Atom = Atom(1362);
    pub const JUMP_START: Atom = Atom(1363);
    pub const JUSTIFY: Atom = Atom(1364);
    pub const KATAKANA: Atom = Atom(1365);
    pub const KATAKANA_IROHA: Atom = Atom(1366);
    pub const KEEP_ALL: Atom = Atom(1367);
    pub const KEYFRAMES: Atom = Atom(1368);
    pub const L: Atom = Atom(1369);
    pub const LAB: Atom = Atom(1370);
    pub const LANDSCAPE: Atom = Atom(1371);
    pub const LARGE: Atom = Atom(1372);
    pub const LARGER: Atom = Atom(1373);
    pub const LAST: Atom = Atom(1374);
    pub const LAST_CHILD: Atom = Atom(1375);
    pub const LAST_OF_TYPE: Atom = Atom(1376);
    pub const LAYER: Atom = Atom(1377);
    pub const LAYOUT: Atom = Atom(1378);
    pub const LCH: Atom = Atom(1379);
    pub const LEGACY: Atom = Atom(1380);
    pub const LH: Atom = Atom(1381);
    pub const LIGHT: Atom = Atom(1382);
    pub const LIGHT_DARK: Atom = Atom(1383);
    pub const LIGHTEN: Atom = Atom(1384);
    pub const LIGHTER: Atom = Atom(1385);
    pub const LINE_THROUGH: Atom = Atom(1386);
    pub const LINEAR: Atom = Atom(1387);
    pub const LINING_NUMS: Atom = Atom(1388);
    pub const LIST_ITEM: Atom = Atom(1389);
    pub const LISTBOX: Atom = Atom(1390);
    pub const LOCAL: Atom = Atom(1391);
    pub const LOCAL_LINK: Atom = Atom(1392);
    pub const LOG: Atom = Atom(1393);
    pub const LONGER: Atom = Atom(1394);
    pub const LOOSE: Atom = Atom(1395);
    pub const LOWER_ALPHA: Atom = Atom(1396);
    pub const LOWER_GREEK: Atom = Atom(1397);
    pub const LOWER_LATIN: Atom = Atom(1398);
    pub const LOWER_ROMAN: Atom = Atom(1399);
    pub const LOWERCASE: Atom = Atom(1400);
    pub const LR: Atom = Atom(1401);
    pub const LR_TB: Atom = Atom(1402);
    pub const LTR: Atom = Atom(1403);
    pub const LUMINANCE: Atom = Atom(1404);
    pub const LUMINOSITY: Atom = Atom(1405);
    pub const LVB: Atom = Atom(1406);
    pub const LVH: Atom = Atom(1407);
    pub const LVI: Atom = Atom(1408);
    pub const LVMAX: Atom = Atom(1409);
    pub const LVMIN: Atom = Atom(1410);
    pub const LVW: Atom = Atom(1411);
    pub const MANUAL: Atom = Atom(1412);
    pub const MATCH_PARENT: Atom = Atom(1413);
    pub const MATCH_SOURCE: Atom = Atom(1414);
    pub const MATCHES: Atom = Atom(1415);
    pub const MATHEMATICAL: Atom = Atom(1416);
    pub const MAX_CONTENT: Atom = Atom(1417);
    pub const MEDIUM: Atom = Atom(1418);
    pub const MENULIST: Atom = Atom(1419);
    pub const MENULIST_BUTTON: Atom = Atom(1420);
    pub const MESSAGE_BOX: Atom = Atom(1421);
    pub const MIDDLE: Atom = Atom(1422);
    pub const MIN_CONTENT: Atom = Atom(1423);
    pub const MINMAX: Atom = Atom(1424);
    pub const MITER: Atom = Atom(1425);
    pub const MIXED: Atom = Atom(1426);
    pub const MM: Atom = Atom(1427);
    pub const MOD: Atom = Atom(1428);
    pub const MODAL: Atom = Atom(1429);
    pub const MONOCHROME: Atom = Atom(1430);
    pub const MONOSPACE: Atom = Atom(1431);
    pub const MOVE: Atom = Atom(1432);
    pub const MULTIPLY: Atom = Atom(1433);
    pub const NAMESPACE: Atom = Atom(1434);
    pub const NAN: Atom = Atom(1435);
    pub const NEAREST: Atom = Atom(1436);
    pub const NO_CLIP: Atom = Atom(1437);
    pub const NO_CLOSE_QUOTE: Atom = Atom(1438);
    pub const NO_COMMON_LIGATURES: Atom = Atom(1439);
    pub const NO_CONTEXTUAL: Atom = Atom(1440);
    pub const NO_DISCRETIONARY_LIGATURES: Atom = Atom(1441);
    pub const NO_ELLIPSIS: Atom = Atom(1442);
    pub const NO_HISTORICAL_LIGATURES: Atom = Atom(1443);
    pub const NO_OPEN_QUOTE: Atom = Atom(1444);
    pub const NO_PREFERENCE: Atom = Atom(1445);
    pub const NO_REPEAT: Atom = Atom(1446);
    pub const NONZERO: Atom = Atom(1447);
    pub const NORMAL: Atom = Atom(1448);
    pub const NOT: Atom = Atom(1449);
    pub const NOT_ALLOWED: Atom = Atom(1450);
    pub const NS_RESIZE: Atom = Atom(1451);
    pub const NTH_CHILD: Atom = Atom(1452);
    pub const NTH_LAST_CHILD: Atom = Atom(1453);
    pub const NTH_LAST_OF_TYPE: Atom = Atom(1454);
    pub const NTH_OF_TYPE: Atom = Atom(1455);
    pub const OBLIQUE: Atom = Atom(1456);
    pub const OFF: Atom = Atom(1457);
    pub const OKLAB: Atom = Atom(1458);
    pub const OKLCH: Atom = Atom(1459);
    pub const OLDSTYLE_NUMS: Atom = Atom(1460);
    pub const ON: Atom = Atom(1461);
    pub const ONLY: Atom = Atom(1462);
    pub const ONLY_CHILD: Atom = Atom(1463);
    pub const ONLY_OF_TYPE: Atom = Atom(1464);
    pub const OPEN_QUOTE: Atom = Atom(1465);
    pub const OPTIONAL: Atom = Atom(1466);
    pub const OR: Atom = Atom(1467);
    pub const ORDINAL: Atom = Atom(1468);
    pub const ORIENTATION: Atom = Atom(1469);
    pub const OUT_OF_RANGE: Atom = Atom(1470);
    pub const OUTSET: Atom = Atom(1471);
    pub const OUTSIDE: Atom = Atom(1472);
    pub const OVERLAY: Atom = Atom(1473);
    pub const OVERLINE: Atom = Atom(1474);
    pub const PADDING_BOX: Atom = Atom(1475);
    pub const PAINT: Atom = Atom(1476);
    pub const PAINTED: Atom = Atom(1477);
    pub const PART: Atom = Atom(1478);
    pub const PAST: Atom = Atom(1479);
    pub const PAUSED: Atom = Atom(1480);
    pub const PC: Atom = Atom(1481);
    pub const PETITE_CAPS: Atom = Atom(1482);
    pub const PI: Atom = Atom(1483);
    pub const PICKER_ICON: Atom = Atom(1484);
    pub const PICTURE_IN_PICTURE: Atom = Atom(1485);
    pub const PIXELATED: Atom = Atom(1486);
    pub const PLACEHOLDER_SHOWN: Atom = Atom(1487);
    pub const PLAYING: Atom = Atom(1488);
    pub const PLUS_LIGHTER: Atom = Atom(1489);
    pub const POINTER: Atom = Atom(1490);
    pub const POPOVER_OPEN: Atom = Atom(1491);
    pub const PORTRAIT: Atom = Atom(1492);
    pub const POW: Atom = Atom(1493);
    pub const PRE_LINE: Atom = Atom(1494);
    pub const PRE_WRAP: Atom = Atom(1495);
    pub const PREFERS_COLOR_SCHEME: Atom = Atom(1496);
    pub const PREFERS_CONTRAST: Atom = Atom(1497);
    pub const PREFERS_REDUCED_DATA: Atom = Atom(1498);
    pub const PREFERS_REDUCED_MOTION: Atom = Atom(1499);
    pub const PREFERS_REDUCED_TRANSPARENCY: Atom = Atom(1500);
    pub const PRESERVE: Atom = Atom(1501);
    pub const PRESERVE_3D: Atom = Atom(1502);
    pub const PRESERVE_BREAKS: Atom = Atom(1503);
    pub const PRESERVE_SPACES: Atom = Atom(1504);
    pub const PRETTY: Atom = Atom(1505);
    pub const PROGRESS_BAR: Atom = Atom(1506);
    pub const PROGRESSIVE: Atom = Atom(1507);
    pub const PROPHOTO_RGB: Atom = Atom(1508);
    pub const PROPORTIONAL_NUMS: Atom = Atom(1509);
    pub const PT: Atom = Atom(1510);
    pub const PX: Atom = Atom(1511);
    pub const RAD: Atom = Atom(1512);
    pub const RADIO: Atom = Atom(1513);
    pub const RCAP: Atom = Atom(1514);
    pub const RCH: Atom = Atom(1515);
    pub const READ_ONLY: Atom = Atom(1516);
    pub const READ_WRITE: Atom = Atom(1517);
    pub const REC2020: Atom = Atom(1518);
    pub const REDUCE: Atom = Atom(1519);
    pub const RELATIVE: Atom = Atom(1520);
    pub const REM: Atom = Atom(1521);
    pub const REPEAT: Atom = Atom(1522);
    pub const REPEAT_X: Atom = Atom(1523);
    pub const REPEAT_Y: Atom = Atom(1524);
    pub const RESET: Atom = Atom(1525);
    pub const RESOLUTION: Atom = Atom(1526);
    pub const REVERSE: Atom = Atom(1527);
    pub const REVERT: Atom = Atom(1528);
    pub const REVERT_LAYER: Atom = Atom(1529);
    pub const REX: Atom = Atom(1530);
    pub const RGB: Atom = Atom(1531);
    pub const RGBA: Atom = Atom(1532);
    pub const RIC: Atom = Atom(1533);
    pub const RIDGE: Atom = Atom(1534);
    pub const RL: Atom = Atom(1535);
    pub const RL_TB: Atom = Atom(1536);
    pub const RLH: Atom = Atom(1537);
    pub const ROOT: Atom = Atom(1538);
    pub const ROUND: Atom = Atom(1539);
    pub const ROW: Atom = Atom(1540);
    pub const ROW_RESIZE: Atom = Atom(1541);
    pub const ROW_REVERSE: Atom = Atom(1542);
    pub const RTL: Atom = Atom(1543);
    pub const RUBY_TEXT: Atom = Atom(1544);
    pub const RUNNING: Atom = Atom(1545);
    pub const SAFE: Atom = Atom(1546);
    pub const SANS_SERIF: Atom = Atom(1547);
    pub const SATURATION: Atom = Atom(1548);
    pub const SCALE_DOWN: Atom = Atom(1549);
    pub const SCAN: Atom = Atom(1550);
    pub const SCREEN: Atom = Atom(1551);
    pub const SCRIPTING: Atom = Atom(1552);
    pub const SCROLL: Atom = Atom(1553);
    pub const SCROLL_STATE: Atom = Atom(1554);
    pub const SEARCHFIELD: Atom = Atom(1555);
    pub const SEEKING: Atom = Atom(1556);
    pub const SELECTION: Atom = Atom(1557);
    pub const SELECTOR: Atom = Atom(1558);
    pub const SELF: Atom = Atom(1559);
    pub const SELF_END: Atom = Atom(1560);
    pub const SELF_START: Atom = Atom(1561);
    pub const SEMI_CONDENSED: Atom = Atom(1562);
    pub const SEMI_EXPANDED: Atom = Atom(1563);
    pub const SEPARATE: Atom = Atom(1564);
    pub const SERIF: Atom = Atom(1565);
    pub const SHORTER: Atom = Atom(1566);
    pub const SHOW: Atom = Atom(1567);
    pub const SIDEWAYS: Atom = Atom(1568);
    pub const SIDEWAYS_LR: Atom = Atom(1569);
    pub const SIDEWAYS_RIGHT: Atom = Atom(1570);
    pub const SIDEWAYS_RL: Atom = Atom(1571);
    pub const SIGN: Atom = Atom(1572);
    pub const SIN: Atom = Atom(1573);
    pub const SLASHED_ZERO: Atom = Atom(1574);
    pub const SLOTTED: Atom = Atom(1575);
    pub const SMALL_CAPS: Atom = Atom(1576);
    pub const SMALL_CAPTION: Atom = Atom(1577);
    pub const SMALLER: Atom = Atom(1578);
    pub const SMOOTH: Atom = Atom(1579);
    pub const SOFT_LIGHT: Atom = Atom(1580);
    pub const SOLID: Atom = Atom(1581);
    pub const SPACE: Atom = Atom(1582);
    pub const SPACE_ALL: Atom = Atom(1583);
    pub const SPACE_AROUND: Atom = Atom(1584);
    pub const SPACE_BETWEEN: Atom = Atom(1585);
    pub const SPACE_EVENLY: Atom = Atom(1586);
    pub const SPACE_FIRST: Atom = Atom(1587);
    pub const SPELLING_ERROR: Atom = Atom(1588);
    pub const SQRT: Atom = Atom(1589);
    pub const SQUARE: Atom = Atom(1590);
    pub const SRGB: Atom = Atom(1591);
    pub const SRGB_LINEAR: Atom = Atom(1592);
    pub const STABLE: Atom = Atom(1593);
    pub const STACKED_FRACTIONS: Atom = Atom(1594);
    pub const STALLED: Atom = Atom(1595);
    pub const STANDARD: Atom = Atom(1596);
    pub const STATE: Atom = Atom(1597);
    pub const STATIC: Atom = Atom(1598);
    pub const STATUS_BAR: Atom = Atom(1599);
    pub const STEP_END: Atom = Atom(1600);
    pub const STEP_START: Atom = Atom(1601);
    pub const STEPS: Atom = Atom(1602);
    pub const STICKY: Atom = Atom(1603);
    pub const STRETCH: Atom = Atom(1604);
    pub const STRICT: Atom = Atom(1605);
    pub const STROKE_BOX: Atom = Atom(1606);
    pub const SUBGRID: Atom = Atom(1607);
    pub const SUBTRACT: Atom = Atom(1608);
    pub const SUPER: Atom = Atom(1609);
    pub const SUPPORTS: Atom = Atom(1610);
    pub const SVB: Atom = Atom(1611);
    pub const SVH: Atom = Atom(1612);
    pub const SVI: Atom = Atom(1613);
    pub const SVMAX: Atom = Atom(1614);
    pub const SVMIN: Atom = Atom(1615);
    pub const SVW: Atom = Atom(1616);
    pub const SYNTAX: Atom = Atom(1617);
    pub const SYSTEM_UI: Atom = Atom(1618);
    pub const TABLE_CAPTION: Atom = Atom(1619);
    pub const TABLE_CELL: Atom = Atom(1620);
    pub const TABLE_COLUMN: Atom = Atom(1621);
    pub const TABLE_COLUMN_GROUP: Atom = Atom(1622);
    pub const TABLE_FOOTER_GROUP: Atom = Atom(1623);
    pub const TABLE_HEADER_GROUP: Atom = Atom(1624);
    pub const TABLE_ROW: Atom = Atom(1625);
    pub const TABLE_ROW_GROUP: Atom = Atom(1626);
    pub const TABULAR_NUMS: Atom = Atom(1627);
    pub const TAN: Atom = Atom(1628);
    pub const TARGET_TEXT: Atom = Atom(1629);
    pub const TARGET_WITHIN: Atom = Atom(1630);
    pub const TB: Atom = Atom(1631);
    pub const TB_RL: Atom = Atom(1632);
    pub const TEXT_BEFORE_EDGE: Atom = Atom(1633);
    pub const TEXT_BOTTOM: Atom = Atom(1634);
    pub const TEXT_TOP: Atom = Atom(1635);
    pub const TEXTFIELD: Atom = Atom(1636);
    pub const THICK: Atom = Atom(1637);
    pub const THIN: Atom = Atom(1638);
    pub const TITLING_CAPS: Atom = Atom(1639);
    pub const TO_ZERO: Atom = Atom(1640);
    pub const TRACK_REVERSE: Atom = Atom(1641);
    pub const TRIM_ALL: Atom = Atom(1642);
    pub const TRIM_BOTH: Atom = Atom(1643);
    pub const TRIM_START: Atom = Atom(1644);
    pub const TRUE: Atom = Atom(1645);
    pub const TURN: Atom = Atom(1646);
    pub const UI_MONOSPACE: Atom = Atom(1647);
    pub const UI_ROUNDED: Atom = Atom(1648);
    pub const UI_SANS_SERIF: Atom = Atom(1649);
    pub const UI_SERIF: Atom = Atom(1650);
    pub const ULTRA_CONDENSED: Atom = Atom(1651);
    pub const ULTRA_EXPANDED: Atom = Atom(1652);
    pub const UNDERLINE: Atom = Atom(1653);
    pub const UNICASE: Atom = Atom(1654);
    pub const UNSAFE: Atom = Atom(1655);
    pub const UNSET: Atom = Atom(1656);
    pub const UP: Atom = Atom(1657);
    pub const UPDATE: Atom = Atom(1658);
    pub const UPPER_ALPHA: Atom = Atom(1659);
    pub const UPPER_LATIN: Atom = Atom(1660);
    pub const UPPER_ROMAN: Atom = Atom(1661);
    pub const UPPERCASE: Atom = Atom(1662);
    pub const UPRIGHT: Atom = Atom(1663);
    pub const URL: Atom = Atom(1664);
    pub const USER_INVALID: Atom = Atom(1665);
    pub const USER_VALID: Atom = Atom(1666);
    pub const VALID: Atom = Atom(1667);
    pub const VB: Atom = Atom(1668);
    pub const VERTICAL: Atom = Atom(1669);
    pub const VERTICAL_LR: Atom = Atom(1670);
    pub const VERTICAL_RL: Atom = Atom(1671);
    pub const VH: Atom = Atom(1672);
    pub const VI: Atom = Atom(1673);
    pub const VIDEO_DYNAMIC_RANGE: Atom = Atom(1674);
    pub const VIEW_BOX: Atom = Atom(1675);
    pub const VIEW_TRANSITION: Atom = Atom(1676);
    pub const VIEW_TRANSITION_GROUP: Atom = Atom(1677);
    pub const VIEW_TRANSITION_IMAGE_PAIR: Atom = Atom(1678);
    pub const VIEW_TRANSITION_NEW: Atom = Atom(1679);
    pub const VIEW_TRANSITION_OLD: Atom = Atom(1680);
    pub const VISIBLE: Atom = Atom(1681);
    pub const VISIBLEFILL: Atom = Atom(1682);
    pub const VISIBLEPAINTED: Atom = Atom(1683);
    pub const VISIBLESTROKE: Atom = Atom(1684);
    pub const VISITED: Atom = Atom(1685);
    pub const VMAX: Atom = Atom(1686);
    pub const VMIN: Atom = Atom(1687);
    pub const VOLUME_LOCKED: Atom = Atom(1688);
    pub const VW: Atom = Atom(1689);
    pub const W: Atom = Atom(1690);
    pub const WAIT: Atom = Atom(1691);
    pub const WAVY: Atom = Atom(1692);
    pub const WEIGHT: Atom = Atom(1693);
    pub const WHERE: Atom = Atom(1694);
    pub const WRAP_REVERSE: Atom = Atom(1695);
    pub const X_LARGE: Atom = Atom(1696);
    pub const X_SMALL: Atom = Atom(1697);
    pub const XX_LARGE: Atom = Atom(1698);
    pub const XX_SMALL: Atom = Atom(1699);
    pub const XXX_LARGE: Atom = Atom(1700);
    pub const XYZ: Atom = Atom(1701);
    pub const XYZ_D50: Atom = Atom(1702);
    pub const XYZ_D65: Atom = Atom(1703);
    pub const Z: Atom = Atom(1704);
    pub const ZOOM_IN: Atom = Atom(1705);
    pub const ZOOM_OUT: Atom = Atom(1706);
}
