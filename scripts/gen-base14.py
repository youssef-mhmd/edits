"""Widths of the standard PDF fonts (Helvetica, Times, Courier and their
bold and italic faces) for crates/edits-edit/src/content/base14.rs.

PDF files may use these fonts without widths; readers must know them. Arial
and Times New Roman are made to the same widths as Helvetica and Times, so
the tables are read from them (Windows' fonts folder) by glyph name, in
units of 1/1000 em. Courier is 600 everywhere.

    uv run --no-project --with fonttools python -I scripts/gen-base14.py
"""

import os

from fontTools.ttLib import TTFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FONTS = os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts")
OUT = os.path.join(ROOT, "crates", "edits-edit", "src", "content", "base14.rs")

FACES = [
    ("Helvetica", "arial.ttf"),
    ("Helvetica-Bold", "arialbd.ttf"),
    ("Helvetica-Oblique", "ariali.ttf"),
    ("Helvetica-BoldOblique", "arialbi.ttf"),
    ("Times-Roman", "times.ttf"),
    ("Times-Bold", "timesbd.ttf"),
    ("Times-Italic", "timesi.ttf"),
    ("Times-BoldItalic", "timesbi.ttf"),
]

# Glyph names the tables cover: every name the base encodings use.
NAMES_RS = os.path.join(ROOT, "crates", "edits-edit", "src", "content", "encoding.rs")


def names():
    import re

    src = open(NAMES_RS, encoding="utf-8").read()
    found = set(re.findall(r'"([A-Za-z][A-Za-z0-9]*)"', src))
    return sorted(found)


def widths(path, wanted):
    f = TTFont(path)
    upm = f["head"].unitsPerEm
    hmtx = f["hmtx"].metrics
    cmap = f.getBestCmap()
    # Glyph names through Unicode, so the font's own glyph names do not matter.
    out = {}
    for n in wanted:
        u = unicode_of(n)
        if u is None or u not in cmap:
            continue
        adv = hmtx[cmap[u]][0]
        out[n] = round(adv * 1000 / upm)
    return out


def unicode_of(name):
    from fontTools import agl

    t = agl.toUnicode(name)
    return ord(t) if len(t) == 1 else None


def tail():
    """What follows the table in the file now (x_height and its tests),
    kept as it is."""
    try:
        with open(OUT, encoding="utf-8", newline="") as f:
            text = f.read()
    except FileNotFoundError:
        return ""
    end = text.find("\n];\n")
    return text[end + 4 :] if end >= 0 else ""


def main():
    wanted = names()
    lines = [
        "//! Widths of the standard fonts by glyph name, 1/1000 em. Made by",
        "//! scripts/gen-base14.py from Arial and Times New Roman, which share",
        "//! Helvetica's and Times' widths. Courier is 600 everywhere.",
        "",
        "/// (font, [(glyph name, width)])",
        "pub const WIDTHS: &[(&str, &[(&str, u16)])] = &[",
    ]
    for face, file in FACES:
        w = widths(os.path.join(FONTS, file), wanted)
        lines.append(f'    ("{face}", &[')
        for n in sorted(w):
            lines.append(f'        ("{n}", {w[n]}),')
        lines.append("    ]),")
    lines.append("];")
    rest = tail()
    with open(OUT, "w", encoding="utf-8", newline="") as f:
        f.write("\n".join(lines) + "\n" + rest)
    print("wrote", OUT, len(wanted), "names")


main()
