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
| `pdf-file.svg`, `docx-file.svg`, `edoc-file.svg` | File icons: an upright page with a cobalt edge, the symbol, and a band with the file type; the turned corner has the band's colour |
| `*-file-small.svg` | The file icons at 32 px and smaller: no letters, a heavier edge |
| `lockup.svg`, `lockup-white.svg`, `lockup-black.svg` | The symbol with the name beside it |
| `lockup-stacked.svg` | The name under the symbol |

The app icon and the file icons are kept apart on purpose: the app is a tile, files are pages. The installer gives PDF and edits documents their icons (`pdf.ico`, `edoc.ico`); `docx.ico` is made for when edits opens Word files.

## Colours

| Name | HEX | RGB | Use |
|---|---|---|---|
| Cobalt | `#2B4EE6` | 43 78 230 | The left page, the app tile, file icon edges, the interface accent, the DOCX band |
| Page light | `#7F95F2` | 127 149 242 | The right page on light backgrounds |
| Page pale | `#C3CDF9` | 195 205 249 | The right page on the cobalt tile |
| Cobalt light | `#4466F5` | 68 102 245 | The light theme's title bar gradient (interface only) |
| Cobalt dark | `#1F37C2` | 31 55 194 | The light theme's title bar gradient (interface only) |
| Coral | `#FF6A3D` | 255 106 61 | The cursor only |
| PDF red | `#E0262B` | 224 38 43 | The PDF band and corner only |
| Ink | `#141A33` | 20 26 51 | The name, text on light backgrounds, the EDOC band |

White on cobalt has a contrast of 6.3:1. Coral is never used for text. In the interface the colours are CSS variables (`--brand`, `--brand-light`, `--brand-dark`, `--brand-cursor` in `ui/src/app.css`). The title bar shows the symbol itself, no tile, in `--logo-left`, `--logo-right` and `--logo-cursor`: the colour symbol on the dark theme's bar, white and pale pages on the light theme's blue bar.

## Type

The name is IBM Plex Sans Arabic Bold (OFL), turned into outlines, so no font is needed to show it. The same family is the one edits embeds in PDFs, and it covers Arabic for an Arabic name later.

## Use

- **Clear space:** keep the cursor's serif width (36 units of 256) free on every side.
- **Smallest size:** the symbol at 16 px (small cut); the name beside it at 20 px high.
- **Backgrounds:** colour on white or light grey; white on cobalt or on dark; black or white where only one colour prints.
- **Don't:** turn, stretch or outline the symbol; change the cursor's colour to anything but coral or the symbol's own colour, or swap the two pages' shades; put the colour symbol on a busy photo; add shadows or effects.

## Notes

- A trademark search has not been done. Do one before relying on the name and symbol commercially.
- Windows shows the PDF file icon only where edits is the default app for PDF files; otherwise Explorer shows the default app's icon.
- The cursor is coral on every file icon; only the band and the turned corner change with the file type.
