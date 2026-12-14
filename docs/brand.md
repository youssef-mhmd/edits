# Brand

## The symbol

An open book seen from the front whose spine is a text cursor: reading and editing in one sign. The left page is cobalt, the right page lighter, as if it were turning; the cursor is coral.

![symbol](../brand/symbol.png)

The masters are in `brand/` and are made by `scripts/gen-brand.py`. Never edit the SVGs by hand: change the script and run it again.

```powershell
uv run --no-project --with fonttools python -I scripts/gen-brand.py   # SVG masters, ui/src/logo.ts
npx prettier --write ui/src/logo.ts
python -I scripts/gen-brand-icons.py                                  # ICO and PNG files
npx tauri icon brand/app-icon.png -o <temp folder>                    # then copy icon.icns to src-tauri/icons
```

| File | Use |
|---|---|
| `symbol.svg` | The symbol in colour (cobalt and light pages, coral cursor) |
| `symbol-black.svg`, `symbol-white.svg` | One colour, on light or dark backgrounds |
| `symbol-small.svg`, `symbol-small-black.svg` | 32 px and smaller: wider gaps beside a heavier cursor |
| `app-icon.svg`, `app-icon-small.svg` | The app icon: white and pale pages and the coral cursor on a flat cobalt tile |
| `pdf-file.svg`, `docx-file.svg`, `edoc-file.svg` | File icons: an upright page, the symbol, and a band with the file type; the edge and the turned corner have the band's colour |
| `*-file-small.svg` | The file icons at 32 px and smaller: no letters, a heavier edge |
| `lockup.svg`, `lockup-white.svg`, `lockup-black.svg` | The symbol with the name beside it |
| `lockup-stacked.svg` | The name under the symbol |

The app icon and the file icons are kept apart on purpose: the app is a tile, files are pages. The installer gives PDF and edits documents their icons (`pdf.ico`, `edoc.ico`); `docx.ico` is made for when edits opens Word files.

## Colours

| Name | HEX | RGB | Use |
|---|---|---|---|
| Cobalt | `#2B4EE6` | 43 78 230 | The left page, the app tile, the interface accent, the DOCX band and edge |
| Page light | `#7F95F2` | 127 149 242 | The right page on light backgrounds |
| Page pale | `#C3CDF9` | 195 205 249 | The right page on the cobalt tile |
| Cobalt light | `#4466F5` | 68 102 245 | The symbol's left page on dark (interface only) |
| Cobalt dark | `#1F37C2` | 31 55 194 | Accent text on Paper (interface only) |
| Coral | `#FF6A3D` | 255 106 61 | The cursor only |
| PDF red | `#E0262B` | 224 38 43 | The PDF band, edge and corner only |
| Ink | `#141A33` | 20 26 51 | The name, text on light backgrounds, the EDOC band and edge |

White on cobalt has a contrast of 6.3:1. Coral is never used for text. In the interface the colours are CSS variables (`--brand`, `--brand-light`, `--brand-dark`, `--brand-cursor` in `ui/src/app.css`). The title bar shows the symbol itself, no tile, in `--logo-left`, `--logo-right` and `--logo-cursor`: the small cut in its own colours on both themes.

## Type

The name is IBM Plex Sans Arabic Bold (OFL), turned into outlines, so no font is needed to show it. The same family is the one edits embeds in PDFs, and it covers Arabic for an Arabic name later.

## The interface

Two themes, both quiet so the page is the brightest thing on screen:

- **Paper** (light): warm off-white bars `#FBFAF7` on `#F6F4F0`, pages on `#EDEAE4`, text in Ink. Cobalt is the accent.
- **Graphite** (dark): warm near-blacks, bars `#1C1B19` on `#161513`, pages on `#0F0E0D`. The accent is Page light (`#7F95F2`), since cobalt is too dark to read on grey.

Cobalt marks what is chosen: the open ribbon tab's underline, the tool in use, the current page. Coral is the cursor: the text caret, the edge of the document tab in front, and the caret drawn in text icons. The interface is set in IBM Plex Sans Arabic (Regular and Bold). The icons are edits' own: one 1.75 stroke on a 24 grid with square ends and sharp corners, like the cursor's serifs (`scripts/gen-icons.mjs`).

## Use

- **Clear space:** keep the cursor's serif width (36 units of 256) free on every side.
- **Smallest size:** the symbol at 16 px (small cut); the name beside it at 20 px high.
- **Backgrounds:** colour on white or light grey; white on cobalt or on dark; black or white where only one colour prints.
- **Don't:** turn, stretch or outline the symbol; change the cursor's colour to anything but coral or the symbol's own colour, or swap the two pages' shades; put the colour symbol on a busy photo; add shadows or effects.

## Notes

- A trademark search has not been done. Do one before relying on the name and symbol commercially.
- Windows shows the PDF file icon only where edits is the default app for PDF files; otherwise Explorer shows the default app's icon.
- The cursor is coral on every file icon; only the band and the turned corner change with the file type.
