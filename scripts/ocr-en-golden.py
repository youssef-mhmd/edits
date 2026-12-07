"""Reference outputs for the English OCR port: RapidOCR running the pinned PP-OCRv5 mobile models.

Run from the repo root (fixtures first: scripts/ocr-en-fixtures.py):

    uv run --python 3.12 --with rapidocr==3.10.0 --with onnxruntime==1.31.1 --with pillow==13.0.0 \
        python -I scripts/ocr-en-golden.py corpus/files/ocr-en tests/ocr-en

Reads every PNG in IMAGES (8-bit grey) and writes OUT/<name>.json:
{ "params", "width", "height", "lines": [{ "corners": [[x,y]x4], "text", "score" }] }.
The grey image goes to RapidOCR as 3 identical channels. The models are vendor/ocr/latin-det-v5.onnx
and latin-rec-v5-en.onnx (the character list is read from the rec model's metadata; it equals
latin-dict-en.txt). No direction classifier, no RapidOCR resizing or padding of the page, no score
filter (text_score 0): the port sees the same pixels and later tasks filter by score themselves.
Coordinates are rounded to 1 decimal, scores to 4.
"""

import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from rapidocr import RapidOCR

ROOT = Path(__file__).resolve().parent.parent
VENDOR = ROOT / "vendor" / "ocr"

PARAMS = {
    "det": {
        "limit_side_len": 960,
        "limit_type": "max",
        "mean": [0.485, 0.456, 0.406],
        "std": [0.229, 0.224, 0.225],
        "thresh": 0.3,
        "box_thresh": 0.6,
        "unclip_ratio": 1.5,
        "use_dilation": False,
        "score_mode": "fast",
        "max_candidates": 1000,
    },
    "rec": {
        "rec_img_shape": [3, 48, 320],
        "rec_batch_num": 6,
        "height": 48,
        # rapidocr 3.10.0 has no width cap: a batch is padded to the widest crop (width/height ratio, at least 320/48).
        "max_width": None,
        "normalise": "(x/255-0.5)/0.5",
    },
    "det_min_box_side": 3,
    "global": {"text_score": 0.0, "use_cls": False, "use_preprocess_img": False, "use_vertical_padding": False},
}


def engine() -> RapidOCR:
    d, r = PARAMS["det"], PARAMS["rec"]
    return RapidOCR(
        params={
            "Global.text_score": 0.0,
            "Global.use_cls": False,
            "Global.use_preprocess_img": False,
            "Global.use_vertical_padding": False,
            "Det.model_path": str(VENDOR / "latin-det-v5.onnx"),
            "Det.limit_side_len": d["limit_side_len"],
            "Det.limit_type": d["limit_type"],
            "Det.mean": d["mean"],
            "Det.std": d["std"],
            "Det.thresh": d["thresh"],
            "Det.box_thresh": d["box_thresh"],
            "Det.unclip_ratio": d["unclip_ratio"],
            "Det.use_dilation": d["use_dilation"],
            "Det.score_mode": d["score_mode"],
            "Det.max_candidates": d["max_candidates"],
            "Rec.model_path": str(VENDOR / "latin-rec-v5-en.onnx"),
            "Rec.rec_img_shape": r["rec_img_shape"],
            "Rec.rec_batch_num": r["rec_batch_num"],
        }
    )


def main(images: Path, out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    ocr = engine()
    for png in sorted(images.glob("*.png")):
        img = Image.open(png)
        assert img.mode == "L", f"{png} is not 8-bit grey"
        grey = np.asarray(img)
        rgb = np.stack([grey, grey, grey], axis=-1)
        res = ocr(rgb)
        lines = []
        if res.boxes is not None and res.txts:
            for box, txt, score in zip(res.boxes, res.txts, res.scores):
                lines.append(
                    {
                        "corners": [[round(float(x), 1), round(float(y), 1)] for x, y in box],
                        "text": txt,
                        "score": round(float(score), 4),
                    }
                )
        doc = {"params": PARAMS, "width": img.width, "height": img.height, "lines": lines}
        with open(out / f"{png.stem}.json", "w", encoding="utf-8", newline="") as f:
            json.dump(doc, f, ensure_ascii=False, indent=1)
            f.write("\n")
        print(f"{png.stem}: {len(lines)} lines")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
