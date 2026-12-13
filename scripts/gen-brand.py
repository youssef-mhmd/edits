"""Brand assets for edits: the book cursor symbol, the app icon, the file
icons (PDF, DOCX, EDOC) and the name set beside the symbol. Writes SVG
masters to brand/.

The letters of "edits" and of the file labels are IBM Plex Sans Arabic Bold
(OFL, bundled in crates/edits-text/fonts) turned into outlines, so no font is
needed to show them.

    uv run --no-project --with fonttools python -I scripts/gen-brand.py

Then scripts/gen-brand-icons.py renders the PNG and ICO files.
"""

import math
import os

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "brand")
FONT = os.path.join(ROOT, "crates", "edits-text", "fonts", "IBMPlexSansArabic-Bold.ttf")

# Colours (docs/brand.md).
COBALT = "#2B4EE6"
COBALT_LIGHT = "#4466F5"
COBALT_DARK = "#1F37C2"
PAGE_LIGHT = "#7F95F2"  # the right-hand page on light backgrounds
PAGE_PALE = "#C3CDF9"  # the right-hand page on the cobalt tile
CORAL = "#FF6A3D"
INK = "#141A33"
PDF_RED = "#E0262B"

# File types: label, colour of the label band and of the turned corner.
FILE_TYPES = [("pdf", "PDF", PDF_RED), ("docx", "DOCX", COBALT), ("edoc", "EDOC", INK)]


def svg(body, w=256, h=256):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">'
        f"{body}</svg>\n"
    )


def write(name, text):
    with open(os.path.join(OUT, name), "w", encoding="utf-8", newline="") as f:
        f.write(text)


# --- The symbol -----------------------------------------------------------
# An open book seen from the front whose spine is a text cursor: reading and
# editing in one sign. On a 256 grid: the pages run from x 32 to 224 with
# curved tops and bottoms, the cursor stands from y 28 to 228. `small` is
# the cut for 16-32 px: wider gaps beside the cursor and a heavier cursor so
# the three parts stay apart.


def book_parts(small=False):
    if small:
        left = "M110 74C90 54 58 48 24 56V196C58 188 90 192 110 212Z"
        right = "M146 74C166 54 198 48 232 56V196C198 188 166 192 146 212Z"
        beam = "M104 20H152V40H137V216H152V236H104V216H119V40H104Z"
    else:
        left = "M118 78C96 58 64 54 32 62V190C64 182 96 186 118 206Z"
        right = "M138 78C160 58 192 54 224 62V190C192 182 160 186 138 206Z"
        beam = "M110 28H146V42H135V214H146V228H110V214H121V42H110Z"
    return left, right, beam


def symbol(left_page, right_page=None, cursor=None, small=False, transform=""):
    left, right, beam = book_parts(small)
    t = f' transform="{transform}"' if transform else ""
    return (
        f'<g{t}><path d="{left}" fill="{left_page}"/>'
        f'<path d="{right}" fill="{right_page or left_page}"/>'
        f'<path d="{beam}" fill="{cursor or left_page}"/></g>'
    )


def placed(scale, cx, cy, small=False, colours=(COBALT, PAGE_LIGHT, CORAL)):
    """The symbol scaled by `scale` with its centre (128, 128) at (cx, cy)."""
    tx, ty = cx - 128 * scale, cy - 128 * scale
    return symbol(*colours, small=small, transform=f"translate({tx:.2f} {ty:.2f}) scale({scale})")


# --- Letters as outlines ----------------------------------------------------

font = TTFont(FONT)
glyphs = font.getGlyphSet()
cmap = font.getBestCmap()
UPM = font["head"].unitsPerEm
CAP = font["OS/2"].sCapHeight


def text_paths(text, size, x, baseline, fill, tracking=0.0):
    """`text` as outlined paths, `size` px per em, starting at x on `baseline`."""
    k = size / UPM
    parts = []
    for ch in text:
        name = cmap[ord(ch)]
        pen = SVGPathPen(glyphs)
        glyphs[name].draw(TransformPen(pen, (k, 0, 0, -k, x, baseline)))
        parts.append(f'<path d="{pen.getCommands()}" fill="{fill}"/>')
        x += glyphs[name].width * k + tracking * size
    return "".join(parts), x


def text_width(text, size, tracking=0.0):
    k = size / UPM
    w = sum(glyphs[cmap[ord(c)]].width * k for c in text)
    return w + tracking * size * (len(text) - 1)


def label(text, cx, cy, cap_px, fill):
    """`text` with capitals `cap_px` tall, centred on (cx, cy)."""
    size = cap_px * UPM / CAP
    w = text_width(text, size, 0.06)
    letters, _ = text_paths(text, size, cx - w / 2, cy + cap_px / 2, fill, 0.06)
    return letters


# --- Files ------------------------------------------------------------------

os.makedirs(OUT, exist_ok=True)

