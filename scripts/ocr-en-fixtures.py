"""Builds the English OCR fixtures in corpus/files/ocr-en (8-bit grayscale PNG, 1700 px wide, 200 dpi on letter).

Run from the repo root with a release edits-bench (cargo build --release -p edits-bench) and the corpus present:

    uv run --python 3.12 --with pillow==13.0.0 python -I scripts/ocr-en-fixtures.py

Fixtures: 10 clean Latin pages, 2 scans (edits-bench make-scan: noise, skew), one page turned 4 degrees, one Arabic+English
page (generated/arabic-mixed.pdf) and one blank page. Output names are the JSON names in tests/ocr-en.
"""

import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / "target" / "release" / "edits-bench.exe"
CORPUS = ROOT / "corpus" / "files"
OUT = CORPUS / "ocr-en"
WIDTH = 1700

CLEAN = [
    ("synthetic-latin", "synthetic/latin-text-20p.pdf", 0),
    ("arxiv-attention", "latex/arxiv-1706.03762.pdf", 0),
    ("arxiv-resnet", "latex/arxiv-1512.03385.pdf", 2),
    ("word-report-calibri", "word/report-calibri.pdf", 0),
    ("word-letter-arial", "word/letter-arial.pdf", 0),
    ("word-newsletter", "word/newsletter-columns.pdf", 0),
    ("real-data-science", "real/data-science-en.pdf", 1),
    ("real-numpy", "real/numpy_notebook.pdf", 0),
    ("real-agent-assignment", "real/agent_assignment.pdf", 0),
    ("real-lec2-notes", "real/Lec 2 - Notes.pdf", 1),
]
# make-scan writes a scanned copy (150 dpi grey, skew +-0.5 degrees, toner noise); page 0 is used.
SCANS = [
    ("scan-letter-arial", "word/letter-arial.pdf"),
    ("scan-report-cambria", "word/report-cambria.pdf"),
]
# A clean page turned 4 degrees (white fill, bicubic): boxes must follow skewed text.
ROTATED = ("rotated-report-calibri", "word/report-calibri.pdf", 0, 4.0)
MIXED = ("mixed-arabic-english", "generated/arabic-mixed.pdf", 0)


def render(pdf: Path, page: int, out: Path) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        rgba = Path(tmp) / "page.png"
        subprocess.run([str(BENCH), "render-png", str(pdf), str(page), str(rgba), str(WIDTH)], check=True)
        Image.open(rgba).convert("L").save(out)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for name, src, page in CLEAN:
        render(CORPUS / src, page, OUT / f"{name}.png")
    for name, src in SCANS:
        with tempfile.TemporaryDirectory() as tmp:
            scan = Path(tmp) / "scan.pdf"
            subprocess.run([str(BENCH), "make-scan", str(CORPUS / src), str(scan)], check=True)
            render(scan, 0, OUT / f"{name}.png")
    name, src, page, angle = ROTATED
    with tempfile.TemporaryDirectory() as tmp:
        flat = Path(tmp) / "flat.png"
        render(CORPUS / src, page, flat)
        Image.open(flat).rotate(angle, resample=Image.BICUBIC, fillcolor=255).save(OUT / f"{name}.png")
    name, src, page = MIXED
    render(CORPUS / src, page, OUT / f"{name}.png")
    Image.new("L", (WIDTH, 2200), 255).save(OUT / "blank.png")
    print(len(list(OUT.glob("*.png"))), "fixtures in", OUT)


if __name__ == "__main__":
    sys.exit(main())
