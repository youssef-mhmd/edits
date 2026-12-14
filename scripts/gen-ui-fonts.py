"""Writes the interface's fonts: IBM Plex Sans Arabic Regular and Bold
(crates/edits-text/fonts, OFL) as WOFF2 in ui/public/fonts (preloaded by ui/index.html).

    uv run --with fonttools --with brotli python -I scripts/gen-ui-fonts.py
"""
from pathlib import Path

from fontTools.ttLib import TTFont

root = Path(__file__).resolve().parent.parent
for weight in ("Regular", "Bold"):
    src = root / "crates/edits-text/fonts" / f"IBMPlexSansArabic-{weight}.ttf"
    out = root / "ui/public/fonts" / f"IBMPlexSansArabic-{weight}.woff2"
    font = TTFont(src)
    font.flavor = "woff2"
    font.save(out)
    print(out.name, out.stat().st_size)