# Symbol masters: colour, one colour black and white, and the small cuts.
write("symbol.svg", svg(symbol(COBALT, PAGE_LIGHT, CORAL)))
write("symbol-black.svg", svg(symbol("#000")))
write("symbol-white.svg", svg(symbol("#fff")))
write("symbol-small.svg", svg(symbol(COBALT, PAGE_LIGHT, CORAL, small=True)))
write("symbol-small-black.svg", svg(symbol("#000", small=True)))


def app_icon(small=False):
    """1024 px app icon: the symbol on a cobalt tile, pages white and pale."""
    k = 2.6 if not small else 2.9
    return svg(
        "<defs><linearGradient id='g' x1='0' y1='0' x2='1' y2='1'>"
        f"<stop offset='0' stop-color='{COBALT_LIGHT}'/><stop offset='1' stop-color='{COBALT_DARK}'/>"
        "</linearGradient></defs>"
        "<rect x='64' y='64' width='896' height='896' rx='216' fill='url(#g)'/>"
        + placed(k, 512, 512, small, ("#fff", PAGE_PALE, CORAL)),
        1024,
        1024,
    )


write("app-icon.svg", app_icon())
write("app-icon-small.svg", app_icon(small=True))

# File icons: an upright page with a cobalt edge, the symbol above a band
# with the file type, and the turned corner in the band's colour. The small
# versions (16-32 px) have no letters, a heavier edge and a larger symbol.
X, Y, W, H, C, R = 54, 16, 148, 224, 44, 10


def page_path(inset=0):
    x0, y0, x1, y1 = X + inset, Y + inset, X + W - inset, Y + H - inset
    r = R
    return (
        f"M{x0 + r} {y0}H{x1 - C}L{x1} {y0 + C}V{y1 - r}A{r} {r} 0 0 1 {x1 - r} {y1}"
        f"H{x0 + r}A{r} {r} 0 0 1 {x0} {y1 - r}V{y0 + r}A{r} {r} 0 0 1 {x0 + r} {y0}Z"
    )


def file_icon(text, colour, small=False):
    edge = 12 if small else 6
    body = f'<path d="{page_path()}" fill="#fff" stroke="{COBALT}" stroke-width="{edge}" stroke-linejoin="round"/>'
    body += f'<path d="M{X + W - C} {Y}L{X + W} {Y + C}H{X + W - C + 8}A8 8 0 0 1 {X + W - C} {Y + C - 8}Z" fill="{colour}"/>'
    if small:
        body += f'<path d="M{X} 168H{X + W}V216H{X}Z" fill="{colour}"/>'
        body += placed(0.44, X + W / 2, 98, small=True)
    else:
        body += f'<path d="M{X} 172H{X + W}V216H{X}Z" fill="{colour}"/>'
        body += label(text, X + W / 2, 194, 24 if len(text) < 4 else 20, "#fff")
        body += placed(0.38, X + W / 2, 96)
    return svg(body)


for ext, text, colour in FILE_TYPES:
    write(f"{ext}-file.svg", file_icon(text, colour))
    write(f"{ext}-file-small.svg", file_icon(text, colour, small=True))

# The name beside the symbol (horizontal) and under it (stacked). The d's
# ascender is as tall as the pages' outer edge (128 units); baselines sit on
# the pages' outer bottom corners.
bp = BoundsPen(glyphs)
glyphs[cmap[ord("d")]].draw(bp)
d_height = bp.bounds[3]  # ascender of d above the baseline, font units
NAME_SIZE = 140 * UPM / d_height  # the d stands 140 px tall


def lockup(ink, colours):
    x = 256 + 24
    letters, end = text_paths("edits", NAME_SIZE, x, 198, ink, -0.01)
    w = math.ceil(end + 12)
    return svg(symbol(*colours) + letters, w, 256)


write("lockup.svg", lockup(INK, (COBALT, PAGE_LIGHT, CORAL)))
write("lockup-white.svg", lockup("#fff", ("#fff", "#fff", CORAL)))
write("lockup-black.svg", lockup("#000", ("#000",)))


def stacked(ink):
    size = NAME_SIZE * 0.9
    w = text_width("edits", size, -0.01)
    width = max(256, math.ceil(w + 24))
    letters, _ = text_paths("edits", size, width / 2 - w / 2, 380, ink, -0.01)
    return svg(symbol(COBALT, PAGE_LIGHT, CORAL, transform=f"translate({width / 2 - 128:.1f} 0)") + letters, width, 410)


write("lockup-stacked.svg", stacked(INK))
print("wrote", sorted(os.listdir(OUT)))

# The title bar's logo (ui/src/logo.ts): the small cut in the text colour.
left, right, beam = book_parts(small=True)
logo = (
    '<svg viewBox="12 12 232 232" width="16" height="16" fill="currentColor">'
    f'<path d="{left}"/><path d="{right}"/><path d="{beam}"/></svg>'
)
with open(os.path.join(ROOT, "ui", "src", "logo.ts"), "w", encoding="utf-8", newline="") as f:
    f.write(
        "// The edits symbol (small cut) for the title bar. Written by scripts/gen-brand.py.\n"
        f"export const LOGO_SVG =\n  '{logo}';\n"
    )
